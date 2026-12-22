//! Huss Zenless Zone Zero adapter.
//!
//! The game's own files are encrypted, so Huss reads what modders share instead:
//! - a ZZMI mod (made with XXMI Tools): an `.ini`, `.buf` vertex buffers, `.ib` index buffers and `.dds`
//!   textures, as a folder, a `.zip` or the `.ini` itself;
//! - a 3DMigoto frame dump (`<Part>-vb0=<hash>.txt`, `<Part>-ib=<hash>.txt`, `<Part>Diffuse.dds`), the form the
//!   community asset repos share the original characters in.
//!
//! One model per mod ini (a folder of several mods lists them all) and one per dump folder. No skeleton or
//! animations: those are the game's and are not in a mod.

pub mod autorig;
pub mod clips;
pub mod dds;
pub mod extract;
pub mod fbx;
pub mod gamerig;
pub mod ini;
pub mod library;
pub mod material;
pub mod mesh;
pub mod source;
pub mod zip;

use huss_core::adapter::{Claim, GameAdapter};
use huss_core::model::Model;
use source::Source;
use std::path::Path;

pub struct Zzz;

impl GameAdapter for Zzz {
    fn id(&self) -> &'static str {
        "zzz"
    }

    fn name(&self) -> &'static str {
        "Zenless Zone Zero"
    }

    fn claim(&self, path: &Path) -> Claim {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
        if name.ends_with(".ini") {
            return match std::fs::read(path) {
                Ok(b) if String::from_utf8_lossy(&b).to_lowercase().contains("[textureoverride") => Claim::Yes,
                _ => Claim::No,
            };
        }
        if !(name.ends_with(".zip") || path.is_dir()) {
            return Claim::No;
        }
        match Source::open(path) {
            Ok(src) if looks_like_zzz(&src) => Claim::Yes,
            _ => Claim::No,
        }
    }
}

/// An ini next to vertex buffers or textures (a texture-only mod is claimed too, to say why it shows nothing),
/// or a frame dump.
fn looks_like_zzz(src: &Source) -> bool {
    let has = |end: &str| src.files().iter().any(|f| f.to_lowercase().ends_with(end));
    (has(".ini") && (has(".buf") || has(".ib") || has(".dds"))) || src.files().iter().any(|f| f.to_lowercase().contains("-vb0=") && f.to_lowercase().ends_with(".txt"))
}

#[derive(Debug, Clone)]
pub enum Kind {
    /// A mod: its ini, relative to the source.
    Mod(String),
    /// A frame dump: its folder, relative to the source.
    Dump(String),
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub label: String,
    pub kind: Kind,
}

/// An opened ZZZ skin: where it came from and the models in it.
pub struct Prepared {
    pub root: String,
    pub name: String,
    pub models: Vec<Entry>,
    source: Source,
}

fn last(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

fn stem(file: &str) -> &str {
    file.rsplit_once('.').map_or(file, |(s, _)| s)
}

/// Opens a mod folder, zip or ini (or a dump folder) and lists its models.
pub fn prepare(path: &Path) -> Result<Prepared, String> {
    let lower = path.to_string_lossy().to_lowercase();
    let only_ini = lower.ends_with(".ini").then(|| path.file_name().unwrap().to_string_lossy().into_owned());
    let root_path = if only_ini.is_some() { path.parent().ok_or("That ini has no folder.")? } else { path };
    let source = Source::open(root_path).map_err(|e| format!("Could not read {}: {e}", root_path.display()))?;
    let name = if only_ini.is_some() || path.is_dir() { path.file_name() } else { path.file_stem() }.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let fallback = root_path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();

    let mut models = Vec::new();
    // mods: every ini that draws something; a DISABLED one only when nothing else is there
    let mut inis: Vec<(&String, bool)> = Vec::new();
    let mut texture_only = false;
    for f in source.files() {
        let file = last(f);
        let fl = file.to_lowercase();
        if !fl.ends_with(".ini") || fl == "desktop.ini" || only_ini.as_ref().is_some_and(|o| !o.eq_ignore_ascii_case(f)) {
            continue;
        }
        let Ok(bytes) = source.read(f) else { continue };
        let text = String::from_utf8_lossy(&bytes).to_lowercase();
        if !text.contains("[textureoverride") {
            continue;
        }
        // it draws when an override binds an index buffer or draws (a resource list naming .ib files is not enough:
        // a texture-only ini copied next to the full mod keeps the full mod's resource list)
        let draws = text.lines().map(str::trim).any(|l| ["drawindexed", "draw ", "draw=", "ib ", "ib="].iter().any(|k| l.starts_with(k)) && !l.starts_with("ib = null"));
        if !draws {
            // a texture-only mod opens on the original character when Huss knows whose hashes these are
            let hashes: Vec<String> = text.lines().filter_map(|l| l.trim().strip_prefix("hash")).filter_map(|r| r.trim_start().strip_prefix('=')).map(|h| h.trim().to_string()).collect();
            if library::match_agent(&hashes).is_none() {
                texture_only = true;
                continue;
            }
        }
        let disabled = f.split('/').any(|c| c.to_lowercase().starts_with("disabled"));
        inis.push((f, disabled));
    }
    let any_enabled = inis.iter().any(|(_, d)| !d);
    for (f, disabled) in inis {
        if disabled && any_enabled {
            continue;
        }
        let dir = source::parent(f);
        let siblings = source.files().iter().filter(|g| source::parent(g) == dir && g.to_lowercase().ends_with(".ini")).count();
        let folder = if dir.is_empty() { fallback.as_str() } else { last(dir) };
        let label = if siblings > 1 { format!("{folder} · {}", stem(last(f))) } else { folder.to_string() };
        models.push(Entry { label, kind: Kind::Mod(f.clone()) });
    }
    // dumps: one per folder holding <Part>-vb0=<hash>.txt files
    if only_ini.is_none() {
        let mut dirs: Vec<&str> = source.files().iter().filter(|f| f.to_lowercase().contains("-vb0=") && f.to_lowercase().ends_with(".txt")).map(|f| source::parent(f)).collect();
        dirs.dedup();
        for d in dirs {
            if !mesh::dump_files(&source, d).is_empty() {
                let label = if d.is_empty() { fallback.clone() } else { last(d).to_string() };
                models.push(Entry { label, kind: Kind::Dump(d.to_string()) });
            }
        }
    }
    if models.is_empty() && texture_only {
        return Err("This mod only changes textures, so it has no model in it to show. Huss shows mods that carry the model (made with XXMI Tools' Export Mod).".into());
    }
    if models.is_empty() {
        return Err("No ZZZ model was found in there. Open a mod made with XXMI Tools (its folder, .zip or .ini), or a character dump folder.".into());
    }
    Ok(Prepared { root: path.to_string_lossy().into_owned(), name, models, source })
}

impl Prepared {
    /// Model `id` and the notes from reading it (missing textures, parts left out).
    pub fn load(&self, id: usize) -> Result<(Model, Vec<String>), String> {
        self.load_with(id, None)
    }

    /// The same, telling `step` what it is doing while it fetches the original character.
    pub fn load_with(&self, id: usize, step: Option<Box<dyn Fn(&str) + Send>>) -> Result<(Model, Vec<String>), String> {
        self.load_full(id, step).map(|l| (l.model, l.warnings))
    }

    /// Model `id` with its notes and animations (the game's own when the agent's rig was extracted).
    pub fn load_full(&self, id: usize, step: Option<Box<dyn Fn(&str) + Send>>) -> Result<mesh::Loaded, String> {
        let e = self.models.get(id).ok_or("That model is not in the skin.")?;
        match &e.kind {
            Kind::Mod(ini) => mesh::load_mod(&self.source, ini, &e.label, step),
            Kind::Dump(dir) => mesh::load_dump(&self.source, dir, &e.label),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Belle export and dump made while building this (C:\Users\PC\Tools\XXMI\_work): skipped when absent.
    #[test]
    fn opens_belle_when_present() {
        for dir in [r"C:\Users\PC\Tools\XXMI\_work\mods\BelleExportTest", r"C:\Users\PC\Tools\XXMI\_work\Belle"] {
            let p = Path::new(dir);
            if !p.is_dir() {
                continue;
            }
            assert_eq!(Zzz.claim(p), Claim::Yes);
            let prep = prepare(p).unwrap();
            let (m, warnings) = prep.load(0).unwrap();
            eprintln!("{dir}: {} vertices, {} parts, {} images, warnings {warnings:?}", m.positions.len(), m.parts.len(), m.images.len());
            for part in &m.parts {
                eprintln!("  {} {} tris tex {:?}", part.name, part.index_count / 3, part.texture);
            }
            let named: Vec<String> = m.bones.iter().filter(|b| !b.name.starts_with("bone_")).map(|b| {
                // world position: sum of locals up the chain
                let mut p = [0f32; 3];
                let mut i = m.bones.iter().position(|x| x.name == b.name).unwrap() as i32;
                while i >= 0 {
                    let x = &m.bones[i as usize];
                    for k in 0..3 { p[k] += x.t[k]; }
                    i = x.parent;
                }
                format!("{} ({:.0},{:.0},{:.0})", b.name, p[0], p[1], p[2])
            }).collect();
            eprintln!("  {} bones; named: {}", m.bones.len(), named.join(", "));
            // the game's skeleton when Belle's rig was extracted, else the fitted one
            let has = |n: &str| m.bones.iter().any(|b| b.name == n);
            let game = has("Bip001 Head");
            assert!(game || (has("head") && has("l_upperarm") && has("r_forearm")));
            if game {
                assert!(has("Bip001 L UpperArm") && has("Bip001 R Forearm") && m.parts.iter().any(|p| p.name == "Face"));
            }
            assert_eq!(m.joints.len(), m.positions.len());
            assert!(m.parts.len() >= 5);
            assert!(m.parts.iter().all(|p| p.texture.is_some()));
            let (lo, hi) = m.body_bounds();
            eprintln!("  bounds {lo:?} {hi:?}");
            assert!(hi[1] - lo[1] > 100.0, "about 1.55 m tall at 75 units per metre");
        }
    }

    #[test]
    fn texture_only_mod_opens_on_the_original() {
        let p = Path::new(r"C:\Users\PC\Tools\XXMI\_work\mods\BelleVioletTest");
        if p.is_dir() {
            // Belle's hashes are known: it opens on her original model, with its violet jacket
            assert_eq!(Zzz.claim(p), Claim::Yes);
            let prep = prepare(p).unwrap();
            assert_eq!(prep.models.len(), 1);
        }
    }

    #[test]
    fn claims_only_mods() {
        assert_eq!(Zzz.claim(Path::new("x/skin.fantome")), Claim::No);
        assert_eq!(Zzz.claim(Path::new("x/pak01_dir.vpk")), Claim::No);
    }
}
