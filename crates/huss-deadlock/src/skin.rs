//! Deadlock skins: a mod .vpk (or a .zip holding one) is turned into a .glb per hero, cached exactly where and how
//! 1.2.7 cached it (%LOCALAPPDATA%\SkinShot Studio\deadlock\<key>), so skins 1.2.7 opened open instantly.

use crate::hero::{ConstraintDef, TargetDef};
use crate::kv3::{self, Value};
use crate::{game, s2v, vpk, zip};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// One hero the skin replaces.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeroModel {
    pub hero: String,
    pub label: String,
    /// The .glb, relative to `Prepared::cache`, with `/`.
    pub glb: String,
    /// One flag per glTF mesh: shown by default. None: everything shows.
    pub mesh_visible: Option<Vec<bool>>,
    /// None when the model could not be read (tried again next time).
    pub constraints: Option<Vec<ConstraintDef>>,
}

/// A prepared skin: `{ root, cache, game: 'deadlock', name, models }` as 1.2.7's /api/scan returned it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Prepared {
    pub root: String,
    pub cache: String,
    pub game: String,
    pub name: String,
    pub models: Vec<HeroModel>,
}

impl Prepared {
    pub fn glb_path(&self, i: usize) -> Option<PathBuf> {
        self.models.get(i).map(|m| Path::new(&self.cache).join(m.glb.replace('/', std::path::MAIN_SEPARATOR_STR)))
    }
}

/// The .vpk a path stands for: the file itself, or the first one inside a .zip. None when it is not a Deadlock skin.
pub fn vpk_inside(file: &Path) -> Option<(String, Option<zip::Entry>)> {
    let lower = file.to_string_lossy().to_lowercase();
    if lower.ends_with(".vpk") {
        return Some((file.file_name()?.to_string_lossy().into_owned(), None));
    }
    if !lower.ends_with(".zip") {
        return None;
    }
    // the zip is opened, listed and closed again (it stayed open and locked on Windows in 1.0)
    let entries = zip::list(file).ok()?;
    let e = entries.into_iter().find(|e| e.name.to_lowercase().ends_with(".vpk"))?;
    let name = e.name.rsplit('/').next().unwrap_or(&e.name).to_string();
    Some((name, Some(e)))
}

pub fn is_deadlock_skin(file: &Path) -> bool {
    vpk_inside(file).is_some()
}

/// A number as JavaScript prints it (String(n)) for the cache key's mtimeMs.
pub(crate) fn js_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e21 {
        format!("{}", n as i128)
    } else {
        format!("{n}")
    }
}

/// Node's stat mtimeMs: seconds * 1000 + nanoseconds / 1e6, in doubles.
pub(crate) fn mtime_ms(meta: &std::fs::Metadata) -> f64 {
    let Ok(t) = meta.modified() else { return 0.0 };
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as f64 * 1e3 + d.subsec_nanos() as f64 / 1e6,
        Err(e) => {
            let d = e.duration();
            // before 1970: negative seconds with positive nanoseconds, as libuv gives them
            let (mut s, mut ns) = (-(d.as_secs() as i64), -(d.subsec_nanos() as i64));
            if ns < 0 {
                s -= 1;
                ns += 1_000_000_000;
            }
            s as f64 * 1e3 + ns as f64 / 1e6
        }
    }
}

/// Node's path.resolve (absolute, normalised).
pub(crate) fn resolve(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// sha1(`lower(resolved path)|size|mtimeMs`), first 16 hex digits: the cache folder's name.
pub fn cache_key(file: &Path) -> std::io::Result<String> {
    let meta = std::fs::metadata(file)?;
    let s = format!("{}|{}|{}", resolve(file).to_string_lossy().to_lowercase(), meta.len(), js_number(mtime_ms(&meta)));
    let h = Sha1::digest(s.as_bytes());
    Ok(h.iter().map(|b| format!("{b:02x}")).collect::<String>()[..16].to_string())
}

pub(crate) fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                out.extend(walk(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// The heroes whose folder a recolour writes into (`models/heroes…/<folder>/…`), each with its model in the game.
fn recolour_heroes(files: &[String], game: &Path) -> Vec<(String, String)> {
    let re = Regex::new(r"(?i)^models/(heroes(?:_[a-z]+)?)/([^/]+)/").unwrap();
    let mut folders: Vec<(String, String)> = Vec::new();
    for p in files {
        if let Some(m) = re.captures(p) {
            let f = (m[1].to_lowercase(), m[2].to_lowercase());
            if !folders.contains(&f) {
                folders.push(f);
            }
        }
    }
    let Ok(g) = crate::vpkfs::Game::get(game) else { return Vec::new() };
    let mut out: Vec<(String, String)> = Vec::new();
    for (kind, folder) in folders {
        // hornet_v3 holds hornet.vmdl_c
        let name = folder.split('_').next().unwrap_or(&folder).to_string();
        for n in [folder.clone(), name] {
            let vmdl = format!("models/{kind}/{folder}/{n}.vmdl_c");
            if g.contains(&vmdl) && !out.iter().any(|(h, _)| *h == n) {
                out.push((n, vmdl));
                break;
            }
        }
    }
    out
}

/// Prepares a skin: each hero's .glb (and its PNG textures) written into the cache. `on_step` gets progress lines.
pub fn prepare(file: &Path, on_step: &dyn Fn(&str)) -> Result<Prepared, String> {
    let game = game::find_game().ok_or("Deadlock was not found. It has to be installed (through Steam) for its skeletons and animations.")?;
    let key = cache_key(file).map_err(|e| e.to_string())?;
    let dir = game::cache_dir().join(&key);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let (name, entry) = vpk_inside(file).ok_or("That file is not a Deadlock skin (a .vpk, or a .zip holding one).")?;
    let mut vpk = file.to_path_buf();
    if let Some(e) = entry {
        vpk = dir.join("skin.vpk");
        if !vpk.exists() {
            on_step("Unpacking the skin");
            let tmp = dir.join("skin.vpk.part");
            {
                let mut f = std::fs::File::open(file).map_err(|e| e.to_string())?;
                let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp).map_err(|e| e.to_string())?);
                zip::extract_to(&mut f, &e, &mut out).map_err(|e| e.to_string())?;
                use std::io::Write;
                out.flush().map_err(|e| e.to_string())?;
            }
            std::fs::rename(&tmp, &vpk).map_err(|e| e.to_string())?;
        }
    }
    // the hero folder is models/heroes, heroes_wip or heroes_staging, and can carry a version after the hero's name
    // (Vindicta is models/heroes_staging/hornet_v3/hornet.vmdl_c), and the file can carry one too (a Rem skin ships
    // models/heroes_wip/familiar/familiar_wip.vmdl_c)
    let re = Regex::new(r"(?i)^models/heroes(?:_[a-z]+)?/([^/]+)/([^/]+)\.vmdl_c$").unwrap();
    let mut found: Vec<(String, String)> = Vec::new();
    let files = vpk::list(&vpk).map_err(|e| e.to_string())?;
    for p in &files {
        if let Some(m) = re.captures(p) {
            let (d, n) = (m[1].to_lowercase(), m[2].to_lowercase());
            let hero = if d == n || d.starts_with(&format!("{n}_")) {
                Some(n)
            } else if n.starts_with(&format!("{d}_")) {
                Some(d)
            } else {
                None
            };
            if let Some(h) = hero {
                if !found.iter().any(|(f, _)| *f == h) {
                    found.push((h, p.clone()));
                }
            }
        }
    }
    if found.is_empty() {
        // a recolour: only the hero's materials and textures (and effects) are in the .vpk, so the game's own
        // model is shown with them (the loader reads the skin's files first, then the game's)
        found = recolour_heroes(&files, game);
    }
    if found.is_empty() {
        return Err("That .vpk does not replace a hero model (models/heroes…/<hero>/<hero>.vmdl_c).".into());
    }
    let mut models = Vec::new();
    for (hero, vmdl) in &found {
        let out = dir.join(hero);
        let glb = out.join(format!("{hero}.glb"));
        // a decode from another model file (an older Huss read a skin's own model as a recolour) is redone
        let source = out.join("source.txt");
        if glb.exists() && std::fs::read_to_string(&source).map_or(true, |s| s != *vmdl) {
            let _ = std::fs::remove_dir_all(&out);
        }
        if !glb.exists() {
            on_step(&format!("Decoding {}", game::hero_name(hero)));
            // the native reader first (HUSS_DEADLOCK_S2V=1 skips it); Source 2 Viewer for anything it can't do
            let forced = std::env::var("HUSS_DEADLOCK_S2V").is_ok_and(|v| v.trim() == "1");
            let native = if forced { Err("forced".to_string()) } else { crate::native::load_hero(&vpk, game, vmdl, &out, hero) };
            if let Err(e) = &native {
                if !forced {
                    eprintln!("native decode of {hero} failed, using Source 2 Viewer: {e}");
                }
                let _ = std::fs::remove_dir_all(&out);
            }
        }
        if !glb.exists() {
            s2v::run(
                &["-i", &s(&vpk), "-f", vmdl, "-o", &s(&out), "--gltf_export_format", "glb", "--gltf_export_materials", "--gltf_textures_adapt", "--gltf_export_animations", "--game", &s(game), "-q"],
                Duration::from_secs(300),
            )?;
            // the exporter keeps the folder structure: move the .glb to a fixed place
            let made = walk(&out).into_iter().find(|f| {
                let n = f.to_string_lossy().to_lowercase();
                n.ends_with(".glb") && !n.ends_with("_physics.glb")
            });
            let made = made.ok_or_else(|| format!("The decoder made no model for {hero}."))?;
            let parent = made.parent().unwrap().to_path_buf();
            if parent != out {
                if let Ok(rd) = std::fs::read_dir(&parent) {
                    for e in rd.flatten() {
                        let _ = std::fs::rename(e.path(), out.join(e.file_name()));
                    }
                }
            }
            let base = made.file_name().unwrap().to_string_lossy().into_owned();
            if base.to_lowercase() != format!("{hero}.glb") {
                let _ = std::fs::rename(out.join(&base), &glb);
            }
        }
        let _ = std::fs::write(&source, vmdl);
        let mut data: Option<Result<String, String>> = None;
        let mut dump = || -> Result<String, String> {
            data.get_or_insert_with(|| s2v::run(&["-i", &s(&vpk), "-f", vmdl, "-b", "DATA"], Duration::from_secs(120))).clone()
        };
        let mesh_visible = default_meshes(&out.join(format!("{hero}.meshes.json")), &mut dump);
        let constraints = bone_constraints(&out.join(format!("{hero}.constraints.json")), &mut dump);
        let rel = glb.strip_prefix(&dir).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_else(|_| format!("{hero}/{hero}.glb"));
        models.push(HeroModel { hero: hero.clone(), label: game::hero_name(hero), glb: rel, mesh_visible, constraints });
    }
    Ok(Prepared { root: s(&resolve(file)), cache: s(&dir), game: "deadlock".into(), name, models })
}

/// The KV3 of a `-b DATA` dump.
pub fn data_block(text: &str) -> Option<Value> {
    const MARK: &str = "--- Data for block \"DATA\" ---";
    let at = text.find(MARK).map(|i| i + MARK.len()).unwrap_or(0);
    kv3::parse(text[at..].trim_start()).ok()
}

/// Which of the hero's meshes the game shows by default, one flag per mesh of the .glb (the top level of detail
/// only, in the same order). Cached beside the .glb; None when nothing is hidden or the model can't be read.
fn default_meshes(cache: &Path, dump: &mut dyn FnMut() -> Result<String, String>) -> Option<Vec<bool>> {
    if let Some(v) = std::fs::read_to_string(cache).ok().and_then(|t| serde_json::from_str::<Option<Vec<bool>>>(&t).ok()) {
        return v;
    }
    let flags = dump().ok().and_then(|text| mesh_flags(&text));
    let _ = std::fs::write(cache, serde_json::to_string(&flags).unwrap());
    flags
}

/// `mesh_flags` for a model's DATA block already read.
pub(crate) fn mesh_flags_of(v: &Value) -> Option<Vec<bool>> {
    let (masks, lods, def) = masks_of(v);
    flags_from(masks, lods, def)
}

fn masks_of(v: &Value) -> (Option<Vec<u64>>, Vec<u64>, Option<u64>) {
    let list = |k: &str| v.find(k).and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|n| n.as_u64()).collect::<Vec<u64>>());
    let def = match v.find("m_nDefaultMeshGroupMask") {
        Some(Value::Int(i)) if *i >= 0 => Some(*i as u64),
        Some(Value::UInt(u)) => Some(*u),
        _ => None,
    };
    (list("m_refMeshGroupMasks"), list("m_refLODGroupMasks").unwrap_or_default(), def)
}

pub fn mesh_flags(text: &str) -> Option<Vec<bool>> {
    let (masks, lods, def) = match data_block(text) {
        Some(v) => masks_of(&v),
        None => {
            // not readable as KV3: 1.2.7's text search
            let list = |k: &str| -> Option<Vec<u64>> {
                let m = Regex::new(&format!(r"\b{k}\s*=\s*\[([^\]]*)\]")).unwrap().captures(text)?;
                Some(Regex::new(r"\d+").unwrap().find_iter(&m[1]).filter_map(|d| d.as_str().parse::<u64>().ok()).collect())
            };
            let def = Regex::new(r"\bm_nDefaultMeshGroupMask\s*=\s*(\d+)").unwrap().captures(text).and_then(|m| m[1].parse::<u64>().ok());
            (list("m_refMeshGroupMasks"), list("m_refLODGroupMasks").unwrap_or_default(), def)
        }
    };
    flags_from(masks, lods, def)
}

fn flags_from(masks: Option<Vec<u64>>, lods: Vec<u64>, def: Option<u64>) -> Option<Vec<bool>> {
    let masks = masks.filter(|m| !m.is_empty())?;
    let on = def?;
    let flags: Vec<bool> = masks.iter().enumerate().filter(|(i, _)| lods.len() != masks.len() || lods[*i] & 1 != 0).map(|(_, m)| m & on != 0).collect();
    if flags.iter().all(|&f| f) {
        None
    } else {
        Some(flags)
    }
}

/// The bones the game drives from other bones (orient and point constraints), which the exporter leaves out of
/// the .glb. Cached beside the .glb; None when the model can't be read (not cached: tried again next time).
fn bone_constraints(cache: &Path, dump: &mut dyn FnMut() -> Result<String, String>) -> Option<Vec<ConstraintDef>> {
    if let Some(v) = std::fs::read_to_string(cache).ok().and_then(|t| serde_json::from_str::<Option<Vec<ConstraintDef>>>(&t).ok()) {
        return v;
    }
    let text = dump().ok()?;
    let out = constraints_of(&text);
    let _ = std::fs::write(cache, serde_json::to_string(&out).unwrap());
    Some(out)
}

/// The first KV3 document held in a string of `v` that has `key` in it.
fn nested_with(v: &Value, key: &str) -> Option<Value> {
    let mut strs = Vec::new();
    v.strings(&mut strs);
    strs.into_iter()
        .filter(|s| s.contains(key))
        .filter_map(|s| kv3::parse(s.trim_start()).ok())
        .find_map(|d| if d.find(key).is_some() { Some(d) } else { nested_with(&d, key) })
}

struct Entry {
    bone: u32,
    name: String,
    weight: f64,
    attachment: bool,
    q: Vec<f64>,
    v: Vec<f64>,
}

fn kv_entry(e: &Value) -> Entry {
    let nums = |k: &str| e.get(k).and_then(|a| a.as_array()).map(|a| a.iter().map(|n| n.as_f64().unwrap_or(f64::NAN)).collect::<Vec<f64>>());
    Entry {
        bone: match e.get("m_nBoneHash") {
            Some(Value::Int(i)) => *i as u32,
            Some(Value::UInt(u)) => *u as u32,
            Some(Value::Float(f)) if f.is_finite() => (*f as i64) as u32,
            _ => 0,
        },
        name: e.get("m_sName").and_then(|s| s.as_str()).unwrap_or("").to_string(),
        weight: e.get("m_flWeight").and_then(|w| w.as_f64()).unwrap_or(1.0),
        attachment: e.get("m_bIsAttachment").and_then(|b| b.as_bool()) == Some(true),
        q: nums("m_qOffset").unwrap_or_else(|| vec![0., 0., 0., 1.]),
        v: nums("m_vOffset").unwrap_or_else(|| vec![0., 0., 0.]),
    }
}

pub fn constraints_of(text: &str) -> Vec<ConstraintDef> {
    match data_block(text) {
        Some(v) => constraints_kv3(&v),
        None => constraints_regex(text),
    }
}

pub(crate) fn constraints_of_kv3(v: &Value) -> Vec<ConstraintDef> {
    constraints_kv3(v)
}

fn constraints_kv3(v: &Value) -> Vec<ConstraintDef> {
    let mut out = Vec::new();
    // the constraints sit in the model's key values, a KV3 document of its own inside the m_keyValueText string
    let nested = if v.find("BoneConstraintList").is_none() { nested_with(v, "BoneConstraintList") } else { None };
    let Some(list) = nested.as_ref().unwrap_or(v).find("BoneConstraintList").and_then(|l| l.as_array()) else { return out };
    for c in list {
        let kind = match c.get("_class").and_then(|s| s.as_str()) {
            Some("COrientConstraint") => "orient",
            Some("CPointConstraint") => "point",
            _ => continue,
        };
        let Some(targets) = c.get("m_targets").and_then(|t| t.as_array()) else { continue };
        let targets: Vec<Entry> = targets.iter().map(kv_entry).filter(|t| t.bone != 0 || !t.name.is_empty()).collect();
        if targets.is_empty() || targets.iter().any(|t| t.attachment) {
            continue;
        }
        for sl in c.get("m_slaves").and_then(|s| s.as_array()).unwrap_or(&[]) {
            let s = kv_entry(sl);
            if (s.bone != 0 || !s.name.is_empty()) && s.weight > 0.99 {
                out.push(ConstraintDef {
                    kind: kind.into(),
                    bone: s.bone,
                    name: s.name,
                    targets: targets.iter().map(|t| TargetDef { bone: t.bone, name: t.name.clone(), weight: t.weight, q: t.q.clone(), v: t.v.clone() }).collect(),
                });
            }
        }
    }
    out
}

/// 1.2.7's text search over the dump, for output the KV3 reader cannot read.
fn constraints_regex(text: &str) -> Vec<ConstraintDef> {
    let mut out = Vec::new();
    let Some(start) = text.find("BoneConstraintList") else { return out };
    let hash_re = Regex::new(r"m_nBoneHash\s*=\s*(-?\d+)").unwrap();
    let name_re = Regex::new(r#"m_sName\s*=\s*"([^"]+)""#).unwrap();
    let weight_re = Regex::new(r"m_flWeight\s*=\s*(-?[\d.]+)").unwrap();
    let att_re = Regex::new(r"m_bIsAttachment\s*=\s*true").unwrap();
    let nums = |s: &str, key: &str| -> Option<Vec<f64>> {
        let m = Regex::new(&format!(r"{key}\s*=\s*\[([^\]]*)\]")).unwrap().captures(s)?;
        Some(m[1].split(',').map(|x| x.trim().parse::<f64>().unwrap_or(if x.trim().is_empty() { 0.0 } else { f64::NAN })).collect())
    };
    let entries = |s: &str| -> Vec<Entry> {
        s.split('{')
            .skip(1)
            .map(|e| Entry {
                bone: hash_re.captures(e).and_then(|m| m[1].parse::<i64>().ok()).map_or(0, |h| h as u32),
                name: name_re.captures(e).map(|m| m[1].to_string()).unwrap_or_default(),
                weight: weight_re.captures(e).and_then(|m| m[1].parse::<f64>().ok()).unwrap_or(1.0),
                attachment: att_re.is_match(e),
                q: nums(e, "m_qOffset").unwrap_or_else(|| vec![0., 0., 0., 1.]),
                v: nums(e, "m_vOffset").unwrap_or_else(|| vec![0., 0., 0.]),
            })
            .collect()
    };
    let class_re = Regex::new(r"_class\s*=\s*").unwrap();
    let type_re = Regex::new(r#"^"C(Orient|Point)Constraint""#).unwrap();
    for block in class_re.split(&text[start..]).skip(1) {
        let Some(kind) = type_re.captures(block).map(|m| m[1].to_lowercase()) else { continue };
        let Some(at) = block.find("m_targets") else { continue };
        let tail = &block[at..];
        let tail = tail.split("]\n\t\t}").next().unwrap_or(tail);
        let targets: Vec<Entry> = entries(tail).into_iter().filter(|t| t.bone != 0 || !t.name.is_empty()).collect();
        if targets.is_empty() || targets.iter().any(|t| t.attachment) {
            continue;
        }
        for s in entries(&block[..at]) {
            if (s.bone != 0 || !s.name.is_empty()) && s.weight > 0.99 {
                out.push(ConstraintDef {
                    kind: kind.clone(),
                    bone: s.bone,
                    name: s.name,
                    targets: targets.iter().map(|t| TargetDef { bone: t.bone, name: t.name.clone(), weight: t.weight, q: t.q.clone(), v: t.v.clone() }).collect(),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = "[1/1] models/x.vmdl_c\n--- Data for block \"DATA\" ---\n<!-- kv3 encoding:text:version{e21c7f3c} format:generic:version{7412167c} -->\n{\n\tm_refMeshGroupMasks = \n\t[\n\t\t1, 2, 18446744073709551615, 4,\n\t]\n\tm_refLODGroupMasks = [ 1, 1, 2, 1 ]\n\tm_nDefaultMeshGroupMask = 1\n\tBoneConstraintList = \n\t[\n\t\t{\n\t\t\t_class = \"COrientConstraint\"\n\t\t\tm_name = \"\"\n\t\t\tm_slaves = \n\t\t\t[\n\t\t\t\t{\n\t\t\t\t\tm_nBoneHash = -5\n\t\t\t\t\tm_flWeight = 1.0\n\t\t\t\t\tm_sName = \"\"\n\t\t\t\t},\n\t\t\t\t{\n\t\t\t\t\tm_nBoneHash = 7\n\t\t\t\t\tm_flWeight = 0.5\n\t\t\t\t\tm_sName = \"\"\n\t\t\t\t},\n\t\t\t]\n\t\t\tm_targets = \n\t\t\t[\n\t\t\t\t{\n\t\t\t\t\tm_qOffset = [ 0.0, -0.0, 0.5, 0.8 ]\n\t\t\t\t\tm_vOffset = [ 1.5, 0.0, 0.0 ]\n\t\t\t\t\tm_nBoneHash = 1237665725\n\t\t\t\t\tm_sName = \"spine\"\n\t\t\t\t\tm_flWeight = 1.0\n\t\t\t\t\tm_bIsAttachment = false\n\t\t\t\t},\n\t\t\t]\n\t\t},\n\t\t{\n\t\t\t_class = \"CTiltTwistConstraint\"\n\t\t\tm_slaves = [ { m_nBoneHash = 9 } ]\n\t\t\tm_targets = [ { m_nBoneHash = 10 } ]\n\t\t},\n\t]\n}\n";

    #[test]
    fn mesh_flags_from_kv3() {
        // LOD 0 meshes only (lod bit 1): masks 1, 2, 4; default mask 1
        assert_eq!(mesh_flags(DUMP), Some(vec![true, false, false]));
    }

    #[test]
    fn constraints_kv3_and_regex_agree() {
        let a = constraints_of(DUMP);
        let b = constraints_regex(DUMP);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].kind, "orient");
        assert_eq!(a[0].bone, (-5i64) as u32);
        assert_eq!(a[0].targets[0].bone, 1237665725);
        assert_eq!(a[0].targets[0].q, vec![0.0, -0.0, 0.5, 0.8]);
        assert_eq!(a, b);
    }

    #[test]
    fn js_numbers() {
        assert_eq!(js_number(1797550860571.861), "1797550860571.861");
        assert_eq!(js_number(1797550860571.0), "1797550860571");
    }
}
