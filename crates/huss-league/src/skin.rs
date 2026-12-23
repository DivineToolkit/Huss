//! Finds the models in a League skin package and turns one into a [`huss_core::model::Model`]
//! (library.js SkinLibrary.detectModels + the League half of app.js loadModel and character.js).

use crate::bin::{self, FileRef};
use crate::package::{FileEntry, Package};
use crate::reader::{err, Result};
use crate::{skl, skn, tex, wad};
use glam::Mat4;
use huss_core::model::{Alpha, Bone, Image, Model, Part};
use std::collections::HashMap;
use std::sync::OnceLock;

/// A model the package defines: a champion skin slot, or a loose mesh.
#[derive(Debug, Clone)]
pub struct ModelDef {
    pub id: usize,
    pub label: String,
    pub champion: String,
    pub skin_number: Option<u32>,
    /// Other skin slots with the same definition.
    pub duplicates: u32,
    pub skn: usize,
    pub skl: Option<usize>,
    pub texture: Option<usize>,
    /// (submesh, file index)
    pub overrides: Vec<(String, usize)>,
    pub hidden: Vec<String>,
    /// Linked animation bins.
    pub animation_bins: Vec<String>,
    /// The skinN.bin that defines it (None for loose meshes).
    pub bin: Option<usize>,
}

/// One animation a model can play (library.js animationsFor).
#[derive(Debug, Clone, Default)]
pub struct AnimInfo {
    /// Display name: the .anm file name without extension, a known clip name, or "clip_<hash>".
    pub name: String,
    /// The .anm in the package (index into `pkg.files`).
    pub file: usize,
    /// Its package path (stable id for caching).
    pub path: String,
}

pub struct Library {
    /// Set once the other models' files were read ahead ([`Library::warm_others`]).
    warmed: std::sync::atomic::AtomicBool,
    pub pkg: Package,
    by_key: HashMap<String, usize>,
    by_hash: HashMap<u64, usize>,
    named_hashes: OnceLock<HashMap<u64, usize>>,
    pub models: Vec<ModelDef>,
}

/// "…/briar.wad.client/assets/x/y.tex" -> "assets/x/y.tex" (the path the game itself uses).
fn game_key(lower: &str) -> Option<String> {
    if lower.starts_with("assets/") || lower.starts_with("data/") {
        return Some(lower.to_string());
    }
    let a = lower.find("/assets/");
    let d = lower.find("/data/");
    let i = match (a, d) {
        (Some(a), Some(d)) => a.min(d),
        (Some(a), None) => a,
        (None, Some(d)) => d,
        _ => return None,
    };
    Some(lower[i + 1..].to_string())
}

fn base_name(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

fn dir_name(p: &str) -> &str {
    p.rfind('/').map_or("", |i| &p[..i])
}

fn stem(n: &str) -> &str {
    n.rfind('.').map_or(n, |i| &n[..i])
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// A spell/recall effect part (character.js EFFECT).
fn is_effect(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with("fx")
        || n.contains("_fx")
        || ["recall", "particle", "vfx", "warp", "rift", "flash", "mist", "cloud", "smoke", "trail", "spark", "portal"].iter().any(|k| n.contains(k))
}

/// "data/characters/<champ>/skins/skin<N>.bin" in a lowercased path.
fn skin_bin_path(lower: &str) -> Option<(String, u32)> {
    let i = lower.find("data/characters/")?;
    if i > 0 && lower.as_bytes()[i - 1] != b'/' {
        return None;
    }
    let rest = &lower[i + "data/characters/".len()..];
    let mut parts = rest.split('/');
    let champ = parts.next()?;
    if parts.next()? != "skins" {
        return None;
    }
    let file = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let n = file.strip_prefix("skin")?.strip_suffix(".bin")?;
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((champ.to_string(), n.parse().ok()?))
}

impl Library {
    pub fn open(path: &std::path::Path) -> Result<Self> {
        let pkg = Package::open(path)?;
        let mut by_key = HashMap::new();
        let mut by_hash = HashMap::new();
        for (i, f) in pkg.files.iter().enumerate() {
            if let Some(h) = f.hash {
                by_hash.entry(h).or_insert(i);
            } else if let Some(k) = game_key(&f.path.to_lowercase()) {
                by_key.entry(k).or_insert(i);
            }
        }
        let mut lib = Self { warmed: Default::default(), pkg, by_key, by_hash, named_hashes: OnceLock::new(), models: Vec::new() };
        lib.detect_models();
        if lib.models.is_empty() {
            return err("No character model was found in this skin.");
        }
        Ok(lib)
    }

    pub fn file(&self, i: usize) -> &FileEntry {
        &self.pkg.files[i]
    }

    pub fn read(&self, i: usize) -> Result<Vec<u8>> {
        self.pkg.read(&self.pkg.files[i])
    }

    /// A reference from a .bin: a game path or an xxh64 path hash.
    pub fn resolve(&self, r: &FileRef) -> Option<usize> {
        match r {
            FileRef::Hash(h) => self.by_hash.get(h).or_else(|| self.named().get(h)).copied(),
            FileRef::Path(p) => {
                let lower = p.to_lowercase().replace('\\', "/");
                if let Some(i) = self.by_key.get(&lower).or_else(|| self.by_hash.get(&wad::path_hash(&lower))) {
                    return Some(*i);
                }
                let name = base_name(&lower);
                let mut same = self.pkg.files.iter().enumerate().filter(|(_, f)| f.hash.is_none() && base_name(&f.path.to_lowercase()) == name);
                match (same.next(), same.next()) {
                    (Some((i, _)), None) => Some(i),
                    _ => None,
                }
            }
        }
    }

    /// Named files by the hash of their game path, for bins that reference files by hash.
    fn named(&self) -> &HashMap<u64, usize> {
        self.named_hashes.get_or_init(|| self.by_key.iter().map(|(k, i)| (wad::path_hash(k), *i)).collect())
    }

    fn detect_models(&mut self) {
        struct Found {
            file: usize,
            champion: String,
            number: u32,
        }
        let mut bins: Vec<Found> = Vec::new();
        for (i, f) in self.pkg.files.iter().enumerate() {
            if f.hash.is_none() {
                if let Some((champion, number)) = skin_bin_path(&f.path.to_lowercase()) {
                    bins.push(Found { file: i, champion, number });
                }
            }
        }
        // packed archives have no file names: look the skin definitions up by their well-known paths
        if !self.by_hash.is_empty() {
            for w in self.pkg.wad_names() {
                let mut champion = w.trim_end_matches(".client").trim_end_matches(".wad").to_string();
                // "ezreal.en_us" -> "ezreal"
                if let Some(dot) = champion.rfind('.') {
                    let loc = &champion[dot + 1..];
                    if loc.len() == 5 && loc.as_bytes()[2] == b'_' && loc.bytes().all(|b| b == b'_' || b.is_ascii_lowercase()) {
                        champion.truncate(dot);
                    }
                }
                for n in 0..=150 {
                    if let Some(&i) = self.by_hash.get(&wad::path_hash(&format!("data/characters/{champion}/skins/skin{n}.bin"))) {
                        if !bins.iter().any(|b| b.file == i) {
                            bins.push(Found { file: i, champion: champion.clone(), number: n });
                        }
                    }
                }
            }
        }
        bins.sort_by(|a, b| a.champion.cmp(&b.champion).then(a.number.cmp(&b.number)));

        let mut models: Vec<ModelDef> = Vec::new();
        let mut signatures: Vec<String> = Vec::new();
        let mut used_skn = Vec::new();
        let bin_data = self.pkg.read_many(&bins.iter().map(|b| &self.pkg.files[b.file]).collect::<Vec<_>>());
        for (b, data) in bins.iter().zip(bin_data) {
            let Ok(data) = data else { continue };
            let Ok(parsed) = bin::parse(&data) else { continue };
            let Some(info) = parsed.skin_info() else { continue };
            let Some(skn) = self.resolve(&info.simple_skin) else { continue };
            let skl = info.skeleton.as_ref().and_then(|r| self.resolve(r));
            let texture = info.texture.as_ref().and_then(|r| self.resolve(r));
            let overrides: Vec<(String, usize)> = info.overrides.iter().filter_map(|(s, r)| self.resolve(r).map(|f| (s.clone(), f))).collect();
            let path = |i: usize| self.pkg.files[i].path.clone();
            let mut sig = vec![path(skn), skl.map(path).unwrap_or_default(), texture.map(path).unwrap_or_default(), info.hidden.join(" ")];
            sig.extend(overrides.iter().map(|(s, f)| format!("{s}={}", path(*f))));
            let sig = sig.join("|");
            // Mods often ship the same definition for every skin slot: list each distinct one once.
            if let Some(k) = signatures.iter().position(|s| *s == sig) {
                models[k].duplicates += 1;
                continue;
            }
            signatures.push(sig);
            used_skn.push(skn);
            models.push(ModelDef {
                id: 0,
                label: String::new(),
                champion: b.champion.clone(),
                skin_number: Some(b.number),
                duplicates: 0,
                skn,
                skl,
                texture,
                overrides,
                hidden: info.hidden,
                animation_bins: parsed.linked.iter().filter(|l| l.to_lowercase().contains("/animations/")).cloned().collect(),
                bin: Some(b.file),
            });
        }
        for k in 0..models.len() {
            let several = models.iter().filter(|x| x.champion == models[k].champion).count() > 1;
            let num = models[k].skin_number.unwrap_or(0);
            models[k].label = capitalise(&models[k].champion) + &if several { format!(" · skin {num}") } else { String::new() };
        }

        // Any other mesh in the package (pets, props, particles) can be opened too.
        let files = &self.pkg.files;
        for (i, f) in files.iter().enumerate() {
            let lower = f.path.to_lowercase();
            if f.hash.is_some() || !lower.ends_with(".skn") || used_skn.contains(&i) {
                continue;
            }
            let dir = dir_name(&lower);
            let st = stem(base_name(&lower)).to_string();
            let in_dir: Vec<(usize, String)> = files
                .iter()
                .enumerate()
                .filter(|(_, g)| g.hash.is_none())
                .map(|(j, g)| (j, g.path.to_lowercase()))
                .filter(|(_, l)| dir_name(l) == dir)
                .collect();
            let skls: Vec<&(usize, String)> = in_dir.iter().filter(|(_, l)| l.ends_with(".skl")).collect();
            let skl = skls.iter().find(|(_, l)| stem(base_name(l)) == st).or(if skls.len() == 1 { skls.first() } else { None }).map(|(j, _)| *j);
            let texs: Vec<&(usize, String)> = in_dir.iter().filter(|(_, l)| l.ends_with(".tex") || l.ends_with(".dds")).collect();
            let first = st.split('_').next().unwrap_or(&st).to_string();
            let texture = texs
                .iter()
                .find(|(_, l)| base_name(l).starts_with(&st))
                .or_else(|| texs.iter().find(|(_, l)| base_name(l).contains(&first)))
                .or(if texs.len() == 1 { texs.first() } else { None })
                .map(|(j, _)| *j);
            models.push(ModelDef {
                id: 0,
                label: format!("Extra: {}", stem(base_name(&f.path))),
                champion: String::new(),
                skin_number: None,
                duplicates: 0,
                skn: i,
                skl,
                texture,
                overrides: Vec::new(),
                hidden: Vec::new(),
                animation_bins: Vec::new(),
                bin: None,
            });
        }
        for (k, m) in models.iter_mut().enumerate() {
            m.id = k;
        }
        self.models = models;
    }

    /// Reads the files of the package's other models ahead (once per opened skin, at most `budget` bytes, in disk
    /// order), so switching to another skin slot or chroma later reads from memory instead of the disk.
    /// Only the system's file cache keeps them: nothing is held here.
    pub fn warm_others(&self, current: usize, budget: u64) {
        if self.warmed.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let mut files: Vec<usize> = Vec::new();
        let mut total = 0u64;
        for m in self.models.iter().filter(|m| m.id != current) {
            let own: Vec<usize> = [Some(m.skn), m.skl, m.texture].into_iter().flatten().chain(m.overrides.iter().map(|(_, f)| *f)).collect();
            for f in own {
                if !files.contains(&f) {
                    total += self.pkg.files[f].size;
                    files.push(f);
                }
            }
            if total >= budget {
                break;
            }
        }
        self.pkg.read_ahead(&files.iter().map(|&f| &self.pkg.files[f]).collect::<Vec<_>>());
    }

    /// Reads and converts one model into the shared model (right-handed, +Y up).
    pub fn load(&self, id: usize) -> Result<(Model, Vec<String>)> {
        let def = self.models.get(id).ok_or_else(|| crate::reader::Error("No such model".into()))?;
        let mut warnings = Vec::new();
        // every file the model needs, read in one sweep
        let mut wanted: Vec<usize> = vec![def.skn];
        wanted.extend(def.skl);
        wanted.extend(def.texture);
        wanted.extend(def.overrides.iter().map(|(_, f)| *f));
        wanted.dedup();
        let mut data: HashMap<usize, Result<Vec<u8>>> = HashMap::new();
        for (i, d) in wanted.iter().zip(self.pkg.read_many(&wanted.iter().map(|&i| &self.pkg.files[i]).collect::<Vec<_>>())) {
            data.entry(*i).or_insert(d);
        }
        let mut take = |i: usize| data.remove(&i).unwrap_or_else(|| self.read(i));
        let skn = skn::parse(&take(def.skn)?)?;
        let skl = match def.skl {
            Some(i) => match take(i).and_then(|d| skl::parse(&d)) {
                Ok(s) => Some(s),
                Err(e) => {
                    warnings.push(format!("The skeleton could not be read ({e})."));
                    None
                }
            },
            None => None,
        };

        // textures: one image per file, shared between parts
        let mut images: Vec<Image> = Vec::new();
        let mut by_file: HashMap<usize, Option<u32>> = HashMap::new();
        let mut load_tex = |file: usize, warnings: &mut Vec<String>| -> Option<u32> {
            *by_file.entry(file).or_insert_with(|| match take(file).and_then(|d| tex::decode(&d)) {
                Ok(img) => {
                    images.push(img);
                    Some(images.len() as u32 - 1)
                }
                Err(e) => {
                    warnings.push(format!("A texture could not be read ({e})."));
                    None
                }
            })
        };
        let main = def.texture.and_then(|f| load_tex(f, &mut warnings));
        let mut overrides: HashMap<String, Option<u32>> = HashMap::new();
        for (sub, f) in &def.overrides {
            overrides.insert(sub.to_lowercase(), load_tex(*f, &mut warnings));
        }
        if main.is_none() && !overrides.values().any(Option::is_some) {
            warnings.push("No texture was found for this model, so it is shown plain grey.".into());
        }

        let n = skn.positions.len();
        // League is left-handed: mirror X and flip the triangle winding to get a right-handed mesh.
        let positions: Vec<[f32; 3]> = skn.positions.iter().map(|p| [-p[0], p[1], p[2]]).collect();
        let normals: Vec<[f32; 3]> = skn.normals.iter().map(|p| [-p[0], p[1], p[2]]).collect();
        let mut indices: Vec<u32> = skn.indices.iter().map(|&i| i as u32).collect();
        for t in indices.chunks_exact_mut(3) {
            t.swap(1, 2);
        }

        let hidden: Vec<String> = def.hidden.iter().map(|h| h.to_lowercase()).collect();
        let mut parts: Vec<Part> = skn
            .submeshes
            .iter()
            .map(|sm| {
                let key = sm.name.to_lowercase();
                let texture = overrides.get(&key).copied().unwrap_or(main);
                let cutout = texture.map(|t| images[t as usize].has_alpha).unwrap_or(false);
                Part {
                    name: sm.name.clone(),
                    start_index: sm.start_index,
                    index_count: sm.index_count,
                    start_vertex: sm.start_vertex,
                    vertex_count: sm.vertex_count,
                    texture,
                    visible: !hidden.contains(&key),
                    is_effect: is_effect(&sm.name),
                    alpha: if cutout { Alpha::Cutout } else { Alpha::Opaque },
                    cutoff: 0.3,
                    double_sided: false,
                    normal_tex: None,
                    orm_tex: None,
                    vertex_color: false,
                    front: 0.0,
                    flat: false,
                    role: Default::default(),
            game_material: None,
                }
            })
            .collect();
        // Skins often carry the meshes of their recall and spell effects; the game only shows them during
        // those animations, so they start hidden (when there is anything else to show).
        if parts.iter().any(|p| !p.is_effect && p.visible) {
            for p in parts.iter_mut().filter(|p| p.is_effect) {
                p.visible = false;
            }
        }

        let mut bones = Vec::new();
        let mut joints = vec![[0u16; 4]; n];
        if let Some(skl) = skl.filter(|s| !s.joints.is_empty()) {
            let count = skl.joints.len();
            let parent_of = |j: &skl::Joint, i: usize| if j.parent >= 0 && (j.parent as usize) < count && j.parent as usize != i { j.parent as i32 } else { -1 };
            if skl.legacy {
                // legacy skeletons store model-space matrices: mirror them, then derive local transforms
                let globals: Vec<Mat4> = skl
                    .joints
                    .iter()
                    .map(|j| {
                        let g = j.global.unwrap_or([1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.]);
                        Mat4::from_cols_array(&[g[0], -g[4], -g[8], 0., -g[1], g[5], g[9], 0., -g[2], g[6], g[10], 0., -g[3], g[7], g[11], 1.])
                    })
                    .collect();
                for (i, j) in skl.joints.iter().enumerate() {
                    let p = parent_of(j, i);
                    let local = if p >= 0 { globals[p as usize].inverse() * globals[i] } else { globals[i] };
                    let (s, r, t) = local.to_scale_rotation_translation();
                    bones.push(Bone { name: j.name.clone(), hash: j.hash, parent: p, t: t.to_array(), r: r.to_array(), s: s.to_array() });
                }
            } else {
                for (i, j) in skl.joints.iter().enumerate() {
                    bones.push(Bone {
                        name: j.name.clone(),
                        hash: j.hash,
                        parent: parent_of(j, i),
                        t: [-j.t[0], j.t[1], j.t[2]],
                        r: [j.r[0], -j.r[1], -j.r[2], j.r[3]],
                        s: j.s,
                    });
                }
            }
            for (v, b) in skn.bone_indices.iter().enumerate() {
                for k in 0..4 {
                    let b = b[k] as usize;
                    let joint = if b < skl.influences.len() { skl.influences[b] as usize } else { b };
                    joints[v][k] = if joint < count { joint as u16 } else { 0 };
                }
            }
        }

        let mut model = Model {
            name: def.label.clone(),
            positions,
            normals,
            uvs: skn.uvs,
            colors: skn.colors,
            joints,
            weights: skn.weights,
            indices,
            parts,
            bones,
            images,
            constraints: Vec::new(),
            lit: false,
            toon: false,
            morphs: Vec::new(),
            game: "league".into(),
        };
        for note in model.repair_normals() {
            warnings.push(format!("Normals repaired: {note}"));
        }
        Ok((model, warnings))
    }
}

/// Lowercased, forward-slashed.
fn norm(p: &str) -> String {
    p.to_lowercase().replace('\\', "/")
}

impl Library {
    /// The extension (".anm") of a named file, "" for a nameless WAD entry.
    fn ext_of(&self, i: usize) -> String {
        let f = &self.pkg.files[i];
        if f.hash.is_some() {
            return String::new();
        }
        let name = base_name(&f.path).to_lowercase();
        name.rfind('.').map_or(String::new(), |d| name[d..].to_string())
    }

    /// Animations that belong to a model, sorted by name (library.js animationsFor).
    pub fn animations(&self, id: usize) -> Result<Vec<AnimInfo>> {
        let model = self.models.get(id).ok_or_else(|| crate::reader::Error("No such model".into()))?;
        let files = &self.pkg.files;
        let named: Vec<usize> = (0..files.len()).filter(|&i| self.ext_of(i) == ".anm").collect();
        let loose = model.bin.is_none();
        // a JS Map: name -> file; a taken name gets " (2)" (which replaces an earlier " (2)")
        let mut out: Vec<(String, usize)> = Vec::new();
        let add = |out: &mut Vec<(String, usize)>, name: String, file: Option<usize>| {
            let Some(file) = file else { return };
            if out.iter().any(|(_, f)| *f == file) {
                return;
            }
            let key = if out.iter().any(|(n, _)| *n == name) { format!("{name} (2)") } else { name };
            match out.iter_mut().find(|(n, _)| *n == key) {
                Some(slot) => slot.1 = file,
                None => out.push((key, file)),
            }
        };
        let display = |i: usize| stem(base_name(&files[i].path)).to_string();

        let skn = &files[model.skn];
        let skn_lower = if skn.hash.is_some() { String::new() } else { skn.path.to_lowercase() };
        if !self.ext_of(model.skn).is_empty() {
            let dir = dir_name(&skn_lower).to_string();
            for &f in &named {
                let fd = dir_name(&files[f].path.to_lowercase()).to_string();
                if fd == dir || fd.starts_with(&format!("{dir}/")) {
                    add(&mut out, display(f), Some(f));
                }
            }
        }

        // the animation list of the skin itself: needed when files have no names, and it also
        // finds animations a mod keeps outside the model folder
        if !loose && (out.is_empty() || !self.by_hash.is_empty()) {
            // last, the skin's own bin: some mods put the animation graph in skin0.bin itself
            let mut candidates: Vec<Option<usize>> = model.animation_bins.iter().map(|p| self.resolve(&FileRef::Path(p.clone()))).collect();
            candidates.push(self.resolve(&FileRef::Path(format!("data/characters/{}/animations/skin{}.bin", model.champion, model.skin_number.unwrap_or(0)))));
            candidates.push(model.bin);
            let known = bin::known_clip_names();
            for file in candidates.into_iter().flatten() {
                let Ok(parsed) = self.read(file).and_then(|d| bin::parse(&d)) else { continue };
                // a packed archive only knows files by hash, so the clip name is the best label there is
                let mut clips: Vec<(usize, Option<String>, u32)> = parsed
                    .animation_clips()
                    .into_iter()
                    .filter_map(|c| {
                        let guess = match &c.file {
                            FileRef::Path(p) => Some(stem(base_name(&norm(p))).to_string()),
                            FileRef::Hash(_) => known.get(&c.key).cloned(),
                        };
                        self.resolve(&c.file).map(|f| (f, guess, c.key))
                    })
                    .collect();
                clips.sort_by_key(|c| c.1.is_none()); // stable: guessed names first
                for (f, guess, key) in clips {
                    let name = if !self.ext_of(f).is_empty() { display(f) } else { guess.unwrap_or_else(|| format!("clip_{key:08x}")).to_lowercase() };
                    add(&mut out, name, Some(f));
                }
                for p in parsed.animation_paths() {
                    let f = self.resolve(&FileRef::Path(p.clone()));
                    add(&mut out, stem(base_name(&norm(&p))).to_string(), f);
                }
                if !out.is_empty() {
                    break;
                }
            }
        }
        if out.is_empty() && !loose {
            let key = if skn.hash.is_some() { String::new() } else { game_key(&skn_lower).unwrap_or_default() };
            let wad_root = skn_lower[..skn_lower.len() - key.len()].to_string();
            for &f in &named {
                let lower = files[f].path.to_lowercase();
                if lower.starts_with(&wad_root) && !dir_name(&lower).contains("particles") {
                    add(&mut out, display(f), Some(f));
                }
            }
        }
        let mut list: Vec<AnimInfo> = out.into_iter().map(|(name, file)| AnimInfo { name, file, path: files[file].path.clone() }).collect();
        list.sort_by(|a, b| crate::text::locale_cmp(&a.name, &b.name, true));
        Ok(list)
    }

    /// Reads one animation (a file index from [`Library::animations`]).
    pub fn load_clip(&self, anim: &AnimInfo) -> Result<huss_core::anim::Clip> {
        let mut clip = crate::anm::parse(&self.read(anim.file)?)?;
        clip.name = anim.name.clone();
        clip.path = anim.path.clone();
        Ok(clip)
    }

    /// Every animation of a model; clips that cannot be read are left out with a warning each.
    pub fn load_clips(&self, id: usize) -> Result<(Vec<huss_core::anim::Clip>, Vec<String>)> {
        let mut clips = Vec::new();
        let mut warnings = Vec::new();
        let list = self.animations(id)?;
        let data = self.pkg.read_many(&list.iter().map(|a| &self.pkg.files[a.file]).collect::<Vec<_>>());
        for (a, d) in list.into_iter().zip(data) {
            let clip = d.and_then(|d| crate::anm::parse(&d)).map(|mut c| {
                c.name = a.name.clone();
                c.path = a.path.clone();
                c
            });
            match clip {
                Ok(c) => clips.push(c),
                Err(e) => warnings.push(format!("The pose \"{}\" could not be read ({e}).", a.name)),
            }
        }
        Ok((clips, warnings))
    }
}
