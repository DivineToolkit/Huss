//! The replay loader: runs the real XXMI on a mod in a hidden helper (huss-replay) that replays the game's draws for
//! the character, and reads back what XXMI drew. See table (what the game draws), xxmi (where XXMI comes from and the
//! sandbox), helper (the warm helper process), keys (toggles and the presses for a look), capture (the model).
//!
//! When it cannot (no table for the agent, no XXMI, the helper fails or times out, XXMI draws nothing of the mod), the
//! caller falls back to the ini reader (`mesh`). Which path ran is written to `<replay>\replay.log` and stderr.
//! `HUSS_ZZZ_REPLAY=0` turns it off.

pub mod builtin;
pub mod capture;
pub mod gamefiles;
pub mod helper;
pub mod keys;
pub mod pose;
pub mod prefab;
pub mod table;
pub mod xxmi;

use crate::source::Source;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use table::Table;

/// Whether the replay is tried at all.
pub fn enabled() -> bool {
    cfg!(windows) && std::env::var("HUSS_ZZZ_REPLAY").map_or(true, |v| v != "0")
}

/// Writes a line to the replay log (and stderr).
pub(crate) fn note(s: &str) {
    eprintln!("[zzz replay] {s}");
    let p = table::replay_dir().join("replay.log");
    let _ = std::fs::create_dir_all(table::replay_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        use std::io::Write;
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{t} {s}");
    }
}

fn hash64(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for p in parts {
        for &b in *p {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
        h = (h ^ 0xff).wrapping_mul(0x100000001b3);
    }
    h
}

fn disabled(rel: &str) -> bool {
    rel.split('/').any(|c| c.to_lowercase().starts_with("disabled"))
}

/// One model of an opened mod, ready to replay.
pub struct Mod {
    name: String,
    key: String,
    dir: PathBuf,
    exclude: Vec<String>,
    inis: Vec<keys::ModIni>,
    pub toggles: Vec<keys::KeyToggle>,
    agent: String,
    table_dir: PathBuf,
    table: Table,
    scene: PathBuf,
    scene_draws: Vec<usize>,
    scene_textures: Vec<String>,
    names: HashMap<(u32, u32), String>,
}

/// The folder XXMI loads the mod from: the mod's own, or (an archive) its files unpacked once into the cache.
fn mod_dir(root: &Path, source: &Source) -> Result<PathBuf, String> {
    if root.is_dir() {
        return Ok(root.to_path_buf());
    }
    if root.extension().is_some_and(|e| e.eq_ignore_ascii_case("ini")) {
        return root.parent().map(Path::to_path_buf).ok_or_else(|| "no folder".into());
    }
    let m = std::fs::metadata(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let key = hash64(&[root.to_string_lossy().as_bytes(), &m.len().to_le_bytes(), format!("{:?}", m.modified().ok()).as_bytes()]);
    let dir = table::replay_dir().join("mods").join(format!("{key:016x}"));
    let done = dir.join(".huss-unpacked");
    if done.exists() {
        return Ok(dir);
    }
    let _ = std::fs::remove_dir_all(&dir);
    for f in source.files() {
        let Some(safe) = crate::source::normalize(f) else { continue };
        let to = dir.join(safe.replace('/', "\\"));
        if let Some(p) = to.parent() {
            std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        let bytes = source.read(f).map_err(|e| format!("{f}: {e}"))?;
        std::fs::write(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    std::fs::write(&done, b"").map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Names for `exclude_recursive` that leave out each of `unwanted` and none of `wanted`: its file name when no wanted
/// ini shares it, else the nearest folder of it that holds no wanted ini.
fn exclusions(unwanted: &[String], wanted: &[String]) -> Result<Vec<String>, String> {
    let low = |s: &str| s.to_lowercase();
    let wanted_parts: HashSet<String> = wanted.iter().flat_map(|w| w.split('/').map(low).collect::<Vec<_>>()).collect();
    let mut out: Vec<String> = Vec::new();
    for u in unwanted {
        let parts: Vec<&str> = u.split('/').collect();
        let pick = parts.iter().rev().find(|p| !wanted_parts.contains(&low(p))).map(|p| p.to_string());
        match pick {
            Some(p) => {
                if !out.iter().any(|o| low(o) == low(&p)) {
                    out.push(p);
                }
            }
            None => return Err(format!("cannot leave out {u} alone")),
        }
    }
    Ok(out)
}

impl Mod {
    /// Gets model `want` (its inis, relative to the source) of the mod at `root` ready: the agent's draw table (built
    /// once), the mod's toggles and the scene. `unwanted`: the source's inis that are not this model's.
    pub fn prepare(root: &Path, source: &Source, want: &[String], unwanted: &[String], hint: Option<&str>, name: &str, step: &dyn Fn(&str)) -> Result<Mod, String> {
        if let Some(d) = want.iter().find(|w| disabled(w)) {
            return Err(format!("{d} is switched off (DISABLED), so XXMI would not load it"));
        }
        // what XXMI loads: every ini of the folder but the other models' and the switched-off ones
        let all: Vec<String> = source.files().iter().filter(|f| f.to_lowercase().ends_with(".ini") && !f.to_lowercase().ends_with("desktop.ini") && !disabled(f)).cloned().collect();
        let unwanted: Vec<String> = unwanted.iter().filter(|u| !want.contains(u) && all.contains(u)).cloned().collect();
        let loaded: Vec<String> = all.iter().filter(|f| !unwanted.contains(f)).cloned().collect();
        let exclude = exclusions(&unwanted, &loaded)?;
        let mut texts: Vec<(String, String)> = Vec::new();
        for f in &loaded {
            let bytes = source.read(f).map_err(|e| format!("{f}: {e}"))?;
            texts.push((f.clone(), String::from_utf8_lossy(&bytes).into_owned()));
        }
        // the agent: the model's own inis say, else the mod's names
        let agent = want
            .iter()
            .filter_map(|w| texts.iter().find(|t| &t.0 == w))
            .find_map(|(rel, text)| crate::mesh::ini_agent(text, rel))
            .or_else(|| hint.map(str::to_string))
            .ok_or("Huss cannot tell which agent the mod is for")?;
        if !table::can_build(&agent) && Table::load(&table::table_dir(&agent)).is_none() {
            return Err(format!("no draw table for {agent} (the game is not where Huss can read it)"));
        }
        let table_dir = table::ensure(&agent, step)?;
        let table = Table::load(&table_dir).ok_or("draw table unreadable")?;
        // the game hashes the mod overrides
        let mod_hashes: HashSet<String> = texts
            .iter()
            .flat_map(|(_, t)| t.lines().filter_map(|l| l.trim().strip_prefix("hash").or_else(|| l.trim().strip_prefix("Hash")).and_then(|r| r.trim_start().strip_prefix('='))).map(|h| h.trim().to_lowercase()).collect::<Vec<_>>())
            .collect();
        let hits = |c: &table::Comp| c.hash.all().filter(|h| mod_hashes.contains(*h)).count();
        if !table.comps.iter().any(|c| hits(c) > 0) {
            return Err(format!("none of the mod's hashes are {agent}'s in this game version"));
        }
        // each renderer's mesh copy: the one the mod's hashes name most, else the one the game binds with no mod; an
        // optional renderer (outfit part, extra weapon) only when the mod hooks it; the game's renderer order kept
        let mut best: HashMap<&str, ((usize, bool), usize)> = HashMap::new();
        for (i, c) in table.comps.iter().enumerate() {
            let k = (hits(c), c.default);
            match best.get(c.group.as_str()) {
                Some((bk, _)) if *bk >= k => {}
                _ => {
                    best.insert(c.group.as_str(), (k, i));
                }
            }
        }
        // an optional renderer (an alternative outfit) only when the mod draws over its index buffer, or retextures it
        // while drawing over none of the base renderers: a hook on one of its vertex buffers alone detects that outfit
        // (`$skin = 2` to hide the mod's hair under it), and a retexture of it next to a base mesh replacement is for
        // players wearing it; the game never draws the outfit and the base renderers together
        let drawn = drawn_over(&texts);
        let base_drawn = table.comps.iter().any(|c| !c.optional && drawn.contains(&c.hash.ib));
        let mut picked: Vec<usize> = best
            .values()
            .filter(|(_, i)| {
                let c = &table.comps[*i];
                !c.optional || drawn.contains(&c.hash.ib) || (!base_drawn && mod_hashes.contains(&c.hash.ib))
            })
            .map(|(_, i)| *i)
            .collect();
        picked.sort();
        // an outfit part's pictures are read when a mod first draws it
        let lacking: Vec<String> = table
            .draws
            .iter()
            .filter(|d| picked.iter().any(|&i| table.comps[i].name == d.comp))
            .flat_map(|d| d.slots.values())
            .filter(|n| table.textures.get(*n).is_some_and(|t| t.png.is_none()))
            .cloned()
            .collect();
        let table = if lacking.is_empty() {
            table
        } else {
            table::ensure_textures(&agent, &table_dir, &lacking, step)?;
            Table::load(&table_dir).ok_or("draw table unreadable")?
        };
        let (scene, scene_draws, scene_textures) = write_scene(&table, &table_dir, &picked, &mod_hashes)?;
        let inis: Vec<keys::ModIni> = texts.iter().map(|(rel, text)| keys::ModIni::new(rel, text)).collect();
        let toggles = keys::toggles(&inis);
        let names = capture::object_names(&inis);
        let helper = helper::exe().map(|p| format!("{:?}", std::fs::metadata(&p).and_then(|m| m.modified()).ok())).unwrap_or_default();
        let key = {
            let mut parts: Vec<&[u8]> = vec![root.as_os_str().as_encoded_bytes(), agent.as_bytes(), helper.as_bytes(), scene.as_os_str().as_encoded_bytes()];
            for (r, t) in &texts {
                parts.push(r.as_bytes());
                parts.push(t.as_bytes());
            }
            let ex = exclude.join("|");
            parts.push(ex.as_bytes());
            format!("{:016x}", hash64(&parts))
        };
        let dir = mod_dir(root, source)?;
        Ok(Mod { name: name.to_string(), key, dir, exclude, inis, toggles, agent, table_dir, table, scene, scene_draws, scene_textures, names })
    }

    /// The model with `look` (toggle var -> value; see `toggles`), from the cache when this look was replayed before.
    pub fn load(&self, look: &HashMap<String, f64>, step: Option<Box<dyn Fn(&str) + Send>>) -> Result<crate::mesh::Loaded, String> {
        let t0 = Instant::now();
        let (presses, missed) = keys::presses_for(&self.inis, &self.toggles, look);
        if !missed.is_empty() {
            note(&format!("{}: could not reach {} by its keys", self.name, missed.join(", ")));
        }
        let flat: Vec<u8> = presses.iter().flat_map(|p| p.iter().copied().chain([0])).collect();
        let results = table::replay_dir().join("results").join(&self.key);
        let out = results.join(format!("{:016x}", hash64(&[&flat])));
        let say = |s: &str| {
            if let Some(f) = &step {
                f(s)
            }
        };
        let mut how = "cached";
        let (mut t_open, mut t_keys, mut t_cap) = (0, 0, 0);
        if !out.join("capture.json").is_file() {
            how = "replayed";
            let exe = helper::exe().ok_or("the replay helper (huss-replay.exe) is not next to Huss")?;
            let sandbox = xxmi::sandbox(&exe, &say)?;
            say("Running the mod in XXMI");
            let tmp = results.join("capture.tmp");
            helper::with(&sandbox, |s| {
                let same_mod = s.open_mod().is_some_and(|o| o.0 == self.key);
                let same_look = s.open_mod().is_some_and(|o| o.0 == self.key && o.1 == presses);
                if !same_look {
                    if !same_mod {
                        s.set_open(None);
                        xxmi::install_mod(&sandbox, &self.dir, &self.exclude)?;
                    }
                    let t = Instant::now();
                    s.call(serde_json::json!({ "op": "open", "scene": self.scene, "reload": true }), Duration::from_secs(240))?;
                    t_open = t.elapsed().as_millis();
                    s.set_open(Some((self.key.clone(), Vec::new())));
                    if !presses.is_empty() {
                        let t = Instant::now();
                        s.call(serde_json::json!({ "op": "keys", "presses": presses }), Duration::from_secs(60))?;
                        t_keys = t.elapsed().as_millis();
                        s.set_open(Some((self.key.clone(), presses.clone())));
                    }
                }
                let t = Instant::now();
                s.call(serde_json::json!({ "op": "capture", "out": tmp, "tex_dir": results.join("tex") }), Duration::from_secs(180))?;
                t_cap = t.elapsed().as_millis();
                Ok(())
            })?;
            let _ = std::fs::remove_dir_all(&out);
            std::fs::rename(&tmp, &out).map_err(|e| format!("{}: {e}", out.display()))?;
        }
        let t = Instant::now();
        let inp = capture::Inputs { table: &self.table, table_dir: &self.table_dir, scene_draws: &self.scene_draws, scene_textures: &self.scene_textures, names: &self.names, agent: &self.agent };
        let got = capture::build(&out, &inp, &self.name, step);
        if got.is_err() {
            // a capture that does not make a model is not kept
            let _ = std::fs::remove_dir_all(&out);
        }
        let l = got?;
        note(&format!(
            "{} ({}): {how}, {} presses; open {t_open} ms, keys {t_keys} ms, capture {t_cap} ms, model {} ms; total {} ms; {} parts",
            self.name,
            self.agent,
            presses.len(),
            t.elapsed().as_millis(),
            t0.elapsed().as_millis(),
            l.model.parts.len()
        ));
        Ok(l)
    }
}

/// The helper's scene for these comps of the table: returns its file, and the table draw and texture of each of its
/// draws and textures. A texture is made at the game's half quality when the mod names only that hash of it.
/// The hashes of the sections that draw over what the game hashes (skip it, swap its index buffer or draw their own).
fn drawn_over(texts: &[(String, String)]) -> HashSet<String> {
    let mut out = HashSet::new();
    for (_, text) in texts {
        let (mut hash, mut draws) = (None::<String>, false);
        let mut flush = |hash: &mut Option<String>, draws: &mut bool| {
            if let (Some(h), true) = (hash.take(), *draws) {
                out.insert(h);
            }
            *draws = false;
        };
        for l in text.lines() {
            let l = l.trim().to_lowercase();
            if l.starts_with('[') {
                flush(&mut hash, &mut draws);
            } else if let Some(h) = l.strip_prefix("hash").and_then(|r| r.trim_start().strip_prefix('=')) {
                hash = Some(h.trim().to_string());
            } else if let Some((k, v)) = l.split_once('=') {
                let (k, v) = (k.trim(), v.trim());
                draws |= k == "ib" || k == "handling" && v == "skip" || k.starts_with("drawindexed") || k == "draw";
            }
        }
        flush(&mut hash, &mut draws);
    }
    out
}

fn write_scene(table: &Table, dir: &Path, comps: &[usize], mod_hashes: &HashSet<String>) -> Result<(PathBuf, Vec<usize>, Vec<String>), String> {
    let idx: HashMap<&str, usize> = comps.iter().enumerate().map(|(n, &i)| (table.comps[i].name.as_str(), n)).collect();
    let draws: Vec<usize> = (0..table.draws.len()).filter(|&i| idx.contains_key(table.draws[i].comp.as_str())).collect();
    let mut texn: Vec<String> = draws.iter().flat_map(|&i| table.draws[i].slots.values().cloned()).collect();
    texn.sort();
    texn.dedup();
    let tix: HashMap<&str, usize> = texn.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
    let uv0 = |c: &table::Comp| {
        c.layout.iter().find(|l| l.0 == "TEXCOORD0").or_else(|| c.layout.iter().find(|l| l.0.starts_with("TEXCOORD"))).map_or((0, false), |l| (l.1, l.2 == "f16"))
    };
    let p = |c: &str, k: &str| Table::bin(dir, c, k).to_string_lossy().into_owned();
    // the game's skin pass per comp (its skinning shader, palette, blendshape pass), in the pose replayed
    let skin = pose::scene_skin(table, dir, comps, &pose::chosen(&table.agent));
    let sc = serde_json::json!({
        "comps": comps.iter().zip(&skin).map(|(&i, sk)| {
            let c = &table.comps[i];
            let mut v = serde_json::json!({ "name": c.name, "pos": p(&c.name, "pos"), "dynamic": c.dynamic, "tex": p(&c.name, "tex"), "tex_stride": c.tex_stride,
                "blend": p(&c.name, "blend"), "blend_stride": c.blend_stride, "ib": p(&c.name, "ib"), "ib32": c.ib32, "uv0": uv0(c) });
            for (k, x) in sk.as_object().into_iter().flatten() {
                v[k] = x.clone();
            }
            v
        }).collect::<Vec<_>>(),
        "draws": draws.iter().map(|&i| {
            let d = &table.draws[i];
            serde_json::json!({ "comp": idx[d.comp.as_str()], "first": d.first, "count": d.count, "color": d.family.is_some(),
                "slots": d.slots.iter().map(|(s, n)| (*s, tix[n.as_str()])).collect::<Vec<_>>(),
                "vs": d.vs.as_deref().map(gamefiles::shader_file), "ps": d.ps.as_deref().map(gamefiles::shader_file) })
        }).collect::<Vec<_>>(),
        "textures": texn.iter().map(|n| {
            let t = &table.textures[n];
            let half = t.hash_half.as_ref().is_some_and(|h| mod_hashes.contains(h)) && !t.hash.as_ref().is_some_and(|h| mod_hashes.contains(h));
            t.scene_json(n, dir, half)
        }).collect::<Vec<_>>(),
    });
    let text = serde_json::to_vec(&sc).map_err(|e| e.to_string())?;
    let name = format!("{}-{:016x}.json", table.agent, hash64(&[&text]));
    let scenes = table::replay_dir().join("scenes");
    std::fs::create_dir_all(&scenes).map_err(|e| format!("{}: {e}", scenes.display()))?;
    let path = scenes.join(name);
    if !path.is_file() {
        std::fs::write(&path, &text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok((path, draws, texn))
}

/// Starts the helper ahead of the first mod, in the background (when the sandbox is already set up).
pub fn warm() {
    if !enabled() {
        return;
    }
    std::thread::spawn(|| {
        let Some(exe) = helper::exe() else { return };
        if xxmi::installed().is_none() && !table::replay_dir().join("xxmi-download").join("ZZMI").is_dir() {
            return;
        }
        if let Ok(sb) = xxmi::sandbox(&exe, &|_| {}) {
            helper::warm(&sb);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawn_over_needs_a_draw_not_a_retexture() {
        let ini = "[TextureOverrideBody]\nhash = 31c1e79c\nhandling = skip\n[TextureOverrideSkin]\nhash = 8e773566\nrun = CommandList\\ZZMI\\SetTextures\n[TextureOverrideHair]\nhash = 72b8995f\nib = ResourceHairIB\n";
        let d = drawn_over(&[("a.ini".to_string(), ini.to_string())]);
        assert!(d.contains("31c1e79c") && d.contains("72b8995f") && !d.contains("8e773566"));
    }

    #[test]
    fn exclusions_leave_out_only_the_other_models() {
        let wanted = vec!["Mod/Hair/mod.ini".to_string(), "Mod/Body.ini".to_string()];
        let unwanted = vec!["Mod/Hair2/mod.ini".to_string(), "Mod/Other.ini".to_string()];
        assert_eq!(exclusions(&unwanted, &wanted).unwrap(), vec!["Hair2".to_string(), "Other.ini".to_string()]);
        assert!(exclusions(&["Mod/Hair/mod.ini".to_string()], &["Mod/Hair/mod.ini".to_string()]).is_err());
    }
}
