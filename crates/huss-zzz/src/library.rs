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
    for (name, a) in &index().agents {
        let ibs: Vec<&str> = a.components.iter().map(|c| c.ib.as_str()).collect();
        let mut score = 0;
        for h in a.hashes() {
            if wanted.iter().any(|w| w.eq_ignore_ascii_case(h)) {
                score += if ibs.contains(&h) { 3 } else { 1 };
            }
        }
        // ties: fewer hashes in all (the base agent over a bigger outfit), then the name, so it is stable
        if score > 0 && best.is_none_or(|(s, n, b)| score > s || (score == s && (a.hashes().count(), name.as_str()) < (b.hashes().count(), n))) {
            best = Some((score, name.as_str(), a));
        }
    }
    best.map(|(_, n, a)| (n, a))
}

/// `%LOCALAPPDATA%\SkinShot Studio\zzz`, next to Deadlock's cache.
pub fn cache_dir() -> PathBuf {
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
    let ix = index();
    let agent = ix.agents.get(name).ok_or_else(|| format!("{name} is not in the character list"))?;
    let dir = cache_dir().join("agents").join(name);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let todo: Vec<&(String, u64)> = agent.files.iter().filter(|(f, size)| wanted(f) && std::fs::metadata(dir.join(f)).map(|m| m.len()).ok() != Some(*size)).collect();
    let total: u64 = todo.iter().map(|(_, s)| s).sum();
    // several files at once: one at a time spends most of its time waiting on each request
    let done = std::sync::atomic::AtomicU64::new(0);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let running = std::sync::atomic::AtomicUsize::new(todo.len().min(6));
    let one = |file: &str, size: u64| fetch(name, &dir, file, size, &|n| { done.fetch_add(n, std::sync::atomic::Ordering::Relaxed); });
    std::thread::scope(|sc| {
        for _ in 0..todo.len().min(6) {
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
                step(&format!("Getting {name}'s original model (once) · {}%", (done.load(std::sync::atomic::Ordering::Relaxed) * 100 / total).min(99)));
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });
    if let Some(e) = failed.into_inner().unwrap() {
        return Err(e);
    }
    Ok(dir)
}

/// Downloads one of an agent's files from the asset repo into `dir` (`got_bytes` hears of each piece it reads).
fn fetch(name: &str, dir: &std::path::Path, file: &str, size: u64, got_bytes: &dyn Fn(u64)) -> Result<(), String> {
    let ix = index();
    let url = format!("https://raw.githubusercontent.com/{}/{}/{}{}/{}", ix.repo, ix.branch, ix.folder, name, file.replace(' ', "%20"));
    let res = ureq::get(&url).header("User-Agent", "Huss").call().map_err(|e| format!("Could not get {name}'s original model ({e}). Check the internet connection."))?;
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
}
