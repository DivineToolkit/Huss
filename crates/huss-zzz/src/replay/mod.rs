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
mod libs;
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
    /// The other models' inis, left out by a view of the mod (`xxmi::install_view`) when names cannot leave them out.
    hide: Vec<String>,
    inis: Vec<keys::ModIni>,
    pub toggles: Vec<keys::KeyToggle>,
    agent: String,
    table_dir: PathBuf,
    table: Table,
    scene: PathBuf,
    scene_draws: Vec<usize>,
    scene_textures: Vec<String>,
    names: HashMap<(u32, u32), String>,
    /// The game draws the mod redraws its own way (`redrawn`).
    redrawn: HashSet<(String, Option<u32>)>,
    /// The player's own copies of the shared libraries the mod calls (`libs`), linked into the sandbox with it.
    libs: Vec<PathBuf>,
    /// The libraries it calls, as it writes them, and those of them found nowhere.
    calls: Vec<String>,
    /// Those of them the mod does not bring itself (shared mods from the player's XXMI Mods folder).
    shared: Vec<String>,
    missing_libs: Vec<String>,
}

/// The folder XXMI loads the mod from: the mod's own folder, or the folder a .rar or .7z was unpacked into (both used
/// in place, linked into the sandbox), or (a .zip) the files XXMI reads unpacked into the cache: every ini, and each
/// file an ini names (`filename = ...`, shaders), unpacked the first time a model needs it.
fn mod_dir(root: &Path, source: &Source, texts: &[(String, String)]) -> Result<PathBuf, String> {
    // (a folder that only holds the mod's archive is read from the archive: XXMI gets what is in it, not the folder)
    if root.is_dir() && source.dir() == Some(root) {
        return Ok(root.to_path_buf());
    }
    if root.extension().is_some_and(|e| e.eq_ignore_ascii_case("ini")) {
        return root.parent().map(Path::to_path_buf).ok_or_else(|| "no folder".into());
    }
    if let Some(d) = source.dir() {
        return Ok(d.to_path_buf());
    }
    let m = std::fs::metadata(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let key = hash64(&[root.to_string_lossy().as_bytes(), &m.len().to_le_bytes(), format!("{:?}", m.modified().ok()).as_bytes()]);
    let dir = table::replay_dir().join("mods").join(format!("{key:016x}"));
    let _ = std::fs::create_dir_all(&dir);
    crate::cachetrim::touch(&dir);
    let mut want: Vec<String> = source.files().iter().filter(|f| f.to_lowercase().ends_with(".ini")).cloned().collect();
    for f in named_files(source, texts) {
        if !want.contains(&f) {
            want.push(f);
        }
    }
    let todo: Vec<(String, PathBuf)> = want
        .into_iter()
        .filter_map(|f| {
            let safe = crate::source::normalize(&f)?;
            let to = dir.join(safe.replace('/', "\\"));
            let size = source.size(&f).ok();
            (std::fs::metadata(&to).ok().map(|m| m.len()) != size).then_some((f, to))
        })
        .collect();
    if todo.is_empty() {
        return Ok(dir);
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let err: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    std::thread::scope(|sc| {
        for _ in 0..todo.len().min(4) {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((f, to)) = todo.get(i) else { break };
                    let r = (|| {
                        if let Some(p) = to.parent() {
                            std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
                        }
                        let bytes = source.read(f).map_err(|e| format!("{f}: {e}"))?;
                        // written whole, then named: a file cut short is never taken for done (named after the whole
                        // file name: Hand.ib and Hand.hlsl are unpacked side by side)
                        let mut tmp = to.clone().into_os_string();
                        tmp.push(".huss-part");
                        let tmp = PathBuf::from(tmp);
                        std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
                        std::fs::rename(&tmp, to).map_err(|e| format!("{}: {e}", to.display()))
                    })();
                    if let Err(e) = r {
                        err.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(e);
                    }
                }
            });
        }
    });
    match err.into_inner().unwrap_or_else(|e| e.into_inner()) {
        Some(e) => Err(e),
        None => Ok(dir),
    }
}

/// The files of `source` the inis name: any `key = value` whose value, taken from the ini's folder (or the mod's
/// root), is a file of the mod (resources' `filename`, custom shaders' `vs`/`ps`, includes).
fn named_files(source: &Source, texts: &[(String, String)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (rel, text) in texts {
        let dir = crate::source::parent(rel);
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with(';') {
                continue;
            }
            let Some((_, v)) = line.split_once('=') else { continue };
            let v = v.trim().trim_matches('"').trim();
            if v.is_empty() || !v.contains('.') || v.len() > 400 {
                continue;
            }
            let v = v.replace('\\', "/");
            let found = source.find(&crate::source::join(dir, &v)).or_else(|| source.find(&v)).map(str::to_string);
            if let Some(f) = found
                && !out.contains(&f)
            {
                out.push(f);
            }
        }
    }
    out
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
        let mut t0 = Instant::now();
        let mut unwanted: Vec<String> = unwanted.iter().filter(|u| !want.contains(u) && all.contains(u)).cloned().collect();
        let read = |f: &String| source.read(f).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("{f}: {e}"));
        // a shared library the mod brings along (RabbitFX in its archive) is loaded with it, as in the game
        let kept: Vec<(String, String)> = all.iter().filter(|f| !unwanted.contains(f)).map(|f| read(f).map(|t| (f.clone(), t))).collect::<Result<_, _>>()?;
        let calls = libs::referenced(&kept);
        if !calls.is_empty() {
            unwanted.retain(|u| read(u).ok().and_then(|t| crate::mesh::ini_namespace(&t)).is_none_or(|ns| !calls.contains(&ns.trim().trim_start_matches('\\').split('\\').next().unwrap_or("").to_lowercase())));
        }
        let loaded: Vec<String> = all.iter().filter(|f| !unwanted.contains(f)).cloned().collect();
        lap("prepare: inis listed", &mut t0);
        let (exclude, hide) = match exclusions(&unwanted, &loaded) {
            Ok(x) => (x, Vec::new()),
            Err(_) => (Vec::new(), unwanted.clone()),
        };
        lap("prepare: exclusions", &mut t0);
        let mut tl = Instant::now();
        let mut texts: Vec<(String, String)> = Vec::new();
        for f in &loaded {
            match kept.iter().find(|k| &k.0 == f) {
                Some(k) => texts.push(k.clone()),
                None => texts.push((f.clone(), read(f)?)),
            }
        }
        // the libraries it calls that neither it nor XXMI's own files have: the player's own copy, else none
        let (mut lib_dirs, mut missing_libs, mut call_names, mut shared) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let calls: Vec<String> = libs::referenced(&texts).into_iter().collect();
        if !calls.is_empty() {
            let own = libs::provided(&texts);
            let xxmi_dir = xxmi::installed();
            let sandbox_dir = table::replay_dir().join("xxmi");
            let core = libs::core(if sandbox_dir.join("Core").is_dir() { &sandbox_dir } else { xxmi_dir.as_deref().unwrap_or(&sandbox_dir) });
            for ns in calls.iter().filter(|n| !core.contains(*n)) {
                call_names.push(libs::written(&texts, ns));
                if own.contains(ns) {
                    continue;
                }
                shared.push(libs::written(&texts, ns));
                match xxmi_dir.as_deref().and_then(|x| libs::installed(x, ns)) {
                    Some(d) => lib_dirs.push(d),
                    None => missing_libs.push(libs::written(&texts, ns)),
                }
            }
        }
        // the agent: the model's own inis say, else the mod's names
        let mut agent = want
            .iter()
            .filter_map(|w| texts.iter().find(|t| &t.0 == w))
            .find_map(|(rel, text)| crate::mesh::ini_agent(text, rel))
            .or_else(|| hint.map(str::to_string))
            .ok_or("Huss cannot tell which agent the mod is for")?;
        if !table::can_build(&agent) && Table::load(&table::table_dir(&agent)).is_none() {
            return Err(format!("no draw table for {agent} (the game is not where Huss can read it)"));
        }
        lap("prepare: inis read", &mut tl);
        let mut table_dir = table::ensure(&agent, step)?;
        let mut table = Table::load(&table_dir).ok_or("draw table unreadable")?;
        let drawn = drawn_over(&texts);
        if let Some(a) = table::outfit_for(&agent, &table, &drawn, step) {
            note(&format!("{agent}: the mod draws over {a}'s own parts, so it is for {a}"));
            agent = a;
            table_dir = table::ensure(&agent, step)?;
            table = Table::load(&table_dir).ok_or("draw table unreadable")?;
        }
        lap("prepare: table", &mut tl);
        // the game hashes the mod overrides
        let mod_hashes: HashSet<String> = texts
            .iter()
            .flat_map(|(_, t)| t.lines().filter_map(|l| l.trim().strip_prefix("hash").or_else(|| l.trim().strip_prefix("Hash")).and_then(|r| r.trim_start().strip_prefix('='))).map(|h| h.trim().to_lowercase()).collect::<Vec<_>>())
            .collect();
        let hits = |c: &table::Comp| c.hash.all().filter(|h| mod_hashes.contains(*h)).count();
        // a mod that only swaps some of the agent's textures (`hash` = a game texture's) is the agent's too: XXMI puts
        // its pictures on the game's own draws
        let textures_hit = || {
            table.textures.values().flat_map(|t| [&t.hash, &t.hash_half]).flatten().any(|h| mod_hashes.contains(&h.to_lowercase()))
                || crate::library::index().agents.get(&agent).is_some_and(|a| a.components.iter().flat_map(|c| c.textures.iter().flat_map(|t| t.values())).any(|h| mod_hashes.contains(&h.to_lowercase())))
        };
        if !table.comps.iter().any(|c| hits(c) > 0) && !textures_hit() {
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
        let picked = one_per_mesh(&table, &picked);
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
        let redrawn = redrawn(&inis);
        let helper = helper::exe().map(|p| format!("{:?}", std::fs::metadata(&p).and_then(|m| m.modified()).ok())).unwrap_or_default();
        let key = {
            let mut parts: Vec<&[u8]> = vec![root.as_os_str().as_encoded_bytes(), agent.as_bytes(), helper.as_bytes(), scene.as_os_str().as_encoded_bytes()];
            for (r, t) in &texts {
                parts.push(r.as_bytes());
                parts.push(t.as_bytes());
            }
            let ex = format!("{}|{}", exclude.join("|"), hide.join("|"));
            parts.push(ex.as_bytes());
            let linked: String = lib_dirs.iter().map(|d: &PathBuf| d.to_string_lossy().into_owned() + "|").collect();
            parts.push(linked.as_bytes());
            format!("{:016x}", hash64(&parts))
        };
        lap("prepare: scene and toggles", &mut tl);
        let dir = mod_dir(root, source, &texts)?;
        lap("prepare: mod dir", &mut tl);
        Ok(Mod { name: name.to_string(), key, dir, exclude, hide, inis, toggles, agent, table_dir, table, scene, scene_draws, scene_textures, names, redrawn, libs: lib_dirs, calls: call_names, shared, missing_libs })
    }

    /// The model with `look` (toggle var -> value; see `toggles`), from the cache when this look was replayed before.
    pub fn load(&self, look: &HashMap<String, f64>, step: Option<Box<dyn Fn(&str) + Send>>) -> Result<crate::mesh::Loaded, String> {
        // no more looks are captured ahead while this one loads (one being captured is waited for only when this
        // look needs the helper)
        stop_ahead();
        let t0 = Instant::now();
        let (presses, missed) = keys::presses_for(&self.inis, &self.toggles, look);
        if !missed.is_empty() {
            note(&format!("{}: could not reach {} by its keys", self.name, missed.join(", ")));
        }
        let out = self.result_dir(&presses);
        // when this model was last used, for trimming the cache
        if let Some(d) = out.parent() {
            let _ = std::fs::create_dir_all(d);
            crate::cachetrim::touch(d);
        }
        let say = |s: &str| {
            if let Some(f) = &step {
                f(s)
            }
        };
        // built before from this capture: read back
        if crate::modelcache::enabled() && out.join("capture.json").is_file() {
            let t = Instant::now();
            if let Some(l) = crate::modelcache::read(&self.cache_slot(&out)) {
                note(&format!("{} ({}): kept model read, {} presses; {} ms; total {} ms", self.name, self.agent, presses.len(), t.elapsed().as_millis(), t0.elapsed().as_millis()));
                return Ok(l);
            }
        }
        let mut how = "cached";
        let (mut t_open, mut t_keys, mut t_cap) = (0, 0, 0);
        // the game's pictures and rig are read while XXMI runs the mod
        let held = std::thread::scope(|sc| -> Result<Vec<std::sync::Arc<huss_core::model::Image>>, String> {
            let ahead = sc.spawn(|| self.read_ahead());
            if !out.join("capture.json").is_file() {
                how = "replayed";
                (t_open, t_keys, t_cap) = self.replay(&presses, look, &out, true, &say)?;
            }
            let mut held = ahead.join().unwrap_or_default();
            held.extend(mod_textures(&out));
            Ok(held)
        })?;
        let t = Instant::now();
        let mut inp = capture::Inputs { table: &self.table, table_dir: &self.table_dir, scene_draws: &self.scene_draws, scene_textures: &self.scene_textures, names: &self.names, redrawn: &self.redrawn, agent: &self.agent, game_only: false };
        let mut got = capture::build(&out, &inp, &self.name, step);
        // a mod that only adds a library's effect (a glow) to the game's draws: the character as the game draws it
        let mut fx_note = None;
        // (for an effect mod, the game's draws alone stand for it only when most of the character is in them: a mod
        // that skips the body to draw it its own way, and drew nothing here, is better read from its ini)
        let most = |g: Result<crate::mesh::Loaded, String>, e: String| match g {
            Ok(l) if l.model.parts.len() * 4 < self.scene_draws.len() * 3 => Err(e),
            g => g,
        };
        if !self.calls.is_empty() && got.as_ref().err().is_some_and(|e| e.contains("drew nothing of the mod")) {
            inp.game_only = true;
            let e = got.err().unwrap_or_default();
            got = most(capture::build(&out, &inp, &self.name, None), e);
            fx_note = Some(match &self.missing_libs[..] {
                // (its own inis' namespaces are not named as if they were other mods)
                [] if self.shared.is_empty() => "This mod's effects (glow, physics or interactive parts) do not show in a still model, so the character is shown as the game draws it under them.".to_string(),
                [] => format!("This mod adds an effect through {} that Huss cannot show, so the character is shown without it.", self.shared.join(" and ")),
                m => format!(
                    "This mod's effect comes from {}, a shared mod that is not in your XXMI Mods folder, so the character is shown without it. Put {} into XXMI's Mods folder to see it.",
                    m.join(" and "),
                    if m.len() == 1 { "it" } else { "them" }
                ),
            });
        }
        drop(held);
        if got.is_err() {
            // a capture that does not make a model is not kept
            let _ = std::fs::remove_dir_all(&out);
        }
        let mut l = got?;
        if let Some(n) = fx_note {
            l.warnings.insert(0, n);
        }
        // kept on disk (in the background) for the next time this look is opened; the stamp is taken now, after the
        // build (which may have pulled the agent's rig out of the game)
        if crate::modelcache::enabled() {
            let tw = Instant::now();
            let wire = huss_core::wire::Wire::from_model(std::mem::take(&mut l.model));
            lap("model split", &mut tw.clone());
            let slot = self.cache_slot(&out);
            let (w, clips, agent, warnings, links) = (wire.clone(), l.clips.clone(), l.agent.clone(), l.warnings.clone(), l.links.clone());
            std::thread::spawn(move || {
                let t = Instant::now();
                crate::modelcache::write(&slot, &w, &clips, &agent, &warnings, &links);
                lap("model kept", &mut t.clone());
            });
            l.wire = Some(wire);
        }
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

    /// Captures, in the background, the looks one toggle away from `look` that were never replayed, so switching
    /// a toggle next only builds the model. They go on from the look the helper shows, by keys only; a load (another
    /// look, another mod) ends them, waiting for at most the one being captured.
    pub fn capture_ahead(self: &std::sync::Arc<Self>, look: &HashMap<String, f64>) {
        let run = AHEAD.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        // each toggle's next value first, then the values after it, round by round
        let others: Vec<(&keys::KeyToggle, Vec<f64>)> = self
            .toggles
            .iter()
            .map(|t| {
                let now = look.get(&t.toggle.var).copied().unwrap_or(t.toggle.start);
                let at = t.toggle.values.iter().position(|v| (v - now).abs() < 1e-9).unwrap_or(0);
                let n = t.toggle.values.len();
                (t, (1..n).map(|k| t.toggle.values[(at + k) % n]).collect())
            })
            .collect();
        let mut looks: Vec<HashMap<String, f64>> = Vec::new();
        for round in 0..others.iter().map(|o| o.1.len()).max().unwrap_or(0) {
            for (t, vals) in &others {
                if let Some(&v) = vals.get(round) {
                    let mut l = look.clone();
                    l.insert(t.toggle.var.clone(), v);
                    looks.push(l);
                }
            }
        }
        looks.truncate(AHEAD_MAX);
        if looks.is_empty() {
            return;
        }
        let m = self.clone();
        std::thread::spawn(move || {
            let t = Instant::now();
            let mut n = 0;
            for l in &looks {
                if AHEAD.load(std::sync::atomic::Ordering::SeqCst) != run {
                    break;
                }
                let (presses, missed) = keys::presses_for(&m.inis, &m.toggles, l);
                let out = m.result_dir(&presses);
                if !missed.is_empty() || out.join("capture.json").is_file() {
                    continue;
                }
                if m.replay(&presses, l, &out, false, &|_| {}).is_err() {
                    break;
                }
                n += 1;
            }
            if n > 0 {
                note(&format!("{}: {n} looks captured ahead in {} ms", m.name, t.elapsed().as_millis()));
            }
        });
    }

    /// Where the capture of the look `presses` (from the mod's start) is kept.
    fn result_dir(&self, presses: &[Vec<u8>]) -> PathBuf {
        let flat: Vec<u8> = presses.iter().flat_map(|p| p.iter().copied().chain([0])).collect();
        table::replay_dir().join("results").join(&self.key).join(format!("{:016x}", hash64(&[&flat])))
    }

    /// Where the model built from capture `out` is kept, and the stamp of what it is built from: this build of
    /// Huss, the capture, the game's table and the scene made from it, the agent's rig and files (any of them
    /// changed builds again).
    fn cache_slot(&self, out: &Path) -> crate::modelcache::Slot {
        use crate::modelcache::{build_stamp, file_stamp, tree_stamp};
        let rig = crate::gamerig::find(&self.agent).map_or_else(|| "-".to_string(), |d| tree_stamp(&d));
        let stamp = format!(
            "{}|{}|capture {}|table {}|scene {}|rig {rig}|agent {}",
            build_stamp(),
            self.agent,
            file_stamp(&out.join("capture.json")),
            file_stamp(&self.table_dir.join("table.json")),
            file_stamp(&self.scene),
            tree_stamp(&crate::library::agent_dir(&self.agent))
        );
        crate::modelcache::Slot { file: out.join("model.hwc"), pictures: out.parent().unwrap_or(out).join("pictures"), stamp }
    }

    /// Runs the mod in XXMI to the look and captures it into `out`: (open, keys, capture) ms. The helper keeps the mod
    /// open between looks: a look of the mod open goes on from the look before by its keys, with no reload.
    /// `reopen`: whether the mod may be opened afresh for it (a look captured ahead only goes on by keys).
    fn replay(&self, presses: &[Vec<u8>], look: &HashMap<String, f64>, out: &Path, reopen: bool, say: &dyn Fn(&str)) -> Result<(u128, u128, u128), String> {
        let exe = helper::exe().ok_or("the replay helper (huss-replay.exe) is not next to Huss")?;
        let sandbox = xxmi::sandbox(&exe, say)?;
        say("Running the mod in XXMI");
        let results = out.parent().ok_or("no results folder")?.to_path_buf();
        let tmp = results.join("capture.tmp");
        let (mut t_open, mut t_keys, mut t_cap) = (0, 0, 0);
        helper::with(&sandbox, |s| {
            // captured meanwhile (ahead, or by another load of this look)
            if out.join("capture.json").is_file() {
                return Ok(());
            }
            // the presses from the look the helper shows, when it shows this mod
            let more = s.open_mod().filter(|o| o.0 == self.key).and_then(|o| keys::presses_between(&self.inis, &self.toggles, &o.1, look).map(|m| (o.1.clone(), m)));
            let (done, more) = match more {
                Some(x) => x,
                None => {
                    if !reopen {
                        return Err("the helper has another look open".into());
                    }
                    if let Some(o) = s.open_mod().filter(|o| o.0 == self.key) {
                        note(&format!("{}: opened afresh, the keys cannot go on from {} presses", self.name, o.1.len()));
                    }
                    if s.open_mod().is_none_or(|o| o.0 != self.key) {
                        s.set_open(None);
                        if self.hide.is_empty() {
                            xxmi::install_mod(&sandbox, &self.dir, &self.exclude)?;
                        } else {
                            xxmi::install_view(&sandbox, &self.dir, &self.hide)?;
                        }
                        xxmi::link_libs(&sandbox, &self.libs)?;
                    }
                    let t = Instant::now();
                    let r = s.call(serde_json::json!({ "op": "open", "scene": self.scene, "reload": true }), Duration::from_secs(240))?;
                    t_open = t.elapsed().as_millis();
                    note(&format!("{}: opened in {t_open} ms, XXMI reading the mod {} ms", self.name, r["reload_ms"].as_u64().unwrap_or(0)));
                    s.set_open(Some((self.key.clone(), Vec::new())));
                    (Vec::new(), presses.to_vec())
                }
            };
            if !more.is_empty() {
                let t = Instant::now();
                // the helper's look is unknown while keys go in: a failed call leaves it to be opened afresh
                s.set_open(None);
                s.call(serde_json::json!({ "op": "keys", "presses": more }), Duration::from_secs(60))?;
                t_keys = t.elapsed().as_millis();
                let mut all = done;
                all.extend(more);
                s.set_open(Some((self.key.clone(), all)));
            }
            let t = Instant::now();
            s.call(serde_json::json!({ "op": "capture", "out": tmp, "tex_dir": results.join("tex") }), Duration::from_secs(180))?;
            t_cap = t.elapsed().as_millis();
            // named while the helper is held: the next capture into capture.tmp waits for it
            let _ = std::fs::remove_dir_all(out);
            std::fs::rename(&tmp, out).map_err(|e| format!("{}: {e}", out.display()))
        })?;
        Ok((t_open, t_keys, t_cap))
    }

    /// Reads what every look of this model needs into the caches, side by side: the game's pictures of the scene
    /// (decoded) and the agent's rig. Returns the pictures, for the load to hold while it builds.
    fn read_ahead(&self) -> Vec<std::sync::Arc<huss_core::model::Image>> {
        let mut t = Instant::now();
        let files: Vec<(PathBuf, Option<bool>)> =
            self.scene_textures.iter().filter_map(|n| self.table.textures.get(n)?.png.as_ref()).map(|p| (self.table_dir.join(p), Some(true))).collect();
        let rig = std::thread::spawn({
            let agent = self.agent.clone();
            move || {
                if let Some(d) = crate::gamerig::find(&agent) {
                    let _ = crate::gamerig::load_dir(&d);
                }
            }
        });
        let held = crate::texcache::prefetch_files(&files);
        let _ = rig.join();
        lap("read ahead (game pictures, rig)", &mut t);
        held
    }
}

/// The mod's textures a capture holds, decoded side by side into the cache.
fn mod_textures(out: &Path) -> Vec<std::sync::Arc<huss_core::model::Image>> {
    #[derive(serde::Deserialize)]
    struct T {
        file: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct C {
        textures: Vec<T>,
        tex_dir: Option<PathBuf>,
    }
    let mut t = Instant::now();
    let Some(c) = std::fs::read(out.join("capture.json")).ok().and_then(|b| serde_json::from_slice::<C>(&b).ok()) else { return Vec::new() };
    let dir = c.tex_dir.unwrap_or_else(|| out.join("tex"));
    let mut files: Vec<(PathBuf, Option<bool>)> = c.textures.iter().filter_map(|t| t.file.as_ref()).map(|f| (dir.join(f), None)).collect();
    files.sort();
    files.dedup();
    let held = crate::texcache::prefetch_files(&files);
    lap("mod textures", &mut t);
    held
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

/// `picked` (comps of `table`, in order) with one comp per mesh: two renderers of one mesh (the same index and vertex
/// buffers: an outfit's copy of another outfit's body) are alternatives the game never draws together, while XXMI
/// would run the mod on both. The agent's own renderer (not optional) is kept over an alternative outfit's; two the
/// agent draws both stay (one mesh worn twice).
fn one_per_mesh(table: &Table, picked: &[usize]) -> Vec<usize> {
    let same = |a: &table::Comp, b: &table::Comp| a.hash.ib == b.hash.ib && a.hash.position_vb == b.hash.position_vb && a.hash.texcoord_vb == b.hash.texcoord_vb && a.hash.blend_vb == b.hash.blend_vb;
    let mut keep: Vec<usize> = Vec::new();
    for &i in picked {
        let c = &table.comps[i];
        match keep.iter().position(|&k| same(&table.comps[k], c)) {
            Some(p) if table.comps[keep[p]].optional && !c.optional => keep[p] = i,
            Some(p) if !table.comps[keep[p]].optional && !c.optional => keep.push(i),
            Some(_) => {}
            None => keep.push(i),
        }
    }
    keep.sort();
    keep
}

/// The game draws a mod's sections redraw their own way, by (index buffer hash, `match_first_index` or None for any):
/// sections that skip the game's draw and draw, swap a buffer or run a list or shader in its place. A section that only
/// skips (`handling = skip` and nothing more) hides that draw: XXMI leaves it out and nothing stands in for it.
fn redrawn(inis: &[keys::ModIni]) -> HashSet<(String, Option<u32>)> {
    let mut out = HashSet::new();
    for m in inis {
        for s in m.ini.sections.iter().filter(|s| s.name.to_lowercase().starts_with("textureoverride")) {
            let (mut hash, mut first, mut skip, mut draws) = (None::<String>, None::<u32>, false, false);
            for l in &s.lines {
                let crate::ini::Line::Set(k, v) = l else { continue };
                let (k, v) = (k.trim().to_lowercase(), v.trim().to_lowercase());
                match k.as_str() {
                    "hash" => hash = Some(v),
                    "match_first_index" => first = v.parse().ok(),
                    "handling" => skip |= v == "skip",
                    _ => {
                        let vb = k.strip_prefix("vb").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
                        draws |= k.starts_with("draw") || k == "dispatch" || k == "ib" || vb || k == "run" || k.starts_with("checktextureoverride");
                    }
                }
            }
            if let (Some(h), true, true) = (hash, skip, draws) {
                out.insert((h, first));
            }
        }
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

/// The newest `capture_ahead` run: an older one stops.
static AHEAD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// At most this many looks are captured ahead after each load (each capture is some 10-30 MB on disk).
const AHEAD_MAX: usize = 8;
/// The replay cache (captures and unpacked zips) is trimmed to this when Huss starts, least recently used first
/// (`cachetrim`).
pub(crate) const BUDGET_MB: u64 = 1536;

static AHEAD_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turns on capturing looks ahead after each load (the app; off for tests and tools, which time single loads).
pub fn set_ahead(on: bool) {
    AHEAD_ON.store(on, std::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn ahead_on() -> bool {
    AHEAD_ON.load(std::sync::atomic::Ordering::SeqCst)
}

/// Stops looks being captured ahead (another skin opened).
pub fn stop_ahead() {
    AHEAD.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

static WARMING: std::sync::Mutex<Option<std::thread::JoinHandle<()>>> = std::sync::Mutex::new(None);

/// Waits for `warm` to finish (tests and timing).
pub fn wait_warm() {
    if let Some(h) = WARMING.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = h.join();
    }
}

/// Profiling lap, printed when HUSS_REPLAY_PROFILE is set.
pub fn lap(what: &str, t: &mut Instant) {
    if std::env::var_os("HUSS_REPLAY_PROFILE").is_some() {
        prof(&format!("{what}: {} ms", t.elapsed().as_millis()));
    }
    *t = Instant::now();
}

/// A profiling line (HUSS_REPLAY_PROFILE set): appended to the file it names when it names one (a path), else
/// printed. Each line says how long after the first one it came.
pub fn prof(line: &str) {
    let Some(v) = std::env::var_os("HUSS_REPLAY_PROFILE") else { return };
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let line = format!("[prof] {line} (at {} ms)", START.get_or_init(Instant::now).elapsed().as_millis());
    if v.to_string_lossy().contains(['/', '\\']) {
        use std::io::Write;
        // opened once and kept open: opening a file per line cost tens of ms each (the virus scanner looks at it)
        static FILE: std::sync::Mutex<Option<std::fs::File>> = std::sync::Mutex::new(None);
        let mut f = FILE.lock().unwrap_or_else(|e| e.into_inner());
        if f.is_none() {
            *f = std::fs::OpenOptions::new().create(true).append(true).open(std::path::PathBuf::from(&v)).ok();
        }
        if let Some(f) = f.as_mut() {
            let _ = writeln!(f, "{line}");
        }
    } else {
        eprintln!("{line}");
    }
}

/// Trims the replay cache to `budget` bytes: whole models' captures (`results\\<model>`) and zips unpacked for XXMI
/// (`mods\\<zip>`), the least recently used first (see `cachetrim`). Run before any mod opens.
pub fn trim_cache(budget: u64) {
    let root = table::replay_dir();
    let freed = crate::cachetrim::trim(&[root.join("results"), root.join("mods")], budget);
    if freed > 0 {
        note(&format!("replay cache trimmed by {} MB", freed >> 20));
    }
}

/// Whether the replay ran on this machine before (its sandbox is set up): Huss then starts the helper with the app.
pub fn set_up_before() -> bool {
    enabled() && table::replay_dir().join("xxmi").join("huss-sandbox.txt").is_file()
}

/// Starts the helper ahead of the first mod, in the background (when the sandbox is already set up).
pub fn warm() {
    if !enabled() {
        return;
    }
    let h = std::thread::spawn(|| {
        let Some(exe) = helper::exe() else { return };
        if xxmi::installed().is_none() && !table::replay_dir().join("xxmi-download").join("ZZMI").is_dir() {
            return;
        }
        if let Ok(sb) = xxmi::sandbox(&exe, &|_| {}) {
            helper::warm(&sb);
        }
    });
    *WARMING.lock().unwrap_or_else(|e| e.into_inner()) = Some(h);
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
    fn a_section_that_only_skips_hides_and_one_that_draws_redraws() {
        // (a tail hidden by its submesh; a body skipped and drawn from the mod's buffers; a skip on a vertex buffer
        // that draws the skinning pass itself)
        let ini = "[TextureOverrideTail]\nhash = 869976a3\nmatch_first_index = 0\nmatch_index_count = 5202\nhandling = skip\n\
                   [TextureOverrideBodyA]\nhash = c0975bbf\nmatch_first_index = 0\nhandling = skip\nib = ResourceBodyIB\ndrawindexed = 66624, 0, 0\n\
                   [TextureOverrideBodyB]\nhash = c0975bbf\nmatch_first_index = 64986\nhandling = skip\n\
                   [TextureOverrideHornsBlend]\nhash = 66e6b18b\nhandling = skip\nif DRAW_TYPE == 1\n  vb0 = ResourcePos\n  draw = 4723, 0\nendif\n\
                   [TextureOverrideSkin]\nhash = 8e773566\nrun = CommandList\\ZZMI\\SetTextures\n";
        let r = redrawn(&[keys::ModIni::new("a.ini", ini)]);
        assert!(r.contains(&("c0975bbf".to_string(), Some(0))));
        assert!(r.contains(&("66e6b18b".to_string(), None)));
        assert!(!r.contains(&("869976a3".to_string(), Some(0))) && !r.contains(&("c0975bbf".to_string(), Some(64986))));
        assert!(!r.iter().any(|x| x.0 == "8e773566"));
    }

    fn comp(name: &str, ib: &str, optional: bool) -> table::Comp {
        table::Comp { name: name.into(), group: name.into(), hash: table::Hashes { ib: ib.into(), position_vb: format!("{ib}p"), texcoord_vb: format!("{ib}t"), ..Default::default() }, optional, default: true, ..Default::default() }
    }

    #[test]
    fn one_renderer_per_mesh() {
        // two outfits' bodies of one mesh: the agent's own is kept, the other outfit's left out, in either order;
        // one mesh the agent draws twice stays twice; other meshes are untouched
        let t = Table {
            version: 0,
            agent: "A".into(),
            comps: vec![comp("Own_Body", "a78033b2", false), comp("Hair", "b11ff137", false), comp("Other_Body", "a78033b2", true), comp("Ring_L", "0e8484c2", false), comp("Ring_R", "0e8484c2", false)],
            draws: Vec::new(),
            textures: Default::default(),
            skipped: Vec::new(),
            extras: 0,
        };
        assert_eq!(one_per_mesh(&t, &[0, 1, 2]), vec![0, 1]);
        let mut t2 = t.clone();
        t2.comps.swap(0, 2);
        assert_eq!(one_per_mesh(&t2, &[0, 1, 2]), vec![1, 2]);
        assert_eq!(one_per_mesh(&t, &[3, 4]), vec![3, 4]);
        // two alternative outfits, neither the agent's: one of them
        let mut t3 = t.clone();
        t3.comps[0].optional = true;
        assert_eq!(one_per_mesh(&t3, &[0, 2]), vec![0]);
        // another texcoord buffer is another mesh
        let mut t4 = t.clone();
        t4.comps[2].hash.texcoord_vb = "x".into();
        assert_eq!(one_per_mesh(&t4, &[0, 2]), vec![0, 2]);
    }

    #[test]
    fn exclusions_leave_out_only_the_other_models() {
        let wanted = vec!["Mod/Hair/mod.ini".to_string(), "Mod/Body.ini".to_string()];
        let unwanted = vec!["Mod/Hair2/mod.ini".to_string(), "Mod/Other.ini".to_string()];
        assert_eq!(exclusions(&unwanted, &wanted).unwrap(), vec!["Hair2".to_string(), "Other.ini".to_string()]);
        assert!(exclusions(&["Mod/Hair/mod.ini".to_string()], &["Mod/Hair/mod.ini".to_string()]).is_err());
    }
}
