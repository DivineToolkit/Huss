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
pub mod identify;
pub mod ini;
mod jobs;
pub mod library;
pub mod material;
pub mod cachetrim;
pub mod replay;
pub mod mesh;
pub mod modelcache;
pub mod source;
mod texcache;
pub mod zip;

use huss_core::adapter::{Claim, GameAdapter};

type ProgressFn = Box<dyn Fn(&str) + Send + Sync>;
static PROGRESS: std::sync::OnceLock<ProgressFn> = std::sync::OnceLock::new();

/// Where huss-zzz says what it is doing when no load asks (unpacking a .rar or .7z as it is dropped or opened):
/// the app shows it as its status line. An empty line: done.
pub fn set_progress(f: impl Fn(&str) + Send + Sync + 'static) {
    let _ = PROGRESS.set(Box::new(f));
}

pub(crate) fn progress(s: &str) {
    if let Some(f) = PROGRESS.get() {
        f(s);
    }
}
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
        if !(name.ends_with(".zip") || name.ends_with(".rar") || name.ends_with(".7z") || path.is_dir()) {
            return Claim::No;
        }
        match Source::open(path) {
            Ok(src) if looks_like_zzz(&src) => Claim::Yes,
            _ => Claim::No,
        }
    }
}

/// An ini next to vertex buffers or textures (a texture-only mod is claimed too, to say why it shows nothing),
/// a frame dump, a 3DMigoto helper ini (claimed to say what it is), or textures named after an agent's parts.
fn looks_like_zzz(src: &Source) -> bool {
    let has = |end: &str| src.files().iter().any(|f| f.to_lowercase().ends_with(end));
    (has(".ini") && (has(".buf") || has(".ib") || has(".dds") || has(".png")))
        || src.files().iter().any(|f| f.to_lowercase().contains("-vb0=") && f.to_lowercase().ends_with(".txt"))
        || helper_inis(src).next().is_some()
        || textures_agent(src).is_some()
}

/// Inis written for 3DMigoto that draw nothing of a character: shared command lists other mods call (SlotFix, ORFix,
/// RabbitFX), menus and the like.
fn helper_inis(src: &Source) -> impl Iterator<Item = &String> {
    src.files().iter().filter(|f| f.to_lowercase().ends_with(".ini") && !f.to_lowercase().ends_with("desktop.ini")).take(16).filter(|f| {
        let text = src.read(f).map(|b| String::from_utf8_lossy(&b).to_lowercase()).unwrap_or_default();
        !text.contains("[textureoverride") && (text.contains("[commandlist") || text.contains("[customshader") || text.contains("[shaderoverride") || text.lines().any(|l| l.trim_start().starts_with("namespace")))
    })
}

/// The agent a pile of textures with no ini is for: the library agent the most of whose part textures they are named
/// after (`MiyabiHairADiffuse.dds`), with how many.
fn textures_agent(src: &Source) -> Option<&'static str> {
    if src.files().iter().any(|f| f.to_lowercase().ends_with(".ini")) {
        return None;
    }
    let names: Vec<String> = src.files().iter().map(|f| last(f).to_lowercase()).filter(|f| f.ends_with(".dds")).collect();
    if names.is_empty() {
        return None;
    }
    let mut best: Option<(usize, &str)> = None;
    for (agent, a) in &library::index().agents {
        let n = a.files.iter().filter(|(f, _)| f.to_lowercase().ends_with(".dds") && names.contains(&f.to_lowercase())).count();
        if n > 0 && best.is_none_or(|(b, name)| n > b || (n == b && agent.as_str() < name)) {
            best = Some((n, agent.as_str()));
        }
    }
    best.map(|(_, a)| a)
}

#[derive(Debug, Clone)]
pub enum Kind {
    /// A mod: its ini, relative to the source.
    Mod(String),
    /// A frame dump: its folder, relative to the source.
    Dump(String),
    /// Several inis of one mod for one character, loaded together (see `packs`).
    Pack { inis: Vec<String>, slots: Vec<Slot> },
    /// Textures with no ini, named after a library agent's parts: shown on that agent's original model.
    Textures(String),
}

/// Inis of a pack that draw the same part with nothing in the mod choosing between them: one is shown.
#[derive(Debug, Clone)]
pub struct Slot {
    /// The part ("Hair"), else their folder.
    pub label: String,
    /// Places in the pack's inis.
    pub options: Vec<usize>,
    /// A name per option.
    pub names: Vec<String>,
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
    pub source: Source,
    /// The agent the mod's names point at (its file, folder and ini names), for a mod whose hashes do not tell.
    pub hint: Option<String>,
    /// Models made ready for the replay, by (model, pack slots picked); None: the replay cannot take it.
    replays: std::sync::Mutex<std::collections::HashMap<(usize, Vec<usize>), Option<std::sync::Arc<replay::Mod>>>>,
    /// The toggles of models the replay loaded last (their keys), shown in place of the ini reader's.
    replay_looks: std::sync::Mutex<std::collections::HashMap<usize, Vec<ini::Toggle>>>,
}

/// What the player should know when `inis` name files (`filename =` in their resources) that the mod does not hold:
/// an upload that is not complete, or an add-on for another mod.
fn missing_files(source: &Source, inis: &[&String]) -> Option<String> {
    let (mut named, mut buffers, mut textures) = (0usize, Vec::new(), Vec::new());
    for ini in inis {
        let Ok(bytes) = source.read(ini) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        let dir = ini.rfind('/').map_or("", |i| &ini[..i]);
        let mut in_resource = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                in_resource = line.to_lowercase().starts_with("[resource");
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            if !in_resource || line.starts_with(';') || !k.trim().eq_ignore_ascii_case("filename") {
                continue;
            }
            let v = v.trim().trim_matches('"').replace('\\', "/");
            if v.is_empty() {
                continue;
            }
            named += 1;
            if source.find(&source::join(dir, &v)).or_else(|| source.find(&v)).is_some() {
                continue;
            }
            let file = last(&v).to_string();
            let list = match file.rsplit_once('.').map(|x| x.1.to_lowercase()).as_deref() {
                Some("buf" | "ib" | "vb") => &mut buffers,
                // XXMI Tools names normal maps it often does not export, and the game draws fine without them
                Some("dds" | "png" | "jpg" | "jpeg" | "tga") if !file.to_lowercase().contains("normalmap") => &mut textures,
                _ => continue,
            };
            if !list.contains(&file) {
                list.push(file);
            }
        }
    }
    let list = |v: &[String]| {
        let mut s = v.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        if v.len() > 3 {
            s += &format!(" and {} more", v.len() - 3);
        }
        s
    };
    if !buffers.is_empty() {
        let n = buffers.len() + textures.len();
        return Some(format!(
            "This mod is missing {n} of the {named} files its ini names ({}). The upload may be incomplete, or it is an add-on for another mod. Parts that need those files don't show.",
            list(&[buffers, textures].concat())
        ));
    }
    // a texture or two of many (a face variant left out) is no news; a good share is
    if !textures.is_empty() && textures.len() * 4 >= named {
        let n = textures.len();
        return Some(format!("{n} {} the mod's ini names {} not in it ({}), so some parts show without {}.", if n == 1 { "texture" } else { "textures" }, if n == 1 { "is" } else { "are" }, list(&textures), if n == 1 { "it" } else { "them" }));
    }
    None
}

fn last(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

fn stem(file: &str) -> &str {
    file.rsplit_once('.').map_or(file, |(s, _)| s)
}

/// What `packs` needs of an ini.
struct Facts {
    rel: String,
    /// Lower case.
    text: String,
    agent: Option<String>,
    /// The hashes it draws its own mesh on.
    claims: Vec<String>,
    /// Its namespace, lower case.
    ns: Option<String>,
}

/// Whether `outfit` is an outfit of `agent` (named after it: "SigridSummer") that every one of `hashes` that is the
/// agent's is the outfit's too: an ini naming only those is as much the outfit's.
fn outfit_fits(agent: &str, outfit: &str, hashes: &[String]) -> bool {
    let ix = library::index();
    let (Some(a), Some(o)) = (ix.agents.get(agent), ix.agents.get(outfit)) else { return false };
    outfit != agent && outfit.starts_with(agent) && hashes.iter().filter(|h| a.has_hash(h)).all(|h| o.has_hash(h))
}

/// The models of a mod's inis. The game loads every ini in a mod folder at once, so the inis for one character
/// make one model (a pack): a hair ini, a weapon ini and the body ini show together, and a merged toggle mod's
/// master ini switches between the looks in the others. Inis that draw the same part with nothing to choose
/// between them (two versions of an outfit side by side) become a choice (a slot) in the Look row.
fn packs(source: &Source, inis: Vec<String>, helpers: Vec<String>, fallback: &str) -> Vec<Entry> {
    let facts = |rel: &String| {
        let text = source.read(rel).map(|b| String::from_utf8_lossy(&b).to_lowercase()).unwrap_or_default();
        let ini = ini::Ini::parse(&text);
        let dir = source::parent(rel);
        // a resource whose file the mod does not have: XXMI loads nothing into it
        let lacks_file = |v: &str| {
            ini.get(mesh::resource_ref(v), "filename").is_some_and(|f| {
                let f = f.trim().trim_matches('"').replace('\\', "/");
                !f.is_empty() && source.find(&source::join(dir, &f)).or_else(|| source.find(&f)).is_none()
            })
        };
        let mut claims: Vec<String> = ini
            .sections
            .iter()
            .filter(|s| s.name.starts_with("textureoverride"))
            // (an index buffer the ini does not have draws nothing: the game skips it)
            .filter(|s| s.lines.iter().any(|l| matches!(l, ini::Line::Set(k, v) if k == "drawindexed" || k == "draw" || (k == "ib" && v != "null" && ini.section(mesh::resource_ref(v)).is_some()))))
            // nor does one whose index buffer file is missing from the mod: XXMI binds an empty buffer there and the
            // draw makes nothing, so the section draws no part another ini could stand in for (a merged pack whose
            // hair filter lost its buffer next to the pack's own hair ini)
            .filter(|s| !s.lines.iter().any(|l| matches!(l, ini::Line::Set(k, v) if k == "ib" && v != "null" && lacks_file(v))))
            .filter_map(|s| ini.get(&s.name, "hash").map(|h| h.trim().to_string()))
            .collect();
        claims.sort();
        claims.dedup();
        Facts { rel: rel.clone(), agent: mesh::ini_agent(&text, rel), claims, ns: mesh::ini_namespace(&text).map(|n| n.to_lowercase()), text }
    };
    let mut draw: Vec<Facts> = inis.iter().map(facts).collect();
    let mut help: Vec<Facts> = helpers.iter().map(facts).collect();
    let mut agents: Vec<String> = Vec::new();
    for f in draw.iter().chain(&help) {
        if let Some(a) = &f.agent
            && !agents.contains(a)
        {
            agents.push(a.clone());
        }
    }
    // by character; an ini Huss cannot place goes with the only character there is, else alone
    // an ini matched to an agent whose outfit the mod's other inis are for, and that names none of the agent's own
    // hashes the outfit does not share (a tail add-on next to a swimsuit), goes with the outfit
    for f in draw.iter_mut().chain(help.iter_mut()) {
        let Some(a) = f.agent.clone() else { continue };
        let hashes: Vec<String> = f.text.lines().filter_map(|l| l.trim().strip_prefix("hash")).filter_map(|r| r.trim_start().strip_prefix('=')).map(|h| h.trim().to_string()).collect();
        if let Some(o) = agents.iter().find(|o| outfit_fits(&a, o, &hashes)) {
            f.agent = Some(o.clone());
        }
    }
    agents.retain(|a| draw.iter().chain(&help).any(|f| f.agent.as_ref() == Some(a)));
    let mut groups: Vec<Vec<Facts>> = (0..agents.len()).map(|_| Vec::new()).collect();
    let mut alone: Vec<Facts> = Vec::new();
    let only = (agents.len() == 1).then(|| agents[0].clone());
    for (f, draws) in draw.into_iter().map(|f| (f, true)).chain(help.into_iter().map(|f| (f, false))) {
        match f.agent.clone().or(only.clone()).and_then(|a| agents.iter().position(|x| *x == a)) {
            Some(i) => groups[i].push(f),
            None if draws => alone.push(f),
            None => {}
        }
    }
    let single = |f: &Facts| {
        let dir = source::parent(&f.rel);
        let siblings = source.files().iter().filter(|g| source::parent(g) == dir && g.to_lowercase().ends_with(".ini")).count();
        let folder = if dir.is_empty() { fallback } else { last(dir) };
        let label = if siblings > 1 { format!("{folder} · {}", stem(last(&f.rel))) } else { folder.to_string() };
        Entry { label, kind: Kind::Mod(f.rel.clone()) }
    };
    let mut out = Vec::new();
    for (gi, mut g) in groups.into_iter().enumerate() {
        if g.is_empty() {
            continue;
        }
        if g.len() == 1 {
            out.push(single(&g[0]));
            continue;
        }
        // in the order of the files
        g.sort_by_key(|f| source.files().iter().position(|x| *x == f.rel));
        let spaces: Vec<String> = g.iter().filter_map(|f| f.ns.clone()).collect();
        // switched by a master ini of the mod (its condition names another ini's namespace)
        let gated = |f: &Facts| spaces.iter().any(|ns| f.ns.as_ref() != Some(ns) && f.text.contains(&format!("$\\{ns}\\")));
        let mut parent: Vec<usize> = (0..g.len()).collect();
        fn root(p: &mut [usize], i: usize) -> usize {
            let mut i = i;
            while p[i] != i {
                p[i] = p[p[i]];
                i = p[i];
            }
            i
        }
        for i in 0..g.len() {
            for j in i + 1..g.len() {
                // alternatives share most of what the smaller one draws; one shared part (a gadget the body and the
                // weapon ini both draw) makes them halves of one outfit
                let shared = g[i].claims.iter().filter(|h| g[j].claims.contains(h)).count();
                let need = (g[i].claims.len().min(g[j].claims.len()) / 2).max(1);
                if shared >= need && !(gated(&g[i]) && gated(&g[j])) {
                    let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                    parent[b] = a;
                }
            }
        }
        let agent = &agents[gi];
        let mut slots: Vec<Slot> = Vec::new();
        let mut seen: Vec<usize> = Vec::new();
        for i in 0..g.len() {
            let r = root(&mut parent, i);
            if seen.contains(&r) {
                continue;
            }
            seen.push(r);
            let options: Vec<usize> = (0..g.len()).filter(|&j| root(&mut parent, j) == r).collect();
            if options.len() < 2 {
                continue;
            }
            // named after the part they share (the library's name for it), else their folder
            let shared: Vec<&String> = g[options[0]].claims.iter().filter(|h| options[1..].iter().any(|&o| g[o].claims.contains(h))).collect();
            let part = library::index().agents.get(agent).and_then(|a| a.components.iter().find(|c| shared.iter().any(|h| c.ib.eq_ignore_ascii_case(h))).map(|c| c.component_name.clone()));
            let dirs: Vec<&str> = options.iter().map(|&o| source::parent(&g[o].rel)).collect();
            let label = part.unwrap_or_else(|| if dirs.iter().all(|d| *d == dirs[0]) && !dirs[0].is_empty() { last(dirs[0]).to_string() } else { format!("Version {}", slots.len() + 1) });
            let stems: Vec<&str> = options.iter().map(|&o| stem(last(&g[o].rel))).collect();
            let unique = stems.iter().enumerate().all(|(i, s)| !stems[..i].iter().any(|t| t.eq_ignore_ascii_case(s)));
            let names = options.iter().zip(&stems).map(|(&o, s)| if unique { s.to_string() } else { last(source::parent(&g[o].rel)).to_string() }).collect();
            slots.push(Slot { label, options, names });
        }
        // the mod's name: the folder that holds them all
        let mut common: Vec<&str> = source::parent(&g[0].rel).split('/').collect();
        for f in &g[1..] {
            let d: Vec<&str> = source::parent(&f.rel).split('/').collect();
            let n = common.iter().zip(&d).take_while(|(a, b)| a == b).count();
            common.truncate(n);
        }
        let label = common.iter().rev().find(|c| !c.is_empty()).map_or(fallback.to_string(), |c| c.to_string());
        out.push(Entry { label, kind: Kind::Pack { inis: g.iter().map(|f| f.rel.clone()).collect(), slots } });
    }
    out.extend(alone.iter().map(single));
    tell_apart(&mut out);
    out
}

/// Models that would show under one name get what sets them apart: the folder (else the ini) each of their inis
/// sits in below the shared one ("Alice - Sky Scroll · Alice" and "Alice - Sky Scroll · Alice Fluffy hair +
/// Hamster's Alice Summer"), else a number.
fn tell_apart(out: &mut [Entry]) {
    let labels: Vec<String> = out.iter().map(|e| e.label.clone()).collect();
    for (i, e) in out.iter_mut().enumerate() {
        if labels.iter().filter(|l| **l == labels[i]).count() < 2 {
            continue;
        }
        let inis: Vec<String> = match &e.kind {
            Kind::Mod(r) => vec![r.clone()],
            Kind::Pack { inis, .. } => inis.clone(),
            _ => continue,
        };
        let mut bits: Vec<String> = Vec::new();
        for r in &inis {
            let parts: Vec<&str> = r.split('/').collect();
            let at = parts.iter().position(|p| *p == e.label).map_or(0, |p| p + 1);
            let bit = if at + 1 < parts.len() { parts[at].to_string() } else { stem(last(r)).to_string() };
            if !bits.contains(&bit) {
                bits.push(bit);
            }
        }
        if !bits.is_empty() {
            e.label = format!("{} · {}", e.label, bits.join(" + "));
        }
    }
    let labels: Vec<String> = out.iter().map(|e| e.label.clone()).collect();
    for (i, e) in out.iter_mut().enumerate() {
        let n = labels[..i].iter().filter(|l| **l == labels[i]).count();
        if n > 0 {
            e.label = format!("{} ({})", e.label, n + 1);
        }
    }
}

/// The agent the mod's names point at: its inis' folders and names and their section names, by the identifier's
/// name rules (a family name several agents share names nobody). The download's own name is not used: it is often
/// a site's or a mirror's, not the mod maker's.
pub fn name_hint(_path: &str, source: &Source) -> Option<String> {
    let inis: Vec<&String> = source.files().iter().filter(|f| f.to_lowercase().ends_with(".ini")).take(64).collect();
    name_hint_in("", source, &inis)
}

/// The same over some inis of the mod only (one of a bundle for several characters).
pub fn name_hint_in(_label: &str, source: &Source, inis: &[&String]) -> Option<String> {
    let mut sections: Vec<String> = Vec::new();
    for f in inis.iter().copied() {
        let Ok(b) = source.read(f) else { continue };
        let text = String::from_utf8_lossy(&b);
        sections.extend(text.lines().map(str::trim).filter_map(|l| l.strip_prefix('[').and_then(|r| r.split_once(']')).map(|x| x.0.to_string())));
    }
    let paths: Vec<&str> = inis.iter().map(|f| f.as_str()).collect();
    identify::by_names(&paths, &sections.iter().map(String::as_str).collect::<Vec<_>>()).map(str::to_string)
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
    // inis that draw nothing and whose character Huss cannot tell, but hold keys (a merged mod's master ini):
    // they join the pack of the mod's character
    let mut helpers: Vec<(&String, bool)> = Vec::new();
    let mut texture_only = false;
    // texture-only inis for a character the asset repo does not have: shown on the game's own model when the mod's
    // names say whose it is and the game's rig is there
    let mut tex_inis: Vec<String> = Vec::new();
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
        // a texture-only ini copied next to the full mod keeps the full mod's resource list), or hides a part of the
        // game's mesh (`handling = skip`: the character is drawn without it)
        let skips = |l: &str| l.strip_prefix("handling").and_then(|r| r.trim_start().strip_prefix('=')).is_some_and(|v| v.trim() == "skip");
        let draws = text.lines().map(str::trim).any(|l| (["drawindexed", "draw ", "draw=", "ib ", "ib="].iter().any(|k| l.starts_with(k)) && !l.starts_with("ib = null")) || skips(l));
        if !draws {
            // a texture-only mod opens on the original character when Huss knows whose hashes these are
            let hashes: Vec<String> = text.lines().filter_map(|l| l.trim().strip_prefix("hash")).filter_map(|r| r.trim_start().strip_prefix('=')).map(|h| h.trim().to_string()).collect();
            if library::match_agent(&hashes).is_none() {
                texture_only = true;
                tex_inis.push(f.clone());
                if text.contains("[key") || mesh::ini_namespace(&text).is_some() {
                    helpers.push((f, f.split('/').any(|c| c.to_lowercase().starts_with("disabled"))));
                }
                continue;
            }
        }
        let disabled = f.split('/').any(|c| c.to_lowercase().starts_with("disabled"));
        inis.push((f, disabled));
    }
    let any_enabled = inis.iter().any(|(_, d)| !d);
    let enabled = |v: Vec<(&String, bool)>| -> Vec<String> { v.into_iter().filter(|(_, d)| !(*d && any_enabled)).map(|(f, _)| f.clone()).collect() };
    models.extend(packs(&source, enabled(inis), enabled(helpers), &fallback));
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
    let hint = name_hint(&path.to_string_lossy(), &source);
    let rig_for = |a: &str| gamerig::find(a).is_some() || extract::can_extract(a);
    // a bundle for several characters names none as a whole: each ini whose own names point at one
    if hint.is_none() && models.is_empty() {
        tex_inis.retain(|f| name_hint_in(f, &source, &[f]).is_some_and(|a| rig_for(&a)));
    }
    if models.is_empty()
        && !tex_inis.is_empty()
        && (hint.as_deref().is_none_or(rig_for))
    {
        let disabled = |f: &String| f.split('/').any(|c| c.to_lowercase().starts_with("disabled"));
        if tex_inis.iter().any(|f| !disabled(f)) {
            tex_inis.retain(|f| !disabled(f));
        }
        models.extend(packs(&source, tex_inis, Vec::new(), &fallback));
    }
    if models.is_empty()
        && only_ini.is_none()
        && let Some(agent) = textures_agent(&source)
    {
        models.push(Entry { label: fallback.clone(), kind: Kind::Textures(agent.to_string()) });
    }
    if models.is_empty() && !texture_only && only_ini.is_none() && helper_inis(&source).next().is_some() {
        let what = helper_inis(&source).map(|f| stem(last(f)).to_string()).take(3).collect::<Vec<_>>().join(", ");
        return Err(format!("This is not a skin: {what} is a helper other mods use (shared commands, no character in it). It goes in the game's Mods folder as it is. Open a character mod to see it in Huss."));
    }
    if models.is_empty() && only_ini.is_none() && !source.files().iter().any(|f| f.to_lowercase().ends_with(".ini")) && source.files().iter().any(|f| f.to_lowercase().ends_with(".dds")) {
        return Err("This holds only textures, with no ini to tell the game where they go: it is an add-on for another mod. Put its files into the mod it was made for and open that mod.".into());
    }
    if models.is_empty() && texture_only {
        return Err("This mod only changes textures, so it has no model in it to show. Huss shows mods that carry the model (made with XXMI Tools' Export Mod).".into());
    }
    if models.is_empty() {
        return Err("No ZZZ model was found in there. Open a mod made with XXMI Tools (its folder, .zip or .ini), or a character dump folder.".into());
    }
    Ok(Prepared { root: path.to_string_lossy().into_owned(), name, models, source, hint, replays: Default::default(), replay_looks: Default::default() })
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
        self.load_look(id, step, &std::collections::HashMap::new())
    }

    /// The looks model `id` can switch between: its ini's toggles (none for a dump).
    pub fn looks(&self, id: usize) -> Vec<ini::Toggle> {
        if let Some(t) = self.replay_looks.lock().unwrap_or_else(|e| e.into_inner()).get(&id) {
            let mut out = self.slot_looks(id);
            out.extend(t.iter().cloned());
            return out;
        }
        match self.models.get(id).map(|e| &e.kind) {
            Some(Kind::Mod(rel)) => {
                let Ok(text) = self.source.read(rel) else { return Vec::new() };
                ini::Ini::parse(&String::from_utf8_lossy(&text)).toggles()
            }
            // the pack's choices, then the toggles of all its inis
            Some(Kind::Pack { inis, slots }) => {
                let mut out: Vec<ini::Toggle> = slots
                    .iter()
                    .enumerate()
                    .map(|(n, s)| ini::Toggle { var: format!("__slot{n}"), label: s.label.clone(), start: 0.0, values: (0..s.options.len()).map(|v| v as f64).collect(), names: s.names.clone() })
                    .collect();
                if let Ok(text) = mesh::pack_texts(&self.source, inis, &|_| true) {
                    out.extend(ini::Ini::parse(&text).toggles());
                }
                out
            }
            _ => Vec::new(),
        }
    }

    /// A pack's choices between inis that draw the same part.
    fn slot_looks(&self, id: usize) -> Vec<ini::Toggle> {
        match self.models.get(id).map(|e| &e.kind) {
            Some(Kind::Pack { slots, .. }) => slots
                .iter()
                .enumerate()
                .map(|(n, s)| ini::Toggle { var: format!("__slot{n}"), label: s.label.clone(), start: 0.0, values: (0..s.options.len()).map(|v| v as f64).collect(), names: s.names.clone() })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The pack option each slot shows (the first to start with).
    fn slot_picks(slots: &[Slot], look: &std::collections::HashMap<String, f64>) -> Vec<usize> {
        slots.iter().enumerate().map(|(n, s)| look.get(&format!("__slot{n}")).map_or(0, |v| (*v as usize).min(s.options.len().saturating_sub(1)))).collect()
    }

    /// Model `id` by the replay (XXMI itself runs the mod), when it can take it.
    fn replayed(&self, id: usize, step: &Option<std::sync::Arc<dyn Fn(&str) + Send + Sync>>, look: &std::collections::HashMap<String, f64>) -> Result<mesh::Loaded, String> {
        let e = self.models.get(id).ok_or("no such model")?;
        let (want, picks): (Vec<String>, Vec<usize>) = match &e.kind {
            Kind::Mod(ini) => (vec![ini.clone()], Vec::new()),
            Kind::Pack { inis, slots } => {
                let picks = Self::slot_picks(slots, look);
                let keep = |i: usize| slots.iter().zip(&picks).all(|(s, &p)| s.options.iter().position(|&o| o == i).is_none_or(|x| x == p));
                (inis.iter().enumerate().filter(|(i, _)| keep(*i)).map(|(_, f)| f.clone()).collect(), picks)
            }
            _ => return Err("not a mod with a model".into()),
        };
        let say = |s: &str| {
            if let Some(f) = step {
                f(s)
            }
        };
        let key = (id, picks);
        let cached = self.replays.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned();
        let m = match cached {
            Some(Some(m)) => m,
            Some(None) => return Err("the replay cannot take this model".into()),
            None => {
                // every other model's inis are left out of what XXMI loads
                let unwanted: Vec<String> = self
                    .models
                    .iter()
                    .flat_map(|m| match &m.kind {
                        Kind::Mod(i) => vec![i.clone()],
                        Kind::Pack { inis, .. } => inis.clone(),
                        _ => Vec::new(),
                    })
                    .filter(|f| !want.contains(f))
                    .collect();
                let own = name_hint_in(&e.label, &self.source, &want.iter().collect::<Vec<_>>()).or_else(|| self.hint.clone());
                let root = Path::new(&self.root);
                let root = if self.root.to_lowercase().ends_with(".ini") { root.parent().unwrap_or(root) } else { root };
                let mut t = std::time::Instant::now();
                let prepared = replay::Mod::prepare(root, &self.source, &want, &unwanted, own.as_deref(), &e.label, &say);
                replay::lap("load: replay prepared", &mut t);
                match prepared {
                    Ok(m) => {
                        let m = std::sync::Arc::new(m);
                        self.replays.lock().unwrap_or_else(|e| e.into_inner()).insert(key, Some(m.clone()));
                        m
                    }
                    Err(err) => {
                        self.replays.lock().unwrap_or_else(|e| e.into_inner()).insert(key, None);
                        return Err(err);
                    }
                }
            }
        };
        let st = step.clone();
        let l = m.load(look, st.map(|f| Box::new(move |s: &str| f(s)) as Box<dyn Fn(&str) + Send>))?;
        self.replay_looks.lock().unwrap_or_else(|e| e.into_inner()).insert(id, m.toggles.iter().map(|t| t.toggle.clone()).collect());
        if replay::ahead_on() {
            m.capture_ahead(look);
        }
        Ok(l)
    }

    /// The same, with some of the mod's toggles switched (`var` -> value, see `looks`).
    pub fn load_look(&self, id: usize, step: Option<Box<dyn Fn(&str) + Send>>, look: &std::collections::HashMap<String, f64>) -> Result<mesh::Loaded, String> {
        let e = self.models.get(id).ok_or("That model is not in the skin.")?;
        let inis: Vec<&String> = match &e.kind {
            Kind::Mod(ini) => vec![ini],
            Kind::Pack { inis, .. } => inis.iter().collect(),
            _ => Vec::new(),
        };
        let mut t = std::time::Instant::now();
        let lacking = missing_files(&self.source, &inis);
        replay::lap("load: missing files", &mut t);
        let mut l = self.load_look_as_is(id, step, look)?;
        if let Some(n) = lacking {
            l.warnings.insert(0, n);
        }
        Ok(l)
    }

    fn load_look_as_is(&self, id: usize, step: Option<Box<dyn Fn(&str) + Send>>, look: &std::collections::HashMap<String, f64>) -> Result<mesh::Loaded, String> {
        let e = self.models.get(id).ok_or("That model is not in the skin.")?;
        // XXMI itself first; the ini reader when it cannot
        let step = if replay::enabled() && matches!(e.kind, Kind::Mod(_) | Kind::Pack { .. }) {
            let shared: Option<std::sync::Arc<dyn Fn(&str) + Send + Sync>> = step.map(|f| {
                let f = std::sync::Mutex::new(f);
                std::sync::Arc::new(move |s: &str| (f.lock().unwrap_or_else(|e| e.into_inner()))(s)) as std::sync::Arc<dyn Fn(&str) + Send + Sync>
            });
            match self.replayed(id, &shared, look) {
                Ok(l) => return Ok(l),
                Err(err) => {
                    replay::note(&format!("{}: ini reader used ({err})", e.label));
                    self.replay_looks.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                }
            }
            shared.map(|f| Box::new(move |s: &str| f(s)) as Box<dyn Fn(&str) + Send>)
        } else {
            step
        };
        match &e.kind {
            Kind::Mod(ini) => {
                // its own names first: a bundle may hold mods for several characters
                let own = name_hint_in(ini, &self.source, &[ini]).or_else(|| self.hint.clone());
                mesh::load_mod(&self.source, ini, &e.label, step, look, own.as_deref())
            }
            Kind::Dump(dir) => mesh::load_dump(&self.source, dir, &e.label),
            Kind::Textures(agent) => mesh::load_textures(&self.source, agent, &e.label, step),
            Kind::Pack { inis, slots } => {
                // each slot shows the option picked (the first to start with)
                let keep = |i: usize| {
                    slots.iter().enumerate().all(|(n, s)| match s.options.iter().position(|&o| o == i) {
                        None => true,
                        Some(p) => p == look.get(&format!("__slot{n}")).map_or(0, |v| (*v as usize).min(s.options.len() - 1)),
                    })
                };
                let own = name_hint_in(&e.label, &self.source, &inis.iter().collect::<Vec<_>>()).or_else(|| self.hint.clone());
                mesh::load_pack(&self.source, inis, &keep, &e.label, step, look, own.as_deref())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_under_one_name_are_told_apart() {
        let mut m = vec![
            Entry { label: "Sky".into(), kind: Kind::Mod("Sky/Alice.ini".into()) },
            Entry { label: "Sky".into(), kind: Kind::Pack { inis: vec!["Sky/Hair/H.ini".into(), "Sky/Summer/S.ini".into()], slots: vec![] } },
            Entry { label: "Other".into(), kind: Kind::Mod("Other/O.ini".into()) },
        ];
        tell_apart(&mut m);
        assert_eq!(m[0].label, "Sky \u{b7} Alice");
        assert_eq!(m[1].label, "Sky \u{b7} Hair + Summer");
        assert_eq!(m[2].label, "Other");
    }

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

    /// A test's folder of files, removed when it goes out of scope (also when the test fails).
    struct Scratch(std::path::PathBuf);

    impl std::ops::Deref for Scratch {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for Scratch {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str, files: &[(&str, &[u8])]) -> Scratch {
        let dir = std::env::temp_dir().join(format!("huss-zzz-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (f, b) in files {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        }
        Scratch(dir)
    }

    #[test]
    fn a_helper_ini_says_what_it_is() {
        let dir = scratch("helper", &[("SlotFix.ini", b"namespace = SlotFix\n[Constants]\nglobal $x = 0\n[CommandListSlotFix]\nrun = CommandListCleanUp\n")]);
        assert_eq!(Zzz.claim(&dir), Claim::Yes);
        let err = prepare(&dir).err().unwrap();
        assert!(err.contains("not a skin") && err.contains("SlotFix"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_model_without_its_buffers_says_so() {
        // it hides Robin's body to draw its own, whose vertex buffer is not there: an error, not Robin with holes
        let ini = b"[TextureOverrideRobinBodyA]\nhash = 0badf00d\nmatch_first_index = 0\nhandling = skip\nib = ResourceRobinBodyAIB\ndrawindexed = 3, 0, 0\n[ResourceRobinBodyAIB]\ntype = Buffer\nformat = DXGI_FORMAT_R32_UINT\nfilename = RobinBodyA.ib\n";
        let dir = scratch("nobuf", &[("Robin.ini", ini), ("RobinBodyA.ib", &[0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0])]);
        let prep = prepare(&dir).unwrap();
        let err = prep.load_look(0, None, &Default::default()).err().unwrap();
        assert!(err.contains("no vertex buffer") && err.contains("robinbodya"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_ini_for_the_agent_goes_with_her_outfit() {
        // Sigrid's hair index buffer, which her summer outfit shares: as much the outfit's
        let hair = library::index().agents["SigridSummer"].components.iter().map(|c| c.ib.clone()).find(|h| library::index().agents["Sigrid"].has_hash(h)).expect("a shared index buffer");
        assert!(outfit_fits("Sigrid", "SigridSummer", &[hair.clone(), "deadbeef".into()]));
        assert!(!outfit_fits("SigridSummer", "Sigrid", std::slice::from_ref(&hair)));
        // one of the agent's own the outfit does not have: the agent's
        let own = library::index().agents["Sigrid"].components.iter().map(|c| c.ib.clone()).find(|h| !library::index().agents["SigridSummer"].has_hash(h)).expect("an index buffer of her own");
        assert!(!outfit_fits("Sigrid", "SigridSummer", &[hair, own]));
    }

    #[test]
    fn textures_without_an_ini() {
        // named after Miyabi's parts: shown on her original model
        let dir = scratch("tex", &[("Extra/MiyabiHairADiffuse.dds", b"DDS not really"), ("Extra/MiyabiHairADiffuse1.dds", b"DDS")]);
        assert_eq!(Zzz.claim(&dir), Claim::Yes);
        let prep = prepare(&dir).unwrap();
        assert!(matches!(&prep.models[0].kind, Kind::Textures(a) if a == "Miyabi"));
        std::fs::remove_dir_all(&dir).ok();
        // named after nothing Huss knows: an add-on for another mod
        let dir = scratch("tex2", &[("a/Glow.dds", b"DDS"), ("a/x.ini.bak", b"")]);
        assert!(prepare(&dir).err().unwrap().contains("only textures"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn files_the_ini_names_but_the_mod_lacks_are_told() {
        let ini = b"[ResourceBodyIB]\nfilename = Body.ib\n[ResourceBodyDiffuse]\nfilename = ../Tex/Body.dds\n[ResourceHairIB]\nfilename = Hair.ib\n[TextureOverrideX]\n; filename = gone.ib\n";
        let dir = scratch("lack", &[("M/Mod.ini", ini), ("M/Body.ib", b"x")]);
        let src = Source::open(&dir).unwrap();
        let ini = "M/Mod.ini".to_string();
        let n = missing_files(&src, &[&ini]).unwrap();
        assert!(n.starts_with("This mod is missing 2 of the 3 files") && n.contains("Hair.ib, Body.dds"), "{n}");
        let dir2 = scratch("lack2", &[("M/Mod.ini", b"[ResourceBodyIB]\nfilename = Body.ib\n[ResourceT]\nfilename = T.dds\n"), ("M/Body.ib", b"x")]);
        assert_eq!(missing_files(&Source::open(&dir2).unwrap(), &[&ini]).as_deref(), Some("1 texture the mod's ini names is not in it (T.dds), so some parts show without it."));
        let dir3 = scratch("lack3", &[("M/Mod.ini", b"[ResourceBodyIB]\nfilename = Body.ib\n"), ("M/Body.ib", b"x")]);
        assert_eq!(missing_files(&Source::open(&dir3).unwrap(), &[&ini]), None);
    }

    #[test]
    fn names_point_at_an_agent() {
        // the ini's names (LindverneBodyA) outweigh the other name in the download's
        let dir = scratch("hint", &[("Modules/WildRanch/Lindverne_WildRanch.ini", b"[TextureOverrideLindverneBodyA]\nhash = c0975bbf\n[ResourceLindverneBodyAIB]\nfilename = a.ib\n")]);
        let src = Source::open(&dir).unwrap();
        assert_eq!(name_hint("dl/Lindverne_Sunbringer__749592.zip", &src).as_deref(), Some("Lindverne"));
        assert_eq!(name_hint("dl/whatever.zip", &Source::open(&scratch("hint2", &[("a.ini", b"[TextureOverrideX]\n")])).unwrap()), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_section_whose_index_buffer_file_is_missing_draws_no_part() {
        // a merged pack: the outfit ini also filters the hair, but its filtered hair buffer was left out of the
        // download; the pack's hair ini draws the hair. XXMI loads both, and only the hair ini's hair shows: one model
        let comps: Vec<String> = library::index().agents["Qingyi"].components.iter().map(|c| c.ib.clone()).collect();
        let (body, hair) = (&comps[0], &comps[1]);
        let outfit = format!(
            "[TextureOverrideBodyA]\nhash = {body}\nmatch_first_index = 0\nhandling = skip\nib = ResourceBodyIB\ndrawindexed = 3, 0, 0\n[ResourceBodyIB]\nfilename = Body.ib\n\
             [TextureOverrideHairFilter]\nhash = {hair}\nmatch_first_index = 0\nhandling = skip\nib = ResourceHairFiltered\ndrawindexed = auto\n[ResourceHairFiltered]\nfilename = HairFiltered.ib\n"
        );
        let hair_ini = format!("[TextureOverrideHairA]\nhash = {hair}\nmatch_first_index = 0\nhandling = skip\nib = ResourceHairIB\ndrawindexed = 3, 0, 0\n[ResourceHairIB]\nfilename = Hair.ib\n");
        let inis = vec!["P/Outfit/Q.ini".to_string(), "P/Hair/Q.ini".to_string()];
        let slots = |extra: &[(&str, &[u8])]| {
            let mut files: Vec<(&str, &[u8])> = vec![("P/Outfit/Q.ini", outfit.as_bytes()), ("P/Outfit/Body.ib", b"x"), ("P/Hair/Q.ini", hair_ini.as_bytes()), ("P/Hair/Hair.ib", b"x")];
            files.extend_from_slice(extra);
            let dir = scratch("lostfilter", &files);
            let out = packs(&Source::open(&dir).unwrap(), inis.clone(), Vec::new(), "x");
            assert_eq!(out.len(), 1);
            match &out[0].kind {
                Kind::Pack { slots, .. } => slots.len(),
                _ => panic!("not a pack"),
            }
        };
        assert_eq!(slots(&[]), 0);
        // with its buffer the filter draws the hair too: the two inis are two versions of the hair
        assert_eq!(slots(&[("P/Outfit/HairFiltered.ib", b"x")]), 1);
    }

    #[test]
    fn claims_only_mods() {
        assert_eq!(Zzz.claim(Path::new("x/skin.fantome")), Claim::No);
        assert_eq!(Zzz.claim(Path::new("x/pak01_dir.vpk")), Claim::No);
    }
}
