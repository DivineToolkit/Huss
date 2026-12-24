//! Turns a ZZMI mod (its ini, vertex buffers, index buffers and textures) or a 3DMigoto frame dump (the txt
//! files the asset repos share) into a `huss_core::Model`.
//!
//! Space: the buffers are the game's left-handed space, Z-up, the character facing -Y, in metres. Huss wants
//! right-handed +Y up facing +Z, so (x, y, z) -> (-x, z, -y) with the triangle winding reversed (as League's
//! mirror), scaled like Deadlock (75 units per metre).
//!
//! There is no skeleton: a mod only carries per-vertex bone indices into the game's own skeleton, which is not
//! in it. The model stays in the pose it was exported in (the game's bind pose, arms out).

use crate::library;
use crate::ini::{self, Ini, Line};
use crate::source::{self, Source};
use huss_core::model::{Alpha, GameMaterial, GameShader, Image, Model, Part};
use std::collections::HashMap;

/// Units per metre, as Deadlock's (huss-deadlock DEADLOCK_SCALE): the camera, ground and lights already suit it.
pub const ZZZ_SCALE: f32 = 75.0;

fn to_huss(p: [f32; 3], scale: f32) -> [f32; 3] {
    [-p[0] * scale, p[2] * scale, -p[1] * scale]
}

fn f16(h: u16) -> f32 {
    let s = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = ((h >> 10) & 0x1f) as i32;
    let m = (h & 0x3ff) as f32;
    s * match e {
        0 => m * 2f32.powi(-24),
        31 => if m == 0.0 { f32::INFINITY } else { f32::NAN },
        _ => (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    }
}

fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// A vertex colour that changes nothing: normal outline width.
pub const NEUTRAL_COLOR: [u8; 4] = [128, 128, 0, 0];

/// One vertex's skinning as the game has it: four slots into its component's bone palette.
pub type Blend = ([u32; 4], [f32; 4]);

/// Collects vertices, parts and (shared) images into one model.
pub(crate) struct Builder {
    pub(crate) model: Model,
    /// Per vertex: its skinning (None: the buffer had none) and which vertex buffer it came from.
    pub(crate) blend: Vec<Option<Blend>>,
    pub(crate) group: Vec<u32>,
    groups: u32,
    /// What to tell the page while slow work runs.
    pub(crate) step: Option<Box<dyn Fn(&str) + Send>>,
    /// Lower-case texture path -> image index (None: it would not read).
    images: HashMap<String, Option<u32>>,
    pub(crate) warnings: Vec<String>,
    /// The agent the mod is for (its game rig, when extracted, gives the real skeleton, face and animations).
    pub(crate) agent: Option<String>,
    /// The face's colour map (mods never draw the face, but carry its texture).
    pub(crate) face_tex: Option<u32>,
    /// With no original from the asset repo: the game's own meshes are drawn for what the mod leaves to the game
    /// (gamerig::add_body); these are the hashes the mod draws over or hides, with their index ranges.
    pub(crate) game_body: Option<Vec<Touched>>,
    /// The mod's textures that swap the game's own by hash (`this = ...`): their look and image, to put on the
    /// game's meshes in place of the game texture they resemble.
    pub(crate) swaps: Vec<(Vec<f32>, u32)>,
    /// A mod that replaces pieces of a character drawn whole from the asset repo's original: its own groups come
    /// first, this many (gamerig::place_loose stands those off the body beside the character).
    pub(crate) pieces: Option<u32>,
    /// The vertex and index buffer files the mod names that are not in it (an incomplete upload).
    missing: Vec<String>,
    /// Part index -> the `match_first_index` of the TextureOverride that drew it (which submesh of the game's mesh it
    /// stands for).
    pub(crate) part_first: HashMap<usize, u32>,
    /// Each set of vertex buffers read (see `Loaded::links`).
    links: Vec<(String, Option<String>, Option<String>)>,
    /// A vertex buffer read was an object of the world's (see `WorldLayout`).
    world: bool,
    /// The model stands still: an object of the world, with no skeleton to move it (one bone holds it).
    still: bool,
    /// Textures decoded ahead, side by side (`prefetch`), by file identity: held for this load.
    pre: HashMap<String, std::sync::Arc<Image>>,
    /// Vertex group -> the game renderer whose draw drew it (the replay knows it; empty: drawn by more than one), so
    /// its vertices are placed where that renderer stands and its blend indices read in that renderer's bone list.
    pub(crate) renderer: HashMap<u32, String>,
    /// Renderers the rig has no mesh of (a weapon kept in its own Animator) that drew some of the model: their bone
    /// list and bind poses from the replay's draw table (Unity path hash, bind pose rows), so `gamerig::apply` skins
    /// what they drew with their own bones.
    pub(crate) table_bones: HashMap<String, Vec<(u32, [f32; 12])>>,
    /// The rig's faces (renderer names) the replay saw drawn as the game's face, its main draw let through as the
    /// game's mesh: `gamerig::apply` adds only those of the rig's faces (None, outside the replay: all of them).
    pub(crate) faces_kept: Option<std::collections::HashSet<String>>,
}

impl Builder {
    pub(crate) fn new(name: &str) -> Self {
        // cel shaded with outlines, as the game draws its characters
        let model = Model { name: name.to_string(), game: "zzz".into(), lit: false, toon: true, ..Default::default() };
        Builder { model, blend: Vec::new(), group: Vec::new(), groups: 0, step: None, images: HashMap::new(), warnings: Vec::new(), agent: None, face_tex: None, game_body: None, swaps: Vec::new(), pieces: None, missing: Vec::new(), pre: HashMap::new(), part_first: HashMap::new(), links: Vec::new(), world: false, still: false, renderer: HashMap::new(), table_bones: HashMap::new(), faces_kept: None }
    }

    /// One bone at the origin holding every vertex: a model that does not move.
    fn hold_still(&mut self) {
        let n = self.model.positions.len();
        self.model.bones = vec![huss_core::model::Bone { name: "root".into(), hash: huss_core::hash::elf("root"), parent: -1, t: [0.0; 3], r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] }];
        self.model.joints = vec![[0; 4]; n];
        self.model.weights = vec![[1.0, 0.0, 0.0, 0.0]; n];
    }

    pub(crate) fn say(&self, s: &str) {
        if let Some(f) = &self.step {
            f(s);
        }
    }

    /// Adds one vertex buffer's vertices (game space); returns the first one's index.
    pub(crate) fn vertices(&mut self, pos: &[[f32; 3]], nrm: &[[f32; 3]], uv: &[[f32; 2]], blend: Option<&[Blend]>) -> u32 {
        let at = self.model.positions.len() as u32;
        self.model.positions.extend(pos.iter().map(|&p| to_huss(p, ZZZ_SCALE)));
        self.model.normals.extend(nrm.iter().map(|&n| to_huss(n, 1.0)));
        self.model.uvs.extend_from_slice(uv);
        // vertex colour: the game's outline width in red (128 = as drawn); set from the buffer when it has one
        self.model.colors.extend(std::iter::repeat_n(NEUTRAL_COLOR, pos.len()));
        match blend.filter(|b| b.len() == pos.len()) {
            Some(b) => self.blend.extend(b.iter().map(|&x| Some(x))),
            None => self.blend.extend(std::iter::repeat_n(None, pos.len())),
        }
        self.group.extend(std::iter::repeat_n(self.groups, pos.len()));
        self.groups += 1;
        at
    }

    /// A texture from `src` (`tag` tells sources apart in the cache of read images).
    pub(crate) fn image(&mut self, src: &Source, tag: &str, rel: &str) -> Option<u32> {
        self.image_with(src, tag, rel, false)
    }

    /// With `alpha`, the texture keeps its alpha (the face atlas: its eye layers are shaped by it).
    pub(crate) fn image_with(&mut self, src: &Source, tag: &str, rel: &str, alpha: bool) -> Option<u32> {
        let key = format!("{tag}|{alpha}|{}", rel.to_lowercase());
        if let Some(&i) = self.images.get(&key) {
            return i;
        }
        let read = self.decoded(src, rel).map(|raw| crate::texcache::colour(&raw, alpha));
        let idx = match read {
            Ok(img) => Some(self.push_image(img)),
            Err(e) => {
                self.warnings.push(format!("{rel}: {e}"));
                None
            }
        };
        self.images.insert(key, idx);
        idx
    }

    /// A data map (light, material or normal map): kept as it is, not as colour.
    pub(crate) fn map(&mut self, src: &Source, tag: &str, rel: &str) -> Option<u32> {
        let key = format!("{tag}|map|{}", rel.to_lowercase());
        if let Some(&i) = self.images.get(&key) {
            return i;
        }
        let read = self.decoded(src, rel).map(|raw| crate::texcache::colour(&raw, true));
        let idx = match read {
            Ok(mut img) => {
                img.linear = true;
                // a two-channel normal map (BC5) has no blue: the game's blue is a shading bias, none here
                if rel.to_lowercase().contains("normalmap") && img.rgba.chunks_exact(4).all(|p| p[2] == 0) {
                    for p in img.rgba.chunks_exact_mut(4) {
                        p[2] = 128;
                    }
                }
                Some(self.push_image(img))
            }
            Err(e) => {
                self.warnings.push(format!("{rel}: {e}"));
                None
            }
        };
        self.images.insert(key, idx);
        idx
    }

    /// The mod's texture to use in place of game texture `img`, when the mod swaps one that looks like it (a recolour
    /// keeps the picture's layout: its light and dark match).
    pub(crate) fn swap_for(&self, img: &Image) -> Option<u32> {
        let want = tone(img);
        let aspect = |w: u32, h: u32| w as f32 / h.max(1) as f32;
        self.swaps
            .iter()
            .filter(|(_, i)| self.model.images.get(*i as usize).is_some_and(|m| (aspect(m.width, m.height) - aspect(img.width, img.height)).abs() < 0.01))
            .map(|(f, i)| (f.iter().zip(&want).map(|(a, b)| a * b).sum::<f32>() / want.len().max(1) as f32, *i))
            .filter(|x| x.0 > 0.6)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|x| x.1)
    }

    /// Texture `rel` of `src` decoded with its alpha: decoded ahead (`prefetch`; let go once taken, the model has
    /// its copy), else from the cache of decoded textures, else read now.
    fn decoded(&mut self, src: &Source, rel: &str) -> Result<std::sync::Arc<Image>, String> {
        if let Some(i) = src.identity(rel).and_then(|id| self.pre.remove(&id)) {
            return Ok(i);
        }
        crate::texcache::decoded(src, rel)
    }

    /// Decodes the textures `rels` of `src` side by side before the parts ask for them one by one (`image` and
    /// `map` then find them decoded), saying how far along it is.
    pub(crate) fn prefetch(&mut self, src: &Source, rels: &[String]) {
        let step = self.step.as_deref();
        let got = crate::texcache::prefetch(src, rels, &|done, total| {
            if let Some(f) = step
                && total > 1
            {
                f(&format!("Reading the textures · {}/{total}", done.min(total)));
            }
        });
        self.pre.extend(got);
    }

    /// The same pixels twice (Belle's hair, legs and jacket share one sheet) are kept once. A texture over 4096
    /// pixels a side is halved until it fits (see `fit_texture`).
    pub(crate) fn push_image(&mut self, img: Image) -> u32 {
        let img = fit_texture(img, MAX_TEXTURE);
        if let Some(i) = self.model.images.iter().position(|o| o.width == img.width && o.height == img.height && o.linear == img.linear && o.rgba == img.rgba) {
            return i as u32;
        }
        self.model.images.push(img);
        (self.model.images.len() - 1) as u32
    }

    /// One drawn part: `idx` are indices into the vertices that start at `first` (`count` of them).
    pub(crate) fn part(&mut self, name: String, idx: &[u32], first: u32, count: u32, texture: Option<u32>, maps: Maps) -> bool {
        if let Some(bad) = idx.iter().find(|&&i| i >= count) {
            self.warnings.push(format!("{name}: index {bad} is past its {count} vertices; left out"));
            return false;
        }
        if idx.len() < 3 {
            return false;
        }
        let start = self.model.indices.len() as u32;
        // mirrored, so each triangle turns the other way round
        for t in idx.chunks_exact(3) {
            self.model.indices.extend([t[0] + first, t[2] + first, t[1] + first]);
        }
        self.model.parts.push(Part {
            name,
            start_index: start,
            index_count: idx.len() as u32 - idx.len() as u32 % 3,
            start_vertex: first,
            vertex_count: count,
            texture,
            visible: true,
            alpha: Alpha::Opaque,
            cutoff: 0.5,
            normal_tex: maps.normal,
            // the game's material is found when the rig is (finish): the maps wait here
            game_material: Some(Box::new(GameMaterial { shader: GameShader::Standard, light_tex: maps.light, material_tex: maps.material, params: Vec::new() })),
            ..Default::default()
        });
        true
    }

    pub(crate) fn finish(mut self) -> Result<Loaded, String> {
        // the textures decoded ahead are in the model by now (the cache of decoded textures keeps some for next time)
        self.pre = HashMap::new();
        // a mod whose own model was left out (its buffers not found) would show the game's character with holes
        // where the mod's model should be: say so instead
        if self.model.parts.is_empty() && self.missing.is_empty() && self.game_body.as_ref().is_some_and(|t| !t.is_empty()) {
            let mut lost: Vec<&str> = self.warnings.iter().filter_map(|w| w.strip_suffix(": no vertex buffer goes with it; left out")).collect();
            if !lost.is_empty() {
                lost.sort();
                lost.dedup();
                return Err(format!("This mod's model could not be read: no vertex buffer goes with its parts ({}), so Huss cannot draw it. The mod may be missing files, or build its buffers in a way Huss does not follow.", lost.join(", ")));
            }
        }
        // a mod that draws nothing of its own still shows on the game's own meshes, when Huss knows whose
        if self.model.parts.is_empty() && (self.game_body.is_none() || std::env::var_os("HUSS_NO_GAME_RIG").is_some() && self.agent.as_deref().and_then(crate::gamerig::find).is_none()) {
            return Err(nothing_drawn(self.agent.as_deref(), &self.missing));
        }
        // the game's own skeleton, face and animations when the agent's rig was extracted; else a skeleton
        // fitted to the shape, with Huss's own standing loops
        // not extracted yet: pulled out of the user's own game install, once, when Huss knows where it is
        let mut rig = self.agent.as_deref().and_then(crate::gamerig::find);
        if rig.is_none()
            && std::env::var_os("HUSS_NO_GAME_RIG").is_none()
            && let Some(agent) = self.agent.clone()
            && crate::extract::can_extract(&agent)
        {
            let say = |s: &str| self.say(s);
            match crate::jobs::rig(&agent, &say) {
                Ok(d) => rig = Some(d),
                Err(e) => self.warnings.push(e),
            }
        }
        // a rig read before Huss read materials: its materials now, once
        if let (Some(d), Some(agent)) = (rig.as_ref(), self.agent.clone())
            && !d.join(crate::material::FILE).exists()
            && !d.join("materials-error.txt").exists()
            && std::env::var_os("HUSS_NO_GAME_RIG").is_none()
            && crate::extract::can_extract(&agent)
        {
            let say = |s: &str| self.say(s);
            if let Err(e) = crate::extract::extract_materials(&agent, d, &say) {
                let _ = std::fs::write(d.join("materials-error.txt"), &e);
                self.warnings.push(e);
            }
        }
        // a rig read before Huss read weapons: its weapon now, once
        if let (Some(d), Some(agent)) = (rig.as_ref(), self.agent.clone())
            && !d.join(crate::gamerig::WEAPON_FBX).exists()
            && !d.join("weapon-error.txt").exists()
            && std::env::var_os("HUSS_NO_GAME_RIG").is_none()
            && crate::extract::entry(&agent).is_some_and(|e| e.weapon.is_some())
            && crate::extract::can_extract(&agent)
        {
            let say = |s: &str| self.say(s);
            if let Err(e) = crate::extract::extract_weapon(&agent, d, &say) {
                let _ = std::fs::write(d.join("weapon-error.txt"), &e);
                self.warnings.push(e);
            }
        }
        // no face colour map in the mod nor the asset repo: the game's own, when it was read from the install next to
        // the rig (textures\<Agent>_Face_D.png; the game's pictures run bottom-up against the mods')
        if self.face_tex.is_none()
            && let Some(d) = rig.as_ref()
            && let Ok(rd) = std::fs::read_dir(d.join("textures"))
        {
            let mut faces: Vec<std::path::PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_lowercase().ends_with("_face_d.png"))).collect();
            faces.sort_by_key(|p| p.as_os_str().len());
            if let Some(mut img) = faces.first().and_then(|p| crate::material::read_png(p, true).ok()) {
                img.has_alpha = true;
                self.face_tex = Some(self.push_image(img));
            }
        }
        if self.model.parts.is_empty() && rig.is_none() {
            return Err(nothing_drawn(self.agent.as_deref(), &self.missing));
        }
        let drawn_by_mod = !self.model.parts.is_empty();
        let clips = match rig.map(|d| crate::gamerig::apply(&mut self, &d)) {
            Some(Ok(clips)) => clips,
            other => {
                if let Some(Err(e)) = other {
                    self.warnings.push(e);
                }
                if self.still {
                    self.hold_still();
                    Vec::new()
                } else {
                    crate::autorig::rig(&mut self);
                    crate::clips::clips(&self.model)
                }
            }
        };
        if !self.model.parts.iter().any(|p| p.role == huss_core::model::Role::Normal && !p.name.to_lowercase().contains("face")) && !drawn_by_mod {
            return Err(nothing_drawn(self.agent.as_deref(), &self.missing));
        }
        self.game_materials();
        // every part keeps its normals as the game has them; a part turned inside out is fixed like League's
        self.warnings.extend(self.model.repair_normals());
        let names: Vec<String> = self.model.parts.iter().map(|p| p.name.clone()).collect();
        for (p, n) in self.model.parts.iter_mut().zip(nice_names(&names)) {
            p.name = n;
        }
        Ok(Loaded { agent: self.agent.clone(), model: self.model, warnings: self.warnings, clips, links: self.links, wire: None })
    }
}

impl Builder {
    /// Each part's game material (its shading colours and values) from the agent's extracted materials; a part
    /// without one keeps Huss's own toon look.
    fn game_materials(&mut self) {
        let set = self.agent.as_deref().and_then(crate::gamerig::find).and_then(|d| crate::material::Set::load(&d));
        for p in self.model.parts.iter_mut() {
            let Some(gm) = p.game_material.as_deref_mut() else { continue };
            if !gm.params.is_empty() {
                continue;
            }
            let light = gm.light_tex.and_then(|t| self.model.images.get(t as usize));
            match set.as_ref().and_then(|s| s.for_part(&p.name, light)) {
                Some(m) => {
                    if std::env::var("HUSS_PARTS").is_ok() {
                        println!("material {} <- {}", p.name, m.name);
                    }
                    gm.params = m.params()
                }
                None => {
                    p.game_material = None;
                    p.normal_tex = None;
                }
            }
        }
    }
}

/// A hash the mod draws over or hides (one game mesh): its index ranges, and the parts it drew.
#[derive(Debug, Clone, Default)]
pub(crate) struct Touched {
    pub layout: crate::extract::ModLayout,
    pub parts: Vec<usize>,
}

/// A texture's light and dark: 24 x 24 cells of brightness, made zero-mean and unit-spread (so two pictures' match
/// is the mean of the products).
pub(crate) fn tone(img: &Image) -> Vec<f32> {
    const N: usize = 24;
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 || img.rgba.len() < w * h * 4 {
        return vec![0.0; N * N];
    }
    let mut sum = vec![0f32; N * N];
    let mut n = vec![0u32; N * N];
    let step = (w.max(h) / (N * 16)).max(1);
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let o = (y * w + x) * 4;
            let c = (y * N / h) * N + x * N / w;
            sum[c] += 0.3 * img.rgba[o] as f32 + 0.59 * img.rgba[o + 1] as f32 + 0.11 * img.rgba[o + 2] as f32;
            n[c] += 1;
        }
    }
    let v: Vec<f32> = sum.iter().zip(&n).map(|(s, &k)| s / k.max(1) as f32).collect();
    let mean = v.iter().sum::<f32>() / v.len() as f32;
    let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / v.len() as f32).sqrt().max(1e-3);
    v.iter().map(|x| (x - mean) / sd).collect()
}

/// Why a mod shows nothing: it draws no model of its own, and Huss has no model of its character to put it on.
fn nothing_drawn(agent: Option<&str>, missing: &[String]) -> String {
    if !missing.is_empty() {
        let names: Vec<&str> = missing.iter().take(3).map(|f| f.rsplit('/').next().unwrap_or(f)).collect();
        let more = if missing.len() > 3 { format!(" and {} more", missing.len() - 3) } else { String::new() };
        return format!("This mod's model files are not in it ({}{more}): the download is incomplete, so there is nothing to show. Download the mod again, or get the full version from its page.", names.join(", "));
    }
    match agent {
        Some(a) => format!("Nothing in this mod draws a model of its own (it changes textures or adds to another mod), and {a}'s model could not be read from the game here, so there is nothing to show it on."),
        None => "Nothing in this mod draws a model of its own (it changes textures or adds to another mod), and Huss cannot tell which character it is for, so there is nothing to show it on.".into(),
    }
}

/// How a texture is read.
#[derive(Clone, Copy)]
enum Load {
    Colour,
    Map,
    Alpha,
}

/// A part's data maps (images in the model).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Maps {
    pub light: Option<u32>,
    pub material: Option<u32>,
    pub normal: Option<u32>,
}

/// A loaded model, the notes from reading it, and its animations.
pub struct Loaded {
    pub model: Model,
    pub warnings: Vec<String>,
    pub clips: Vec<huss_core::anim::Clip>,
    /// The agent it is (the index's name, "Pheony"), when Huss knows.
    pub agent: Option<String>,
    /// Each set of vertex buffers read, as (positions, texture coordinates, skinning) resource names.
    pub links: Vec<(String, Option<String>, Option<String>)>,
    /// The model split for sending, when it was kept on disk or is being kept (modelcache); `model` is then empty.
    pub wire: Option<huss_core::wire::Wire>,
}

/// Names for the Parts list: the agent's name they all start with goes ("BelleBodyA" -> "Body A"), words are
/// split, and a lone "A" goes when there is no B of it ("BelleHairA" -> "Hair").
fn nice_names(names: &[String]) -> Vec<String> {
    let mut cut = 0;
    if names.len() > 1 {
        let first = names[0].as_bytes();
        let mut common = first.len();
        for n in &names[1..] {
            common = common.min(first.iter().zip(n.as_bytes()).take_while(|(a, b)| a == b).count());
        }
        // back to where a capital starts the rest of every name, leaving something of each
        cut = (0..=common).rev().find(|&i| names.iter().all(|n| n.len() > i && n.is_char_boundary(i) && n[i..].starts_with(|c: char| c.is_ascii_uppercase()))).unwrap_or(0);
    }
    let split = |s: &str| {
        let mut out = String::new();
        let mut prev: Option<char> = None;
        for c in s.chars() {
            if c == '_' || c == '-' {
                out.push(' ');
            } else {
                if c.is_ascii_uppercase() && prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit()) {
                    out.push(' ');
                }
                out.push(c);
            }
            prev = Some(c);
        }
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let words: Vec<String> = names.iter().map(|n| split(&n[cut..])).collect();
    // "Hair A" with no other "Hair X" -> "Hair"; "Body A" and "Body B" stay
    let stem = |w: &str| w.rsplit_once(' ').filter(|(_, l)| l.len() == 1 && l.chars().all(|c| c.is_ascii_uppercase())).map(|(s, _)| s.to_string());
    words
        .iter()
        .map(|w| match stem(w) {
            Some(s) if w.ends_with(" A") && words.iter().filter(|o| stem(o).as_deref() == Some(s.as_str())).count() == 1 => s,
            _ => w.clone(),
        })
        .collect()
}

/* ------------------------------------------------------------------ ZZMI mods */

/// A component's vertex buffers, read once.
/// A resource name and the ".<look>" after it: the GIMI merger numbers each look's copy of a resource in a merged
/// mod ("resourceellenbodyaib.2" -> ("resourceellenbodyaib", ".2")), and some modders name them (".full", ".front",
/// ".1-2" for outfit 1, variant 2). A part's position, index and texture resources of one look share it.
fn split_tag(s: &str) -> (&str, &str) {
    match s.rsplit_once('.') {
        Some((a, n)) if !a.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') => (a, &s[a.len()..]),
        _ => (s, ""),
    }
}

/// One `drawindexed` the mod makes, with what was bound when it ran.
#[derive(Debug, Clone)]
struct Draw {
    /// Lower-case resource section name of the index buffer.
    ib: String,
    /// None: `auto` (the whole buffer).
    count: Option<u32>,
    start: u32,
    base: i64,
    diffuse: Option<String>,
    /// The light, material and normal map resources bound with it.
    maps: [Option<String>; 3],
    /// The comment above it (XXMI Tools writes the Blender object's name there).
    label: Option<String>,
    /// The TextureOverride group it ran in (index into the groups), set after the group ran.
    group: usize,
    /// The vertex buffers bound with it (see `State::vb`).
    vb: [Vec<String>; 3],
}

#[derive(Default, Clone)]
struct State {
    /// Inside a branch whose condition only the game knows (taken, see `run`).
    guess: bool,
    ib: Option<String>,
    diffuse: Option<String>,
    /// The numbered slot `diffuse` came by (`ps-t3 = ResourceBodyDiffuse`), if it did.
    diffuse_slot: Option<u32>,
    maps: [Option<String>; 3],
    label: Option<String>,
    /// `handling = skip` ran: the game's own draw of this hash is left out.
    skip: bool,
    /// The game's own draw is made again by the mod (`draw = from_caller`, or a `drawindexed` with no index buffer
    /// of the mod's bound: the game's is): its part shows as the game has it, skipped or not.
    native: bool,
    /// `ib = null`: the game's draw of this range is left with no index buffer, so nothing shows (how a mod takes
    /// a part off when its own index buffer section draws the game's again).
    nulled: bool,
    /// What each resource or texture slot assigned so far holds (lower case: `resource\\zzmi\\diffuse`, `ps-t3`,
    /// `resourcex`) -> the resource section it now names (None: null). 3DMigoto resources are global, so this
    /// carries from one group to the next.
    alias: HashMap<String, Option<String>>,
    /// `this = ...` in a texture's TextureOverride: what is put in that texture's place.
    this: Option<Option<String>>,
    /// What a custom shader reads (`cs-tN = ...`), in order.
    cs_in: Vec<String>,
    /// The vertex buffers bound (vb0 positions, vb1 texture coordinates, vb2 skinning) as lower-case resource
    /// names: the one bound last first, then those bound in branches that may run in game but were not taken
    /// (`elif DRAW_TYPE == 1`), as fallbacks.
    vb: [Vec<String>; 3],
    /// How many vertices the bound buffers hold, as `draw = <n>, 0` or `override_vertex_count` says.
    vcount: Option<u32>,
    /// `ResourceA = copy vb0` where the game binds that buffer, not the mod: (a, the slot, the index buffer bound
    /// then). A is the buffer the mod binds for that index buffer, found once all is run.
    copied: Vec<(String, usize, Option<String>)>,
    /// The stream-output buffer bound (`so0 = ref ResourceX`): the skinning pass writes the vertices it draws there.
    so: Option<String>,
    /// Each stream-output buffer a skinning pass filled (`draw = <n>, 0` with `so0` bound), with the vertex buffers
    /// bound then: the mod's own unskinned vertices, which its later draws read back posed from that buffer.
    streamed: Vec<(String, [Vec<String>; 3])>,
}

/// One `if` as `run` walks it.
struct Frame {
    /// The branch Huss takes runs.
    on: bool,
    /// A branch of this `if` was taken.
    taken: bool,
    /// The enclosing branch is taken.
    parent: bool,
    /// Its condition is one only the game knows.
    unknown: bool,
    /// The branch may run in game: its condition is not known to be false and no branch before it is known to
    /// run. What it binds as vertex buffers is kept as a fallback (a mod binds vb0 under `elif DRAW_TYPE == 1`
    /// after an `if DRAW_TYPE == 2` Huss takes).
    loose: bool,
    loose_parent: bool,
    /// A branch of this `if` is known to run: none after it does.
    settled: bool,
}

/// The names ZZMI binds the data maps by, in Maps order.
const MAP_SLOTS: [&str; 3] = ["lightmap", "materialmap", "normalmap"];

/// The resource a value names, as written: `ref ResourceX`, `copy ResourceX` or `ResourceX` -> "ResourceX".
pub(crate) fn resource_ref(v: &str) -> &str {
    let v = v.trim();
    v.strip_prefix("ref ").or_else(|| v.strip_prefix("copy ")).unwrap_or(v).trim()
}

/// The resource a value names: `ref ResourceX`, `copy ResourceX`, `ResourceX unless_null` or `ResourceX` ->
/// "resourcex".
impl State {
    /// Whether the group leaves the game's own part out: skipped and not drawn again by the mod, or drawn with its
    /// index buffer taken away (`ib = null`) and nothing of the mod's in its place.
    fn hides(&self, drew: bool) -> bool {
        (self.skip && !self.native) || (self.nulled && self.ib.is_none() && !drew)
    }
}

fn resource_name(v: &str) -> String {
    let v = v.trim();
    let v = v.strip_prefix("ref ").or_else(|| v.strip_prefix("copy ")).or_else(|| v.strip_prefix("copy_desc ")).unwrap_or(v);
    let v = v.trim();
    let v = v.strip_suffix("unless_null").unwrap_or(v);
    v.trim().to_lowercase()
}

/// What an assignment's value puts in place, as 3DMigoto reads it: Some(Some(section)) a resource (followed
/// through what a slot or resource was given before), Some(None) null, None a name that is nowhere (another
/// mod's `Resource\\RabbitFX\\X`): 3DMigoto leaves such a line out, so nothing changes.
fn resolve(ini: &Ini, st: &State, v: &str) -> Option<Option<String>> {
    let n = resource_name(v);
    if n == "null" {
        return Some(None);
    }
    if let Some(a) = st.alias.get(&n) {
        return Some(a.clone());
    }
    ini.section(&n).map(|_| Some(n))
}

/// The colour map kind a slot assignment names: by the slot (`Resource\\ZZMI\\Diffuse`, `ps-t[FilterXDiffuse]`) or
/// by the resource put in a numbered slot (`ps-t3 = ResourceBodyDiffuse`, SSMT's `Resource_<hash>-1-DiffuseMap`).
/// 0: colour, 1..=3: light, material, normal map.
fn slot_kind(key: &str, value: &str) -> Option<usize> {
    let k = key.trim_end_matches(']');
    // the slot names it: `Resource\\ZZMI\\Diffuse`, `ps-t[FilterBodyADiffuse]`
    if k.contains('\\') || key.starts_with("ps-t[") {
        let last = k.rsplit(['\\', '[']).next().unwrap_or(k);
        if last.ends_with("diffuse") {
            return Some(0);
        }
        return MAP_SLOTS.iter().position(|m| last.ends_with(m) && !last.ends_with("highlightmap")).map(|i| i + 1);
    }
    // a numbered slot given a resource named for it (ResourceBodyDiffuse, SSMT's Resource_<hash>-1-DiffuseMap,
    // ResourceHairLight, ResourceBodyNormal)
    if !key.starts_with("ps-t") {
        return None;
    }
    let v = value.rsplit('\\').next().unwrap_or(value);
    if ["diffuse", "albedo", "basecolor"].iter().any(|w| v.contains(w)) {
        Some(0)
    } else if v.contains("light") && !v.contains("highlight") {
        Some(1)
    } else if v.contains("material") {
        Some(2)
    } else if v.contains("normal") {
        Some(3)
    } else {
        None
    }
}

/// `vb0`..`vb2 = ResourceX`, `draw = <n>, 0` and `override_vertex_count = <n>` into `st` (`strong`: in a branch
/// Huss takes, else a fallback). False when the line is none of those.
fn bind(st: &mut State, key: &str, v: &str, strong: bool) -> bool {
    if let Some(k) = key.strip_prefix("vb").and_then(|n| n.parse::<usize>().ok()).filter(|&k| k < 3) {
        let r = resource_name(v);
        if r.starts_with("resource") && !r.contains('\\') {
            let list = &mut st.vb[k];
            if strong {
                list.retain(|x| *x != r);
                list.insert(0, r);
            } else if !list.contains(&r) {
                list.push(r);
            }
        }
        return true;
    }
    if key == "draw" || key == "override_vertex_count" {
        if let Some(n) = v.split(',').next().and_then(|n| n.trim().parse::<u32>().ok()).filter(|&n| n > 0)
            && (strong || st.vcount.is_none())
        {
            st.vcount = Some(n);
        }
        return true;
    }
    false
}

/// A command's key as `run` reads it, lower case: 3DMigoto's `pre` (before the game's draw, as a plain command
/// is) and `post` (after it: `post run = CommandListDrawOurs` draws the mod's parts once the game's draw, skipped
/// with `pre handling = skip`, is done) prefixes taken off. None for `post $var = ...`: what a section puts back
/// once its draw is done is not how the parts are seen.
fn command_key(k: &str) -> Option<String> {
    let key = k.trim().to_lowercase();
    if let Some(rest) = key.strip_prefix("pre ") {
        return Some(rest.trim_start().to_string());
    }
    match key.strip_prefix("post ") {
        Some(rest) if rest.trim_start().starts_with('$') => None,
        Some(rest) => Some(rest.trim_start().to_string()),
        None => Some(key),
    }
}

fn run(ini: &Ini, lines: &[Line], vars: &mut HashMap<String, f64>, st: &mut State, draws: &mut Vec<Draw>, depth: u32) {
    // A branch on something only the game knows (`if vb2->stride == 32`, another mod's variable) is taken, so what
    // it draws shows, but what it sets is not kept: such checks look for other mods (`$toota = 1` when an add-on
    // is there) and would switch the mod to parts that are not in it.
    let mut stack: Vec<Frame> = Vec::new();
    let on = |s: &Vec<Frame>| s.last().is_none_or(|f| f.on);
    let loose = |s: &Vec<Frame>| s.last().is_none_or(|f| f.loose);
    let outer = st.guess;
    for l in lines {
        st.guess = outer || stack.iter().any(|f| f.unknown);
        match l {
            Line::If(c) => {
                let (parent, lp) = (on(&stack), loose(&stack));
                let e = ini::eval(c, vars);
                let v = e.unwrap_or(true);
                stack.push(Frame { on: parent && v, taken: v, parent, unknown: e.is_none(), loose: lp && e != Some(false), loose_parent: lp, settled: e == Some(true) });
            }
            Line::ElseIf(c) => {
                if let Some(f) = stack.last_mut() {
                    let e = ini::eval(c, vars);
                    let v = !f.taken && e.unwrap_or(true);
                    f.on = f.parent && v;
                    f.taken |= v;
                    f.loose = f.loose_parent && !f.settled && e != Some(false);
                    f.settled |= e == Some(true);
                }
            }
            Line::Else => {
                if let Some(f) = stack.last_mut() {
                    f.on = f.parent && !f.taken;
                    f.taken = true;
                    f.loose = f.loose_parent && !f.settled;
                    f.settled = true;
                }
            }
            Line::EndIf => {
                stack.pop();
            }
            Line::Set(k, v) if !on(&stack) => {
                if loose(&stack)
                    && let Some(key) = command_key(k)
                {
                    bind(st, &key, v, false);
                }
            }
            _ if !on(&stack) => {}
            // a look's name, from `pack_text`
            // a look's name, from `pack_text`
            Line::Comment(c) if c.starts_with("huss-look:") => {}
            Line::Comment(c) => {
                if let Some(t) = ini::object_name(c) {
                    st.label = Some(t);
                }
            }
            Line::Set(k, v) => {
                let Some(key) = command_key(k) else { continue };
                if key == "handling" && v.trim().eq_ignore_ascii_case("skip") {
                    st.skip = true;
                } else if key == "ib" {
                    // (a name that is nowhere, one a texture-only mod kept from the full mod it was cut from, is a
                    // line 3DMigoto leaves out: the game's own index buffer stays)
                    if let Some(r) = resolve(ini, st, v) {
                        st.nulled = r.is_none();
                        st.ib = r;
                    }
                } else if key == "draw" && v.trim().eq_ignore_ascii_case("from_caller") {
                    st.native = true;
                } else if key == "so0" {
                    st.so = resolve(ini, st, v).flatten();
                } else if key == "draw"
                    && let Some(so) = st.so.clone()
                {
                    // the skinning pass, its output kept in a buffer of the mod's
                    st.streamed.push((so, st.vb.clone()));
                    bind(st, &key, v, true);
                } else if key == "drawindexed" {
                    if st.ib.is_none() {
                        st.native = true;
                    }
                    if let Some(ib) = &st.ib {
                        let nums: Vec<i64> = v.split(',').filter_map(|n| n.trim().parse().ok()).collect();
                        let auto = v.trim().eq_ignore_ascii_case("auto");
                        if auto || nums.len() >= 2 {
                            draws.push(Draw {
                                ib: ib.clone(),
                                count: if auto { None } else { Some(nums[0].max(0) as u32) },
                                start: if auto { 0 } else { nums[1].max(0) as u32 },
                                base: if auto { 0 } else { nums.get(2).copied().unwrap_or(0) },
                                diffuse: st.diffuse.clone(),
                                maps: st.maps.clone(),
                                label: st.label.take(),
                                group: 0,
                                vb: st.vb.clone(),
                            });
                        }
                    }
                } else if key == "run" {
                    if depth < 16
                        && let Some(s) = ini.section(v.trim())
                    {
                        run(ini, &s.lines, vars, st, draws, depth + 1);
                    }
                } else if bind(st, &key, v, true) {
                } else if key.starts_with("resource")
                    && !key.contains('\\')
                    && let Some(k) = resource_name(v).strip_prefix("vb").and_then(|n| n.parse::<usize>().ok()).filter(|&k| k < 3)
                {
                    // a copy of the vertex buffer bound now (a clone of another part's vertices)
                    match st.vb[k].first() {
                        Some(b) => {
                            let b = b.clone();
                            st.alias.insert(key, Some(b));
                        }
                        None => st.copied.push((key, k, st.ib.clone())),
                    }
                } else if key == "this" {
                    if let Some(r) = resolve(ini, st, v) {
                        st.this = Some(r);
                    }
                } else if key.starts_with("resource") || key.starts_with("ps-t") || key.starts_with("cs-t") || key.starts_with("cs-u") {
                    // a slot or resource given another: what it now holds, followed through earlier assignments
                    let Some(r) = resolve(ini, st, v) else { continue };
                    if r.is_none() && v.to_lowercase().contains("unless_null") {
                        continue;
                    }
                    if key.starts_with("cs-t")
                        && let Some(n) = &r
                    {
                        st.cs_in.push(n.clone());
                    }
                    match slot_kind(&key, &v.to_lowercase()) {
                        // a resource named as a colour map in a higher numbered slot than the one the colour map came
                        // by is another sheet the shader reads there (GIMI exports name every sheet Diffuse:
                        // `ps-t3 = ResourceBodyADiffuse`, `ps-t4 = ResourceBodyA1Diffuse`, ...)
                        Some(0) => {
                            let n = key.strip_prefix("ps-t").and_then(|n| n.parse::<u32>().ok());
                            if !(st.diffuse.is_some() && n.is_some_and(|n| st.diffuse_slot.is_some_and(|m| m < n))) {
                                st.diffuse = r.clone();
                                st.diffuse_slot = n;
                            }
                        }
                        Some(k) => st.maps[k - 1] = r.clone(),
                        None => {}
                    }
                    st.alias.insert(key, r);
                } else if let Some(var) = key.strip_prefix('$').filter(|n| !n.contains('\\'))
                    && let Ok(n) = v.parse::<f64>()
                    && !st.guess
                {
                    vars.insert(var.to_string(), n);
                }
            }
        }
    }
    st.guess = outer;
}

/// The ini, plus sections that draw the parts exported next to it but not drawn by it, when Huss does not know the
/// character: a mod that keeps the game's own face (a texture swap in a second ini) still ships the face it was made
/// with as <Name>FacePosition.buf and <Name>FaceA.ib. With no original to take the face from, those are drawn.
fn with_leftovers(src: &Source, dir: &str, text: &str, hint: &str) -> String {
    with_leftovers_of(src, dir, text, "", hint)
}

/// As `with_leftovers`, `pack` being the other inis loaded with it (lower case): what they know or draw counts too
/// (a mod's toggle-wheel ini next to its main one has no hashes of its own).
fn with_leftovers_of(src: &Source, dir: &str, text: &str, pack: &str, hint: &str) -> String {
    let lower = format!("{}\n{pack}", text.to_lowercase());
    let hashes: Vec<String> = lower.lines().filter_map(|l| l.trim().strip_prefix("hash")).filter_map(|r| r.trim_start().strip_prefix('=')).map(|h| h.trim().to_string()).collect();
    if library::match_agent(&hashes).is_some() || game_agent(&Ini::parse(text), hint).is_some() || (!pack.is_empty() && game_agent(&Ini::parse(pack), hint).is_some()) {
        return text.to_string();
    }
    let rel = |f: &str| f.strip_prefix(dir).map(|r| r.trim_start_matches('/').to_string());
    let here: Vec<(String, String)> = src.files().iter().filter(|f| source::parent(f) == dir).filter_map(|f| rel(f).map(|r| (r.to_lowercase(), r))).collect();
    let mut out = text.to_string();
    for (l, file) in &here {
        let Some(comp) = l.strip_suffix("position.buf") else { continue };
        if comp.is_empty() || lower.contains(&format!("[resource{comp}position]")) {
            continue;
        }
        let name = &file[..comp.len()];
        let Some(n) = src.read(&source::join(dir, file)).ok().map(|b| b.len() / 40).filter(|&n| n > 0) else { continue };
        out += &format!("\n[Resource{name}Position]\ntype = Buffer\nstride = 40\nfilename = {file}\n");
        for (kind, min) in [("Texcoord", 8), ("Blend", 4)] {
            if let Some((_, f)) = here.iter().find(|(x, _)| *x == format!("{comp}{}.buf", kind.to_lowercase()))
                && let Some(len) = src.read(&source::join(dir, f)).ok().map(|b| b.len())
                && len % n == 0
                && len / n >= min
            {
                out += &format!("[Resource{name}{kind}]\ntype = Buffer\nstride = {}\nfilename = {f}\n", len / n);
            }
        }
        // its colour map: <Name><Part>Diffuse.dds anywhere under the mod's folder (not an eyebrow variant's copy)
        let diffuse = |part: &str| {
            let want = format!("{comp}{part}diffuse.dds");
            let mut c: Vec<String> = src.files().iter().filter_map(|f| rel(f)).filter(|r| r.to_lowercase().rsplit('/').next() == Some(want.as_str())).collect();
            c.sort_by_key(|r| (r.to_lowercase().contains("eyebrow"), r.len()));
            c.into_iter().next()
        };
        for (l2, ib) in &here {
            let Some(part) = l2.strip_prefix(comp).and_then(|r| r.strip_suffix(".ib")) else { continue };
            if part.len() != 1 {
                continue;
            }
            let p = &ib[comp.len()..comp.len() + 1];
            out += &format!("[Resource{name}{p}IB]\ntype = Buffer\nformat = DXGI_FORMAT_R32_UINT\nfilename = {ib}\n");
            let tex = diffuse(part).or_else(|| diffuse("a"));
            if let Some(t) = &tex {
                out += &format!("[Resource{name}{p}Diffuse]\nfilename = {t}\n");
            }
            out += &format!("[TextureOverride{name}{p}Leftover]\nib = Resource{name}{p}IB\n");
            if tex.is_some() {
                out += &format!("Resource\\ZZMI\\Diffuse = ref Resource{name}{p}Diffuse\n");
            }
            out += &format!("; {name}{p}\ndrawindexed = auto\n");
        }
    }
    out
}

/// The character an ini is for: the library's match for its hashes, else one from the user's game by its numbers and
/// names (`rel`: where the ini is in the mod).
pub fn ini_agent(text: &str, rel: &str) -> Option<String> {
    let ini = Ini::parse(text);
    let hashes: Vec<String> = text.lines().filter_map(|l| l.trim().strip_prefix("hash")).filter_map(|r| r.trim_start().strip_prefix('=')).map(|h| h.trim().to_lowercase()).collect();
    library::match_agent(&hashes).map(|(n, _)| n.to_string()).or_else(|| game_agent(&ini, rel).map(str::to_string))
}

/// A character from the user's game, for a mod whose hashes the library does not know, when Huss can pull its rig
/// (`hint`: the ini's folders and file name).
fn game_agent(ini: &Ini, hint: &str) -> Option<&'static str> {
    crate::identify::identify(ini, hint).filter(|a| crate::extract::can_extract(a) || crate::gamerig::find(a).is_some())
}

/// What one TextureOverride group (sections sharing a hash and first index) did.
struct GroupInfo {
    /// Its first section's name, lower case.
    name: String,
    hash: Option<String>,
    first_index: Option<u32>,
    /// `match_index_count`: how many indices of the game's mesh that submesh has.
    index_count: Option<u32>,
    /// It drew something of the mod's own.
    drew: bool,
    /// `handling = skip`: the game's own part is not drawn.
    skip: bool,
    /// Its hash is a vertex buffer's (`[TextureOverrideBodyPosition]`, `...Blend`): the same game mesh as an index
    /// buffer's hash of the mod.
    vertex: bool,
    /// The colour map it binds (file, relative to the mod).
    diffuse: Option<String>,
    /// The light, material and normal maps it binds (files).
    maps: [Option<String>; 3],
    /// The vertex buffers it binds (see `State::vb`).
    vb: [Vec<String>; 3],
    /// How many vertices they hold, when it says.
    vcount: Option<u32>,
    /// Its first section's name cut by `stem`, without "textureoverride" (a pack's tag kept).
    stem: String,
}

/// A name cut to what parts of one component share: letters and digits only, without the endings of the
/// sections a component's buffers are bound in ("NicoleBodyBlend", "NicoleBodyVertexLimitRaise" -> "nicolebody").
fn stem(name: &str) -> String {
    let mut s: String = name.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    const ENDS: [&str; 10] = ["vertexlimitraise", "preskinning", "position", "texcoord", "blend", "vlr", "pos", "ib", "vb", "uv"];
    while let Some(e) = ENDS.iter().find(|e| s.len() > e.len() && s.ends_with(**e)) {
        s.truncate(s.len() - e.len());
    }
    s
}

/// Whether `name` holds `hash` as a word of its own ("TextureOverride_VB_c209c22b_Body_Position", "c209c22b").
fn has_token(name: &str, hash: &str) -> bool {
    !hash.is_empty() && name.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).any(|t| t == hash)
}

/// The resource a name ends at: one assigned another as run (`ResourceA = ref ResourceB`) goes to that one, else
/// one with a file is itself, else an empty one goes to what fills it in lines Huss does not run (`[Present]`'s
/// `ResourceA = copy_desc ResourceA.B`).
fn resolve_buffer(name: &str, files: &HashMap<String, String>, aliases: &HashMap<String, String>, fills: &HashMap<String, Vec<String>>, depth: u32) -> Option<String> {
    if depth > 16 {
        return None;
    }
    if let Some(a) = aliases.get(name)
        && let Some(r) = resolve_buffer(a, files, aliases, fills, depth + 1)
    {
        return Some(r);
    }
    if files.contains_key(name) {
        return Some(name.to_string());
    }
    fills.get(name)?.iter().find_map(|f| resolve_buffer(f, files, aliases, fills, depth + 1))
}

/// The size a resource with no file is declared at: `byte_width`, else `array` elements of `stride` bytes (4 for a
/// 32-bit format).
fn declared_bytes(ini: &Ini, res: &str) -> Option<usize> {
    let num = |k: &str| ini.get(res, k).and_then(|v| v.trim().parse::<usize>().ok());
    num("byte_width").or_else(|| Some(num("array")? * num("stride").unwrap_or(4)))
}

/// A part's vertex buffers: positions, texture coordinates and skinning (resources holding a file).
#[derive(Clone, PartialEq, Eq, Hash)]
struct VbSet {
    pos: String,
    tex: Option<String>,
    blend: Option<String>,
}

/// The mod's vertex buffers, read when a part needs them.
struct Buffers<'a> {
    src: &'a Source,
    ini: &'a Ini,
    /// Lower-case resource name -> its file.
    files: &'a HashMap<String, String>,
    /// The size of each buffer looked at (None: it is not there).
    sizes: HashMap<String, Option<usize>>,
    /// Vertex counts the mod states for position buffers (`draw = <n>, 0` where it binds them).
    hint: HashMap<String, u32>,
    /// Each set of buffers added to the model: its first vertex and vertex count.
    added: HashMap<VbSet, (u32, u32)>,
}

impl Buffers<'_> {
    fn len(&mut self, res: &str, b: &mut Builder) -> Option<usize> {
        if !self.sizes.contains_key(res) {
            let got = self.files.get(res).and_then(|f| match self.src.size(f) {
                Ok(x) => Some(x as usize),
                Err(e) => {
                    b.warnings.push(format!("{f}: {e}"));
                    None
                }
            });
            self.sizes.insert(res.to_string(), got);
        }
        self.sizes[res]
    }

    fn read(&mut self, res: &str, b: &mut Builder) -> Option<Vec<u8>> {
        self.len(res, b)?;
        let f = self.files.get(res)?;
        match self.src.read(f) {
            Ok(x) => Some(x),
            Err(e) => {
                b.warnings.push(format!("{f}: {e}"));
                None
            }
        }
    }

    fn stride(&self, res: &str) -> Option<usize> {
        self.ini.get(res, "stride").and_then(|v| v.trim().parse::<usize>().ok()).filter(|&v| v > 0)
    }

    /// A position buffer's stride: the section's, else its size over the vertex count the mod states, else 40.
    fn pos_stride(&mut self, res: &str, b: &mut Builder) -> usize {
        if let Some(s) = self.stride(res).filter(|&s| s >= 12) {
            return s;
        }
        let hint = self.hint.get(res).copied();
        let len = self.len(res, b).unwrap_or(0);
        match hint {
            Some(n) if len > 0 && len % n as usize == 0 && len / n as usize >= 12 => len / n as usize,
            _ => 40,
        }
    }

    /// How many vertices a position buffer holds (None: it would not read, or it is a texture).
    fn count(&mut self, res: &str, b: &mut Builder) -> Option<u32> {
        let f = self.files.get(res)?.to_lowercase();
        if [".dds", ".png", ".jpg", ".jpeg", ".ib"].iter().any(|e| f.ends_with(e)) {
            return None;
        }
        let stride = self.pos_stride(res, b);
        let n = self.len(res, b)? / stride;
        (n > 0).then_some(n as u32)
    }

    /// Whether `res` can be the texture coordinates (`min` 8) or skinning (`min` 32) of `n` vertices.
    fn fits(&mut self, res: &str, n: u32, min: usize, b: &mut Builder) -> bool {
        let given = self.stride(res);
        let Some(len) = self.len(res, b) else { return false };
        let n = n as usize;
        let s = given.unwrap_or(if n > 0 { len / n } else { 0 });
        n > 0 && s >= min && len >= s * n
    }

    /// Whether `res` holds exactly `n` vertices (by its stride, else some whole number of bytes each).
    fn exact(&mut self, res: &str, n: u32, b: &mut Builder) -> bool {
        let given = self.stride(res);
        let Some(len) = self.len(res, b) else { return false };
        let n = n as usize;
        n > 0 && match given {
            Some(s) => len == s * n,
            None => len % n == 0,
        }
    }

    /// Adds a set of buffers' vertices to the model (once); returns the first one and how many.
    fn add(&mut self, set: &VbSet, b: &mut Builder) -> Option<(u32, u32)> {
        if let Some(&x) = self.added.get(set) {
            return Some(x);
        }
        let cname = {
            let (n, t) = split_tag(&set.pos);
            let n = n.strip_prefix("resource").unwrap_or(n);
            let n = n.rfind("position").map_or(n, |i| &n[..i]);
            format!("{}{t}", n.strip_suffix("pos").unwrap_or(n))
        };
        let stride = self.pos_stride(&set.pos, b);
        let pos = self.read(&set.pos, b)?;
        let n = pos.len() / stride;
        let mut p = Vec::with_capacity(n);
        let mut nr = Vec::with_capacity(n);
        // an object of the world's buffer: everything in one, the position as four halves
        let world = WorldLayout::of(&pos, stride, n);
        for i in 0..n {
            let o = i * stride;
            match &world {
                Some(w) => {
                    let h = |k: usize| f16(u16::from_le_bytes([pos[o + k], pos[o + k + 1]]));
                    // (the world's space is the game engine's, +Y up, where a character's buffers stand on +Z)
                    p.push([h(0), -h(4), h(2)]);
                    let n = match w.normal {
                        Some(k) => [0, 1, 2].map(|j| (pos[o + k + j] as i8) as f32 / 127.0),
                        None => [0.0, 1.0, 0.0],
                    };
                    nr.push([n[0], -n[2], n[1]]);
                }
                None => {
                    p.push([f32_at(&pos, o), f32_at(&pos, o + 4), f32_at(&pos, o + 8)]);
                    nr.push(if stride >= 24 { [f32_at(&pos, o + 12), f32_at(&pos, o + 16), f32_at(&pos, o + 20)] } else { [0.0, 1.0, 0.0] });
                }
            }
        }
        if world.is_some() {
            b.world = true;
        }
        // the texture coordinates: COLOR (4 bytes), then TEXCOORD0 as two halves
        let mut uv = vec![[0.0f32; 2]; n];
        let mut col: Vec<[u8; 4]> = Vec::new();
        let tex = set.tex.as_deref().filter(|t| world.as_ref().is_none_or(|w| w.uv.is_none()) || self.fits(t, n as u32, 8, b));
        if let Some(k) = world.as_ref().and_then(|w| w.uv).filter(|_| tex.is_none()) {
            for (i, u) in uv.iter_mut().enumerate() {
                let o = i * stride + k;
                *u = [f16(u16::from_le_bytes([pos[o], pos[o + 1]])), f16(u16::from_le_bytes([pos[o + 2], pos[o + 3]]))];
            }
        } else {
        match tex {
            Some(tsec) if n > 0 => {
                let given = self.stride(tsec);
                let t = self.read(tsec, b).unwrap_or_default();
                let ts = given.unwrap_or(t.len() / n);
                if ts >= 8 && t.len() >= ts * n {
                    let floats = uv_floats(&t, ts, n);
                    for (i, u) in uv.iter_mut().enumerate() {
                        let o = i * ts + 4;
                        *u = if floats {
                            [f32_at(&t, o), f32_at(&t, o + 4)]
                        } else {
                            [f16(u16::from_le_bytes([t[o], t[o + 1]])), f16(u16::from_le_bytes([t[o + 2], t[o + 3]]))]
                        };
                    }
                    col = (0..n).map(|i| [t[i * ts], t[i * ts + 1], t[i * ts + 2], t[i * ts + 3]]).collect();
                } else {
                    b.warnings.push(format!("{cname}: texture coordinates do not fit its vertices"));
                }
            }
            _ => b.warnings.push(format!("{cname}: no texture coordinates")),
        }
        }
        // the skinning: four weights (floats), then four bone slots (u32)
        let blend: Option<Vec<Blend>> = set.blend.as_deref().and_then(|bsec| {
            let given = self.stride(bsec);
            let bb = self.read(bsec, b)?;
            let bs = given.unwrap_or(if n > 0 { bb.len() / n } else { 0 });
            read_blend(&bb, bs, n)
        });
        let first = b.vertices(&p, &nr, &uv, blend.as_deref());
        for (i, c) in col.into_iter().enumerate() {
            b.model.colors[first as usize + i] = c;
        }
        let got = (first, n as u32);
        self.added.insert(set.clone(), got);
        b.links.push((set.pos.clone(), set.tex.clone(), set.blend.clone()));
        Some(got)
    }
}

/// Where a vertex buffer of an object of the world (a statue, a prop: drawn unskinned, from one buffer) keeps what:
/// the position as four halves first (its w 1), then a normal as four signed bytes, and texture coordinates as two
/// halves, when they are there.
#[derive(Debug, PartialEq)]
struct WorldLayout {
    /// Byte offset of the normal.
    normal: Option<usize>,
    /// Byte offset of the first texture coordinates.
    uv: Option<usize>,
}

impl WorldLayout {
    /// The layout of `n` vertices of `stride` bytes, when it is one (every vertex's fourth half 1.0, which a buffer of
    /// floats never holds).
    fn of(buf: &[u8], stride: usize, n: usize) -> Option<WorldLayout> {
        if stride < 8 || n == 0 || buf.len() < stride * n {
            return None;
        }
        let u16_at = |o: usize| u16::from_le_bytes([buf[o], buf[o + 1]]);
        let step = (n / 2000).max(1);
        let rows: Vec<usize> = (0..n).step_by(step).collect();
        if !rows.iter().all(|&i| u16_at(i * stride + 6) == 0x3c00) {
            return None;
        }
        // a normal: three signed bytes of about unit length
        let normal = (8..stride.saturating_sub(3)).step_by(4).find(|&k| {
            rows.iter().all(|&i| {
                let o = i * stride + k;
                let v = [0, 1, 2].map(|j| (buf[o + j] as i8) as f32 / 127.0);
                ((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() - 1.0).abs() < 0.1
            })
        });
        // texture coordinates: two halves, within the sheet, that are not all the same
        let uv = (8..stride.saturating_sub(3)).step_by(4).filter(|&k| Some(k) != normal).find(|&k| {
            let vals: Vec<[f32; 2]> = rows.iter().map(|&i| [f16(u16_at(i * stride + k)), f16(u16_at(i * stride + k + 2))]).collect();
            vals.iter().all(|v| v.iter().all(|x| (-0.05..=1.05).contains(x))) && vals.iter().any(|v| v != &vals[0])
        });
        Some(WorldLayout { normal, uv })
    }
}

/// The vertex buffers some groups bind, slot by slot, in their order.
fn merge<'a>(groups: impl Iterator<Item = &'a GroupInfo>) -> [Vec<String>; 3] {
    let mut m: [Vec<String>; 3] = Default::default();
    for g in groups {
        for (k, list) in g.vb.iter().enumerate() {
            for r in list {
                if !m[k].contains(r) {
                    m[k].push(r.clone());
                }
            }
        }
    }
    m
}

/// The tag `pack_text` gave a resource of one ini of a pack ("resource__2_bodyaib" -> "resource__2_").
fn untag_prefix(res: &str) -> Option<String> {
    let rest = res.strip_prefix("resource__")?;
    let (n, _) = rest.split_once('_')?;
    (!n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())).then(|| format!("resource__{n}_"))
}

/// The buffer named like `pos` for another role: "resourcebodyposition.2" -> "resourcebodytexcoord.2", then
/// "resourcebodytexcoord".
fn sibling(pos: &str, role: &str) -> Vec<String> {
    let (n, t) = split_tag(pos);
    let base = match n.rfind("position") {
        Some(i) => format!("{}{role}{}", &n[..i], &n[i + "position".len()..]),
        None => match n.strip_suffix("pos") {
            Some(h) => format!("{h}{role}"),
            None => return Vec::new(),
        },
    };
    let mut out = vec![format!("{base}{t}")];
    if !t.is_empty() {
        out.push(base);
    }
    out
}

/// Reads a mod: `ini_rel` is its ini inside the source. The parts of the original character it leaves alone
/// come from the asset repo (fetched once), with the mod's textures on them.
pub fn load_mod(src: &Source, ini_rel: &str, name: &str, step: Option<Box<dyn Fn(&str) + Send>>, look: &HashMap<String, f64>, named_agent: Option<&str>) -> Result<Loaded, String> {
    let text = src.read(ini_rel).map_err(|e| e.to_string())?;
    let dir = source::parent(ini_rel).to_string();
    let text = with_leftovers(src, &dir, &String::from_utf8_lossy(&text), ini_rel);
    load_text(src, &dir, &text, name, ini_rel, step, look, named_agent)
}

/// Reads several inis of one mod as one, the way the game loads every ini in a mod folder together (see `pack_text`).
pub fn load_pack(src: &Source, inis: &[String], keep: &dyn Fn(usize) -> bool, name: &str, step: Option<Box<dyn Fn(&str) + Send>>, look: &HashMap<String, f64>, named_agent: Option<&str>) -> Result<Loaded, String> {
    let text = pack_texts(src, inis, keep)?;
    load_text(src, "", &text, name, name, step, look, named_agent)
}

/// The inis of a pack that `keep` keeps as one text, each rewritten by `pack_text` (its tag is its place in
/// `inis`, so a look's variables keep their names whichever inis are left out).
pub fn pack_texts(src: &Source, inis: &[String], keep: &dyn Fn(usize) -> bool) -> Result<String, String> {
    let mut texts = Vec::new();
    let mut spaces: HashMap<String, usize> = HashMap::new();
    let raws: Vec<String> = inis.iter().map(|rel| src.read(rel).map(|r| String::from_utf8_lossy(&r).into_owned()).map_err(|e| format!("{rel}: {e}"))).collect::<Result<_, _>>()?;
    let all = raws.join("\n").to_lowercase();
    for (tag, (rel, raw)) in inis.iter().zip(&raws).enumerate() {
        let text = with_leftovers_of(src, source::parent(rel), raw, &all, rel);
        if let Some(ns) = ini_namespace(&text) {
            spaces.entry(ns.to_lowercase()).or_insert(tag);
        }
        texts.push(text);
    }
    let mut out = String::new();
    for (tag, (rel, text)) in inis.iter().zip(&texts).enumerate().filter(|(t, _)| keep(*t)) {
        // a look's name: its folder, unless other inis of the mod share it (then its file name)
        let dir = source::parent(rel);
        let stem = rel.rsplit('/').next().unwrap_or(rel);
        let stem = stem.rsplit_once('.').map_or(stem, |(s, _)| s);
        let shared = inis.iter().filter(|o| source::parent(o) == dir).count() > 1;
        let name = if shared || dir.is_empty() { stem } else { dir.rsplit('/').next().unwrap_or(dir) };
        out += &pack_text(text, tag, rel, name, &spaces);
        out.push('\n');
    }
    Ok(out)
}

/// An ini's `namespace = ...` (the line before its first section), which other inis reach its variables by
/// (`$\\<namespace>\\<var>`).
pub fn ini_namespace(text: &str) -> Option<String> {
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') {
            break;
        }
        if let Some((k, v)) = l.split_once('=')
            && k.trim().eq_ignore_ascii_case("namespace")
        {
            return Some(v.trim().trim_matches('\\').to_string()).filter(|v| !v.is_empty());
        }
    }
    None
}

/// The section kinds other lines name (`ib = ResourceX`, `run = CommandListY`).
const NAMED: [&str; 6] = ["resource", "commandlist", "customshader", "textureoverride", "shaderoverride", "shaderregex"];

/// One ini rewritten so it can sit in one text with the others of its mod: its sections and `$variables` get
/// the tag `__<tag>_` (two inis may both have a [ResourceBodyIB] or a `$swapvar`), a `$\\<namespace>\\var` or
/// `Resource\\<namespace>\\X` of another ini of the mod points at that ini's, and file names are made relative
/// to the mod's root. A merged toggle mod (the GIMI merger's master ini holding the key, each look in its own
/// ini under `if $\\body\\Master\\swapvar == 1`) then works as in game, with each look named after its folder.
fn pack_text(text: &str, tag: usize, rel: &str, look_name: &str, spaces: &HashMap<String, usize>) -> String {
    let dir = source::parent(rel);
    let own_ns = ini_namespace(text);
    let ns_label = own_ns.as_deref().map(|n| {
        let f = n.split('\\').next().unwrap_or(n);
        let mut c = f.chars();
        c.next().map(|x| x.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    });
    let tagged = |name: &str, kind_len: usize, t: usize| format!("{}__{t}_{}", &name[..kind_len], &name[kind_len..]);
    let kind_of = |l: &str| NAMED.iter().find(|k| l.starts_with(**k)).map(|k| k.len());
    let own: std::collections::HashSet<String> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix('[').and_then(|x| x.strip_suffix(']')))
        .map(|x| x.trim().to_lowercase())
        .filter(|x| kind_of(x).is_some())
        .collect();
    let foreign = |cond: &str| {
        let c = cond.to_lowercase();
        spaces.iter().any(|(ns, &t)| t != tag && c.contains(&format!("$\\{ns}\\")))
    };
    // (names may hold any letter: CommandList_IB_Yixuan_身体_Component1)
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
    let mut out = String::new();
    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw.trim();
        if line.starts_with(';') || line.is_empty() {
            out += raw;
            out.push('\n');
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
            let name = name.trim();
            let l = name.to_lowercase();
            let renamed = match kind_of(&l) {
                Some(k) => tagged(name, k, tag),
                // a master's key: named after its namespace ("hair\\Master" -> Hair), as every GIMI master calls it KeySwap
                None if l.starts_with("key") && ns_label.is_some() => {
                    let rest = &name[3..];
                    let ns = ns_label.clone().unwrap_or_default();
                    if rest.eq_ignore_ascii_case("swap") || rest.is_empty() { format!("Key{ns}") } else { format!("Key{ns}_{rest}") }
                }
                None => name.to_string(),
            };
            out += &format!("[{renamed}]\n");
            continue;
        }
        if line.split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case("namespace")) && !line.contains('[') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case("filename")
        {
            let f = v.trim().trim_matches('"');
            let full = source::normalize(&source::join(dir, f)).unwrap_or_else(|| f.to_string());
            out += &format!("filename = {full}\n");
            continue;
        }
        let ch: Vec<char> = line.chars().collect();
        let mut o = String::new();
        let mut i = 0;
        while i < ch.len() {
            let c = ch[i];
            if c == '$' {
                let mut j = i + 1;
                if j < ch.len() && ch[j] == '\\' {
                    // $\\namespace\\var
                    j += 1;
                    while j < ch.len() && (word(ch[j]) || ch[j] == '\\' || ch[j] == '-') {
                        j += 1;
                    }
                    let path: String = ch[i + 2..j].iter().collect();
                    match path.rsplit_once('\\').and_then(|(ns, var)| spaces.get(&ns.to_lowercase()).map(|t| (*t, var))) {
                        Some((t, var)) => o += &format!("$__{t}_{var}"),
                        None => o.extend(&ch[i..j]),
                    }
                } else {
                    while j < ch.len() && (ch[j].is_alphanumeric() || ch[j] == '_') {
                        j += 1;
                    }
                    let var: String = ch[i + 1..j].iter().collect();
                    if var.is_empty() { o.push('$') } else { o += &format!("$__{tag}_{var}") }
                }
                i = j;
                continue;
            }
            if c.is_ascii_alphabetic() && (i == 0 || !(word(ch[i - 1]) || ch[i - 1] == '-' || ch[i - 1] == '\\')) {
                let mut j = i;
                // a look tag may hold a dash (ResourceHairAIB.1-2), a sum never follows a dot
                while j < ch.len() && (word(ch[j]) || ch[j] == '\\' || (ch[j] == '-' && ch[i..j].contains(&'.') && ch.get(j + 1).is_some_and(|c| c.is_alphanumeric()))) {
                    j += 1;
                }
                // a name with dashes in it (SSMT's Resource_<hash>-1-DiffuseMap) when this ini has a section so named
                let mut k = j;
                while k < ch.len() && (word(ch[k]) || ch[k] == '\\' || ch[k] == '-') {
                    k += 1;
                }
                if k > j && own.contains(&ch[i..k].iter().collect::<String>().to_lowercase()) {
                    j = k;
                }
                let tok: String = ch[i..j].iter().collect();
                let l = tok.to_lowercase();
                let rewritten = match kind_of(&l) {
                    // Resource\\namespace\\X -> that ini's ResourceX
                    Some(k) if tok.contains('\\') => tok.rsplit_once('\\').and_then(|(head, last)| {
                        let ns = head.get(k + 1..)?;
                        spaces.get(&ns.to_lowercase()).map(|t| format!("{}__{t}_{last}", &tok[..k]))
                    }),
                    Some(k) if own.contains(&l) => Some(tagged(&tok, k, tag)),
                    _ => None,
                };
                o += rewritten.as_deref().unwrap_or(&tok);
                i = j;
                continue;
            }
            o.push(c);
            i += 1;
        }
        out += &o;
        out.push('\n');
        // a look's branch: named after the ini's folder, for the Look list
        let low = line.to_lowercase();
        if (low.starts_with("if ") || low.starts_with("elif ") || low.starts_with("else if ")) && foreign(line) {
            out += &format!("; huss-look: {look_name}\n");
        }
    }
    out
}

/// Section names as tagged by `pack_text` ("__2_BodyA" -> "BodyA"), for showing.
pub(crate) fn untag(s: &str) -> &str {
    s.strip_prefix("__").and_then(|r| r.split_once('_')).filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map_or(s, |(_, r)| r)
}

/// The texture files `load_text`'s parts will read (their colour and data maps, and the face's colour map), to
/// decode them ahead side by side. Only a speed-up: a texture missed here is read when its part asks for it.
fn draw_textures(draws: &[Draw], resource_file: &dyn Fn(&str) -> Option<String>, src: &Source) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for d in draws {
        let (ib_name, itag) = split_tag(&d.ib);
        let short = ib_name.strip_prefix("resource").unwrap_or(ib_name);
        let short = short.strip_suffix("ib").unwrap_or(short);
        let mut sections = vec![d.diffuse.clone().unwrap_or_else(|| format!("resource{short}diffuse{itag}"))];
        for (k, m) in MAP_SLOTS.iter().enumerate() {
            sections.push(d.maps[k].clone().unwrap_or_else(|| format!("resource{short}{m}{itag}")));
        }
        out.extend(sections.iter().filter_map(|s| resource_file(s)).filter(|f| src.find(f).is_some()));
    }
    out.extend(src.files().iter().find(|f| { let l = f.to_lowercase(); l.ends_with(".dds") && l.contains("face") && l.contains("diffuse") }).cloned());
    out
}

/// The file a resource reads. One with no file of its own (a compute shader's RWTexture2D output, a resource
/// filled at run time) reads as what it is made from: the textures the shader writing it reads (a colour map
/// first), else what is copied into it.
fn resource_source(ini: &Ini, res: &str, vars: &HashMap<String, f64>, file_of: &dyn Fn(&str) -> Option<String>, depth: u32) -> Option<String> {
    let sec = ini.section(res)?;
    if let Some(f) = file_of(&sec.name) {
        return Some(f);
    }
    if depth > 4 {
        return None;
    }
    let res = res.to_lowercase();
    let mut from: Vec<String> = Vec::new();
    for s in &ini.sections {
        let writes = s.lines.iter().any(|l| {
            matches!(l, Line::Set(k, v) if {
                let k = k.to_lowercase();
                (k.starts_with("cs-u") || k.starts_with("ps-u") || (k.starts_with('o') && k[1..].bytes().all(|c| c.is_ascii_digit()) && k.len() > 1)) && resource_name(v) == res
            })
        });
        if writes {
            // what it reads when it runs, as the toggles stand
            let mut st = State::default();
            run(ini, &s.lines, &mut vars.clone(), &mut st, &mut Vec::new(), 0);
            let mut ins: Vec<String> = st.cs_in.into_iter().filter(|r| *r != res).collect();
            ins.sort_by_key(|r| !r.contains("diffuse"));
            from.extend(ins);
        }
        // `ResourceX = copy ResourceY` wherever it is
        for l in &s.lines {
            if let Line::Set(k, v) = l
                && k.eq_ignore_ascii_case(&res)
            {
                let n = resource_name(v);
                if n != res && ini.section(&n).is_some() {
                    from.push(n);
                }
            }
        }
    }
    from.iter().find_map(|r| resource_source(ini, r, vars, file_of, depth + 1))
}

/// `hint`: where the text is from (the ini's place in the mod, or the pack's name), which can name the character;
/// `named_agent`: the agent the mod's names point at, for when nothing else tells.
fn load_text(src: &Source, dir: &str, text: &str, name: &str, hint: &str, step: Option<Box<dyn Fn(&str) + Send>>, look: &HashMap<String, f64>, named_agent: Option<&str>) -> Result<Loaded, String> {
    let dir = dir.to_string();
    let ini = Ini::parse(text);
    let file_of = |section: &str| -> Option<String> {
        let f = ini.get(section, "filename")?;
        source::normalize(&source::join(&dir, f.trim_matches('"')))
    };
    let mut b = Builder::new(name);
    b.step = step;
    // the model files it names that it does not have: said when nothing can be shown
    for sec in ini.sections.iter().filter(|x| x.name.to_lowercase().starts_with("resource")) {
        if let Some(f) = file_of(&sec.name)
            && (f.to_lowercase().ends_with(".buf") || f.to_lowercase().ends_with(".ib"))
            && src.find(&f).is_none()
            && !b.missing.contains(&f)
        {
            b.missing.push(f);
        }
    }

    // the resources holding a file, and what fills an empty one in lines Huss does not run ([Present]'s
    // `ResourceBodyPosition = copy_desc ResourceBodyPosition.B`)
    let mut files: HashMap<String, String> = HashMap::new();
    let mut fills: HashMap<String, Vec<String>> = HashMap::new();
    for s in &ini.sections {
        let lower = s.name.to_lowercase();
        if lower.starts_with("resource")
            && let Some(f) = file_of(&s.name)
        {
            files.entry(lower).or_insert(f);
        }
        for l in &s.lines {
            if let Line::Set(k, v) = l {
                let (k, r) = (k.to_lowercase(), resource_name(v));
                if k.starts_with("resource") && !k.contains('\\') && r.starts_with("resource") && !r.contains('\\') && r != k {
                    let e = fills.entry(k).or_default();
                    if !e.contains(&r) {
                        e.push(r);
                    }
                }
            }
        }
    }
    // a compute shader that writes a buffer as long as the one it reads (`cs-t0`, `cs-u0`): a pass over the vertices
    // (a jiggle, a morph) whose output a draw reads as positions; unposed, they are its input's
    for s in ini.sections.iter().filter(|s| s.name.to_lowercase().starts_with("customshader")) {
        let first = |slot: &str| s.lines.iter().find_map(|l| match l {
            Line::Set(k, v) if k.eq_ignore_ascii_case(slot) && !v.trim().to_lowercase().starts_with("ref ") && !v.trim().eq_ignore_ascii_case("null") => Some(resource_name(v)),
            _ => None,
        });
        if let (Some(inp), Some(out)) = (first("cs-t0"), first("cs-u0"))
            && inp != out
            && declared_bytes(&ini, &inp).is_some()
            && declared_bytes(&ini, &inp) == declared_bytes(&ini, &out)
        {
            let e = fills.entry(out).or_default();
            if !e.contains(&inp) {
                e.push(inp);
            }
        }
    }
    // the position buffers by name, for a part whose buffers the ini does not say: [Resource<Name>Position]
    // (name, look tag, resource)
    let mut named: Vec<(String, String, String)> = Vec::new();
    for s in &ini.sections {
        let full = s.name.to_lowercase();
        let (lower, ctag) = split_tag(&full);
        let Some(cname) = lower.strip_prefix("resource").and_then(|n| n.strip_suffix("position").or_else(|| n.strip_suffix("pos"))) else { continue };
        if files.get(&full).is_some_and(|f| f.to_lowercase().ends_with(".buf")) && !named.iter().any(|n| n.2 == full) {
            named.push((cname.to_string(), ctag.to_string(), full.clone()));
        }
    }

    // what it draws: every TextureOverride, those that share a hash and first index run together
    // the toggles as the mod starts them, but for those the user switched (its looks)
    let mut vars = ini.constants();
    // (the flags it raises while the character is drawn, as they stand then)
    vars.extend(ini.frame_flags());
    vars.extend(look.iter().map(|(k, v)| (k.to_lowercase(), *v)));
    let mut draws = Vec::new();
    let mut groups: Vec<(String, Vec<&ini::Section>)> = Vec::new();
    // the game draws a far-away level of detail on its own hashes: a mod's sections for it (named ...LOD1) are left out
    let far = |n: &str| {
        let t = n.trim_end_matches(|c: char| c.is_ascii_digit());
        t.len() < n.len() && t.to_lowercase().ends_with("lod") && n[t.len()..].parse::<u32>().is_ok_and(|v| v > 0)
    };
    for s in ini.sections.iter().filter(|s| s.name.to_lowercase().starts_with("textureoverride") && !far(&s.name)) {
        let key = match ini.get(&s.name, "hash") {
            Some(h) => format!("{}|{}", h.to_lowercase(), ini.get(&s.name, "match_first_index").unwrap_or("")),
            None => s.name.to_lowercase(),
        };
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1.push(s),
            None => groups.push((key, vec![s])),
        }
    }
    let mut infos = Vec::new();
    // an index buffer resource whose file is not in the mod
    let ib_missing = |ib: &str| file_of(ib).is_some_and(|f| src.find(&f).is_none());
    // the hashes some of whose draws were left out for that
    let mut lost: std::collections::HashSet<String> = Default::default();
    // texture hash -> what `this = ...` in its TextureOverride puts in its place
    let mut this_of: HashMap<String, Option<String>> = HashMap::new();
    let mut alias: HashMap<String, Option<String>> = HashMap::new();
    let mut copied: Vec<(String, usize, usize, Option<String>)> = Vec::new();
    // stream-output buffer -> the vertex buffers its skinning pass read
    let mut streamed: HashMap<String, [Vec<String>; 3]> = HashMap::new();
    for (gi, (_, sections)) in groups.iter().enumerate() {
        let mut st = State { alias: std::mem::take(&mut alias), ..Default::default() };
        let before = draws.len();
        for s in sections {
            run(&ini, &s.lines, &mut vars, &mut st, &mut draws, 0);
        }
        // an index buffer whose file the mod does not have draws nothing (an ini shared without its buffers)
        let ran = draws.len();
        let mut kept: Vec<Draw> = draws.drain(before..).filter(|d| !ib_missing(&d.ib)).collect();
        draws.append(&mut kept);
        // (the older layout's index buffer below too)
        let lost_ib = st.ib.as_deref().is_some_and(ib_missing);
        if lost_ib {
            st.ib = None;
        }
        if (draws.len() < ran || lost_ib)
            && let Some(h) = ini.get(&sections[0].name, "hash")
        {
            lost.insert(h.trim().to_lowercase());
        }
        // the older layout (GIMI, early ZZMI): a part's section only swaps in its index buffer (`ib = ResourceBodyAIB`
        // under `match_first_index`) and the game's own draw call, kept by `drawindexed = auto` in the [..IB]
        // section, draws it
        // (an index buffer with a file of the mod's: not one saved from the game's and put back, `ib = ref
        // ResourceSavedIB`)
        if draws.len() == before
            && let Some(ib) = st.ib.clone()
            && file_of(&ib).is_some()
        {
            draws.push(Draw { ib, count: None, start: 0, base: 0, diffuse: st.diffuse.clone(), maps: st.maps.clone(), label: st.label.take(), group: 0, vb: st.vb.clone() });
        }
        for d in &mut draws[before..] {
            d.group = infos.len();
        }
        copied.extend(st.copied.drain(..).map(|(k, slot, ib)| (k, slot, gi, ib)));
        for (so, vb) in st.streamed.drain(..) {
            streamed.entry(so).or_insert(vb);
        }
        if let Some(t) = st.this.take()
            && let Some(h) = ini.get(&sections[0].name, "hash")
        {
            this_of.entry(h.trim().to_lowercase()).or_insert(t);
        }
        alias = std::mem::take(&mut st.alias);
        let first = sections[0];
        // (HUSS_LINK: what each group did)
        if std::env::var_os("HUSS_LINK").is_some() {
            println!("group {} drew={} skip={} native={} vb={:?} draws={:?}", first.name, draws.len() > before, st.skip, st.native, st.vb, draws[before..].iter().map(|d| (&d.ib, d.count, d.start)).collect::<Vec<_>>());
        }
        infos.push(GroupInfo {
            name: untag(&first.name).to_lowercase(),
            hash: ini.get(&first.name, "hash").map(|h| h.trim().to_lowercase()),
            first_index: ini.get(&first.name, "match_first_index").and_then(|v| v.trim().parse().ok()),
            index_count: ini.get(&first.name, "match_index_count").and_then(|v| v.trim().parse().ok()).filter(|&c: &u32| c > 0),
            drew: draws.len() > before,
            // (no first index, no index buffer bound or drawn, and not named as an index buffer's)
            vertex: ini.get(&first.name, "match_first_index").is_none() && draws.len() == before && st.ib.is_none() && !first.name.to_lowercase().ends_with("ib"),
            skip: st.hides(draws.len() > before),
            diffuse: st.diffuse.clone(),
            maps: st.maps.clone(),
            vb: st.vb.clone(),
            vcount: st.vcount,
            stem: stem(first.name.to_lowercase().strip_prefix("textureoverride").unwrap_or(&first.name.to_lowercase())),
        });
    }
    unskip_lost(&mut infos, &lost);
    // the same draw twice (a far level of detail's section running the near one's command list, as
    // [TextureOverrideDialynLoDHairA] does) shows once: the game only ever draws one of them
    let mut seen = std::collections::HashSet::new();
    draws.retain(|d| seen.insert((d.ib.clone(), d.count, d.start, d.base)));
    // a resource's file, or for one with none (a compute shader's output) what it is made from
    let sources: std::cell::RefCell<HashMap<String, Option<String>>> = Default::default();
    let source_of = |res: &str| {
        if let Some(f) = sources.borrow().get(res) {
            return f.clone();
        }
        let f = resource_source(&ini, res, &vars, &file_of, 0);
        sources.borrow_mut().insert(res.to_string(), f.clone());
        f
    };
    for g in infos.iter_mut() {
        g.diffuse = g.diffuse.take().and_then(|r| source_of(&r));
        g.maps = std::mem::take(&mut g.maps).map(|m| m.and_then(|r| source_of(&r)));
    }
    // the TextureOverrides that swap a texture by name ([TextureOverrideBelleHairADiffuse] this = ...), for parts
    // whose game textures Huss does not know: "bellehairadiffuse" -> what is put in its place
    let this_by_name: HashMap<String, String> = groups
        .iter()
        .filter_map(|(_, secs)| {
            let h = ini.get(&secs[0].name, "hash")?.trim().to_lowercase();
            let r = this_of.get(&h)?.clone()?;
            // (a size after it, "LucyHairADiffuse.2048", is the texture's quality level)
            let n = untag(&secs[0].name["textureoverride".len()..]).to_lowercase();
            let n = n.rsplit_once('.').filter(|(_, q)| !q.is_empty() && q.bytes().all(|c| c.is_ascii_digit())).map_or(n.as_str(), |(a, _)| a).replace(['_', '.', '-'], "");
            Some((n, r))
        })
        .collect();
    let hashes: Vec<String> = infos.iter().filter_map(|g| g.hash.clone()).collect();
    let lib = library::match_agent(&hashes);
    // the face's colour map as the mod binds it: a face's (or head's) TextureOverride that draws nothing of its own
    // but binds a colour map ([TextureOverrideDracaeneFaceIB] run = CommandListHeadDiffuse)
    let face_bound = infos.iter().find(|g| !g.drew && (g.name.contains("face") || g.name.contains("head")) && g.diffuse.as_ref().is_some_and(|f| src.find(f).is_some())).and_then(|g| g.diffuse.clone());
    // the game's own textures of a part (fetched once from the asset repo): what a part the mod draws shows where the
    // mod binds none of its own
    let mut orig: Option<Source> = None;
    // (`how`: Colour, Map, or Alpha for a colour map that keeps its alpha: the face's)
    let mut original = |b: &mut Builder, pk: &library::PartKey, kind: &str, how: Load| -> Option<u32> {
        let (agent_name, agent) = lib?;
        // the part's own file, else that of a part the game draws with the same texture (Hair B shares Hair A's
        // sheet, and the repo keeps it once)
        let mut parts = vec![pk.clone()];
        if let Some(h) = agent.texture_of(pk, kind) {
            parts.extend(agent.parts_with_texture(h, kind).into_iter().filter(|p| p != pk));
        }
        let file_of_part = |p: &library::PartKey| {
            let want = format!("{}{}{kind}.dds", p.component, p.letter).to_lowercase();
            let exact = format!("{agent_name}{want}").to_lowercase();
            agent.files.iter().map(|(f, _)| f).filter(|f| f.to_lowercase().ends_with(&want)).min_by_key(|f| (f.to_lowercase() != exact, f.len())).cloned()
        };
        let file = parts.iter().find_map(file_of_part)?;
        let path = library::ensure_file(agent_name, &file)?;
        if orig.as_ref().is_none_or(|o| o.find(&file).is_none()) {
            orig = Source::open(path.parent()?).ok();
        }
        let o = orig.as_ref()?;
        match how {
            Load::Colour => b.image(o, "orig", &file),
            Load::Map => b.map(o, "orig", &file),
            Load::Alpha => b.image_with(o, "orig", &file, true),
        }
    };

    // the resources one was given as run (`ResourceA = ref ResourceB`, a copy of vb0), for the vertex buffers
    let mut aliases: HashMap<String, String> = alias.iter().filter(|(k, _)| k.starts_with("resource") && !k.contains('\\')).filter_map(|(k, v)| Some((k.clone(), v.clone()?))).filter(|(k, v)| k != v).collect();
    // a stream-output buffer holds, posed, the positions its skinning pass drew: those (with a file) stand for it
    for (so, vb) in &streamed {
        if let Some(p) = vb[0].iter().find(|c| files.contains_key(*c)) {
            aliases.entry(so.clone()).or_insert_with(|| p.clone());
        }
    }
    // the groups that bind vertex buffers for others (the sections on a part's vertex buffer hashes: what a group
    // that draws binds goes with its own draws), and their name stems
    let binders: Vec<usize> = (0..infos.len()).filter(|&i| !infos[i].drew && infos[i].vb.iter().any(|v| !v.is_empty())).collect();
    let stems: Vec<String> = infos.iter().map(|g| g.stem.clone()).collect();
    // the game's vertex buffers each of its index buffers is drawn with (every agent the library knows)
    let mut lib_vbs: HashMap<String, Vec<String>> = HashMap::new();
    for a in library::index().agents.values() {
        for c in &a.components {
            let e = lib_vbs.entry(c.ib.to_lowercase()).or_default();
            for h in [&c.position_vb, &c.texcoord_vb, &c.blend_vb, &c.draw_vb].into_iter().flatten() {
                let h = h.to_lowercase();
                if !h.is_empty() && !e.contains(&h) {
                    e.push(h);
                }
            }
        }
    }
    // an index buffer's own group: of those drawing it, the one named most like it (a part's index buffer can be
    // drawn again from another part's section, on that part's hash, with that part's vertices copied in)
    let ib_stem = |ib: &str| stem(split_tag(ib).0.strip_prefix("resource").unwrap_or(ib));
    let mut home: HashMap<String, (usize, usize)> = HashMap::new();
    for d in &draws {
        let gi = d.group;
        let own = ib_stem(&d.ib);
        let common = own.chars().zip(stems[gi].chars()).take_while(|(a, b)| a == b).count();
        let e = home.entry(d.ib.clone()).or_insert((gi, common));
        if common > e.1 {
            *e = (gi, common);
        }
    }
    // the position buffer named for an index buffer: the longest [Resource<Name>Position] whose name its own starts
    // with (BelleBodyA -> BelleBody), of the same look in a merged mod (underscores aside: one exporter writes
    // Resource53d3f4e5Position and Resource_53d3f4e5_Head); with the length of the name matched
    let by_name = |ib: &str| -> Option<(usize, String)> {
        let (ib_name, itag) = split_tag(ib);
        let short = ib_name.strip_prefix("resource").unwrap_or(ib_name);
        let short = short.strip_suffix("ib").unwrap_or(short);
        let bare = |s: &str| s.replace('_', "");
        named.iter().filter(|c| c.1 == itag && bare(short).starts_with(&bare(&c.0))).max_by_key(|c| c.0.len()).or(if named.len() == 1 { named.first() } else { None }).map(|c| (bare(&c.0).len(), c.2.clone()))
    };
    // the vertex buffers the ini binds for an index buffer drawn in group `gi`, from the surest: those the sections
    // on the vertex buffer hashes the game draws it with bind (the library's); those of the sections named with its
    // hash (SSMT's TextureOverride_VB_<ib hash>_...); those of the sections named as its own are (NicoleBodyBlend
    // for NicoleBodyA), unless a position buffer is named more closely for it
    let sources_for = |gi: usize, ib: &str| -> Vec<[Vec<String>; 3]> {
        let gi = home.get(ib).map_or(gi, |h| h.0);
        let g = &infos[gi];
        let own = [stems[gi].clone(), ib_stem(ib)];
        let named = by_name(ib);
        let named_len = named.as_ref().map_or(0, |n| n.0);
        let lib = g.hash.as_ref().and_then(|h| lib_vbs.get(h)).map(|vbs| merge(infos.iter().filter(|o| o.hash.as_ref().is_some_and(|x| vbs.contains(x)))));
        let token = g.hash.as_ref().map(|h| merge(binders.iter().map(|&i| &infos[i]).filter(|o| has_token(&o.name, h))));
        let stemmed = binders
            .iter()
            .map(|&i| &stems[i])
            .filter(|s| s.len() >= 3 && s.len() >= named_len && own.iter().any(|x| x.starts_with(s.as_str())))
            .max_by_key(|s| s.len())
            .map(|best| merge(binders.iter().filter(|&&i| &stems[i] == best).map(|&i| &infos[i])));
        // the library speaks for the hash's own part: an index buffer named for another part, drawn on this hash with
        // vertices the game does not bind (RinaHair drawn on the body's hash), goes by its name first
        let agree = own[1].starts_with(own[0].as_str()) || own[0].starts_with(own[1].as_str());
        let mut out = Vec::new();
        if agree {
            out.extend(lib.clone());
        }
        out.extend(token);
        out.extend(stemmed);
        if !agree {
            if let Some((_, r)) = named {
                out.push([vec![r], Vec::new(), Vec::new()]);
            }
            out.extend(lib);
        }
        out
    };
    // `ResourceClone = copy vb0`: the buffer the ini binds for the index buffer drawn there
    for (key, slot, gi, ib) in &copied {
        let ib = ib.clone().unwrap_or_default();
        let got = sources_for(*gi, &ib).iter().flat_map(|s| s[*slot].clone()).find_map(|c| resolve_buffer(&c, &files, &aliases, &fills, 0)).or_else(|| (*slot == 0).then(|| by_name(&ib).map(|n| n.1)).flatten());
        if let Some(r) = got
            && !aliases.contains_key(key)
        {
            aliases.insert(key.clone(), r);
        }
    }
    let res = |n: &str| resolve_buffer(n, &files, &aliases, &fills, 0);
    let has_buffers = !named.is_empty() || binders.iter().any(|&i| infos[i].vb[0].iter().any(|c| res(c).is_some()));
    let mut counts = HashMap::new();
    for g in &infos {
        if let Some(n) = g.vcount {
            for r in g.vb[0].iter().filter_map(|c| res(c)) {
                counts.entry(r).or_insert(n);
            }
        }
    }
    let mut bufs = Buffers { src, ini: &ini, files: &files, sizes: HashMap::new(), hint: counts, added: HashMap::new() };

    // the agent's rig, when it has to come out of the game, starts on its own now; finish waits for it
    if let Some(a) = library::match_agent(&infos.iter().filter_map(|g| g.hash.clone()).collect::<Vec<_>>()).map(|(n, _)| n).or_else(|| game_agent(&ini, hint)) {
        crate::jobs::warm_rig(a);
    }
    // every texture the parts below ask for, decoded side by side first
    b.prefetch(src, &draw_textures(&draws, &source_of, src));

    let mut ibs: HashMap<String, Vec<u32>> = HashMap::new();
    // each part drawn, with the data maps the mod bound for it
    let mut drawn_maps: Vec<(usize, [Option<String>; 3])> = Vec::new();
    let mut named_parts: HashMap<String, u32> = HashMap::new();
    // the parts each group drew
    let mut group_parts: Vec<Vec<usize>> = vec![Vec::new(); infos.len()];
    for d in &draws {
        let (ib_name, itag) = split_tag(&d.ib);
        let short = ib_name.strip_prefix("resource").unwrap_or(ib_name);
        let short = short.strip_suffix("ib").unwrap_or(short).to_string();
        if !ibs.contains_key(&d.ib) {
            let Some(sec) = ini.sections.iter().find(|s| s.name.eq_ignore_ascii_case(&d.ib)) else { continue };
            let Some(file) = file_of(&sec.name) else { continue };
            let bytes = match src.read(&file) {
                Ok(x) => x,
                Err(e) => {
                    b.warnings.push(format!("{file}: {e}"));
                    continue;
                }
            };
            let r16 = ini.get(&sec.name, "format").is_some_and(|f| f.to_uppercase().contains("R16"));
            let idx: Vec<u32> = if r16 {
                bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as u32).collect()
            } else {
                bytes.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect()
            };
            ibs.insert(d.ib.clone(), idx);
        }
        let all = &ibs[&d.ib];
        let start = (d.start as usize).min(all.len());
        let end = d.count.map_or(all.len(), |c| (start + c as usize).min(all.len()));
        let idx: Vec<u32> = all[start..end].iter().map(|&i| (i as i64 + d.base).max(0) as u32).collect();
        let need = idx.iter().max().map_or(0, |&m| m + 1);

        // its vertex buffers, as the ini binds them: those bound with the draw itself, then as `sources_for` finds
        let mut sources: Vec<[Vec<String>; 3]> = vec![d.vb.clone()];
        // drawn from a stream-output buffer: the skinning pass's buffers, its blend with them
        let mut through = d.vb[0].clone();
        let mut seen_so = std::collections::HashSet::new();
        while let Some(c) = through.pop() {
            if !seen_so.insert(c.clone()) {
                continue;
            }
            if let Some(vb) = streamed.get(&c) {
                sources.insert(0, vb.clone());
            }
            through.extend(aliases.get(&c).cloned());
            through.extend(fills.get(&c).into_iter().flatten().cloned());
        }
        sources.extend(sources_for(d.group, &d.ib));
        // of a merged mod's look, its own resources first
        let pack = untag_prefix(&d.ib);
        let order = |l: &[String]| -> Vec<String> {
            let mut v = l.to_vec();
            if let Some(p) = &pack {
                v.sort_by_key(|r| !r.starts_with(p.as_str()));
            }
            v
        };
        // the positions: the first bound that holds every vertex the draw uses
        let mut chosen: Option<(usize, String)> = None;
        let mut unfit: Option<String> = None;
        'find: for (si, s) in sources.iter().enumerate() {
            for c in order(&s[0]) {
                let Some(r) = res(&c) else { continue };
                let Some(n) = bufs.count(&r, &mut b) else { continue };
                if n >= need {
                    chosen = Some((si, r));
                    break 'find;
                }
                unfit.get_or_insert(r);
            }
        }
        // else by name
        let by_name = by_name(&d.ib).map(|n| n.1);
        if chosen.is_none()
            && let Some(r) = &by_name
            && bufs.count(r, &mut b).is_some_and(|n| n >= need)
        {
            chosen = Some((sources.len(), r.clone()));
        }
        // else the one position buffer exactly as long as the whole index buffer needs (its highest index + 1)
        if chosen.is_none() {
            let whole = all.iter().max().map(|&m| (m as i64 + d.base).max(0) as u32 + 1);
            let mut pool: Vec<String> = named.iter().map(|n| n.2.clone()).collect();
            for o in binders.iter().map(|&i| &infos[i]) {
                for r in o.vb[0].iter().filter_map(|c| res(c)) {
                    if !pool.contains(&r) {
                        pool.push(r);
                    }
                }
            }
            let mut hits: Vec<String> = Vec::new();
            for r in pool {
                if whole.is_some() && bufs.count(&r, &mut b) == whole && !hits.iter().any(|h| files.get(h) == files.get(&r)) {
                    hits.push(r);
                }
            }
            if hits.len() == 1 {
                chosen = hits.pop().map(|r| (sources.len(), r));
            }
        }
        // else what was found, too short for it (the part is left out, with a warning)
        let Some((si, pos)) = chosen.or(by_name.map(|r| (sources.len(), r))).or(unfit.map(|r| (0, r))) else {
            b.warnings.push(format!("{short}: no vertex buffer goes with it; left out"));
            continue;
        };
        // (HUSS_LINK: which buffers each draw got, and from where)
        if std::env::var_os("HUSS_LINK").is_some() {
            println!("link {} [{start}+{}] needs {need}: {pos} (source {si} of {:?})", d.ib, idx.len(), sources);
        }
        // its texture coordinates and skinning, the first that fits its vertices: bound with the positions, else
        // named as the positions are (ResourceBodyTexcoord with ResourceBodyPosition), else bound elsewhere for it
        let n = bufs.count(&pos, &mut b).unwrap_or(0);
        let mut pick = |k: usize, role: &str, min: usize, b: &mut Builder| -> Option<String> {
            let mut cands: Vec<String> = Vec::new();
            if let Some(s) = sources.get(si) {
                cands.extend(order(&s[k]));
            }
            cands.extend(sibling(&pos, role));
            let near = cands.len();
            for s in &sources {
                cands.extend(order(&s[k]));
            }
            // one bound with the positions or named for them may be longer; one bound for other vertices (another
            // part's skinning, the game mesh's own a splice mod also draws) holds exactly as many
            cands.iter().enumerate().filter_map(|(i, c)| Some((i, res(c)?))).find(|(i, r)| bufs.fits(r, n, min, b) && (*i < near || bufs.exact(r, n, b))).map(|x| x.1)
        };
        let tex = pick(1, "texcoord", 8, &mut b);
        let blend = pick(2, "blend", 32, &mut b);
        let Some((first, count)) = bufs.add(&VbSet { pos, tex, blend }, &mut b) else { continue };
        // the colour map and data maps, as the game would have them when this draws: the resource bound (followed
        // through `ref`s and compute shaders), else what the mod's `this = ...` puts in place of the part's own game
        // texture, else <Part>Diffuse by name, else the game's own texture of the part
        let g = &infos[d.group];
        let pk = lib.and_then(|(_, a)| a.part_of(g.hash.as_deref()?, g.first_index));
        let mut why = String::new();
        let mut maps = Maps::default();
        let mut texture = None;
        for (k, kind) in ["Diffuse", "LightMap", "MaterialMap", "NormalMap"].iter().enumerate() {
            let low = kind.to_lowercase();
            let bound = if k == 0 { d.diffuse.clone() } else { d.maps[k - 1].clone() };
            let game_hash = pk.as_ref().and_then(|pk| lib.and_then(|(_, a)| a.texture_of(pk, kind)));
            let candidates = [
                ("bound", bound),
                ("this", game_hash.and_then(|h| this_of.get(h).cloned().flatten())),
                ("named", Some(format!("resource{short}{low}{itag}"))),
                ("named", (!itag.is_empty()).then(|| format!("resource{short}{low}"))),
                ("this-named", this_by_name.get(&format!("{}{low}", short.replace(['_', '.', '-'], ""))).cloned()),
            ];
            let mut got = None;
            for (how, res) in candidates {
                let Some(file) = res.as_deref().and_then(source_of) else { continue };
                if src.find(&file).is_none() {
                    let w = format!("{file} is missing");
                    if !b.warnings.contains(&w) {
                        b.warnings.push(w);
                    }
                    continue;
                }
                got = if k == 0 { b.image(src, "mod", &file) } else { b.map(src, "mod", &file) };
                if got.is_some() {
                    if k == 0 {
                        why = format!("{how} {file}");
                    }
                    break;
                }
            }
            // a texture swapped by hash in an ini of its own whose file says the part (DBMT's
            // `<ib hash>_<component>_<texture hash>_Hash_DiffuseMap.dds`)
            if got.is_none()
                && let Some(h) = &g.hash
                && let Some(file) = hash_named_texture(src.files(), h, component_number(&infos, d.group), kind)
            {
                got = if k == 0 { b.image(src, "mod", &file) } else { b.map(src, "mod", &file) };
                if k == 0 && got.is_some() {
                    why = format!("hash-named {file}");
                }
            }
            if got.is_none()
                && let Some(pk) = &pk
            {
                got = original(&mut b, pk, kind, if k > 0 { Load::Map } else { Load::Colour });
                if k == 0 && got.is_some() {
                    why = format!("original {}{}", pk.component, pk.letter);
                }
            }
            match k {
                0 => texture = got,
                1 => maps.light = got,
                2 => maps.material = got,
                _ => maps.normal = got,
            }
        }
        // a name for the Parts list: the object's, else the index buffer's; repeats get a number
        let base_name = d.label.clone().unwrap_or_else(|| ini.sections.iter().find(|s| s.name.eq_ignore_ascii_case(&d.ib)).map_or(short.clone(), |s| {
            let n = untag(split_tag(&s.name["resource".len().min(s.name.len())..]).0);
            n.strip_suffix("IB").or_else(|| n.strip_suffix("ib")).unwrap_or(n).to_string()
        }));
        let k = named_parts.entry(base_name.to_lowercase()).or_insert(0);
        *k += 1;
        let name = if *k > 1 { format!("{base_name} {k}") } else { base_name };
        if std::env::var_os("HUSS_TEX").is_some() {
            println!("TEX mod\t{name}\t{}\t{}\tidx={}\tgroup={}", if texture.is_some() { "ok" } else { "none" }, why, idx.len(), infos[d.group].name);
        }
        let shared = d.maps.clone();
        if b.part(name, &idx, first, count, texture, maps) {
            if let Some(f) = infos[d.group].first_index {
                b.part_first.insert(b.model.parts.len() - 1, f);
            }
            drawn_maps.push((b.model.parts.len() - 1, shared));
            group_parts[d.group].push(b.model.parts.len() - 1);
        }
    }
    // a part with no colour map Huss can find (its game texture is not in the asset repo, its file is not in the mod)
    // that the mod draws with another part's light, material or normal map shares that part's texture sheet: it
    // takes that part's colour map
    for (i, m) in &drawn_maps {
        if b.model.parts[*i].texture.is_some() {
            continue;
        }
        // the same light or material map counts most: one normal map often serves every sheet
        let score = |o: &[Option<String>; 3]| (0..3).filter(|&k| m[k].is_some() && m[k] == o[k]).map(|k| if k == 2 { 1 } else { 2 }).sum::<u32>();
        let sibling = drawn_maps.iter().filter(|(j, o)| j != i && b.model.parts[*j].texture.is_some() && score(o) > 0).max_by_key(|(j, o)| (score(o), std::cmp::Reverse(*j))).and_then(|(j, _)| b.model.parts[*j].texture);
        if let Some(t) = sibling {
            if std::env::var_os("HUSS_TEX").is_some() {
                println!("TEX sibling\t{}", b.model.parts[*i].name);
            }
            b.model.parts[*i].texture = Some(t);
        }
    }

    // the original character under it: the parts it does not replace, with the textures it gives them
    // for the game's own meshes, when there is no original: the hashes the mod draws over or hides (one game mesh
    // each), and the textures it swaps in by hash
    let touched: Vec<Touched> = {
        let mut by: Vec<(String, Touched)> = Vec::new();
        for (gi, g) in infos.iter().enumerate().filter(|(_, g)| (g.drew || g.skip) && !g.vertex) {
            let Some(h) = &g.hash else { continue };
            let i = match by.iter().position(|x| &x.0 == h) {
                Some(i) => i,
                None => {
                    by.push((h.clone(), Touched::default()));
                    by.len() - 1
                }
            };
            by[i].1.layout.firsts.extend(g.first_index);
            by[i].1.layout.counts.extend(g.index_count);
            by[i].1.parts.extend(group_parts[gi].iter().copied());
        }
        by.into_iter().map(|x| x.1).collect()
    };
    let game_body = |b: &mut Builder| {
        b.game_body = Some(touched.clone());
        let mut files: Vec<String> = this_of.values().flatten().filter_map(|r| source_of(r)).collect();
        files.extend(infos.iter().filter(|g| !g.drew).filter_map(|g| g.diffuse.clone()));
        files.sort();
        files.dedup();
        for f in files.iter().filter(|f| src.find(f).is_some()) {
            if let Some(i) = b.image(src, "mod", f) {
                let fp = tone(&b.model.images[i as usize]);
                b.swaps.push((fp, i));
            }
        }
    };
    match lib {
        Some((agent_name, agent)) => {
            b.agent = Some(agent_name.to_string());
            let face = |s: &Source| s.files().iter().find(|f| { let l = f.to_lowercase(); l.ends_with(".dds") && l.contains("face") && l.contains("diffuse") }).cloned();
            let face_pk = agent.components.iter().find(|c| c.component_name.eq_ignore_ascii_case("face")).map(|c| library::PartKey { component: c.component_name.clone(), letter: c.object_classifications.first().cloned().unwrap_or_else(|| "A".into()) });
            let face_swap = face_pk.as_ref().and_then(|pk| agent.texture_of(pk, "Diffuse")).and_then(|h| this_of.get(h).cloned().flatten()).and_then(|r| source_of(&r)).filter(|f| src.find(f).is_some());
            // what the mod puts in place of the game's face texture, else a face texture it carries
            let mod_face = face_swap.or_else(|| face_bound.clone()).or_else(|| face(src));
            let mut replaced = std::collections::HashSet::new();
            let mut tex: HashMap<library::PartKey, String> = HashMap::new();
            let mut mod_maps: HashMap<library::PartKey, [Option<String>; 3]> = HashMap::new();
            for g in &infos {
                let Some(pk) = g.hash.as_deref().and_then(|h| agent.part_of(h, g.first_index)) else { continue };
                if g.drew || g.skip {
                    replaced.insert(pk.clone());
                }
                if g.maps.iter().any(|m| m.is_some()) {
                    mod_maps.insert(pk.clone(), g.maps.clone());
                }
                if let Some(d) = &g.diffuse {
                    tex.insert(pk, d.clone());
                }
            }
            // a texture the mod swaps by its hash (`this = ...`) goes on every part the game draws with it; not when
            // the mod draws meshes on index buffers the asset repo does not know (made for another game version):
            // its textures are made for those meshes, not for the original's parts shown in their place
            let skewed = infos.iter().any(|g| g.drew && g.hash.as_deref().is_some_and(|h| agent.part_of(h, g.first_index).is_none() && !agent.components.iter().any(|c| c.ib.eq_ignore_ascii_case(h))));
            let swapped = |pk: &library::PartKey, kind: &str| (!skewed).then(|| agent.texture_of(pk, kind)).flatten().and_then(|h| this_of.get(h).cloned().flatten()).and_then(|r| source_of(&r)).filter(|f| src.find(f).is_some());
            for c in &agent.components {
                for l in &c.object_classifications {
                    let pk = library::PartKey { component: c.component_name.clone(), letter: l.clone() };
                    if !tex.contains_key(&pk)
                        && let Some(f) = swapped(&pk, "Diffuse")
                    {
                        tex.insert(pk.clone(), f);
                    }
                    let m = mod_maps.entry(pk.clone()).or_default();
                    for (k, kind) in ["LightMap", "MaterialMap", "NormalMap"].iter().enumerate() {
                        if m[k].is_none() {
                            m[k] = swapped(&pk, kind);
                        }
                    }
                }
            }
            let drawable = |c: &&library::Component| c.position_vb.as_deref().is_some_and(|v| !v.is_empty());
            let missing = agent.components.iter().filter(drawable).flat_map(|c| c.object_classifications.iter().map(|l| library::PartKey { component: c.component_name.clone(), letter: l.clone() })).any(|k| !replaced.contains(&k));
            let key = |stem: &str| {
                let l = stem.to_lowercase();
                agent.components.iter().find_map(|c| {
                    c.object_classifications.iter().find(|x| l.ends_with(&format!("{}{}", c.component_name, x).to_lowercase())).map(|x| library::PartKey { component: c.component_name.clone(), letter: x.clone() })
                })
            };
            let keep = |stem: &str| key(stem).is_none_or(|k| !replaced.contains(&k));
            let texture_of = |stem: &str| key(stem).and_then(|k| tex.get(&k).cloned());
            let maps_of = |stem: &str| key(stem).and_then(|k| mod_maps.get(&k).cloned()).unwrap_or_default();
            // only the original's files this needs, fetched once: the parts the mod does not replace (with the maps
            // it does not bring), and with them the face's colour map when the mod has none (the game rig's face
            // wears it; as the whole original was fetched before, a mod that replaces every part uses it only when
            // it is already here)
            let want_face = missing && mod_face.is_none() && (crate::gamerig::find(agent_name).is_some() || crate::extract::can_extract(agent_name));
            let needed = if missing {
                let brings = |stem: &str, k: usize| if k == 0 { texture_of(stem) } else { maps_of(stem)[k - 1].clone() }.filter(|f| src.find(f).is_some()).is_some();
                library::files_for(agent_name, &keep, &|stem, k| !brings(stem, k), want_face)
            } else {
                Vec::new()
            };
            let got = if needed.is_empty() {
                Ok(library::agent_dir(agent_name))
            } else {
                let say = |s: &str| b.say(s);
                library::ensure_files(agent_name, &needed, &say)
            };
            let base = got.and_then(|d| Source::open(&d).map_err(|e| e.to_string()));
            // the face's colour map: the mod's own, else the original's
            b.face_tex = match &mod_face {
                Some(f) => b.image_with(src, "mod", f, true),
                // the original's: from the files fetched, else its one face file
                None => match base.as_ref().ok().and_then(|o| face(o).and_then(|f| b.image_with(o, "orig", &f, true))) {
                    Some(t) => Some(t),
                    None => face_pk.as_ref().and_then(|pk| original(&mut b, pk, "Diffuse", Load::Alpha)),
                },
            };
            if missing {
                match base {
                    Ok(base) => {
                        b.pieces = Some(b.groups);
                        add_dump(&mut b, &base, "", &keep, &texture_of, &maps_of, src);
                    }
                    Err(e) => {
                        // no original to put under it: the game's own meshes, when its rig is there
                        let rig_ok = crate::gamerig::find(agent_name).is_some() || (std::env::var_os("HUSS_NO_GAME_RIG").is_none() && crate::extract::can_extract(agent_name));
                        if b.model.parts.is_empty() && !rig_ok {
                            return Err(e);
                        }
                        b.warnings.push(e);
                        game_body(&mut b);
                    }
                }
            }
        }
        // an object of the world (a statue: its buffers in the world's layout, with no skinning anywhere): no
        // character's, whatever its folder is called; shown standing as it is
        None if b.world && b.blend.iter().all(Option::is_none) && !b.model.parts.is_empty() => {
            b.still = true;
            b.warnings.push("This mod changes an object of the world, not a character: it is shown as it stands, without a skeleton or animations.".into());
        }
        None if let Some(agent) = game_agent(&ini, hint).map(str::to_string).or_else(|| named_agent.filter(|a| !crate::identify::contradicts(&ini, hint, a)).map(str::to_string)) => {
            // a character the library does not have yet, found in the user's game by the mod's index ranges (or
            // named by the mod): the game's skeleton, face, animations and the meshes the mod leaves to the game
            // come with the rig (finish); the face keeps the mod's colour map
            game_body(&mut b);
            // no game rig to be had here (the game is not installed): the asset repo's original, when it has one
            let rig_ok = crate::gamerig::find(&agent).is_some() || (std::env::var_os("HUSS_NO_GAME_RIG").is_none() && crate::extract::can_extract(&agent));
            if !rig_ok && library::index().agents.contains_key(&agent) {
                b.game_body = None;
                let got = {
                    let say = |s: &str| b.say(s);
                    library::ensure_agent(&agent, &say)
                };
                match got.and_then(|d| Source::open(&d).map_err(|e| e.to_string())) {
                    Ok(base) => {
                        let before = b.model.parts.len();
                        add_dump(&mut b, &base, "", &|_| true, &|_| None, &|_| Default::default(), src);
                        for i in before..b.model.parts.len() {
                            if let Some(t) = b.model.parts[i].texture
                                && let Some(s) = b.swap_for(&b.model.images[t as usize])
                            {
                                b.model.parts[i].texture = Some(s);
                            }
                        }
                    }
                    Err(e) => b.warnings.push(e),
                }
            }
            b.agent = Some(agent);
            let mut faces: Vec<&String> = src.files().iter().filter(|f| { let l = f.to_lowercase(); l.ends_with(".dds") && l.contains("face") && l.contains("diffuse") }).collect();
            faces.sort_by_key(|f| (f.to_lowercase().contains("eyebrow"), f.len()));
            if let Some(f) = face_bound.clone().or_else(|| faces.first().map(|f| f.to_string())) {
                b.face_tex = b.image_with(src, "mod", &f, true);
            }
        }
        None if !has_buffers && !draws.is_empty() => {
            return Err("This mod draws its model from a vertex buffer laid out in a way Huss does not read (an object of the world or an older tool's export, not an agent exported with XXMI Tools), so there is no model to show.".into());
        }
        None if !has_buffers => {
            return Err("This mod only changes textures, and Huss cannot tell which character it is for, so there is no model to show.".into());
        }
        None => {
            // said plainly: without the character, the parts the mod does not carry are not there
            b.warnings.push("Huss could not tell which character this mod is for (it may be an NPC, or an agent newer than this Huss), so the face, eyes and hair it does not carry itself are missing.".into());
            // a face with no maps of its own (one drawn from the leftover files, see with_leftovers): lit flat, as the
            // game keeps a face, not with the body's light
            for p in b.model.parts.iter_mut().filter(|p| p.name.to_lowercase().contains("face") && p.normal_tex.is_none()) {
                if p.game_material.as_ref().is_none_or(|g| g.light_tex.is_none()) {
                    p.game_material = None;
                    p.flat = true;
                }
            }
        }
    }
    b.finish()
}

/// The largest texture side kept. Mods ship 8192-pixel sheets (ten of them are 3 GB as RGBA, more than a GPU holds
/// with everything else); 4096 is still finer than a full-body shot in a 4K still can show.
const MAX_TEXTURE: u32 = 4096;

/// `img` halved (each pixel the mean of four) until neither side is over `max`.
fn fit_texture(mut img: Image, max: u32) -> Image {
    while img.width.max(img.height) > max && img.width >= 2 && img.height >= 2 {
        let (w, h) = (img.width as usize / 2, img.height as usize / 2);
        let sw = img.width as usize;
        let mut out = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let at = |xx: usize, yy: usize| img.rgba[(yy * sw + xx) * 4 + c] as u32;
                    let v = at(2 * x, 2 * y) + at(2 * x + 1, 2 * y) + at(2 * x, 2 * y + 1) + at(2 * x + 1, 2 * y + 1);
                    out[(y * w + x) * 4 + c] = ((v + 2) / 4) as u8;
                }
            }
        }
        img.rgba = out;
        img.width = w as u32;
        img.height = h as u32;
    }
    img
}

/* ------------------------------------------------------------------ frame dumps */

/// One `<Name>-vb0=<hash>.txt` dump's vertices (and skinning, when the dump has it).
/// A Blend buffer of `n` vertices, `stride` bytes each, laid out as the game's own buffer for that part is (the
/// XXMI exporters keep the dump's layout): `k` weights (floats) then `k` bone slots (u32) for a stride of 8k
/// (four for most parts, two for some props); a stride of 4 is one slot (a rigid prop, all its weight on one bone);
/// a stride of 8 that is not a weight and a slot is a slot and a second word the game does not weigh by.
/// A game mesh the mod meant to replace but cannot (`lost`: the hashes some of whose draws were left out, their index
/// buffers not being in the mod) stays the game's: its `handling = skip` was there to make room for what the mod
/// would draw. When some of it is still drawn, the rest is the mod's to hide.
fn unskip_lost(infos: &mut [GroupInfo], lost: &std::collections::HashSet<String>) {
    let gone: Vec<&String> = lost.iter().filter(|h| !infos.iter().any(|g| g.drew && g.hash.as_ref() == Some(*h))).collect();
    for g in infos.iter_mut().filter(|g| g.hash.as_ref().is_some_and(|h| gone.contains(&h))) {
        g.skip = false;
    }
}

/// Which of its index buffer's parts group `g` is, counted from 1 in the order of their first indices (DBMT's
/// Component1, Component2...).
fn component_number(infos: &[GroupInfo], g: usize) -> usize {
    let first = infos[g].first_index.unwrap_or(0);
    let mut firsts: Vec<u32> = infos.iter().filter(|o| o.hash.is_some() && o.hash == infos[g].hash && o.drew).map(|o| o.first_index.unwrap_or(0)).collect();
    firsts.sort();
    firsts.dedup();
    firsts.iter().position(|&f| f == first).unwrap_or(0) + 1
}

/// A texture file named for the part it goes on, the way DBMT/SSMT's texture inis name them:
/// `<ib hash>_<component>_<texture hash>_Hash_DiffuseMap.dds` (`kind`: "Diffuse", "LightMap", "MaterialMap",
/// "NormalMap"). The component's own, else the only one there is for that index buffer.
fn hash_named_texture(files: &[String], ib: &str, component: usize, kind: &str) -> Option<String> {
    let suffix = if kind == "Diffuse" { "_diffusemap.dds".to_string() } else { format!("_{}.dds", kind.to_lowercase()) };
    let ib = ib.to_lowercase();
    let of_ib: Vec<&String> = files
        .iter()
        .filter(|f| {
            let n = f.rsplit('/').next().unwrap_or(f).to_lowercase();
            n.ends_with(&suffix) && n.strip_prefix(&ib).is_some_and(|r| r.starts_with('_') && r.contains("_hash_"))
        })
        .collect();
    let own = of_ib.iter().find(|f| f.rsplit('/').next().unwrap_or(f).to_lowercase().starts_with(&format!("{ib}_{component}_")));
    own.or((of_ib.len() == 1).then(|| &of_ib[0])).map(|f| f.to_string())
}

/// Whether a texcoord buffer (`stride` bytes a vertex, COLOR first) carries TEXCOORD0 as two full floats rather
/// than two halves. 28 bytes a vertex (a rigid part such as a hairpin) is floats and the 20 and 24 byte layouts of
/// skinned parts halves, as XXMI Tools writes them; other tools (SSMT's NPC exports) put floats in 20 bytes. What the
/// bytes hold settles it when the size's usual reading gives texture coordinates no mesh has.
fn uv_floats(t: &[u8], stride: usize, n: usize) -> bool {
    let usual = stride >= 28;
    if stride < 12 || n == 0 || t.len() < stride * n {
        return usual;
    }
    let sane = |x: f32| x.is_finite() && x.abs() <= 16.0;
    let share = |floats: bool| {
        let step = (n / 2000).max(1);
        let rows: Vec<usize> = (0..n).step_by(step).collect();
        let ok = rows.iter().filter(|&&i| {
            let o = i * stride + 4;
            if floats {
                sane(f32_at(t, o)) && sane(f32_at(t, o + 4))
            } else {
                sane(f16(u16::from_le_bytes([t[o], t[o + 1]]))) && sane(f16(u16::from_le_bytes([t[o + 2], t[o + 3]])))
            }
        });
        ok.count() as f32 / rows.len() as f32
    };
    if share(usual) >= 0.9 {
        return usual;
    }
    if share(!usual) >= 0.99 { !usual } else { usual }
}

pub(crate) fn read_blend(bb: &[u8], stride: usize, n: usize) -> Option<Vec<Blend>> {
    if stride < 4 || stride % 4 != 0 || n == 0 || bb.len() < stride * n {
        return None;
    }
    let u = |o: usize| u32::from_le_bytes(bb[o..o + 4].try_into().unwrap());
    // four weights, four slots
    if stride >= 32 {
        return Some((0..n).map(|i| {
            let o = i * stride;
            ([0, 1, 2, 3].map(|k| u(o + 16 + k * 4)), [0, 1, 2, 3].map(|k| f32::from_bits(u(o + k * 4))))
        }).collect());
    }
    // a slot: a small index into a part's bone list (the game's lists hold a few hundred at most)
    let slot = |x: u32| x < 1024;
    let weight = |x: u32| {
        let f = f32::from_bits(x);
        f == 0.0 || (f.is_normal() && (0.0..=1.001).contains(&f))
    };
    let k = (stride / 8).min(4);
    let rows = 0..n;
    // weights then slots, the way every skinned part has it
    let paired = k >= 1 && rows.clone().all(|i| (0..k).all(|j| weight(u(i * stride + j * 4)) && slot(u(i * stride + (k + j) * 4))))
        // (a part with all its weights zero is not weighed by them)
        && rows.clone().any(|i| (0..k).any(|j| f32::from_bits(u(i * stride + j * 4)) > 0.0));
    if paired {
        return Some(
            rows.map(|i| {
                let o = i * stride;
                let (mut j, mut w) = ([0u32; 4], [0f32; 4]);
                for c in 0..k {
                    w[c] = f32::from_bits(u(o + c * 4));
                    j[c] = u(o + (k + c) * 4);
                }
                (j, w)
            })
            .collect(),
        );
    }
    // one slot a vertex, first in its row, carrying all the weight
    if stride <= 8 && rows.clone().all(|i| slot(u(i * stride))) {
        return Some(rows.map(|i| ([u(i * stride), 0, 0, 0], [1.0, 0.0, 0.0, 0.0])).collect());
    }
    None
}

fn read_vb_txt(text: &str) -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<Blend>) {
    let (mut p, mut n, mut t) = (Vec::new(), Vec::new(), Vec::new());
    let (mut bw, mut bi): (Vec<[f32; 4]>, Vec<[u32; 4]>) = (Vec::new(), Vec::new());
    let nums = |s: &str| -> Vec<f32> { s.split(',').filter_map(|x| x.trim().parse().ok()).collect() };
    for line in text.lines() {
        // vb0[12]+024 NORMAL: 0.1, 0.2, 0.3
        let Some(rest) = line.strip_prefix("vb0[") else { continue };
        let Some((_, sem)) = rest.split_once(' ') else { continue };
        let Some((name, vals)) = sem.split_once(':') else { continue };
        let v = nums(vals);
        let at = |i: usize, d: f32| v.get(i).copied().unwrap_or(d);
        match name.trim() {
            "POSITION" => p.push([at(0, 0.0), at(1, 0.0), at(2, 0.0)]),
            "NORMAL" => n.push([at(0, 0.0), at(1, 1.0), at(2, 0.0)]),
            "TEXCOORD" => t.push([at(0, 0.0), at(1, 0.0)]),
            "BLENDWEIGHTS" | "BLENDWEIGHT" => {
                // a missing last weight is what the others leave of 1
                let mut w = [at(0, 0.0), at(1, 0.0), at(2, 0.0), 0.0];
                w[3] = if v.len() >= 4 { at(3, 0.0) } else { (1.0 - w[0] - w[1] - w[2]).max(0.0) };
                bw.push(w);
            }
            "BLENDINDICES" => bi.push([at(0, 0.0) as u32, at(1, 0.0) as u32, at(2, 0.0) as u32, at(3, 0.0) as u32]),
            _ => {}
        }
    }
    n.resize(p.len(), [0.0, 1.0, 0.0]);
    t.resize(p.len(), [0.0, 0.0]);
    let blend = if bw.len() == p.len() && bi.len() == p.len() { bi.into_iter().zip(bw).collect() } else { Vec::new() };
    (p, n, t, blend)
}

/// One `<Name>-ib=<hash>.txt` dump's indices (only this draw's: the header's first index is already applied).
fn read_ib_txt(text: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let mut body = false;
    for line in text.lines() {
        let l = line.trim();
        if !body {
            // the header ends at the first line of numbers
            if l.is_empty() || l.contains(':') {
                continue;
            }
            body = true;
        }
        out.extend(l.split_whitespace().filter_map(|x| x.parse::<u32>().ok()));
    }
    out
}

/// The dumps in folder `dir` (relative): (`<Name>`, vb file, ib file).
pub fn dump_files(src: &Source, dir: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for f in src.files() {
        if source::parent(f) != dir {
            continue;
        }
        let file = &f[dir.len() + usize::from(!dir.is_empty())..];
        let lower = file.to_lowercase();
        if !lower.ends_with(".txt") {
            continue;
        }
        let Some(at) = lower.find("-vb0=") else { continue };
        let stem = &file[..at];
        let ib_prefix = format!("{}-ib=", stem.to_lowercase());
        let ib = src.files().iter().find(|g| source::parent(g) == dir && {
            let name = g[dir.len() + usize::from(!dir.is_empty())..].to_lowercase();
            name.starts_with(&ib_prefix) && name.ends_with(".txt")
        });
        if let Some(ib) = ib {
            out.push((stem.to_string(), f.clone(), ib.clone()));
        }
    }
    out
}

/// Adds the dump parts in folder `dir` of `src` that `keep` keeps; `texture` may name a colour map in `mod_src`
/// to use instead of the dump's own.
/// `maps` may name light, material and normal maps in `mod_src` the same way.
fn add_dump(b: &mut Builder, src: &Source, dir: &str, keep: &dyn Fn(&str) -> bool, texture: &dyn Fn(&str) -> Option<String>, maps: &dyn Fn(&str) -> [Option<String>; 3], mod_src: &Source) {
    // the textures the parts below ask for, decoded side by side first (the mod's, then the dump's own)
    let files = dump_files(src, dir);
    let (mut from_mod, mut own) = (Vec::new(), Vec::new());
    for (stem, _, _) in files.iter().filter(|f| keep(&f.0)) {
        let given = maps(stem);
        for (k, slot) in ["Diffuse", "LightMap", "MaterialMap", "NormalMap"].iter().enumerate() {
            let named = if k == 0 { texture(stem) } else { given[k - 1].clone() };
            match named.filter(|f| mod_src.find(f).is_some()) {
                Some(f) => from_mod.push(f),
                None => own.push(source::join(dir, &format!("{stem}{slot}.dds"))),
            }
        }
    }
    own.retain(|f| src.find(f).is_some());
    b.prefetch(mod_src, &from_mod);
    b.prefetch(src, &own);
    // the same vertex buffer twice (BodyA and BodyB draw from one) is added once
    let mut by_vb: HashMap<String, (u32, u32)> = HashMap::new();
    for (stem, vb, ib) in files {
        if !keep(&stem) {
            continue;
        }
        let vb_hash = vb.to_lowercase().rsplit_once("-vb0=").map_or(vb.clone(), |(_, h)| h.to_string());
        let (first, count) = match by_vb.get(&vb_hash) {
            Some(&v) => v,
            None => {
                let text = match src.read(&vb) {
                    Ok(t) => t,
                    Err(e) => {
                        b.warnings.push(format!("{vb}: {e}"));
                        continue;
                    }
                };
                let (p, n, t, blend) = read_vb_txt(&String::from_utf8_lossy(&text));
                let first = b.vertices(&p, &n, &t, (!blend.is_empty()).then_some(&blend[..]));
                by_vb.insert(vb_hash, (first, p.len() as u32));
                (first, p.len() as u32)
            }
        };
        let Ok(text) = src.read(&ib) else { continue };
        let idx = read_ib_txt(&String::from_utf8_lossy(&text));
        // the mod's for it, else (none, or one that would not read) the dump's own
        let tex = texture(&stem).filter(|f| mod_src.find(f).is_some()).and_then(|f| b.image(mod_src, "mod", &f)).or_else(|| {
            let own = source::join(dir, &format!("{stem}Diffuse.dds"));
            if src.find(&own).is_some() { b.image(src, "dump", &own) } else { None }
        });
        if std::env::var_os("HUSS_TEX").is_some() {
            println!("TEX orig\t{stem}\t{:?}\t{}\tidx={}", texture(&stem), if tex.is_some() { "ok" } else { "none" }, idx.len());
        }
        let given = maps(&stem);
        let mut m = Maps::default();
        for (k, slot) in ["LightMap", "MaterialMap", "NormalMap"].iter().enumerate() {
            let got = match given[k].as_deref().filter(|f| mod_src.find(f).is_some()) {
                Some(f) => b.map(mod_src, "mod", f),
                None => {
                    let own = source::join(dir, &format!("{stem}{slot}.dds"));
                    if src.find(&own).is_some() { b.map(src, "dump", &own) } else { None }
                }
            };
            *[&mut m.light, &mut m.material, &mut m.normal][k] = got;
        }
        b.part(stem, &idx, first, count, tex, m);
    }
}

/// Textures with no ini, named after `agent`'s parts (`MiyabiHairADiffuse.dds`): the agent's original model with
/// them on the parts they name.
pub fn load_textures(src: &Source, agent: &str, name: &str, step: Option<Box<dyn Fn(&str) + Send>>) -> Result<Loaded, String> {
    let mut b = Builder::new(name);
    b.step = step;
    b.agent = Some(agent.to_string());
    let dir = {
        let say = |s: &str| b.say(s);
        library::ensure_agent(agent, &say)?
    };
    let base = Source::open(&dir).map_err(|e| e.to_string())?;
    // a file of the mod by its name, wherever it is (the shortest path: not a copy in a variant folder)
    let by_name = |want: String| -> Option<String> {
        let want = want.to_lowercase();
        src.files().iter().filter(|f| f.rsplit('/').next().is_some_and(|n| n.to_lowercase() == want)).min_by_key(|f| f.len()).cloned()
    };
    let face = by_name(format!("{agent}FaceADiffuse.dds"));
    add_dump(&mut b, &base, "", &|_| true, &|stem| by_name(format!("{stem}Diffuse.dds")), &|stem| ["LightMap", "MaterialMap", "NormalMap"].map(|k| by_name(format!("{stem}{k}.dds"))), src);
    b.face_tex = match face {
        Some(f) => b.image_with(src, "mod", &f, true),
        None => base.files().iter().find(|f| f.to_lowercase().ends_with("faceadiffuse.dds")).cloned().and_then(|f| b.image_with(&base, "orig", &f, true)),
    };
    b.warnings.push(format!("These textures came without an ini, so Huss put them on {agent}'s original model by their names. In game they only show with the mod they were made for."));
    b.finish()
}

/// Reads the frame dump in folder `dir` (relative).
pub fn load_dump(src: &Source, dir: &str, name: &str) -> Result<Loaded, String> {
    let mut b = Builder::new(name);
    // an agent's original dump (the hashes in its file names): its game rig and face, as for a mod
    let hash = |f: &str| f.rsplit_once('=').map(|(_, h)| h.trim_end_matches(".txt").trim_end_matches(".TXT").to_lowercase());
    let hashes: Vec<String> = dump_files(src, dir).iter().flat_map(|(_, vb, ib)| [hash(vb), hash(ib)]).flatten().collect();
    let matched = library::match_agent(&hashes);
    // the light, material and normal maps: the dump's own, else the asset repo's for the same part
    let repo = matched.and_then(|(agent, _)| library::ensure_agent(agent, &|_| {}).ok()).and_then(|d| Source::open(&d).ok());
    match &repo {
        Some(r) => add_dump(&mut b, src, dir, &|_| true, &|_| None, &|stem| ["LightMap", "MaterialMap", "NormalMap"].map(|k| Some(format!("{stem}{k}.dds"))), r),
        None => add_dump(&mut b, src, dir, &|_| true, &|_| None, &|_| Default::default(), src),
    }
    if let Some((agent, _)) = matched {
        b.agent = Some(agent.to_string());
        let face = src.files().iter().find(|f| source::parent(f) == dir && { let l = f.to_lowercase(); l.ends_with(".dds") && l.contains("face") && l.contains("diffuse") }).cloned();
        b.face_tex = face.and_then(|f| b.image_with(src, "dump", &f, true));
    }
    b.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_textures_are_halved() {
        let img = Image { width: 8, height: 4, has_alpha: false, linear: false, rgba: (0..8 * 4).flat_map(|i| [if i % 2 == 0 { 0 } else { 200 }, 10, 20, 255]).collect() };
        let f = fit_texture(img, 4);
        assert_eq!((f.width, f.height), (4, 2));
        assert_eq!(&f.rgba[..4], &[100, 10, 20, 255]);
    }

    fn words(w: &[u32]) -> Vec<u8> {
        w.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    #[test]
    fn blend_layouts_of_every_stride() {
        let f = |x: f32| x.to_bits();
        // four weights, four slots
        let b = read_blend(&words(&[f(0.75), f(0.25), 0, 0, 7, 3, 0, 0]), 32, 1).unwrap();
        assert_eq!(b[0], ([7, 3, 0, 0], [0.75, 0.25, 0.0, 0.0]));
        // two weights, two slots (a prop)
        let b = read_blend(&words(&[f(1.0), 0, 4, 0, f(0.5), f(0.5), 2, 3]), 16, 2).unwrap();
        assert_eq!(b[0], ([4, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]));
        assert_eq!(b[1], ([2, 3, 0, 0], [0.5, 0.5, 0.0, 0.0]));
        // one slot a vertex (a rigid prop)
        let b = read_blend(&words(&[0, 2, 1]), 4, 3).unwrap();
        assert_eq!(b.iter().map(|x| x.0[0]).collect::<Vec<_>>(), vec![0, 2, 1]);
        assert!(b.iter().all(|x| x.1 == [1.0, 0.0, 0.0, 0.0]));
        // a slot and a word that is no weight (the knives, eyebrows and holsters XXMI writes)
        let b = read_blend(&words(&[4, 1, 0, 1]), 8, 2).unwrap();
        assert_eq!((b[0].0[0], b[1].0[0]), (4, 0));
        assert_eq!(b[0].1, [1.0, 0.0, 0.0, 0.0]);
        // a weight and a slot
        let b = read_blend(&words(&[f(1.0), 5]), 8, 1).unwrap();
        assert_eq!(b[0], ([5, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]));
        // too short, or not slots at all
        assert!(read_blend(&words(&[0, 1]), 8, 2).is_none());
        assert!(read_blend(&words(&[f(0.3)]), 4, 1).is_none());
    }

    #[test]
    fn pack_joins_a_merged_toggle_mod() {
        let master = "namespace = body\\Master\n[Constants]\nglobal persist $swapvar = 0\n[KeySwap]\n$swapvar = 0,1\n";
        let look = "[TextureOverrideBodyA]\nhash = ced49ff8\nif $\\body\\Master\\swapvar==1\nib = ResourceBodyAIB\nrun = CommandListX\nendif\n[CommandListX]\n$local = 1\n[ResourceBodyAIB]\nfilename = .\\BodyA.ib\n";
        let spaces: HashMap<String, usize> = [("body\\master".to_string(), 0)].into();
        let m = pack_text(master, 0, "Mod/Masterbody.ini", "Masterbody", &spaces);
        let l = pack_text(look, 1, "Mod/Short/Body.ini", "Short", &spaces);
        assert!(m.contains("[KeyBody]") && m.contains("$__0_swapvar = 0,1"), "{m}");
        assert!(!m.contains("namespace"), "{m}");
        assert!(l.contains("[TextureOverride__1_BodyA]"), "{l}");
        assert!(l.contains("if $__0_swapvar==1\n; huss-look: Short"), "{l}");
        assert!(l.contains("ib = Resource__1_BodyAIB") && l.contains("run = CommandList__1_X") && l.contains("$__1_local = 1"), "{l}");
        assert!(l.contains("filename = Mod/Short/BodyA.ib"), "{l}");
        let t = Ini::parse(&(m + &l)).toggles();
        assert_eq!(t.len(), 1);
        assert_eq!((t[0].label.as_str(), t[0].names[1].as_str()), ("Body", "Short"));
    }

    #[test]
    fn pack_keeps_dashed_look_tags() {
        let text = "[TextureOverrideHairA]\nib = ResourceHairAIB.1-2\n$x = 3-1\n[ResourceHairAIB.1-2]\nfilename = h.ib\n";
        let out = pack_text(text, 1, "m/a.ini", "a", &HashMap::new());
        assert!(out.contains("ib = Resource__1_HairAIB.1-2"), "{out}");
        assert!(out.contains("[Resource__1_HairAIB.1-2]"), "{out}");
    }

    /// A mod that builds its colour map from layers: the part's texture is the game's swapped by hash (`this =`), a
    /// resource with no file that starts as a copy of one with a file (a PNG).
    #[test]
    fn texture_swapped_by_hash_through_a_copy() {
        let dir = std::env::temp_dir().join(format!("huss-swap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut pos = Vec::new();
        for p in [[0.0f32, 0.0, 0.0], [0.1, 0.0, 0.0], [0.0, 0.0, 0.1]] {
            for v in p.iter().chain(&[0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0]) {
                pos.extend(v.to_le_bytes());
            }
        }
        std::fs::write(dir.join("BodyPosition.buf"), pos).unwrap();
        std::fs::write(dir.join("BodyA.ib"), [0u32, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&[200u8; 16]).unwrap();
        }
        std::fs::write(dir.join("base.png"), png_bytes).unwrap();
        let ini = "[Constants]\nResourceBodyVirtualDiffuse = copy ResourceBodyBase\n[TextureOverrideBodyA]\nhash = 0badf00d\nmatch_first_index = 0\nib = ResourceBodyAIB\ndrawindexed = auto\n[TextureOverride.Body.A.Diffuse]\nhash = 0badcafe\nthis = ResourceBodyVirtualDiffuse\n[ResourceBodyPosition]\ntype = Buffer\nstride = 40\nfilename = BodyPosition.buf\n[ResourceBodyAIB]\ntype = Buffer\nformat = DXGI_FORMAT_R32_UINT\nfilename = BodyA.ib\n[ResourceBodyVirtualDiffuse]\n[ResourceBodyBase]\nfilename = base.png\n";
        std::fs::write(dir.join("mod.ini"), ini).unwrap();
        let src = Source::open(&dir).unwrap();
        let l = load_mod(&src, "mod.ini", "t", None, &HashMap::new(), None).unwrap();
        let body = l.model.parts.iter().find(|p| p.name.contains("Body")).unwrap();
        let tex = body.texture.expect("the swapped texture");
        assert_eq!(l.model.images[tex as usize].rgba[..3], [200, 200, 200]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn textures_follow_refs_filters_and_compute_shaders() {
        let text = "[Constants]\nglobal $tone = 1\n\
[TextureOverrideBodyA]\nhash = 1\nmatch_first_index = 0\nib = ResourceBodyAIB\n\
Resource\\ZZMI\\Diffuse = ref ResourceBodyADiffuse\nResourceKeep = ref Resource\\ZZMI\\Diffuse unless_null\n\
Resource\\ZZMI\\Diffuse = ref Resource\\RabbitFX\\Missing\ndrawindexed = 3, 0, 0\n\
Resource\\ZZMI\\Diffuse = null\nResource\\ZZMI\\Diffuse = ref ResourceKeep\nps-t5 = ResourceSkin.Light\nps-t6 = Resource_1-1-HighLightMap\ndrawindexed = 3, 3, 0\n\
run = CommandListTone\ndrawindexed = 3, 6, 0\n\
[CommandListTone]\nif $tone == 1\nps-t[FilterBodyADiffuse] = ref ResourceSkin.Fair\nendif\n\
[TextureOverrideBodyADiffuse]\nhash = abcd\nthis = ResourceRecolor\n\
[CustomShaderRecolor]\nif $tone == 1\ncs-t50 = ResourceBodyADiffuse.Alt\nendif\ncs-t51 = ResourceMask\ncs-u5 = ResourceRecolor\nDispatch = 1, 1, 1\ncs-t50 = null\n\
[ResourceRecolor]\ntype = RWTexture2D\n[ResourceBodyAIB]\n[ResourceKeep]\n[ResourceMask]\nfilename = Mask.dds\n\
[ResourceBodyADiffuse]\nfilename = A.dds\n[ResourceBodyADiffuse.Alt]\nfilename = Alt.dds\n[ResourceSkin.Fair]\nfilename = Fair.dds\n[ResourceSkin.Light]\nfilename = L.dds\n[Resource_1-1-HighLightMap]\nfilename = H.dds\n";
        let ini = Ini::parse(text);
        let mut vars = ini.constants();
        let mut st = State::default();
        let mut draws = Vec::new();
        run(&ini, &ini.section("TextureOverrideBodyA").unwrap().lines, &mut vars, &mut st, &mut draws, 0);
        // another mod's resource changes nothing; a null then a ref back to what was kept
        assert_eq!(draws[0].diffuse.as_deref(), Some("resourcebodyadiffuse"));
        assert_eq!(draws[1].diffuse.as_deref(), Some("resourcebodyadiffuse"));
        // a highlight map is not the light map
        assert_eq!(draws[1].maps[0].as_deref(), Some("resourceskin.light"));
        // a slot named by its texture filter
        assert_eq!(draws[2].diffuse.as_deref(), Some("resourceskin.fair"));
        // every sheet named Diffuse in numbered slots: the lowest slot's is the colour map
        let nike = Ini::parse("[TextureOverrideNikeA]\nhash = 1\nib = ResourceNikeAIB\nps-t3 = ResourceNikeADiffuse\nps-t4 = ResourceNikeA1Diffuse\nps-t5 = ResourceNikeA2Diffuse\ndrawindexed = auto\nps-t3 = ResourceNikeA3Diffuse\ndrawindexed = 3, 0, 0\n[ResourceNikeAIB]\n[ResourceNikeADiffuse]\n[ResourceNikeA1Diffuse]\n[ResourceNikeA2Diffuse]\n[ResourceNikeA3Diffuse]\n");
        let mut draws = Vec::new();
        run(&nike, &nike.section("TextureOverrideNikeA").unwrap().lines, &mut vars, &mut State::default(), &mut draws, 0);
        assert_eq!(draws[0].diffuse.as_deref(), Some("resourcenikeadiffuse"));
        // the same slot given another one later is that one
        assert_eq!(draws[1].diffuse.as_deref(), Some("resourcenikea3diffuse"));
        let mut st = State::default();
        run(&ini, &ini.section("TextureOverrideBodyADiffuse").unwrap().lines, &mut vars, &mut st, &mut Vec::new(), 0);
        assert_eq!(st.this, Some(Some("resourcerecolor".into())));
        // a compute shader's output reads as the colour map it recolours
        let file_of = |s: &str| ini.get(s, "filename").map(str::to_string);
        assert_eq!(resource_source(&ini, "resourcerecolor", &vars, &file_of, 0).as_deref(), Some("Alt.dds"));
        assert_eq!(resource_source(&ini, "resourcekeep", &vars, &file_of, 0), None);
    }

    #[test]
    fn pack_keeps_dashed_names() {
        let ini = "[TextureOverrideHead]\nhash = 5f803336\nps-t3 = Resource_5f803336-1-DiffuseMap\n[Resource_5f803336-1-DiffuseMap]\nfilename = 5f803336-1-DiffuseMap.dds\n";
        let t = pack_text(ini, 2, "Mod/x.ini", "x", &HashMap::new());
        assert!(t.contains("ps-t3 = Resource__2__5f803336-1-DiffuseMap") && t.contains("[Resource__2__5f803336-1-DiffuseMap]"), "{t}");
    }

    #[test]
    fn look_tags() {
        assert_eq!(split_tag("resourceellenbodyaib.2"), ("resourceellenbodyaib", ".2"));
        assert_eq!(split_tag("resourceerenhairposition.full"), ("resourceerenhairposition", ".full"));
        assert_eq!(split_tag("resourcebodyaib"), ("resourcebodyaib", ""));
        assert_eq!(split_tag("resourceyanagihairaib.1-2"), ("resourceyanagihairaib", ".1-2"));
        assert_eq!(untag("__12_BodyA"), "BodyA");
        assert_eq!(untag("_53d3f4e5_Head"), "_53d3f4e5_Head");
    }

    #[test]
    fn part_names() {
        let n = |v: &[&str]| nice_names(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(n(&["BelleHairA", "BelleBodyA", "BelleBodyB", "BelleLegsA"]), ["Hair", "Body A", "Body B", "Legs"]);
        assert_eq!(n(&["Jacket", "Jacket 2"]), ["Jacket", "Jacket 2"]);
        assert_eq!(n(&["EllenHairA"]), ["Ellen Hair"]);
        assert_eq!(n(&["Body_Main", "Body_Hat"]), ["Main", "Hat"]);
    }

    #[test]
    fn texcoords_read_as_floats_or_halves_by_what_they_hold() {
        // COLOR, then TEXCOORD0 and TEXCOORD1: 20 bytes a vertex as halves (XXMI Tools) and as floats (SSMT)
        let uvs = [[0.14f32, 0.23], [0.5, 0.75], [0.9, 0.01], [0.33, 0.66]];
        let mut halves = Vec::new();
        let mut floats = Vec::new();
        let h = |x: f32| -> [u8; 2] {
            // (exact for these values' first bits, enough for the test)
            let b = x.to_bits();
            let e = ((b >> 23) & 0xff) as i32 - 127 + 15;
            (((e as u16) << 10) | ((b >> 13) & 0x3ff) as u16).to_le_bytes()
        };
        for [u, v] in uvs {
            halves.extend([255u8; 4]);
            halves.extend(h(u));
            halves.extend(h(v));
            halves.extend([0u8; 12]);
            floats.extend([255u8; 4]);
            floats.extend(u.to_le_bytes());
            floats.extend(v.to_le_bytes());
            floats.extend(0f32.to_le_bytes());
            floats.extend(1f32.to_le_bytes());
        }
        assert!(!uv_floats(&halves, 20, 4));
        assert!(uv_floats(&floats, 20, 4));
        // 28 bytes stays floats
        let mut f28 = Vec::new();
        for [u, v] in uvs {
            f28.extend([255u8; 4]);
            f28.extend(u.to_le_bytes());
            f28.extend(v.to_le_bytes());
            f28.extend([0u8; 16]);
        }
        assert!(uv_floats(&f28, 28, 4));
    }

    #[test]
    fn index_buffers_the_mod_lacks() {
        // `ib = ` a resource that is nowhere is left out: nothing is drawn, the game's own index buffer stays
        let ini = Ini::parse("[TextureOverrideHairA]\nhash = 1\nmatch_first_index = 0\nib = ResourceHairAIB\nrun = CommandListSkinTexture\n");
        let (mut st, mut draws) = (State::default(), Vec::new());
        run(&ini, &ini.section("TextureOverrideHairA").unwrap().lines, &mut ini.constants(), &mut st, &mut draws, 0);
        assert!(st.ib.is_none() && draws.is_empty());
        // a hash whose draws were all lost keeps the game's mesh; one still drawn in part hides the rest
        let g = |hash: &str, drew: bool| GroupInfo { name: String::new(), hash: Some(hash.into()), first_index: Some(0), index_count: None, drew, skip: true, vertex: false, diffuse: None, maps: Default::default(), vb: Default::default(), vcount: None, stem: String::new() };
        let mut infos = vec![g("body", false), g("body", false), g("legs", false), g("legs", true), g("hat", false)];
        unskip_lost(&mut infos, &["body".to_string(), "legs".to_string()].into_iter().collect());
        assert_eq!(infos.iter().map(|g| g.skip).collect::<Vec<_>>(), [false, false, true, true, true]);
    }

    #[test]
    fn textures_named_for_their_part_by_hash() {
        let files: Vec<String> = ["M/Texture/ac36aea1_1_f1772c8c_Hash_DiffuseMap.dds", "M/Texture/ac36aea1_1_2af66072_Hash_HighLightMap.dds", "M/Texture/ac36aea1_1_8e3a20ea_Hash_LightMap.dds", "M/Texture/c4eb6168_1_a84d933f_Hash_DiffuseMap.dds", "M/Texture/c4eb6168_2_d9a12c0a_Hash_DiffuseMap.dds", "M/Texture/81f7d37c_81f7d37c-BC7_UNORM.dds"].iter().map(|s| s.to_string()).collect();
        assert_eq!(hash_named_texture(&files, "AC36AEA1", 1, "Diffuse").as_deref(), Some("M/Texture/ac36aea1_1_f1772c8c_Hash_DiffuseMap.dds"));
        // the light map, not the highlight map
        assert_eq!(hash_named_texture(&files, "ac36aea1", 1, "LightMap").as_deref(), Some("M/Texture/ac36aea1_1_8e3a20ea_Hash_LightMap.dds"));
        assert_eq!(hash_named_texture(&files, "ac36aea1", 1, "NormalMap"), None);
        assert_eq!(hash_named_texture(&files, "c4eb6168", 2, "Diffuse").as_deref(), Some("M/Texture/c4eb6168_2_d9a12c0a_Hash_DiffuseMap.dds"));
        // a third component with none of its own: two others to choose from, so none
        assert_eq!(hash_named_texture(&files, "c4eb6168", 3, "Diffuse"), None);
        // one sheet for the index buffer serves its other parts
        assert_eq!(hash_named_texture(&files, "ac36aea1", 2, "Diffuse").as_deref(), Some("M/Texture/ac36aea1_1_f1772c8c_Hash_DiffuseMap.dds"));
        assert_eq!(hash_named_texture(&files, "81f7d37c", 1, "Diffuse"), None);
    }

    #[test]
    fn halves() {
        assert_eq!(f16(0x3c00), 1.0);
        assert_eq!(f16(0x3800), 0.5);
        assert_eq!(f16(0xc000), -2.0);
        assert_eq!(f16(0), 0.0);
    }

    #[test]
    fn dump_text() {
        let vb = "stride: 96\nvertex-data:\n\nvb0[0]+000 POSITION: 1, 2, 3\nvb0[0]+012 NORMAL: 0, 0, 1\nvb0[0]+076 TEXCOORD: 0.25, 0.5\nvb0[0]+080 TEXCOORD1: 9, 9\n";
        let (p, n, t, blend) = read_vb_txt(vb);
        assert!(blend.is_empty());
        assert_eq!(p, vec![[1.0, 2.0, 3.0]]);
        assert_eq!(n, vec![[0.0, 0.0, 1.0]]);
        assert_eq!(t, vec![[0.25, 0.5]]);
        let ib = "byte offset: 0\nfirst index: 6\nindex count: 6\nformat: DXGI_FORMAT_R16_UINT\n\n0 1 2\n2 1 3\n";
        assert_eq!(read_ib_txt(ib), vec![0, 1, 2, 2, 1, 3]);
        assert_eq!(to_huss([1.0, 2.0, 3.0], 1.0), [-1.0, 3.0, -2.0]);
    }

    #[test]
    fn toggles_pick_the_starting_branch() {
        let text = "[Constants]\nglobal persist $hat = 0\n[TextureOverrideBodyA]\nhash = 1\nib = ResourceBodyAIB\nResource\\ZZMI\\Diffuse = ref ResourceBodyADiffuse\n; Body (10)\ndrawindexed = 30, 0, 0\nif $hat == 1\n; Hat (4)\ndrawindexed = 6, 30, 0\nelse\n; Bare (4)\ndrawindexed = 3, 36, 0\nendif\nrun = CommandListExtra\n[CommandListExtra]\nif DRAW_TYPE == 9\ndrawindexed = auto\nendif\n[ResourceBodyAIB]\n[ResourceBodyADiffuse]\nfilename = BodyADiffuse.dds\n";
        let ini = Ini::parse(text);
        let mut vars = ini.constants();
        let mut st = State::default();
        let mut draws = Vec::new();
        run(&ini, &ini.section("TextureOverrideBodyA").unwrap().lines, &mut vars, &mut st, &mut draws, 0);
        let got: Vec<_> = draws.iter().map(|d| (d.label.clone().unwrap_or_default(), d.count, d.start)).collect();
        assert_eq!(got, vec![("Body".into(), Some(30), 0), ("Bare".into(), Some(3), 36), (String::new(), None, 0)]);
        assert_eq!(draws[0].diffuse.as_deref(), Some("resourcebodyadiffuse"));
        assert_eq!(draws[0].ib, "resourcebodyaib");
    }

    /// A mod folder in the temp folder with these files.
    fn mod_dir(tag: &str, files: &[(&str, Vec<u8>)]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("huss-zzz-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for (f, b) in files {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        }
        d
    }

    /// `n` vertices (stride 40) on a line, `x` apart, so a part's vertices tell which buffer they came from.
    fn positions(n: usize, x: f32) -> Vec<u8> {
        let mut out = Vec::new();
        for i in 0..n {
            for v in [x * i as f32, (i % 2) as f32, (i % 3) as f32, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0] {
                out.extend(v.to_le_bytes());
            }
        }
        out
    }

    /// Texture coordinates (stride 20): COLOR, then u = 0.5 and v = 0.25 as halves, then padding.
    fn texcoords(n: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..n {
            out.extend([128, 128, 0, 0]);
            out.extend(0x3800u16.to_le_bytes());
            out.extend(0x3400u16.to_le_bytes());
            out.extend([0u8; 12]);
        }
        out
    }

    fn blends(n: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..n {
            for w in [1.0f32, 0.0, 0.0, 0.0] {
                out.extend(w.to_le_bytes());
            }
            out.extend([0u8; 16]);
        }
        out
    }

    fn indices(idx: &[u32]) -> Vec<u8> {
        idx.iter().flat_map(|i| i.to_le_bytes()).collect()
    }

    /// Loads `ini` from a folder with `files`; (part name, vertex count, the first vertex's u) per part.
    fn load(tag: &str, ini: &str, files: &[(&str, Vec<u8>)], look: &[(&str, f64)]) -> (Vec<(String, u32, f32)>, Vec<String>) {
        let d = mod_dir(tag, files);
        let src = Source::open(&d).unwrap();
        let look: HashMap<String, f64> = look.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        let l = load_text(&src, "", ini, "test", "test", None, &look, None).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        let m = &l.model;
        (m.parts.iter().map(|p| (p.name.clone(), p.vertex_count, m.uvs[p.start_vertex as usize][0])).collect(), l.warnings)
    }

    #[test]
    fn stream_output_draws_read_their_skinning_pass() {
        // the skinning pass streams the mod's vertices into a buffer with no file; the draws read them back from it,
        // one through a compute pass that writes a buffer as long as its input
        let ini = "[TextureOverrideSkin]\nhash = aa000001\nhandling = skip\nResourceSaved = ref vb0\nso0 = ref ResourceSO\nvb1 = ResourceTex\nvb2 = ResourceBlend\nif DRAW_TYPE == 1\nvb0 = ResourcePos\ndraw = 4, 0\nendif\nvb0 = ref ResourceSaved\n\
            [TextureOverrideDraw]\nhash = aa000002\nmatch_first_index = 0\nvb0 = ref ResourceSO\nvb1 = ResourceTex\nib = ResourceIB\ndrawindexed = 3, 0, 0\nResourceIn = copy ResourceSO\nrun = CustomShaderJiggle\nvb0 = ref ResourceOut\ndrawindexed = 3, 3, 0\n\
            [CustomShaderJiggle]\ncs-t0 = ResourceIn\ncs-u0 = ResourceOut\ndispatch = 1, 1, 1\n\
            [ResourceSO]\ntype = Buffer\nstride = 40\narray = 4\nbind_flags = vertex_buffer stream_output\n[ResourceSaved]\n\
            [ResourceIn]\ntype = Buffer\narray = 40\nformat = R32_UINT\n[ResourceOut]\ntype = RWBuffer\narray = 40\nformat = R32_UINT\n\
            [ResourcePos]\ntype = Buffer\nstride = 40\nfilename = p.buf\n[ResourceTex]\ntype = Buffer\nstride = 20\nfilename = t.buf\n\
            [ResourceBlend]\ntype = Buffer\nstride = 32\nfilename = b.buf\n[ResourceIB]\nformat = DXGI_FORMAT_R32_UINT\nfilename = i.ib\n";
        let files = [("p.buf", positions(4, 1.0)), ("t.buf", texcoords(4)), ("b.buf", blends(4)), ("i.ib", indices(&[0, 1, 2, 2, 1, 3]))];
        let (parts, _) = load("so", ini, &files, &[]);
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|p| p.1 == 4 && p.2 == 0.5), "{parts:?}");
    }

    #[test]
    fn a_draw_after_the_games_waits_on_flags_raised_while_drawn() {
        // `pre handling = skip` / `post run = ...` draw the mod's part after the game's; `$seen` is raised by the
        // skinning pass behind a check only the game answers, and [Present] lowers it every frame
        let ini = "[Constants]\nglobal $seen = 0\n[Present]\npost $seen = 0\n\
            [TextureOverrideBlend]\nhash = bb000001\nif DRAW_TYPE == 1 && vs-t0 !== null\n$seen = 1\nendif\n\
            [TextureOverrideBody]\nhash = bb000002\nmatch_first_index = 0\nif $seen\npre handling = skip\npost run = CommandListOurs\nendif\n\
            [CommandListOurs]\nvb0 = ResourcePos\nvb1 = ResourceTex\nib = ResourceIB\ndrawindexed = 6, 0, 0\n\
            [ResourcePos]\ntype = Buffer\nstride = 40\nfilename = p.buf\n[ResourceTex]\ntype = Buffer\nstride = 20\nfilename = t.buf\n\
            [ResourceIB]\nformat = DXGI_FORMAT_R32_UINT\nfilename = i.ib\n";
        let files = [("p.buf", positions(4, 1.0)), ("t.buf", texcoords(4)), ("i.ib", indices(&[0, 1, 2, 2, 1, 3]))];
        let (parts, _) = load("post", ini, &files, &[]);
        assert_eq!(parts.len(), 1);
        assert_eq!(command_key("post run").as_deref(), Some("run"));
        assert_eq!(command_key("pre handling").as_deref(), Some("handling"));
        assert_eq!(command_key("post $seen"), None);
    }

    #[test]
    fn the_games_own_draw_made_again_is_not_a_hidden_part() {
        let ini = Ini::parse("[TextureOverrideHair]\nhash = cc000001\npre handling = skip\npost run = CommandListNative\n[CommandListNative]\nResourceSavedIB = ref ib\nib = ref ResourceSavedIB\ndraw = from_caller\n[TextureOverrideHairB]\nhash = cc000001\nhandling = skip\ndrawindexed = 30, 60, 0\n[ResourceSavedIB]\n");
        for sec in ["TextureOverrideHair", "TextureOverrideHairB"] {
            let mut st = State::default();
            let mut draws = Vec::new();
            run(&ini, &ini.section(sec).unwrap().lines, &mut HashMap::new(), &mut st, &mut draws, 0);
            assert!(st.skip && st.native, "{sec}");
            assert!(draws.is_empty(), "{sec}");
            assert!(!st.hides(false), "{sec}");
        }
    }

    #[test]
    fn a_part_taken_off_under_the_games_draw_made_again_stays_off() {
        // the index buffer's section skips the game's draw and makes it again; the part's own section takes its
        // index buffer away: that part shows nothing, the one given the mod's buffer shows the mod's
        let ini = Ini::parse("[TextureOverrideHatIB]\nhash = cc000002\nhandling = skip\ndrawindexed = auto\n[TextureOverrideHatA]\nhash = cc000002\nmatch_first_index = 0\nib = null\n[TextureOverrideHatB]\nhash = cc000002\nmatch_first_index = 90\nib = ResourceHatB\n[ResourceHatB]\nformat = DXGI_FORMAT_R32_UINT\nfilename = b.ib\n");
        let hides = |sec: &str| {
            let (mut st, mut draws) = (State::default(), Vec::new());
            run(&ini, &ini.section(sec).unwrap().lines, &mut HashMap::new(), &mut st, &mut draws, 0);
            st.hides(!draws.is_empty())
        };
        assert!(!hides("TextureOverrideHatIB"));
        assert!(hides("TextureOverrideHatA"));
        assert!(!hides("TextureOverrideHatB"));
    }

    #[test]
    fn skinning_bound_for_other_vertices_is_left_off() {
        // a splice mod draws its own vertices (no skinning bound with them) where the game mesh's skinning, for many
        // more vertices, is bound on the same hash: that one is not theirs
        let ini = "[TextureOverrideBodyBlend]\nhash = dd000001\nvb2 = ResourceGameBlend\nvb0 = ResourceGamePos\ndraw = 8, 0\n\
            [TextureOverrideBodyA]\nhash = dd000002\nmatch_first_index = 0\nvb0 = ResourceOurs\nvb1 = ResourceTex\nib = ResourceIB\ndrawindexed = 6, 0, 0\n\
            [ResourceGameBlend]\ntype = Buffer\nstride = 32\nfilename = gb.buf\n[ResourceGamePos]\ntype = Buffer\nstride = 40\nfilename = gp.buf\n\
            [ResourceOurs]\ntype = Buffer\nstride = 40\nfilename = p.buf\n[ResourceTex]\ntype = Buffer\nstride = 20\nfilename = t.buf\n\
            [ResourceIB]\nformat = DXGI_FORMAT_R32_UINT\nfilename = i.ib\n";
        let half: Vec<u8> = (0..8).flat_map(|_| [0.5f32, 0.5, 0.0, 0.0].iter().flat_map(|w| w.to_le_bytes()).chain([0u8, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).collect::<Vec<u8>>()).collect();
        let files = [("gb.buf", half), ("gp.buf", positions(8, 2.0)), ("p.buf", positions(4, 1.0)), ("t.buf", texcoords(4)), ("i.ib", indices(&[0, 1, 2, 2, 1, 3]))];
        let d = mod_dir("foreign", &files);
        let src = Source::open(&d).unwrap();
        let l = load_text(&src, "", ini, "test", "test", None, &HashMap::new(), None).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(l.model.parts.len(), 1);
        let p = &l.model.parts[0];
        assert_eq!(p.vertex_count, 4);
        // left unskinned: not the game mesh's skinning
        assert_eq!(l.links, vec![("resourceours".to_string(), Some("resourcetex".to_string()), None)]);
    }

    /// `n` vertices of an object of the world (stride 24): position as halves (w 1), a normal and a tangent as signed
    /// bytes, texture coordinates (from 0.5, 0.25) and lightmap coordinates as halves.
    fn world_vertices(n: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for i in 0..n {
            for h in [0x3c00u16 * (i as u16 % 2), 0x4000 * (i as u16 / 2), 0, 0x3c00] {
                out.extend(h.to_le_bytes());
            }
            out.extend([0u8, 127, 0, 0, 127, 0, 0, 127]);
            out.extend((0x3800u16 + i as u16).to_le_bytes());
            out.extend(0x3400u16.to_le_bytes());
            out.extend((0x3000u16 + i as u16).to_le_bytes());
            out.extend(0x3c00u16.to_le_bytes());
        }
        out
    }

    #[test]
    fn an_object_of_the_world_stands_still_in_its_own_layout() {
        let buf = world_vertices(4);
        assert_eq!(WorldLayout::of(&buf, 24, 4), Some(WorldLayout { normal: Some(8), uv: Some(16) }));
        // a character's buffer of floats is not one
        assert_eq!(WorldLayout::of(&positions(4, 1.0), 40, 4), None);
        // XXMI Tools' export of a statue: one buffer, no skinning, in a folder named for the agents it shows
        let ini = "[TextureOverrideStatue]\nhash = ee000001\nvb0 = ResourceStatue\n[TextureOverrideStatueA]\nhash = ee000002\nmatch_first_index = 0\nhandling = skip\nib = ResourceStatueAIB\ndrawindexed = 6, 0, 0\n\
            [ResourceStatue]\ntype = Buffer\nstride = 24\nfilename = s.buf\n[ResourceStatueAIB]\nformat = DXGI_FORMAT_R32_UINT\nfilename = a.ib\n";
        let d = mod_dir("world", &[("s.buf", buf), ("a.ib", indices(&[0, 1, 2, 2, 1, 3]))]);
        let src = Source::open(&d).unwrap();
        let l = load_text(&src, "", ini, "test", "Nicole and Wise statue/statue.ini", None, &HashMap::new(), Some("Nicole")).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(l.agent, None);
        assert!(l.clips.is_empty());
        assert_eq!(l.model.bones.len(), 1);
        assert_eq!(l.model.uvs[0], [0.5, 0.25]);
        // upright: the world's +Y is Huss's up
        assert!(l.model.positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max) > 100.0);
    }

    #[test]
    fn ssmt_buffers_named_by_hash() {
        // SSMT: [Resource<ib hash>Position] and [Resource_LOD0.<ib hash>_0_Index], bound on the vertex buffer hash
        let ini = "[TextureOverride_VB_fa000001_Body_Position]\nhash = fa000002\nvb2 = Resourcefa000001Blend\nvb0 = Resourcefa000001Position\nhandling = skip\ndraw = 4, 0\n\
            [TextureOverride_VB_fa000001_Body_Texcoord]\nhash = fa000003\nvb1 = Resourcefa000001Texcoord\n\
            [TextureOverride_LOD0.fa000001_0]\nhash = fa000001\nmatch_first_index = 0\nib = Resource_LOD0.fa000001_0_Index\n; [mesh:Body] [vertex_count:4]\ndrawindexed = 6,0,0\n\
            [Resourcefa000001Position]\ntype = Buffer\nstride = 40\nfilename = Meshes/fa000001-Position.buf\n\
            [Resourcefa000001Texcoord]\ntype = Buffer\nstride = 20\nfilename = Meshes/fa000001-Texcoord.buf\n\
            [Resourcefa000001Blend]\ntype = Buffer\nstride = 32\nfilename = Meshes/fa000001-Blend.buf\n\
            [Resource_LOD0.fa000001_0_Index]\ntype = Buffer\nformat = DXGI_FORMAT_R32_UINT\nfilename = Meshes/LOD0.fa000001-0-Index.buf\n";
        let files = [
            ("Meshes/fa000001-Position.buf", positions(4, 1.0)),
            ("Meshes/fa000001-Texcoord.buf", texcoords(4)),
            ("Meshes/fa000001-Blend.buf", blends(4)),
            ("Meshes/LOD0.fa000001-0-Index.buf", indices(&[0, 1, 2, 2, 1, 3])),
        ];
        let (parts, warn) = load("ssmt", ini, &files, &[]);
        assert_eq!(parts.len(), 1, "{warn:?}");
        assert_eq!((parts[0].1, parts[0].2), (4, 0.5), "{warn:?}");
    }

    #[test]
    fn buffers_bound_under_other_names() {
        // positions, texture coordinates and skinning named freely (ResourceFLVUV), the index buffer too
        let ini = "[TextureOverrideFLVTexcoord]\nhash = fa000004\nvb1 = ResourceFLVUV\n\
            [TextureOverrideFLVBlend]\nhash = fa000005\nhandling = skip\nif DRAW_TYPE == 2\n    vb1 = ResourceFLVUV\n    vb2 = ResourceFLVSkin\nelif DRAW_TYPE == 1\n    vb0 = ResourceFLVVerts\n    vb2 = ResourceFLVSkin\n    draw = 4, 0\nendif\n\
            [TextureOverrideFLVBodyIB]\nhash = fa000006\nmatch_first_index = 0\nib = ResourceFLVIB\ndrawindexed = 6, 0, 0\n\
            [ResourceFLVVerts]\ntype = Buffer\nstride = 40\nfilename = Position.buf\n\
            [ResourceFLVSkin]\ntype = Buffer\nstride = 32\nfilename = Blend.buf\n\
            [ResourceFLVUV]\ntype = Buffer\nstride = 20\nfilename = Texcoord.buf\n\
            [ResourceFLVIB]\ntype = Buffer\nformat = DXGI_FORMAT_R32_UINT\nfilename = FeiLing.ib\n";
        let files = [("Position.buf", positions(4, 1.0)), ("Texcoord.buf", texcoords(4)), ("Blend.buf", blends(4)), ("FeiLing.ib", indices(&[0, 1, 2, 2, 1, 3]))];
        let (parts, warn) = load("free", ini, &files, &[]);
        assert_eq!(parts.len(), 1, "{warn:?}");
        assert_eq!((parts[0].1, parts[0].2), (4, 0.5), "{warn:?}");
    }

    #[test]
    fn empty_buffer_filled_from_another() {
        // [ResourceBodyPosition] has no file: [Present] copies ResourceBodyPosition.B into it (shape keys)
        let ini = "[Constants]\nglobal $active = 0\nglobal $first_run = 1\n[Present]\nif $active\n  if $first_run\n    ResourceSunBodyPosition = copy_desc ResourceSunBodyPosition.B\n  endif\nendif\n\
            [TextureOverrideSunBodyBlend]\nhash = fa000007\nhandling = skip\n$active = 1\nif DRAW_TYPE == 2 || DRAW_TYPE == 4\n\tvb1 = ResourceSunBodyTexcoord\n\tvb2 = ResourceSunBodyBlend\nelif DRAW_TYPE == 1\n\tvb0 = ResourceSunBodyPosition\n\tvb2 = ResourceSunBodyBlend\n\tDraw = 4, 0\nendif\n\
            [TextureOverrideSunBodyA]\nhash = fa000008\nmatch_first_index = 0\nib = ResourceSunBodyAIB\ndrawindexed = 6, 0, 0\n\
            [ResourceSunBodyPosition]\n\n[ResourceSunBodyPosition.B]\ntype = Buffer\nstride = 40\nfilename = SunBodyPosition.buf\n\
            [ResourceSunBodyPosition.Pre]\ntype = Buffer\nstride = 40\nfilename = SunBodyPositionPre.buf\n\
            [ResourceSunBodyBlend]\ntype = Buffer\nstride = 32\nfilename = SunBodyBlend.buf\n\
            [ResourceSunBodyTexcoord]\ntype = Buffer\nstride = 20\nfilename = SunBodyTexcoord.buf\n\
            [ResourceSunBodyAIB]\ntype = Buffer\nformat = DXGI_FORMAT_R32_UINT\nfilename = SunBodyA.ib\n";
        let files = [
            ("SunBodyPosition.buf", positions(4, 1.0)),
            ("SunBodyPositionPre.buf", positions(4, 9.0)),
            ("SunBodyTexcoord.buf", texcoords(4)),
            ("SunBodyBlend.buf", blends(4)),
            ("SunBodyA.ib", indices(&[0, 1, 2, 2, 1, 3])),
        ];
        let d = mod_dir("fill", &files);
        let src = Source::open(&d).unwrap();
        let l = load_text(&src, "", ini, "test", "test", None, &HashMap::new(), None).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(l.model.parts.len(), 1, "{:?}", l.warnings);
        let p = &l.model.parts[0];
        // the base buffer's (1 apart), not the shape key's (9 apart), with its texture coordinates
        let at = |i: u32| l.model.positions[(p.start_vertex + i) as usize];
        assert_eq!((at(1)[0] - at(0)[0]).abs(), ZZZ_SCALE, "{:?}", l.warnings);
        assert_eq!(l.model.uvs[p.start_vertex as usize], [0.5, 0.25]);
    }

    #[test]
    fn toggles_pick_the_bound_buffers() {
        // a look switches the vertex buffers (and the index buffer) of one component
        let ini = "[Constants]\nglobal persist $variant = 1\n[KeyVariant]\nkey = ]\n$variant = 1,2\n\
            [TextureOverrideQuxoBodyBlend]\nhash = fa000009\nhandling = skip\nif $variant == 1\n    vb2 = ResourceQuxoBodyBlendV1\nelse\n    vb2 = ResourceQuxoBodyBlendV2\nendif\nif DRAW_TYPE == 1\n    if $variant == 1\n        vb0 = ResourceQuxoBodyPositionV1\n        draw = 4,0\n    else\n        vb0 = ResourceQuxoBodyPositionV2\n        draw = 5,0\n    endif\nendif\n\
            [TextureOverrideQuxoBodyTexcoord]\nhash = fa00000a\nif $variant == 1\n    vb1 = ResourceQuxoBodyTexcoordV1\nelse\n    vb1 = ResourceQuxoBodyTexcoordV2\nendif\n\
            [TextureOverrideQuxoBodyA]\nhash = fa00000b\nmatch_first_index = 0\nif $variant == 1\n    ib = ResourceQuxoBodyAIBV1\nelse\n    ib = ResourceQuxoBodyAIBV2\nendif\ndrawindexed = 6, 0, 0\n\
            [ResourceQuxoBodyPositionV1]\ntype = Buffer\nstride = 40\nfilename = P1.buf\n[ResourceQuxoBodyPositionV2]\ntype = Buffer\nstride = 40\nfilename = P2.buf\n\
            [ResourceQuxoBodyTexcoordV1]\ntype = Buffer\nstride = 20\nfilename = T1.buf\n[ResourceQuxoBodyTexcoordV2]\ntype = Buffer\nstride = 20\nfilename = T2.buf\n\
            [ResourceQuxoBodyBlendV1]\ntype = Buffer\nstride = 32\nfilename = B1.buf\n[ResourceQuxoBodyBlendV2]\ntype = Buffer\nstride = 32\nfilename = B2.buf\n\
            [ResourceQuxoBodyAIBV1]\ntype = Buffer\nformat = DXGI_FORMAT_R32_UINT\nfilename = A1.ib\n[ResourceQuxoBodyAIBV2]\ntype = Buffer\nformat = DXGI_FORMAT_R32_UINT\nfilename = A2.ib\n";
        let files = [
            ("P1.buf", positions(4, 1.0)),
            ("P2.buf", positions(5, 1.0)),
            ("T1.buf", texcoords(4)),
            ("T2.buf", texcoords(5)),
            ("B1.buf", blends(4)),
            ("B2.buf", blends(5)),
            ("A1.ib", indices(&[0, 1, 2, 2, 1, 3])),
            ("A2.ib", indices(&[0, 1, 2, 2, 3, 4])),
        ];
        let (one, w1) = load("look1", ini, &files, &[]);
        assert_eq!(one.iter().map(|p| (p.1, p.2)).collect::<Vec<_>>(), [(4, 0.5)], "{w1:?}");
        let (two, w2) = load("look2", ini, &files, &[("variant", 2.0)]);
        assert_eq!(two.iter().map(|p| (p.1, p.2)).collect::<Vec<_>>(), [(5, 0.5)], "{w2:?}");
    }

    #[test]
    fn bound_buffer_wins_over_a_name_match() {
        // by name ResourceYeFrontHairAIB would take ResourceYePosition; the draw's section binds its own
        let ini = "[TextureOverrideYeFrontHairA]\nhash = fa00000c\nmatch_first_index = 0\nvb0 = ResourceYeBaseHairFrontPosition\nvb1 = ResourceYeBaseHairFrontTexcoord\nib = ResourceYeFrontHairAIB\ndrawindexed = 6, 0, 0\n\
            [ResourceYePosition]\ntype = Buffer\nstride = 40\nfilename = Ye.buf\n[ResourceYeTexcoord]\ntype = Buffer\nstride = 20\nfilename = YeT.buf\n\
            [ResourceYeBaseHairFrontPosition]\ntype = Buffer\nstride = 40\nfilename = Hair.buf\n[ResourceYeBaseHairFrontTexcoord]\ntype = Buffer\nstride = 20\nfilename = HairT.buf\n\
            [ResourceYeFrontHairAIB]\ntype = Buffer\nformat = DXGI_FORMAT_R32_UINT\nfilename = A.ib\n";
        let files = [("Ye.buf", positions(8, 1.0)), ("YeT.buf", texcoords(8)), ("Hair.buf", positions(4, 1.0)), ("HairT.buf", texcoords(4)), ("A.ib", indices(&[0, 1, 2, 2, 1, 3]))];
        let (parts, warn) = load("bound", ini, &files, &[]);
        assert_eq!(parts.iter().map(|p| p.1).collect::<Vec<_>>(), [4], "{warn:?}");
    }

    #[test]
    fn unbound_buffer_found_by_its_vertex_count() {
        // nothing binds or names the positions: the one buffer exactly as long as the index buffer needs
        let ini = "[TextureOverrideThing]\nhash = 11111111\nmatch_first_index = 0\nib = ResourceThingIndices\ndrawindexed = 6, 0, 0\n\
            [ResourceMeshAPosition]\ntype = Buffer\nstride = 40\nfilename = A.buf\n[ResourceMeshBPosition]\ntype = Buffer\nstride = 40\nfilename = B.buf\n\
            [ResourceThingIndices]\ntype = Buffer\nformat = DXGI_FORMAT_R32_UINT\nfilename = T.ib\n";
        let files = [("A.buf", positions(8, 1.0)), ("B.buf", positions(4, 1.0)), ("T.ib", indices(&[0, 1, 2, 2, 1, 3]))];
        let (parts, warn) = load("count", ini, &files, &[]);
        assert_eq!(parts.iter().map(|p| p.1).collect::<Vec<_>>(), [4], "{warn:?}");
    }

    #[test]
    fn name_rule_still_links_plain_mods() {
        // the plain XXMI layout, nothing bound: BelleBodyA and BelleBodyB draw from [ResourceBelleBodyPosition]
        let ini = "[TextureOverrideBelleBodyA]\nhash = 22222222\nmatch_first_index = 0\nib = ResourceBelleBodyAIB\ndrawindexed = 3, 0, 0\n\
            [TextureOverrideBelleBodyB]\nhash = 22222222\nmatch_first_index = 3\nib = ResourceBelleBodyBIB\ndrawindexed = 3, 0, 0\n\
            [TextureOverrideBelleHairA]\nhash = 33333333\nmatch_first_index = 0\nib = ResourceBelleHairAIB\ndrawindexed = 3, 0, 0\n\
            [ResourceBelleBodyPosition]\ntype = Buffer\nstride = 40\nfilename = Body.buf\n[ResourceBelleBodyTexcoord]\ntype = Buffer\nstride = 20\nfilename = BodyT.buf\n\
            [ResourceBelleHairPosition]\ntype = Buffer\nstride = 40\nfilename = Hair.buf\n\
            [ResourceBelleBodyAIB]\nformat = DXGI_FORMAT_R32_UINT\nfilename = BA.ib\n[ResourceBelleBodyBIB]\nformat = DXGI_FORMAT_R32_UINT\nfilename = BB.ib\n[ResourceBelleHairAIB]\nformat = DXGI_FORMAT_R32_UINT\nfilename = HA.ib\n";
        let files = [
            ("Body.buf", positions(6, 1.0)),
            ("BodyT.buf", texcoords(6)),
            ("Hair.buf", positions(3, 1.0)),
            ("BA.ib", indices(&[0, 1, 2])),
            ("BB.ib", indices(&[3, 4, 5])),
            ("HA.ib", indices(&[0, 1, 2])),
        ];
        let (parts, warn) = load("plain", ini, &files, &[]);
        assert_eq!(parts.iter().map(|p| (p.1, p.2)).collect::<Vec<_>>(), [(6, 0.5), (6, 0.5), (3, 0.0)], "{warn:?}");
        assert!(warn.iter().any(|w| w.contains("bellehair: no texture coordinates")), "{warn:?}");
    }
    #[test]
    fn copied_vertex_buffer_follows_its_part() {
        // the legs' index buffer is drawn again from the body's section, with the legs' vertices copied in
        let ini = "[TextureOverrideLegsBlend]\nhash = fb000001\nvb0 = ResourceLegsVerts\nvb1 = ResourceLegsUV\n\
            [TextureOverrideBodyBlend]\nhash = fb000002\nvb0 = ResourceBodyVerts\nvb1 = ResourceBodyUV\n\
            [ResourceClone]\n\
            [TextureOverrideLegsA]\nResourceClone = copy vb0\nhash = fb000003\nmatch_first_index = 0\nib = ResourceLegsAIB\ndrawindexed = 3, 0, 0\n\
            [TextureOverrideBodyA]\nhash = fb000004\nmatch_first_index = 0\nib = ResourceBodyAIB\ndrawindexed = 3, 0, 0\nib = ResourceLegsAIB\nvb0 = ResourceClone\ndrawindexed = 3, 3, 0\n\
            [ResourceLegsVerts]\nstride = 40\nfilename = L.buf\n[ResourceLegsUV]\nstride = 20\nfilename = LT.buf\n\
            [ResourceBodyVerts]\nstride = 40\nfilename = B.buf\n[ResourceBodyUV]\nstride = 20\nfilename = BT.buf\n\
            [ResourceLegsAIB]\nformat = DXGI_FORMAT_R32_UINT\nfilename = L.ib\n[ResourceBodyAIB]\nformat = DXGI_FORMAT_R32_UINT\nfilename = B.ib\n";
        let files = [
            ("L.buf", positions(5, 1.0)),
            ("LT.buf", texcoords(5)),
            ("B.buf", positions(4, 1.0)),
            ("BT.buf", texcoords(4)),
            ("L.ib", indices(&[0, 1, 2, 2, 3, 4])),
            ("B.ib", indices(&[0, 1, 2])),
        ];
        let (parts, warn) = load("clone", ini, &files, &[]);
        assert_eq!(parts.iter().map(|p| (p.1, p.2)).collect::<Vec<_>>(), [(5, 0.5), (4, 0.5), (5, 0.5)], "{warn:?}");
    }
}
