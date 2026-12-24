//! The original characters, from the community asset repo (leotorrez/ZZ-Model-Importer-Assets): frame dumps of
//! every agent and outfit, the same files modders start from. An index of each one's hashes ships inside Huss
//! (zzz_index.json, made from the repo's hash.json files), so a mod is matched to its agent without the network;
//! the agent's files are fetched once, when a mod needs them, into `%LOCALAPPDATA%\SkinShot Studio\zzz\agents`.
//!
//! A mod needs them when it only changes textures (they go on the original model) or replaces some parts only
//! (the rest of the character comes from the original).

use serde::Deserialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::OnceLock;

const INDEX: &str = include_str!("zzz_index.json");

#[derive(Debug, Clone, Deserialize)]
pub struct Component {
    pub component_name: String,
    pub ib: String,
    #[serde(default)]
    pub position_vb: Option<String>,
    #[serde(default)]
    pub blend_vb: Option<String>,
    #[serde(default)]
    pub texcoord_vb: Option<String>,
    #[serde(default)]
    pub draw_vb: Option<String>,
    #[serde(default)]
    pub object_indexes: Vec<u32>,
    #[serde(default)]
    pub object_classifications: Vec<String>,
    /// Per object: the game's texture hash of each map it draws with ("Diffuse", "LightMap", "MaterialMap",
    /// "NormalMap"), from the repo's hash.json (scripts/zzz-texture-index.py).
    #[serde(default)]
    pub textures: Vec<HashMap<String, String>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Agent {
    pub components: Vec<Component>,
    /// (file name, size in bytes).
    pub files: Vec<(String, u64)>,
}

#[derive(Debug, Deserialize)]
pub struct Index {
    pub repo: String,
    pub branch: String,
    pub folder: String,
    pub agents: HashMap<String, Agent>,
}

pub fn index() -> &'static Index {
    static I: OnceLock<Index> = OnceLock::new();
    I.get_or_init(|| serde_json::from_str(INDEX).expect("zzz_index.json"))
}

/// One part of an agent: a component and the letter of one of its draws (Body A = first index 0).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PartKey {
    pub component: String,
    pub letter: String,
}

impl Agent {
    /// The part a TextureOverride's `hash` (an index buffer) and `match_first_index` select; None when the
    /// hash is not one of this agent's index buffers. No first index: the component's first part.
    pub fn part_of(&self, ib: &str, first_index: Option<u32>) -> Option<PartKey> {
        let c = self.components.iter().find(|c| c.ib.eq_ignore_ascii_case(ib))?;
        let i = match first_index {
            Some(f) => c.object_indexes.iter().position(|&o| o == f)?,
            None => 0,
        };
        Some(PartKey { component: c.component_name.clone(), letter: c.object_classifications.get(i).cloned().unwrap_or_else(|| "A".into()) })
    }

    /// The game's hash of a part's `kind` map ("Diffuse", "LightMap", ...).
    pub fn texture_of(&self, part: &PartKey, kind: &str) -> Option<&str> {
        let c = self.components.iter().find(|c| c.component_name == part.component)?;
        let i = c.object_classifications.iter().position(|l| *l == part.letter)?;
        c.textures.get(i)?.iter().find(|(k, _)| k.eq_ignore_ascii_case(kind)).map(|(_, h)| h.as_str()).filter(|h| !h.is_empty())
    }

    /// The parts whose `kind` map is the game texture `hash`.
    pub fn parts_with_texture(&self, hash: &str, kind: &str) -> Vec<PartKey> {
        let mut out = Vec::new();
        for c in &self.components {
            for (i, t) in c.textures.iter().enumerate() {
                if t.iter().any(|(k, h)| k.eq_ignore_ascii_case(kind) && h.eq_ignore_ascii_case(hash)) {
                    out.push(PartKey { component: c.component_name.clone(), letter: c.object_classifications.get(i).cloned().unwrap_or_else(|| "A".into()) });
                }
            }
        }
        out
    }

    /// Whether the game draws this agent with `hash`.
    pub fn has_hash(&self, hash: &str) -> bool {
        self.hashes().any(|h| h.eq_ignore_ascii_case(hash))
    }

    /// Every hash the game draws this agent with.
    fn hashes(&self) -> impl Iterator<Item = &str> {
        self.components.iter().flat_map(|c| [Some(&c.ib), c.position_vb.as_ref(), c.blend_vb.as_ref(), c.texcoord_vb.as_ref(), c.draw_vb.as_ref()].into_iter().flatten()).map(|s| s.as_str()).filter(|s| !s.is_empty())
    }
}

/// The agent a mod is for: the one whose hashes the mod's TextureOverride sections name most often (index
/// buffers count most). Outfits share some hashes with the base agent; the closer match wins.
pub fn match_agent(hashes: &[String]) -> Option<(&'static str, &'static Agent)> {
    let wanted: Vec<String> = hashes.iter().map(|h| h.to_lowercase()).collect();
    let mut best: Option<(i32, &str, &Agent)> = None;
    // in name order: the index is a hash map, and the tie rule below is not a full order (an outfit named after its
    // agent wins over it, other ties by size), so walking the map's own (random) order picked a different agent from
    // run to run when three tied
    let mut agents: Vec<(&String, &Agent)> = index().agents.iter().collect();
    agents.sort_by(|a, b| a.0.cmp(b.0));
    for (name, a) in agents {
        let ibs: Vec<&str> = a.components.iter().map(|c| c.ib.as_str()).collect();
        let mut score = 0;
        // the parts the matched hashes belong to: the vertex buffers of one small part (an earring, a brow) can be
        // the same data in two characters, so they alone do not say whose mod it is; an index buffer, or hashes of
        // two parts, do
        let mut parts: Vec<&str> = Vec::new();
        let mut ib_hit = false;
        for c in &a.components {
            for h in [Some(&c.ib), c.position_vb.as_ref(), c.blend_vb.as_ref(), c.texcoord_vb.as_ref(), c.draw_vb.as_ref()].into_iter().flatten().filter(|s| !s.is_empty()) {
                if wanted.iter().any(|w| w.eq_ignore_ascii_case(h)) {
                    score += if ibs.contains(&h.as_str()) { 3 } else { 1 };
                    ib_hit |= ibs.contains(&h.as_str());
                    if !parts.contains(&c.component_name.as_str()) {
                        parts.push(c.component_name.as_str());
                    }
                }
            }
        }
        if !ib_hit && parts.len() < 2 {
            continue;
        }
        // ties: fewer hashes in all (the base agent over a bigger outfit), then the name, so it is stable
        // one vertex buffer hash alone is not enough: another character's mod can share one by chance (an NPC mod
        // naming one of Aria's), where an index buffer, or two hashes, say it is this character's
        // (an outfit is named after its agent, "YixuanTrailsOfInk": on a tie the agent wins even when the outfit has
        // fewer hashes)
        let wins_tie = |n: &str, b: &Agent| match (n.starts_with(name.as_str()), name.starts_with(n)) {
            (true, false) => true,
            (false, true) => false,
            _ => (a.hashes().count(), name.as_str()) < (b.hashes().count(), n),
        };
        if score >= 2 && best.is_none_or(|(s, n, b)| score > s || (score == s && wins_tie(n, b))) {
            best = Some((score, name.as_str(), a));
        }
    }
    best.map(|(_, n, a)| (n, a))
}

/// `%LOCALAPPDATA%\SkinShot Studio\zzz`, next to Deadlock's cache; `HUSS_ZZZ_CACHE` puts it elsewhere (tests and
/// tools keep it off the system drive). Kept to a size by `cachetrim`.
pub fn cache_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("HUSS_ZZZ_CACHE").filter(|v| !v.is_empty()) {
        return PathBuf::from(d);
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("SkinShot Studio").join("zzz")
}

/// The files of an agent Huss uses: the dumps, and the colour, light, material and normal maps.
fn wanted(file: &str) -> bool {
    let l = file.to_lowercase();
    (l.ends_with(".txt") && (l.contains("-vb0=") || l.contains("-ib="))) || ["diffuse.dds", "lightmap.dds", "materialmap.dds", "normalmap.dds"].iter().any(|e| l.ends_with(e))
}

/// The agent's folder in the cache, fetched first if it is not complete. `step` gets a line to show.
pub fn ensure_agent(name: &str, step: &dyn Fn(&str)) -> Result<PathBuf, String> {
    let agent = index().agents.get(name).ok_or_else(|| format!("{name} is not in the character list"))?;
    let all: Vec<String> = agent.files.iter().filter(|(f, _)| wanted(f)).map(|(f, _)| f.clone()).collect();
    ensure_files(name, &all, step)
}

/// The dump stem of a library file name (`BelleBodyA-vb0=5838ad30.txt` -> `BelleBodyA`), for vertex and index
/// buffer dumps.
fn dump_stem(file: &str) -> Option<&str> {
    let l = file.to_lowercase();
    let at = l.find("-vb0=").or_else(|| l.find("-ib="))?;
    l.ends_with(".txt").then(|| &file[..at])
}

/// The files of agent `name` a load needs: for each dump part `keep` keeps, its vertex and index buffer dumps and
/// those of its colour, light, material and normal maps `texture(stem, slot)` asks for (slot 0 colour, then light,
/// material, normal: false when the mod brings its own), and the face's colour map with `face`.
pub fn files_for(name: &str, keep: &dyn Fn(&str) -> bool, texture: &dyn Fn(&str, usize) -> bool, face: bool) -> Vec<String> {
    let Some(agent) = index().agents.get(name) else { return Vec::new() };
    let has = |f: &str| agent.files.iter().any(|(g, _)| g.eq_ignore_ascii_case(f));
    let mut out: Vec<String> = Vec::new();
    for (f, _) in &agent.files {
        let Some(stem) = dump_stem(f) else { continue };
        if !f.to_lowercase().contains("-vb0=") || !keep(stem) {
            continue;
        }
        // a part shows only when its index buffer dump is there too (mesh::dump_files)
        let prefix = format!("{}-ib=", stem.to_lowercase());
        let Some((ib, _)) = agent.files.iter().find(|(g, _)| g.to_lowercase().starts_with(&prefix) && g.to_lowercase().ends_with(".txt")) else { continue };
        out.push(f.clone());
        out.push(ib.clone());
        for (k, slot) in ["Diffuse", "LightMap", "MaterialMap", "NormalMap"].iter().enumerate() {
            let t = format!("{stem}{slot}.dds");
            if texture(stem, k) && has(&t) {
                out.push(t);
            }
        }
    }
    if face && let Some(f) = face_file(name) {
        out.push(f);
    }
    out.sort();
    out.dedup();
    out
}

/// The original's face colour map: the first file (in the order a folder lists them) named like one, as
/// mesh::load_text picks it from a full download.
pub fn face_file(name: &str) -> Option<String> {
    let agent = index().agents.get(name)?;
    let mut files: Vec<&String> = agent.files.iter().map(|(f, _)| f).filter(|f| wanted(f)).collect();
    files.sort();
    files.into_iter().find(|f| {
        let l = f.to_lowercase();
        l.ends_with(".dds") && l.contains("face") && l.contains("diffuse")
    }).cloned()
}

/// One HTTP agent for every download: its connections (and their TLS sessions) are kept and reused.
fn http() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| ureq::Agent::config_builder().max_idle_connections_per_host(8).build().new_agent())
}

/// At most one download per agent at a time: a second load of the same agent waits for the first's files.
fn agent_lock(name: &str) -> std::sync::Arc<std::sync::Mutex<()>> {
    static L: OnceLock<std::sync::Mutex<HashMap<String, std::sync::Arc<std::sync::Mutex<()>>>>> = OnceLock::new();
    L.get_or_init(Default::default).lock().unwrap().entry(name.to_string()).or_default().clone()
}

/// The agent's folder in the cache, with `files` (library file names) fetched first when they are not there.
/// Files whose bytes are the same (BodyA and BodyB dump one vertex buffer) are fetched once and copied.
pub fn ensure_files(name: &str, files: &[String], step: &dyn Fn(&str)) -> Result<PathBuf, String> {
    let ix = index();
    let agent = ix.agents.get(name).ok_or_else(|| format!("{name} is not in the character list"))?;
    let dir = cache_dir().join("agents").join(name);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    crate::cachetrim::touch(&dir);
    // other agents' files go if the folder is over its budget (this one was just marked used, so it stays)
    crate::cachetrim::trim_soon("agents");
    let lock = agent_lock(name);
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    let size_of = |f: &str| agent.files.iter().find(|(g, _)| g == f).map(|(_, s)| *s);
    let have = |f: &str, size: u64| std::fs::metadata(dir.join(f)).map(|m| m.len()).ok() == Some(size);
    let missing: Vec<(&str, u64)> = files.iter().filter_map(|f| size_of(f).map(|s| (f.as_str(), s))).filter(|(f, s)| !have(f, *s)).collect();
    // the same vertex buffer (its hash in the name) at the same size: one download, the rest copied from it
    let vb_key = |f: &str, s: u64| f.to_lowercase().rsplit_once("-vb0=").map(|(_, h)| (h.to_string(), s));
    let mut todo: Vec<(&str, u64)> = Vec::new();
    let mut copies: Vec<(&str, &str)> = Vec::new();
    for &(f, s) in &missing {
        let key = vb_key(f, s);
        let twin = key.as_ref().and_then(|k| {
            // one already in the cache, else one about to be fetched
            agent.files.iter().find(|(g, gs)| g != f && vb_key(g, *gs).as_ref() == Some(k) && have(g, *gs)).map(|(g, _)| g.as_str()).or_else(|| todo.iter().find(|(g, gs)| vb_key(g, *gs).as_ref() == Some(k)).map(|(g, _)| *g))
        });
        match twin {
            Some(t) => copies.push((t, f)),
            None => todo.push((f, s)),
        }
    }
    let total: u64 = todo.iter().map(|(_, s)| s).sum();
    // several files at once: one at a time spends most of its time waiting on each request
    let done = std::sync::atomic::AtomicU64::new(0);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let workers = todo.len().min(8);
    let running = std::sync::atomic::AtomicUsize::new(workers);
    let one = |file: &str, size: u64| fetch(name, &dir, file, size, &|n| { done.fetch_add(n, std::sync::atomic::Ordering::Relaxed); });
    std::thread::scope(|sc| {
        for _ in 0..workers {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((file, size)) = todo.get(i) else { break };
                    if failed.lock().unwrap().is_some() {
                        break;
                    }
                    if let Err(e) = one(file, *size) {
                        failed.lock().unwrap().get_or_insert(e);
                        break;
                    }
                }
                running.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
            });
        }
        // the progress line comes from here: `step` stays on this thread
        while running.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            if total > 0 {
                let d = done.load(std::sync::atomic::Ordering::Relaxed);
                step(&format!("Getting {name}'s original model (once) · {}% · {} of {} MB", (d * 100 / total).min(99), d >> 20, (total >> 20).max(1)));
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });
    if let Some(e) = failed.into_inner().unwrap() {
        return Err(e);
    }
    for (from, to) in copies {
        let part = dir.join(format!("{to}.part"));
        std::fs::copy(dir.join(from), &part).and_then(|_| std::fs::rename(&part, dir.join(to))).map_err(|e| format!("{to}: {e}"))?;
    }
    Ok(dir)
}

/// Downloads one of an agent's files from the asset repo into `dir` (`got_bytes` hears of each piece it reads).
fn fetch(name: &str, dir: &std::path::Path, file: &str, size: u64, got_bytes: &dyn Fn(u64)) -> Result<(), String> {
    let ix = index();
    let url = format!("https://raw.githubusercontent.com/{}/{}/{}{}/{}", ix.repo, ix.branch, ix.folder, name, file.replace(' ', "%20"));
    let res = http().get(&url).header("User-Agent", "Huss").call().map_err(|e| format!("Could not get {name}'s original model ({e}). Check the internet connection."))?;
    let mut body = res.into_body().into_reader();
    let part = dir.join(format!("{file}.part"));
    let mut out = std::io::BufWriter::new(std::fs::File::create(&part).map_err(|e| e.to_string())?);
    let mut buf = vec![0u8; 1 << 16];
    let mut got = 0u64;
    loop {
        let n = body.read(&mut buf).map_err(|e| format!("{file}: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        got_bytes(n as u64);
    }
    out.flush().map_err(|e| e.to_string())?;
    drop(out);
    if got != size {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{file} came in cut short. Try again."));
    }
    std::fs::rename(&part, dir.join(file)).map_err(|e| e.to_string())
}

/// One of an agent's files (`file` as the repo names it, matched without case), fetched once if it is not in the
/// cache yet; None when the repo has no such file or it could not be fetched.
pub fn ensure_file(name: &str, file: &str) -> Option<PathBuf> {
    let agent = index().agents.get(name)?;
    let (f, size) = agent.files.iter().find(|(f, _)| f.eq_ignore_ascii_case(file))?;
    let dir = cache_dir().join("agents").join(name);
    let path = dir.join(f);
    if std::fs::metadata(&path).map(|m| m.len()).ok() == Some(*size) {
        return Some(path);
    }
    if std::env::var_os("HUSS_OFFLINE").is_some() {
        return None;
    }
    std::fs::create_dir_all(&dir).ok()?;
    fetch(name, &dir, f, *size, &|_| {}).ok()?;
    Some(path)
}

/// True when the agent's files are already in the cache.
pub fn is_cached(name: &str) -> bool {
    let Some(agent) = index().agents.get(name) else { return false };
    let dir = cache_dir().join("agents").join(name);
    agent.files.iter().filter(|(f, _)| wanted(f)).all(|(f, size)| std::fs::metadata(dir.join(f)).map(|m| m.len()).ok() == Some(*size))
}

/// The folder of an agent's dump, as a path to open (for tests and the still example).
pub fn agent_dir(name: &str) -> PathBuf {
    cache_dir().join("agents").join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_reads_and_matches_belle() {
        let ix = index();
        assert!(ix.agents.len() > 80);
        // Belle's body, hair and legs index buffers
        let (name, a) = match_agent(&["c2b4ce3a".into(), "aa9ffb85".into(), "e6afd8d1".into()]).unwrap();
        assert_eq!(name, "Belle");
        assert_eq!(a.part_of("c2b4ce3a", Some(31275)), Some(PartKey { component: "Body".into(), letter: "B".into() }));
        assert_eq!(a.part_of("C2B4CE3A", None), Some(PartKey { component: "Body".into(), letter: "A".into() }));
        assert_eq!(a.part_of("c2b4ce3a", Some(7)), None);
        assert!(match_agent(&["deadbeef".into()]).is_none());
    }

    #[test]
    fn one_small_parts_vertex_buffers_alone_name_nobody() {
        // an older Eldreda brow's blend and draw buffers are also a Belle Brilliance earring's: two hashes, but of one
        // part and no index buffer, so they do not make an Eldreda mod a Belle one (the mod's names decide)
        assert!(match_agent(&["611f1c52".into(), "e2c8decf".into(), "deeb209c".into()]).is_none());
        // the same pick every time (the index is walked in name order)
        let first = match_agent(&["ac8e9ee3".into(), "8b067f99".into()]).map(|x| x.0);
        for _ in 0..20 {
            assert_eq!(match_agent(&["ac8e9ee3".into(), "8b067f99".into()]).map(|x| x.0), first);
        }
    }

    #[test]
    fn a_tie_goes_to_the_agent_over_its_outfit() {
        // Yixuan's hair and face index buffers, which her Trails of Ink outfit shares (and has fewer hashes in all)
        let (name, _) = match_agent(&["ac8e9ee3".into(), "8b067f99".into()]).unwrap();
        assert_eq!(name, "Yixuan");
        // the outfit's own body still says the outfit
        let (name, _) = match_agent(&["ac8e9ee3".into(), "8b067f99".into(), "95de0d39".into()]).unwrap();
        assert_eq!(name, "YixuanTrailsOfInk");
    }

    #[test]
    fn fetches_only_what_a_load_needs() {
        assert_eq!(dump_stem("BelleBodyA-vb0=5838ad30.txt"), Some("BelleBodyA"));
        assert_eq!(dump_stem("BelleBodyADiffuse.dds"), None);
        // Belle's hair only, the mod bringing its colour map: the hair's dumps and its other maps, and the face
        let got = files_for("Belle", &|s| s == "BelleHairA", &|_, k| k != 0, true);
        assert!(got.iter().any(|f| f.starts_with("BelleHairA-vb0=")) && got.iter().any(|f| f.starts_with("BelleHairA-ib=")));
        assert!(got.contains(&"BelleHairALightMap.dds".to_string()) && !got.contains(&"BelleHairADiffuse.dds".to_string()));
        assert!(!got.iter().any(|f| f.starts_with("BelleBody")));
        assert_eq!(face_file("Belle").as_deref(), Some("BelleFaceADiffuse.dds"));
        assert!(got.contains(&"BelleFaceADiffuse.dds".to_string()));
        // everything kept: every wanted file but the ones the mod brings
        let all = files_for("Belle", &|_| true, &|_, _| true, true);
        let wanted_n = index().agents["Belle"].files.iter().filter(|(f, _)| wanted(f)).count();
        assert!(all.len() <= wanted_n && all.len() + 4 >= wanted_n, "{} of {wanted_n}", all.len());
    }
}
