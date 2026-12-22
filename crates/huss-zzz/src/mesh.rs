//! Turns a ZZMI mod (its ini, vertex buffers, index buffers and textures) or a 3DMigoto frame dump (the txt
//! files the asset repos share) into a `huss_core::Model`.
//!
//! Space: the buffers are the game's left-handed space, Z-up, the character facing -Y, in metres. Huss wants
//! right-handed +Y up facing +Z, so (x, y, z) -> (-x, z, -y) with the triangle winding reversed (as League's
//! mirror), scaled like Deadlock (75 units per metre).
//!
//! There is no skeleton: a mod only carries per-vertex bone indices into the game's own skeleton, which is not
//! in it. The model stays in the pose it was exported in (the game's bind pose, arms out).

use crate::dds;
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
}

impl Builder {
    pub(crate) fn new(name: &str) -> Self {
        // cel shaded with outlines, as the game draws its characters
        let model = Model { name: name.to_string(), game: "zzz".into(), lit: false, toon: true, ..Default::default() };
        Builder { model, blend: Vec::new(), group: Vec::new(), groups: 0, step: None, images: HashMap::new(), warnings: Vec::new(), agent: None, face_tex: None }
    }

    pub(crate) fn say(&self, s: &str) {
        if let Some(f) = &self.step {
            f(s);
        }
    }

    /// Adds one vertex buffer's vertices (game space); returns the first one's index.
    fn vertices(&mut self, pos: &[[f32; 3]], nrm: &[[f32; 3]], uv: &[[f32; 2]], blend: Option<&[Blend]>) -> u32 {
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
        let read = src.read(rel).map_err(|e| e.to_string()).and_then(|b| dds::decode(&b, alpha));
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
        let read = src.read(rel).map_err(|e| e.to_string()).and_then(|b| dds::decode(&b, true));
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

    /// The same pixels twice (Belle's hair, legs and jacket share one sheet) are kept once.
    pub(crate) fn push_image(&mut self, img: Image) -> u32 {
        if let Some(i) = self.model.images.iter().position(|o| o.width == img.width && o.height == img.height && o.linear == img.linear && o.rgba == img.rgba) {
            return i as u32;
        }
        self.model.images.push(img);
        (self.model.images.len() - 1) as u32
    }

    /// One drawn part: `idx` are indices into the vertices that start at `first` (`count` of them).
    fn part(&mut self, name: String, idx: &[u32], first: u32, count: u32, texture: Option<u32>, maps: Maps) -> bool {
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

    fn finish(mut self) -> Result<Loaded, String> {
        if self.model.parts.is_empty() {
            return Err("Nothing in this mod draws a model (it may only change textures).".into());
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
            match crate::extract::extract(&agent, &say) {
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
        let clips = match rig.map(|d| crate::gamerig::apply(&mut self, &d)) {
            Some(Ok(clips)) => clips,
            other => {
                if let Some(Err(e)) = other {
                    self.warnings.push(e);
                }
                crate::autorig::rig(&mut self);
                crate::clips::clips(&self.model)
            }
        };
        self.game_materials();
        // every part keeps its normals as the game has them; a part turned inside out is fixed like League's
        self.warnings.extend(self.model.repair_normals());
        let names: Vec<String> = self.model.parts.iter().map(|p| p.name.clone()).collect();
        for (p, n) in self.model.parts.iter_mut().zip(nice_names(&names)) {
            p.name = n;
        }
        Ok(Loaded { agent: self.agent.clone(), model: self.model, warnings: self.warnings, clips })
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

/// A resource name and the ".<look>" after it: the GIMI merger numbers each look's copy of a resource in a merged
/// mod ("resourceellenbodyaib.2" -> ("resourceellenbodyaib", ".2")), and some modders name them (".full", ".front").
/// A part's position, index and texture resources of one look share it.
fn split_tag(s: &str) -> (&str, &str) {
    match s.rsplit_once('.') {
        Some((a, n)) if !a.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') => (a, &s[a.len()..]),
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
    /// The vertex buffers bound with it (see `State::vb`).
    vb: [Vec<String>; 3],
}

#[derive(Default, Clone)]
struct State {
    /// Inside a branch whose condition only the game knows (taken, see `run`).
    guess: bool,
    ib: Option<String>,
    diffuse: Option<String>,
    maps: [Option<String>; 3],
    label: Option<String>,
    /// The vertex buffers bound (vb0 positions, vb1 texture coordinates, vb2 skinning) as lower-case resource
    /// names: the one bound last first, then those bound in branches that may run in game but were not taken
    /// (`elif DRAW_TYPE == 1`), as fallbacks.
    vb: [Vec<String>; 3],
    /// How many vertices the bound buffers hold, as `draw = <n>, 0` or `override_vertex_count` says.
    vcount: Option<u32>,
}

/// What running a mod's sections gives, besides each group's state.
#[derive(Default)]
struct Out {
    draws: Vec<Draw>,
    /// `ResourceA = ref ResourceB` (or `copy`) as run: a -> b, the last one run.
    aliases: HashMap<String, String>,
    /// `ResourceA = copy vb0` where the game binds that buffer, not the mod: (a, the slot, the index buffer bound
    /// then). A is the buffer the mod binds for that index buffer, found once all is run.
    copied: Vec<(String, usize, Option<String>)>,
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

/// The resource a value names: `ref ResourceX`, `copy ResourceX` or `ResourceX` -> "resourcex".
fn resource_name(v: &str) -> String {
    let v = v.trim();
    let v = v.strip_prefix("ref ").or_else(|| v.strip_prefix("copy_desc ")).or_else(|| v.strip_prefix("copy ")).unwrap_or(v);
    v.trim().to_lowercase()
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

fn run(ini: &Ini, lines: &[Line], vars: &mut HashMap<String, f64>, st: &mut State, out: &mut Out, depth: u32) {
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
                if loose(&stack) {
                    bind(st, &k.to_lowercase(), v, false);
                }
            }
            _ if !on(&stack) => {}
            // a look's name, from `pack_text`
            Line::Comment(c) if c.starts_with("huss-look:") => {}
            Line::Comment(c) => {
                if let Some(t) = ini::object_name(c) {
                    st.label = Some(t);
                }
            }
            Line::Set(k, v) => {
                let key = k.to_lowercase();
                if key == "ib" {
                    st.ib = (!v.eq_ignore_ascii_case("null")).then(|| resource_name(v));
                } else if key == "drawindexed" {
                    if let Some(ib) = &st.ib {
                        let nums: Vec<i64> = v.split(',').filter_map(|n| n.trim().parse().ok()).collect();
                        let auto = v.trim().eq_ignore_ascii_case("auto");
                        if auto || nums.len() >= 2 {
                            out.draws.push(Draw {
                                ib: ib.clone(),
                                count: if auto { None } else { Some(nums[0].max(0) as u32) },
                                start: if auto { 0 } else { nums[1].max(0) as u32 },
                                base: if auto { 0 } else { nums.get(2).copied().unwrap_or(0) },
                                diffuse: st.diffuse.clone(),
                                maps: st.maps.clone(),
                                label: st.label.take(),
                                vb: st.vb.clone(),
                            });
                        }
                    }
                } else if key == "run" {
                    if depth < 16
                        && let Some(s) = ini.section(v.trim())
                    {
                        run(ini, &s.lines, vars, st, out, depth + 1);
                    }
                } else if key.ends_with("\\diffuse") || (key.starts_with("ps-t") && v.to_lowercase().contains("diffuse")) {
                    st.diffuse = Some(resource_name(v));
                } else if let Some(k) = MAP_SLOTS.iter().position(|m| key.ends_with(&format!("\\{m}")) || (key.starts_with("ps-t") && v.to_lowercase().contains(m))) {
                    st.maps[k] = Some(resource_name(v));
                } else if bind(st, &key, v, true) {
                } else if key.starts_with("resource") && !key.contains('\\') {
                    // one resource made another (a shape key's buffer filled from the base one)
                    let r = resource_name(v);
                    if r.starts_with("resource") && !r.contains('\\') && r != key {
                        out.aliases.insert(key, r);
                    } else if let Some(k) = r.strip_prefix("vb").and_then(|n| n.parse::<usize>().ok()).filter(|&k| k < 3) {
                        // a copy of what is bound now (a clone of another part's vertices)
                        match st.vb[k].first() {
                            Some(b) => {
                                out.aliases.insert(key, b.clone());
                            }
                            None => out.copied.push((key, k, st.ib.clone())),
                        }
                    }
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
fn with_leftovers(src: &Source, dir: &str, text: &str) -> String {
    let lower = text.to_lowercase();
    let hashes: Vec<String> = lower.lines().filter_map(|l| l.trim().strip_prefix("hash")).filter_map(|r| r.trim_start().strip_prefix('=')).map(|h| h.trim().to_string()).collect();
    if library::match_agent(&hashes).is_some() || game_agent(&Ini::parse(text)).is_some() {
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
        for (kind, min) in [("Texcoord", 8), ("Blend", 32)] {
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

/// The mod's index ranges per hash (match_first_index, match_index_count), as the game meshes have them.
fn layout_groups(ini: &Ini) -> Vec<crate::extract::ModLayout> {
    let mut by: HashMap<String, crate::extract::ModLayout> = HashMap::new();
    for s in ini.sections.iter().filter(|s| s.name.to_lowercase().starts_with("textureoverride")) {
        let Some(h) = ini.get(&s.name, "hash") else { continue };
        let g = by.entry(h.trim().to_lowercase()).or_default();
        let num = |k: &str| ini.get(&s.name, k).and_then(|v| v.trim().parse::<u32>().ok());
        g.firsts.extend(num("match_first_index"));
        g.counts.extend(num("match_index_count"));
    }
    by.into_values().filter(|g| !g.firsts.is_empty() || !g.counts.is_empty()).collect()
}

/// The character an ini is for: the library's match for its hashes, else one from the user's game by its layout.
pub fn ini_agent(text: &str) -> Option<String> {
    let ini = Ini::parse(text);
    let hashes: Vec<String> = text.lines().filter_map(|l| l.trim().strip_prefix("hash")).filter_map(|r| r.trim_start().strip_prefix('=')).map(|h| h.trim().to_lowercase()).collect();
    library::match_agent(&hashes).map(|(n, _)| n.to_string()).or_else(|| game_agent(&ini).map(str::to_string))
}

/// A character from the user's game, for a mod whose hashes the library does not know, when Huss can pull its rig.
fn game_agent(ini: &Ini) -> Option<&'static str> {
    crate::extract::match_layout(&layout_groups(ini)).filter(|a| crate::extract::can_extract(a) || crate::gamerig::find(a).is_some())
}

/// What one TextureOverride group (sections sharing a hash and first index) did.
struct GroupInfo {
    hash: Option<String>,
    first_index: Option<u32>,
    /// It drew something of the mod's own.
    drew: bool,
    /// `handling = skip`: the game's own part is not drawn.
    skip: bool,
    /// The colour map it binds (file, relative to the mod).
    diffuse: Option<String>,
    /// The light, material and normal maps it binds (files).
    maps: [Option<String>; 3],
    /// The vertex buffers it binds (see `State::vb`).
    vb: [Vec<String>; 3],
    /// How many vertices they hold, when it says.
    vcount: Option<u32>,
    /// Its first section's name, lower case, without "textureoverride".
    name: String,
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
fn resolve(name: &str, files: &HashMap<String, String>, aliases: &HashMap<String, String>, fills: &HashMap<String, Vec<String>>, depth: u32) -> Option<String> {
    if depth > 16 {
        return None;
    }
    if let Some(a) = aliases.get(name)
        && let Some(r) = resolve(a, files, aliases, fills, depth + 1)
    {
        return Some(r);
    }
    if files.contains_key(name) {
        return Some(name.to_string());
    }
    fills.get(name)?.iter().find_map(|f| resolve(f, files, aliases, fills, depth + 1))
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
        for i in 0..n {
            let o = i * stride;
            p.push([f32_at(&pos, o), f32_at(&pos, o + 4), f32_at(&pos, o + 8)]);
            nr.push(if stride >= 24 { [f32_at(&pos, o + 12), f32_at(&pos, o + 16), f32_at(&pos, o + 20)] } else { [0.0, 1.0, 0.0] });
        }
        // the texture coordinates: COLOR (4 bytes), then TEXCOORD0 as two halves
        let mut uv = vec![[0.0f32; 2]; n];
        let mut col: Vec<[u8; 4]> = Vec::new();
        match set.tex.as_deref() {
            Some(tsec) if n > 0 => {
                let given = self.stride(tsec);
                let t = self.read(tsec, b).unwrap_or_default();
                let ts = given.unwrap_or(t.len() / n);
                if ts >= 8 && t.len() >= ts * n {
                    for (i, u) in uv.iter_mut().enumerate() {
                        let o = i * ts + 4;
                        // 28 bytes a vertex (a rigid part such as a hairpin) is COLOR then full floats; the 20 and 24 byte
                        // layouts of skinned parts carry halves
                        *u = if ts >= 28 {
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
        // the skinning: four weights (floats), then four bone slots (u32)
        let blend: Option<Vec<Blend>> = set.blend.as_deref().and_then(|bsec| {
            let given = self.stride(bsec);
            let bb = self.read(bsec, b)?;
            let bs = given.unwrap_or(if n > 0 { bb.len() / n } else { 0 });
            (bs >= 32 && bb.len() >= bs * n).then(|| {
                (0..n)
                    .map(|i| {
                        let o = i * bs;
                        let w = [f32_at(&bb, o), f32_at(&bb, o + 4), f32_at(&bb, o + 8), f32_at(&bb, o + 12)];
                        let j = [0, 1, 2, 3].map(|k| u32::from_le_bytes(bb[o + 16 + k * 4..o + 20 + k * 4].try_into().unwrap()));
                        (j, w)
                    })
                    .collect()
            })
        });
        let first = b.vertices(&p, &nr, &uv, blend.as_deref());
        for (i, c) in col.into_iter().enumerate() {
            b.model.colors[first as usize + i] = c;
        }
        let got = (first, n as u32);
        self.added.insert(set.clone(), got);
        Some(got)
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
pub fn load_mod(src: &Source, ini_rel: &str, name: &str, step: Option<Box<dyn Fn(&str) + Send>>, look: &HashMap<String, f64>) -> Result<Loaded, String> {
    let text = src.read(ini_rel).map_err(|e| e.to_string())?;
    let dir = source::parent(ini_rel).to_string();
    let text = with_leftovers(src, &dir, &String::from_utf8_lossy(&text));
    load_text(src, &dir, &text, name, step, look)
}

/// Reads several inis of one mod as one, the way the game loads every ini in a mod folder together (see `pack_text`).
pub fn load_pack(src: &Source, inis: &[String], keep: &dyn Fn(usize) -> bool, name: &str, step: Option<Box<dyn Fn(&str) + Send>>, look: &HashMap<String, f64>) -> Result<Loaded, String> {
    let text = pack_texts(src, inis, keep)?;
    load_text(src, "", &text, name, step, look)
}

/// The inis of a pack that `keep` keeps as one text, each rewritten by `pack_text` (its tag is its place in
/// `inis`, so a look's variables keep their names whichever inis are left out).
pub fn pack_texts(src: &Source, inis: &[String], keep: &dyn Fn(usize) -> bool) -> Result<String, String> {
    let mut texts = Vec::new();
    let mut spaces: HashMap<String, usize> = HashMap::new();
    for (tag, rel) in inis.iter().enumerate() {
        let raw = src.read(rel).map_err(|e| format!("{rel}: {e}"))?;
        let text = with_leftovers(src, source::parent(rel), &String::from_utf8_lossy(&raw));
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
                while j < ch.len() && (word(ch[j]) || ch[j] == '\\') {
                    j += 1;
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

fn load_text(src: &Source, dir: &str, text: &str, name: &str, step: Option<Box<dyn Fn(&str) + Send>>, look: &HashMap<String, f64>) -> Result<Loaded, String> {
    let dir = dir.to_string();
    let ini = Ini::parse(text);
    let file_of = |section: &str| -> Option<String> {
        let f = ini.get(section, "filename")?;
        source::normalize(&source::join(&dir, f.trim_matches('"')))
    };
    let mut b = Builder::new(name);
    b.step = step;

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
    vars.extend(look.iter().map(|(k, v)| (k.to_lowercase(), *v)));
    let mut out = Out::default();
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
    let resource_file = |res: &str| ini.sections.iter().find(|x| x.name.eq_ignore_ascii_case(res)).and_then(|x| file_of(&x.name));
    let mut infos = Vec::new();
    // the group each draw came from
    let mut draw_group: Vec<usize> = Vec::new();
    let mut copied: Vec<(String, usize, usize, Option<String>)> = Vec::new();
    for (gi, (_, sections)) in groups.iter().enumerate() {
        let mut st = State::default();
        let before = out.draws.len();
        for s in sections {
            run(&ini, &s.lines, &mut vars, &mut st, &mut out, 0);
        }
        // the older layout (GIMI, early ZZMI): a part's section only swaps in its index buffer (`ib = ResourceBodyAIB`
        // under `match_first_index`) and the game's own draw call, kept by `drawindexed = auto` in the [..IB]
        // section, draws it
        if out.draws.len() == before
            && let Some(ib) = st.ib.clone()
        {
            out.draws.push(Draw { ib, count: None, start: 0, base: 0, diffuse: st.diffuse.clone(), maps: st.maps.clone(), label: st.label.take(), vb: st.vb.clone() });
        }
        draw_group.resize(out.draws.len(), gi);
        copied.extend(out.copied.drain(..).map(|(k, slot, ib)| (k, slot, gi, ib)));
        let first = sections[0];
        let lower = first.name.to_lowercase();
        infos.push(GroupInfo {
            hash: ini.get(&first.name, "hash").map(|h| h.trim().to_lowercase()),
            first_index: ini.get(&first.name, "match_first_index").and_then(|v| v.trim().parse().ok()),
            drew: out.draws.len() > before,
            skip: sections.iter().any(|s| s.lines.iter().any(|l| matches!(l, Line::Set(k, v) if k.eq_ignore_ascii_case("handling") && v.eq_ignore_ascii_case("skip")))),
            diffuse: st.diffuse.as_deref().and_then(resource_file),
            maps: st.maps.clone().map(|m| m.as_deref().and_then(resource_file)),
            vb: st.vb.clone(),
            vcount: st.vcount,
            name: lower.strip_prefix("textureoverride").unwrap_or(&lower).to_string(),
        });
    }
    let Out { draws, mut aliases, .. } = out;
    // the groups that bind vertex buffers for others (the sections on a part's vertex buffer hashes: what a group
    // that draws binds goes with its own draws), and their name stems
    let binders: Vec<usize> = (0..infos.len()).filter(|&i| !infos[i].drew && infos[i].vb.iter().any(|v| !v.is_empty())).collect();
    let stems: Vec<String> = infos.iter().map(|g| stem(&g.name)).collect();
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
    for (di, d) in draws.iter().enumerate() {
        let gi = draw_group[di];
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
        let mut out = Vec::new();
        if let Some(h) = &g.hash {
            if let Some(vbs) = lib_vbs.get(h) {
                out.push(merge(infos.iter().filter(|o| o.hash.as_ref().is_some_and(|x| vbs.contains(x)))));
            }
            out.push(merge(binders.iter().map(|&i| &infos[i]).filter(|o| has_token(&o.name, h))));
        }
        let own = [stems[gi].clone(), ib_stem(ib)];
        let named_len = by_name(ib).map_or(0, |n| n.0);
        if let Some(best) = binders.iter().map(|&i| &stems[i]).filter(|s| s.len() >= 3 && s.len() >= named_len && own.iter().any(|x| x.starts_with(s.as_str()))).max_by_key(|s| s.len()) {
            out.push(merge(binders.iter().filter(|&&i| &stems[i] == best).map(|&i| &infos[i])));
        }
        out
    };
    // `ResourceClone = copy vb0`: the buffer the ini binds for the index buffer drawn there
    for (key, slot, gi, ib) in &copied {
        let ib = ib.clone().unwrap_or_default();
        let got = sources_for(*gi, &ib).iter().flat_map(|s| s[*slot].clone()).find_map(|c| resolve(&c, &files, &aliases, &fills, 0)).or_else(|| (*slot == 0).then(|| by_name(&ib).map(|n| n.1)).flatten());
        if let Some(r) = got
            && !aliases.contains_key(key)
        {
            aliases.insert(key.clone(), r);
        }
    }
    let res = |n: &str| resolve(n, &files, &aliases, &fills, 0);
    let has_buffers = !named.is_empty() || binders.iter().any(|&i| infos[i].vb[0].iter().any(|c| res(c).is_some()));
    let mut hint = HashMap::new();
    for g in &infos {
        if let Some(n) = g.vcount {
            for r in g.vb[0].iter().filter_map(|c| res(c)) {
                hint.entry(r).or_insert(n);
            }
        }
    }
    let mut bufs = Buffers { src, ini: &ini, files: &files, sizes: HashMap::new(), hint, added: HashMap::new() };

    let mut ibs: HashMap<String, Vec<u32>> = HashMap::new();
    let mut named_parts: HashMap<String, u32> = HashMap::new();
    for (di, d) in draws.iter().enumerate() {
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
        sources.extend(sources_for(draw_group[di], &d.ib));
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
            for s in &sources {
                cands.extend(order(&s[k]));
            }
            cands.iter().filter_map(|c| res(c)).find(|r| bufs.fits(r, n, min, b))
        };
        let tex = pick(1, "texcoord", 8, &mut b);
        let blend = pick(2, "blend", 32, &mut b);
        let Some((first, count)) = bufs.add(&VbSet { pos, tex, blend }, &mut b) else { continue };
        // the colour map: the resource bound as Diffuse, else <Part>Diffuse
        let tex_section = d.diffuse.clone().unwrap_or_else(|| format!("resource{short}diffuse{itag}"));
        let texture = resource_file(&tex_section).and_then(|f| {
            if src.find(&f).is_none() {
                b.warnings.push(format!("{f} is missing"));
                return None;
            }
            b.image(src, "mod", &f)
        });
        // the data maps: those bound, else <Part>LightMap and so on
        let mut maps = Maps::default();
        for (k, m) in MAP_SLOTS.iter().enumerate() {
            let sec = d.maps[k].clone().unwrap_or_else(|| format!("resource{short}{m}{itag}"));
            let got = resource_file(&sec).filter(|f| src.find(f).is_some()).and_then(|f| b.map(src, "mod", &f));
            *[&mut maps.light, &mut maps.material, &mut maps.normal][k] = got;
        }
        // a name for the Parts list: the object's, else the index buffer's; repeats get a number
        let base_name = d.label.clone().unwrap_or_else(|| ini.sections.iter().find(|s| s.name.eq_ignore_ascii_case(&d.ib)).map_or(short.clone(), |s| {
            let n = untag(split_tag(&s.name["resource".len().min(s.name.len())..]).0);
            n.strip_suffix("IB").or_else(|| n.strip_suffix("ib")).unwrap_or(n).to_string()
        }));
        let k = named_parts.entry(base_name.to_lowercase()).or_insert(0);
        *k += 1;
        let name = if *k > 1 { format!("{base_name} {k}") } else { base_name };
        b.part(name, &idx, first, count, texture, maps);
    }

    // the original character under it: the parts it does not replace, with the textures it gives them
    let hashes: Vec<String> = infos.iter().filter_map(|g| g.hash.clone()).collect();
    match library::match_agent(&hashes) {
        Some((agent_name, agent)) => {
            b.agent = Some(agent_name.to_string());
            // the face's colour map: the mod's own, else the original's when it was fetched
            let face = |s: &Source| s.files().iter().find(|f| { let l = f.to_lowercase(); l.ends_with(".dds") && l.contains("face") && l.contains("diffuse") }).cloned();
            b.face_tex = match face(src) {
                Some(f) => b.image_with(src, "mod", &f, true),
                None => library::is_cached(agent_name).then(|| Source::open(&library::agent_dir(agent_name)).ok()).flatten().and_then(|o| face(&o).and_then(|f| b.image_with(&o, "orig", &f, true))),
            };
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
            let drawable = |c: &&library::Component| c.position_vb.as_deref().is_some_and(|v| !v.is_empty());
            let missing = agent.components.iter().filter(drawable).flat_map(|c| c.object_classifications.iter().map(|l| library::PartKey { component: c.component_name.clone(), letter: l.clone() })).any(|k| !replaced.contains(&k));
            if missing {
                let got = {
                    let say = |s: &str| b.say(s);
                    library::ensure_agent(agent_name, &say)
                };
                match got.and_then(|d| Source::open(&d).map_err(|e| e.to_string())) {
                    Ok(base) => {
                        let key = |stem: &str| {
                            let l = stem.to_lowercase();
                            agent.components.iter().find_map(|c| {
                                c.object_classifications.iter().find(|x| l.ends_with(&format!("{}{}", c.component_name, x).to_lowercase())).map(|x| library::PartKey { component: c.component_name.clone(), letter: x.clone() })
                            })
                        };
                        let maps_of = |stem: &str| key(stem).and_then(|k| mod_maps.get(&k).cloned()).unwrap_or_default();
                        add_dump(&mut b, &base, "", &|stem| key(stem).is_none_or(|k| !replaced.contains(&k)), &|stem| key(stem).and_then(|k| tex.get(&k).cloned()), &maps_of, src);
                    }
                    Err(e) if b.model.parts.is_empty() => return Err(e),
                    Err(e) => b.warnings.push(e),
                }
            }
        }
        None if let Some(agent) = game_agent(&ini) => {
            // a character the library does not have yet, found in the user's game by the mod's index ranges: the
            // game's skeleton, face and animations come with the rig (finish); the face keeps the mod's colour map
            b.agent = Some(agent.to_string());
            let mut faces: Vec<&String> = src.files().iter().filter(|f| { let l = f.to_lowercase(); l.ends_with(".dds") && l.contains("face") && l.contains("diffuse") }).collect();
            faces.sort_by_key(|f| (f.to_lowercase().contains("eyebrow"), f.len()));
            if let Some(f) = faces.first().map(|f| f.to_string()) {
                b.face_tex = b.image_with(src, "mod", &f, true);
            }
        }
        None if !has_buffers => {
            return Err("This mod only changes textures, and Huss does not know which character it is for, so there is no model to show.".into());
        }
        None => {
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

/* ------------------------------------------------------------------ frame dumps */

/// One `<Name>-vb0=<hash>.txt` dump's vertices (and skinning, when the dump has it).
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
    // the same vertex buffer twice (BodyA and BodyB draw from one) is added once
    let mut by_vb: HashMap<String, (u32, u32)> = HashMap::new();
    for (stem, vb, ib) in dump_files(src, dir) {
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
        let tex = match texture(&stem).filter(|f| mod_src.find(f).is_some()) {
            Some(f) => b.image(mod_src, "mod", &f),
            None => {
                let own = source::join(dir, &format!("{stem}Diffuse.dds"));
                if src.find(&own).is_some() { b.image(src, "dump", &own) } else { None }
            }
        };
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
    fn look_tags() {
        assert_eq!(split_tag("resourceellenbodyaib.2"), ("resourceellenbodyaib", ".2"));
        assert_eq!(split_tag("resourceerenhairposition.full"), ("resourceerenhairposition", ".full"));
        assert_eq!(split_tag("resourcebodyaib"), ("resourcebodyaib", ""));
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
        let text = "[Constants]\nglobal persist $hat = 0\n[TextureOverrideBodyA]\nhash = 1\nib = ResourceBodyAIB\nResource\\ZZMI\\Diffuse = ref ResourceBodyADiffuse\n; Body (10)\ndrawindexed = 30, 0, 0\nif $hat == 1\n; Hat (4)\ndrawindexed = 6, 30, 0\nelse\n; Bare (4)\ndrawindexed = 3, 36, 0\nendif\nrun = CommandListExtra\n[CommandListExtra]\nif DRAW_TYPE == 9\ndrawindexed = auto\nendif\n";
        let ini = Ini::parse(text);
        let mut vars = ini.constants();
        let mut st = State::default();
        let mut out = Out::default();
        run(&ini, &ini.section("TextureOverrideBodyA").unwrap().lines, &mut vars, &mut st, &mut out, 0);
        let draws = out.draws;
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
        let l = load_text(&src, "", ini, "test", None, &look).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        let m = &l.model;
        (m.parts.iter().map(|p| (p.name.clone(), p.vertex_count, m.uvs[p.start_vertex as usize][0])).collect(), l.warnings)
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
        let l = load_text(&src, "", ini, "test", None, &HashMap::new()).unwrap();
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
            [TextureOverrideNicoleBodyBlend]\nhash = fa000009\nhandling = skip\nif $variant == 1\n    vb2 = ResourceNicoleBodyBlendV1\nelse\n    vb2 = ResourceNicoleBodyBlendV2\nendif\nif DRAW_TYPE == 1\n    if $variant == 1\n        vb0 = ResourceNicoleBodyPositionV1\n        draw = 4,0\n    else\n        vb0 = ResourceNicoleBodyPositionV2\n        draw = 5,0\n    endif\nendif\n\
            [TextureOverrideNicoleBodyTexcoord]\nhash = fa00000a\nif $variant == 1\n    vb1 = ResourceNicoleBodyTexcoordV1\nelse\n    vb1 = ResourceNicoleBodyTexcoordV2\nendif\n\
            [TextureOverrideNicoleBodyA]\nhash = fa00000b\nmatch_first_index = 0\nif $variant == 1\n    ib = ResourceNicoleBodyAIBV1\nelse\n    ib = ResourceNicoleBodyAIBV2\nendif\ndrawindexed = 6, 0, 0\n\
            [ResourceNicoleBodyPositionV1]\ntype = Buffer\nstride = 40\nfilename = P1.buf\n[ResourceNicoleBodyPositionV2]\ntype = Buffer\nstride = 40\nfilename = P2.buf\n\
            [ResourceNicoleBodyTexcoordV1]\ntype = Buffer\nstride = 20\nfilename = T1.buf\n[ResourceNicoleBodyTexcoordV2]\ntype = Buffer\nstride = 20\nfilename = T2.buf\n\
            [ResourceNicoleBodyBlendV1]\ntype = Buffer\nstride = 32\nfilename = B1.buf\n[ResourceNicoleBodyBlendV2]\ntype = Buffer\nstride = 32\nfilename = B2.buf\n\
            [ResourceNicoleBodyAIBV1]\ntype = Buffer\nformat = DXGI_FORMAT_R32_UINT\nfilename = A1.ib\n[ResourceNicoleBodyAIBV2]\ntype = Buffer\nformat = DXGI_FORMAT_R32_UINT\nfilename = A2.ib\n";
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
