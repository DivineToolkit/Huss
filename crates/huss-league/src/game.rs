//! The installed League of Legends, read in place (game.js + the pure-data half of env.js map loading).
//! Nothing in the game folder is ever written.

use crate::reader::{err, Error, Result};
use crate::wad::{self, FileSource, Wad};
use crate::{bin, mapgeo, tex};
use glam::{Mat3, Mat4, Vec3};
use huss_core::hash::fnv1a;
use huss_core::model::Alpha;
use huss_core::scene::{Scene, SceneMaterial, SceneMesh, SceneSubmesh, SceneTexture};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

const MAPS_REL: [&str; 5] = ["Game", "DATA", "FINAL", "Maps", "Shipping"];
const CHAMPS_REL: [&str; 4] = ["Game", "DATA", "FINAL", "Champions"];

fn join(root: &Path, rel: &[&str]) -> PathBuf {
    rel.iter().fold(root.to_path_buf(), |p, s| p.join(s))
}

/// Friendly names for the maps, and for the variants whose internal name says little.
fn map_name(map: &str) -> Option<&'static str> {
    Some(match map {
        "map11" => "Summoner's Rift",
        "map12" => "Howling Abyss",
        "map30" => "Arena",
        "map22" => "Teamfight Tactics",
        "map453" => "Jade",
        _ => return None,
    })
}

fn variant_name(id: &str) -> Option<&'static str> {
    Some(match id {
        "map11/base_srx" => "Summoner's Rift",
        "map11/bloom" => "Spirit Blossom Rift",
        "map11/arcade" => "Arcade Rift",
        "map11/base" => "Summoner's Rift (classic)",
        "map11/urf" => "URF Rift",
        "map11/tutorial" => "Tutorial Rift",
        "map11/10year" => "10 year Rift",
        "map12/base" => "Howling Abyss",
        "map12/bilgewater" => "Butcher's Bridge",
        "map12/bloom" => "Spirit Blossom Abyss",
        "map12/jade" => "Jade Abyss",
        _ => return None,
    })
}

/// Shown first, in this order; everything else follows by name.
const FAVOURITES: [&str; 5] = ["map11/base_srx", "map11/bloom", "map11/arcade", "map12/base", "map12/bilgewater"];

/// The install folder from a folder that is it or anything inside it (up to 6 levels).
fn game_root_from(dir: &Path) -> Option<PathBuf> {
    let mut d = std::path::absolute(dir).ok()?;
    for _ in 0..6 {
        if join(&d, &MAPS_REL).is_dir() {
            return Some(d);
        }
        match d.parent() {
            Some(up) if up != d => d = up.to_path_buf(),
            _ => break,
        }
    }
    None
}

/// Where League is installed, or None. `hint` is a folder the user pointed at (game.js findGame).
pub fn find_game(hint: Option<&str>) -> Option<PathBuf> {
    let mut tries: Vec<String> = Vec::new();
    if let Some(h) = hint.map(|h| h.trim().trim_matches('"')).filter(|h| !h.is_empty()) {
        tries.push(h.to_string());
    }
    if let Ok(e) = std::env::var("SKINSHOT_GAME_DIR") {
        tries.push(e);
    }
    // Riot's own record of the install location
    let program_data = std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into());
    let yaml = Path::new(&program_data).join("Riot Games").join("Metadata").join("league_of_legends.live").join("league_of_legends.live.product_settings.yaml");
    if let Ok(text) = std::fs::read_to_string(yaml) {
        if let Some(line) = text.lines().find_map(|l| l.trim_start().strip_prefix("product_install_full_path:")) {
            let v = line.trim().trim_start_matches('"');
            let v = v.split('"').next().unwrap_or(v).trim();
            if !v.is_empty() {
                tries.push(v.to_string());
            }
        }
    }
    for drive in ["C", "D", "E", "F", "G"] {
        tries.push(format!("{drive}:\\Riot Games\\League of Legends"));
        tries.push(format!("{drive}:\\Games\\Riot Games\\League of Legends"));
        tries.push(format!("{drive}:\\Program Files\\Riot Games\\League of Legends"));
    }
    tries.iter().find_map(|t| game_root_from(Path::new(t)))
}

/// One map variant of the install.
#[derive(Debug, Clone)]
pub struct MapInfo {
    /// "map11/base_srx"
    pub id: String,
    pub map: String,
    pub name: String,
    pub label: String,
    /// Size of its .mapgeo in bytes.
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct Champion {
    /// Internal name ("monkeyking").
    pub id: String,
    /// Display name ("Wukong").
    pub name: String,
}

/// An icon file from the game or a skin.
#[derive(Debug, Clone)]
pub struct Icon {
    pub name: String,
    pub data: Vec<u8>,
}

/// The installed game, with its opened archives cached.
pub struct Game {
    pub root: PathBuf,
    wads: Mutex<HashMap<PathBuf, Arc<Wad>>>,
    maps: OnceLock<Vec<MapInfo>>,
    champions: Mutex<Option<(Vec<Champion>, bool)>>,
}

/// Every [`[A-Za-z0-9_]{3,40}`] run of a byte string, lowercased (game.js reads the map .bin as latin1 this way).
fn words(b: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !(b[i].is_ascii_alphanumeric() || b[i] == b'_') {
            i += 1;
            continue;
        }
        let s = i;
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
            i += 1;
        }
        // a greedy {3,40} match repeats along a longer run
        for chunk in b[s..i].chunks(40) {
            if chunk.len() >= 3 {
                out.push(String::from_utf8_lossy(chunk).to_lowercase());
            }
        }
    }
    out
}

fn pretty(name: &str) -> String {
    let s = name.replace('_', " ");
    let mut out = String::with_capacity(s.len());
    let mut prev_word = false;
    for c in s.chars() {
        let word = c.is_ascii_alphanumeric() || c == '_';
        out.push(if !prev_word && c.is_ascii_lowercase() { c.to_ascii_uppercase() } else { c });
        prev_word = word;
    }
    out
}

/// Which ability a HUD icon file is for, from its name: briarq, ezreal_q, icons_ahri_q, leesinq1, kaisa_passive
/// (game.js abilitySlot). Returns (slot "Q"/"W"/"E"/"R"/"P", rank: lower is better).
pub fn ability_slot(file: &str, champ: &str) -> Option<(String, f64)> {
    let base = file.replace('\\', "/");
    let base = base.rsplit('/').next().unwrap_or(&base).to_lowercase();
    let n = base.strip_suffix(".dds").or_else(|| base.strip_suffix(".tex")).unwrap_or(&base).to_string();
    if champ.is_empty() || !n.contains(champ) || ["buff", "debuff", "cancel", "quest"].iter().any(|k| n.contains(k)) || n.ends_with("64") {
        return None;
    }
    // the slot letter must follow the champion's name directly: "monkeykingcyclone" is not an E
    let rest = &n[n.find(champ).unwrap() + champ.len()..];
    let rest = rest.strip_prefix('_').unwrap_or(rest);
    let (letter, digit) = match rest.len() {
        _ if rest.starts_with("passive") => ("passive", &rest[7..]),
        _ if !rest.is_empty() && "qwerp".contains(&rest[..1]) => (&rest[..1], &rest[1..]),
        _ => return None,
    };
    let num = match digit {
        "" => 0.0,
        "1" => 1.0,
        "2" => 2.0,
        _ => return None,
    };
    let slot = if letter == "passive" { "P".to_string() } else { letter.to_uppercase() };
    Some((slot, num + n.chars().count() as f64 / 100.0))
}

fn valid_champ(c: &str) -> bool {
    !c.is_empty() && c.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// "assets/…/x.dds" strings in a byte string (game.js: /assets\/[a-z0-9_\/.-]+?\.dds/gi), lowercased.
fn dds_paths(b: &[u8]) -> Vec<String> {
    let class = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'/' | b'.' | b'-');
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i + 7 <= b.len() {
        if !b[i..i + 7].eq_ignore_ascii_case(b"assets/") {
            i += 1;
            continue;
        }
        let mut j = i + 7;
        let mut end = None;
        while j < b.len() && class(b[j]) {
            if j > i + 7 && j + 4 <= b.len() && b[j..j + 4].eq_ignore_ascii_case(b".dds") {
                end = Some(j + 4);
                break;
            }
            j += 1;
        }
        match end {
            Some(e) => {
                let s = String::from_utf8_lossy(&b[i..e]).to_lowercase();
                if !out.contains(&s) {
                    out.push(s);
                }
                i = e;
            }
            None => i += 1,
        }
    }
    out
}

/// A 16-digit hash, or "data/…" / "assets/…" path of a .mapgeo, .bin, .tex or .dds (server.js /api/game/file).
fn valid_ref(r: &str) -> bool {
    if r.len() == 16 && r.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return true;
    }
    (r.starts_with("data/") || r.starts_with("assets/"))
        && [".mapgeo", ".bin", ".tex", ".dds"].iter().any(|e| r.len() > e.len() + 1 && r.ends_with(e))
        && r.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'/' | b'-'))
}

fn is_ground(material: &str) -> bool {
    let m = material.to_lowercase();
    ["ground", "terrain", "floor", "lane", "road", "path", "river", "bridge", "platform"].iter().any(|k| m.contains(k))
}

impl Game {
    pub fn open(root: PathBuf) -> Self {
        Self { root, wads: Mutex::new(HashMap::new()), maps: OnceLock::new(), champions: Mutex::new(None) }
    }

    /// Finds and opens the install (see [`find_game`]).
    pub fn find(hint: Option<&str>) -> Option<Self> {
        find_game(hint).map(Self::open)
    }

    /// The archive `<name>.wad.client` in a game folder (file names compared case-insensitively).
    fn archive(&self, rel: &[&str], name: &str) -> Result<Option<Arc<Wad>>> {
        let dir = join(&self.root, rel);
        let want = format!("{name}.wad.client");
        let Some(file) = std::fs::read_dir(&dir)?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|f| f.to_lowercase() == want) else {
            return Ok(None);
        };
        let full = dir.join(&file);
        let mut wads = self.wads.lock().unwrap();
        if let Some(w) = wads.get(&full) {
            return Ok(Some(w.clone()));
        }
        // where it sits in the game ("data/final/maps/shipping/map11.wad") names its table of pieces
        let game_path = format!("{}/{}", rel[1..].join("/"), file.trim_end_matches(".client").trim_end_matches(".CLIENT")).to_lowercase();
        let w = Arc::new(Wad::open(Box::new(FileSource::open(&full)?), &file, Some(game_path))?);
        wads.insert(full, w.clone());
        Ok(Some(w))
    }

    fn map_archive(&self, map: &str) -> Result<Option<Arc<Wad>>> {
        let ok = map.strip_prefix("map").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
        if !ok {
            return Ok(None);
        }
        self.archive(&MAPS_REL, map)
    }

    /// Every map variant in the install, favourites first (game.js listMaps). Cached.
    pub fn maps(&self) -> Result<&Vec<MapInfo>> {
        if let Some(m) = self.maps.get() {
            return Ok(m);
        }
        let mut out = Vec::new();
        let mut files: Vec<String> = std::fs::read_dir(join(&self.root, &MAPS_REL))?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        files.sort(); // readdir order on NTFS is by name
        for file in files {
            let lower = file.to_lowercase();
            let Some(map) = lower.strip_suffix(".wad.client").filter(|m| m.strip_prefix("map").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))) else {
                continue;
            };
            if map == "map22" {
                continue; // TFT boards: tiny arenas, not useful as scenery
            }
            let Ok(Some(arc)) = self.map_archive(map) else { continue };
            // archives only know files by hash, so variant names come from the map's own description
            let mut names: Vec<String> = ["base", "base_srx", "bloom", "arcade"].iter().map(|s| s.to_string()).collect();
            if let Ok(Some(b)) = arc.get(wad::path_hash(&format!("data/maps/shipping/{map}/{map}.bin"))) {
                for w in words(&b) {
                    if !names.contains(&w) {
                        names.push(w);
                    }
                }
            }
            let sizes: HashMap<u64, u32> = arc.list().collect();
            for name in names {
                let geo = wad::path_hash(&format!("data/maps/mapgeometry/{map}/{name}.mapgeo"));
                if !arc.has(geo) || !arc.has(wad::path_hash(&format!("data/maps/mapgeometry/{map}/{name}.materials.bin"))) {
                    continue;
                }
                let id = format!("{map}/{name}");
                let label = variant_name(&id).map(str::to_string).unwrap_or_else(|| format!("{}: {}", map_name(map).unwrap_or(map), pretty(&name)));
                out.push(MapInfo { size: sizes.get(&geo).copied().unwrap_or(0) as u64, id, map: map.to_string(), name, label });
            }
        }
        let rank = |v: &MapInfo| FAVOURITES.iter().position(|f| *f == v.id).unwrap_or(FAVOURITES.len());
        out.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| crate::text::locale_cmp(&a.label, &b.label, false)));
        Ok(self.maps.get_or_init(|| out))
    }

    /// One file of a map archive, by path ("data/maps/…") or by its 16-digit hash (game.js readMapFile).
    pub fn read_map_file(&self, map: &str, r: &str) -> Result<Option<Vec<u8>>> {
        let Some(arc) = self.map_archive(map)? else { return Ok(None) };
        let r = r.to_lowercase();
        let hash = if r.len() == 16 && r.bytes().all(|b| b.is_ascii_hexdigit()) { u64::from_str_radix(&r, 16).unwrap() } else { wad::path_hash(&r) };
        arc.get(hash)
    }

    fn champion_archive(&self, champ: &str) -> Result<Option<Arc<Wad>>> {
        if !valid_champ(champ) {
            return Ok(None);
        }
        self.archive(&CHAMPS_REL, champ)
    }

    /// The champion's square portrait (a .tex/.dds file), or None. `champ` is the internal name ("briar").
    pub fn champion_icon(&self, champ: &str) -> Result<Option<Vec<u8>>> {
        let champ = champ.to_lowercase();
        let Some(arc) = self.champion_archive(&champ)? else { return Ok(None) };
        // the name varies between champions: briar_square_0.tex, jinx_square.tex, ...
        for name in ["_square.tex", "_square_0.tex", "_square.dds", "_square_0.dds"] {
            let h = wad::path_hash(&format!("assets/characters/{champ}/hud/{champ}{name}"));
            if arc.has(h) {
                return arc.get(h);
            }
        }
        Ok(None)
    }

    /// The champion's ability icons as the game lists them, best of each slot (game.js gameAbilityIcons).
    pub fn ability_icons(&self, champ: &str) -> Result<Vec<(String, Icon)>> {
        let champ = champ.to_lowercase();
        let Some(arc) = self.champion_archive(&champ)? else { return Ok(Vec::new()) };
        let Some(b) = arc.get(wad::path_hash(&format!("data/characters/{champ}/{champ}.bin")))? else { return Ok(Vec::new()) };
        let mut best: Vec<(String, f64, String)> = Vec::new(); // slot, rank, path
        for raw in dds_paths(&b) {
            if !raw.contains("/icons2d/") {
                continue;
            }
            let Some((slot, rank)) = ability_slot(&raw, &champ) else { continue };
            // the game ships the .dds names in its data but stores most of them as .tex
            let tex = format!("{}.tex", raw.strip_suffix(".dds").unwrap_or(&raw));
            let Some(r) = [tex, raw.clone()].into_iter().find(|p| arc.has(wad::path_hash(p))) else { continue };
            match best.iter_mut().find(|b| b.0 == slot) {
                Some(b) if rank < b.1 => *b = (slot, rank, r),
                Some(_) => {}
                None => best.push((slot, rank, r)),
            }
        }
        let mut out = Vec::new();
        for (slot, _, p) in best {
            if let Ok(Some(data)) = arc.get(wad::path_hash(&p)) {
                out.push((slot, Icon { name: p.rsplit('/').next().unwrap_or(&p).to_string(), data }));
            }
        }
        Ok(out)
    }

    /// Every champion in the install, names from the Ability Bar's wiki data (ChampionData.lua) when given,
    /// else from the file name (game.js listChampions). A list built without the names is rebuilt once they are there.
    pub fn champions(&self, wiki_lua: Option<&Path>) -> Result<Vec<Champion>> {
        let mut cache = self.champions.lock().unwrap();
        if let Some((list, named)) = cache.as_ref() {
            if *named || wiki_lua.is_none() {
                return Ok(list.clone());
            }
        }
        let names = wiki_lua.and_then(|p| std::fs::read_to_string(p).ok()).map(|t| wiki_names(&t)).unwrap_or_default();
        let mut out = Vec::new();
        for e in std::fs::read_dir(join(&self.root, &CHAMPS_REL))?.flatten() {
            let f = e.file_name().to_string_lossy().to_lowercase();
            let Some(id) = f.strip_suffix(".wad.client").filter(|id| valid_champ(id)) else { continue };
            if ["ruby_", "tft", "pet", "slime", "strawberry", "kingporo", "annietibbers"].iter().any(|p| id.starts_with(p)) {
                continue; // not playable champions
            }
            let name = names.get(id).cloned().unwrap_or_else(|| {
                let mut c = id.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            });
            out.push(Champion { id: id.to_string(), name });
        }
        out.sort_by(|a, b| crate::text::locale_cmp(&a.name, &b.name, false));
        *cache = Some((out.clone(), !names.is_empty()));
        Ok(out)
    }

    /// Loads a map variant ("map11/base_srx") as a scene in model space (env.js MapEnvironment.load, data part).
    /// `compressed`: keep BC textures as blocks (the renderer uploads them directly); otherwise RGBA8.
    /// `progress` gets messages like "Loading the map 40%". Returns warnings too.
    pub fn load_map(&self, id: &str, compressed: bool, progress: &(dyn Fn(String) + Sync)) -> Result<(Scene, Vec<String>)> {
        let (map, name) = id.split_once('/').ok_or_else(|| Error(format!("bad map id {id}")))?;
        let get = |r: &str| -> Result<Vec<u8>> { self.read_map_file(map, r)?.ok_or_else(|| Error("a map file could not be read".into())) };
        progress("Reading the map".into());
        let geo_buf = get(&format!("data/maps/mapgeometry/{map}/{name}.mapgeo"))?;
        let mat_buf = get(&format!("data/maps/mapgeometry/{map}/{name}.materials.bin"))?;

        // A map file holds several seasonal layers on top of each other. Keep the main one:
        // the first layer, unless another one clearly holds more of the map.
        let outline = mapgeo::parse(&geo_buf, &|_| false)?;
        let mut per_bit = [0u64; 8];
        for m in &outline.meshes {
            for (b, n) in per_bit.iter_mut().enumerate() {
                if m.visibility & (1 << b) != 0 {
                    *n += m.index_count as u64;
                }
            }
        }
        let mut bit = per_bit.iter().position(|&n| n > 0).unwrap_or(0);
        for b in bit + 1..8 {
            if per_bit[b] as f64 > per_bit[bit] as f64 * 1.4 {
                bit = b;
            }
        }
        drop(outline);
        let geo = mapgeo::parse(&geo_buf, &|m| m.visibility & (1 << bit) != 0)?;
        drop(geo_buf);
        let picked: Vec<mapgeo::Mesh> = geo.meshes.into_iter().filter(|m| m.positions.is_some() && m.indices.is_some() && m.uvs.is_some()).collect();

        // material name -> texture file
        let mats = bin::parse(&mat_buf)?;
        let defs: HashMap<u32, &bin::Entry> = mats.entries.iter().map(|e| (e.path_hash, e)).collect();
        let mut refs: HashMap<String, Option<String>> = HashMap::new();
        let mut material_order: Vec<String> = Vec::new();
        for m in &picked {
            for s in &m.submeshes {
                if !refs.contains_key(&s.material) {
                    let r = defs.get(&fnv1a(&s.material)).and_then(|e| bin::map_material_texture(&e.fields));
                    refs.insert(s.material.clone(), r);
                    material_order.push(s.material.clone());
                }
            }
        }
        let mut unique: Vec<String> = Vec::new();
        for m in &material_order {
            if let Some(r) = &refs[m] {
                if !unique.contains(r) {
                    unique.push(r.clone());
                }
            }
        }

        // textures, six at a time (a missing texture leaves that surface out)
        let total = unique.len();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let done = std::sync::atomic::AtomicUsize::new(0);
        let loaded: Mutex<Vec<(usize, SceneTexture)>> = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(|| loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= total {
                        break;
                    }
                    // the same file references 1.2.7's server accepted
                    if !valid_ref(&unique[i]) {
                        done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        continue;
                    }
                    if let Ok(t) = self.read_map_file(map, &unique[i]).and_then(|d| d.ok_or_else(|| Error("missing".into()))).and_then(|d| tex::scene_texture(&d, compressed, if compressed { 1024 } else { 512 })) {
                        loaded.lock().unwrap().push((i, t));
                    }
                    let d = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    progress(format!("Loading the map {}%", (100 * d + total / 2) / total.max(1)));
                });
            }
        });
        let mut loaded = loaded.into_inner().unwrap();
        loaded.sort_by_key(|(i, _)| *i);
        let mut textures = Vec::new();
        let mut tex_of_ref: HashMap<&str, u32> = HashMap::new();
        for (i, t) in loaded {
            tex_of_ref.insert(unique[i].as_str(), textures.len() as u32);
            textures.push(t);
        }
        let mut warnings = Vec::new();
        if tex_of_ref.len() < total {
            warnings.push(format!("{} of the map's {} textures could not be read.", total - tex_of_ref.len(), total));
        }

        let mut materials: Vec<SceneMaterial> = Vec::new();
        let mut material_index: HashMap<String, u32> = HashMap::new();
        let mut meshes: Vec<SceneMesh> = Vec::new();
        for m in picked {
            let mut subs = Vec::new();
            for s in &m.submeshes {
                // no painted texture: a glow or light-shaft effect
                let Some(&t) = refs[&s.material].as_deref().and_then(|r| tex_of_ref.get(r)) else { continue };
                let mi = *material_index.entry(s.material.clone()).or_insert_with(|| {
                    let cut = textures[t as usize].has_alpha;
                    materials.push(SceneMaterial {
                        name: s.material.clone(),
                        texture: Some(t),
                        alpha: if cut { Alpha::Cutout } else { Alpha::Opaque },
                        cutoff: 0.35,
                        double_sided: true,
                        ground: is_ground(&s.material),
                        color: [1.0; 4],
                        roughness: 1.0,
                        ..Default::default()
                    });
                    materials.len() as u32 - 1
                });
                subs.push(SceneSubmesh { material: mi, start: s.start, count: s.count });
            }
            if subs.is_empty() {
                continue;
            }
            let mat = Mat4::from_cols_array(&m.transform);
            let identity = mat == Mat4::IDENTITY;
            let normal_mat = Mat3::from_mat4(mat).inverse().transpose();
            let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
            // League is left-handed: mirror X the same way the characters are
            let positions: Vec<[f32; 3]> = m
                .positions
                .unwrap()
                .into_iter()
                .map(|p| {
                    let mut v = Vec3::from(p);
                    if !identity {
                        v = mat.transform_point3(v);
                    }
                    v.x = -v.x;
                    lo = lo.min(v);
                    hi = hi.max(v);
                    v.to_array()
                })
                .collect();
            let normals = m
                .normals
                .map(|ns| {
                    ns.into_iter()
                        .map(|n| {
                            let mut v = if identity { Vec3::from(n) } else { normal_mat * Vec3::from(n) };
                            v.x = -v.x;
                            v.normalize_or_zero().to_array()
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut indices: Vec<u32> = m.indices.unwrap().into_iter().map(u32::from).collect();
            // mirrored, so flip the winding (every map surface is drawn double-sided anyway)
            if m.submeshes.iter().all(|s| s.start % 3 == 0) {
                for t in indices.chunks_exact_mut(3) {
                    t.swap(1, 2);
                }
            }
            if positions.is_empty() {
                lo = Vec3::ZERO;
                hi = Vec3::ZERO;
            }
            meshes.push(SceneMesh {
                positions,
                normals,
                uvs: m.uvs.unwrap(),
                colors: m.colors.unwrap_or_default(),
                indices,
                submeshes: subs,
                bounds_min: lo.to_array(),
                bounds_max: hi.to_array(),
                uvs2: Vec::new(),
                ..Default::default()
            });
        }
        if meshes.is_empty() {
            return err("this map has no geometry this app can show");
        }
        // drop textures no shown surface uses
        let mut scene = Scene {
            id: id.to_string(),
            name: self.maps().ok().and_then(|l| l.iter().find(|v| v.id == id).map(|v| v.label.clone())).unwrap_or_else(|| id.to_string()),
            game: "league".into(),
            meshes,
            materials,
            textures,
            layer: bit as u8,
            ..Default::default()
        };
        prune_textures(&mut scene);
        layout(&mut scene);
        Ok((scene, warnings))
    }
}

/// Removes textures no material points at (renumbering the rest).
fn prune_textures(s: &mut Scene) {
    let mut used = vec![false; s.textures.len()];
    for m in &s.materials {
        if let Some(t) = m.texture {
            used[t as usize] = true;
        }
    }
    let mut remap = vec![0u32; s.textures.len()];
    let mut k = 0u32;
    for (i, u) in used.iter().enumerate() {
        if *u {
            remap[i] = k;
            k += 1;
        }
    }
    let mut i = 0;
    s.textures.retain(|_| {
        i += 1;
        used[i - 1]
    });
    for m in &mut s.materials {
        if let Some(t) = &mut m.texture {
            *t = remap[*t as usize];
        }
    }
}

/// Bounds, the top view of the busy middle, and the typical floor height (env.js after building the meshes).
fn layout(s: &mut Scene) {
    let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for m in &s.meshes {
        lo = lo.min(Vec3::from(m.bounds_min));
        hi = hi.max(Vec3::from(m.bounds_max));
    }
    s.bounds_min = lo.to_array();
    s.bounds_max = hi.to_array();
    // Maps come with far-away scenery around the part you play on. The top view shows the busy
    // middle: where most of the detail (triangles) is.
    let spread = |axis: usize| -> (f64, f64) {
        let mut items: Vec<(f64, f64)> = s.meshes.iter().map(|m| ((m.bounds_min[axis] as f64 + m.bounds_max[axis] as f64) / 2.0, m.indices.len() as f64)).collect();
        items.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let total: f64 = items.iter().map(|i| i.1).sum();
        let (mut lo, mut hi, mut run) = (items[0].0, items[items.len() - 1].0, 0.0);
        for (value, weight) in &items {
            if run <= total * 0.04 {
                lo = *value;
            }
            run += weight;
            if run <= total * 0.96 {
                hi = *value;
            }
        }
        (lo, hi)
    };
    let (x0, x1) = spread(0);
    let (z0, z1) = spread(2);
    // the height most of the map sits at: tells the floor apart from pits and far-away backdrops
    let mut heights: Vec<(f64, f64)> = s.meshes.iter().map(|m| ((m.bounds_min[1] as f64 + m.bounds_max[1] as f64) / 2.0, m.indices.len() as f64)).collect();
    heights.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut half = heights.iter().map(|h| h.1).sum::<f64>() / 2.0;
    let mut typical = heights[heights.len() - 1].0;
    for (value, weight) in &heights {
        half -= weight;
        if half <= 0.0 {
            typical = *value;
            break;
        }
    }
    s.typical_y = typical as f32;
    s.view = [((x0 + x1) / 2.0) as f32, ((z0 + z1) / 2.0) as f32, ((x1 - x0).max(z1 - z0).max(2000.0) / 2.0 * 1.25) as f32];
}

/// Display names by internal name from the wiki's ChampionData.lua:
///   \n  ["Wukong"] = {\n    ["id"] = 62,\n    ["apiname"] = "MonkeyKing",
fn wiki_names(lua: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut rest = lua;
    while let Some(i) = rest.find("\n  [\"") {
        rest = &rest[i + 5..];
        let Some(q) = rest.find('"') else { break };
        let name = &rest[..q];
        let after = &rest[q..];
        // "] = {" then whitespace, newline, ["id"] = digits, newline, ["apiname"] = "X"
        let parse = || -> Option<String> {
            let a = after.strip_prefix("\"] = {")?;
            let a = a.trim_start_matches(|c: char| c.is_whitespace() && c != '\n').strip_prefix('\n')?.trim_start();
            let a = a.strip_prefix("[\"id\"]")?.trim_start().strip_prefix('=')?.trim_start();
            let digits = a.bytes().take_while(|b| b.is_ascii_digit()).count();
            if digits == 0 {
                return None;
            }
            let a = &a[digits..];
            let a = a.strip_prefix(',')?;
            let a = a.trim_start_matches(|c: char| c.is_whitespace() && c != '\n').strip_prefix('\n')?.trim_start();
            let a = a.strip_prefix("[\"apiname\"]")?.trim_start().strip_prefix('=')?.trim_start().strip_prefix('"')?;
            Some(a[..a.find('"')?].to_string())
        };
        if name.contains('\n') {
            continue;
        }
        if let Some(api) = parse() {
            out.insert(api.to_lowercase(), name.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots() {
        assert_eq!(ability_slot("assets/x/hud/icons2d/briarq.tex", "briar").map(|s| s.0), Some("Q".into()));
        assert_eq!(ability_slot("ezreal_q.dds", "ezreal").map(|s| s.0), Some("Q".into()));
        assert_eq!(ability_slot("icons_ahri_q.dds", "ahri").map(|s| s.0), Some("Q".into()));
        let (s, r) = ability_slot("leesinq1.dds", "leesin").unwrap();
        assert_eq!(s, "Q");
        assert!((r - (1.0 + 0.08)).abs() < 1e-9);
        assert_eq!(ability_slot("kaisa_passive.tex", "kaisa").map(|s| s.0), Some("P".into()));
        assert_eq!(ability_slot("monkeykingcyclone.dds", "monkeyking"), None);
        assert_eq!(ability_slot("ezreal_q_buff.dds", "ezreal"), None);
        assert_eq!(ability_slot("ezreal_q64.dds", "ezreal"), None);
        assert_eq!(ability_slot("ezreal_q3.dds", "ezreal"), None);
    }

    #[test]
    fn word_runs() {
        assert_eq!(words(b"\x00ab\x01base_srx\x02Bloom"), vec!["base_srx", "bloom"]);
        let long = [b'a'; 82];
        assert_eq!(words(&long).iter().map(|w| w.len()).collect::<Vec<_>>(), vec![40, 40]);
        assert_eq!(pretty("10year_rift"), "10year Rift");
    }

    #[test]
    fn dds() {
        let b = b"xx ASSETS/Characters/Ezreal/HUD/Icons2D/Ezreal_Q.dds\x00assets/a b.dds assets/x.dds.dds";
        assert_eq!(dds_paths(b), vec!["assets/characters/ezreal/hud/icons2d/ezreal_q.dds", "assets/x.dds"]);
    }

    #[test]
    fn wiki() {
        let lua = "return {\n  [\"Wukong\"] = {\n    [\"id\"] = 62,\n    [\"apiname\"] = \"MonkeyKing\",\n  },\n  [\"Ahri\"] = {\n    [\"id\"] = 103,\n    [\"apiname\"] = \"Ahri\",";
        let n = wiki_names(lua);
        assert_eq!(n.get("monkeyking").map(String::as_str), Some("Wukong"));
        assert_eq!(n.get("ahri").map(String::as_str), Some("Ahri"));
    }
}
