//! Pulls an agent's game rig (skeleton, meshes with the face and its expressions, every animation) out of the
//! user's own ZZZ install, once, into the rig cache gamerig reads (`zzz\rigs\<Agent>`).
//!
//! The game's files are read with AnimeStudio (MIT, LegionInstaller/AnimeStudioUltimate), fetched once into
//! the cache. zzz_rigs.json (made by scripts/zzz-rig-index.py) says which of the game's Blocks files hold each
//! agent's Animator, meshes and clips, so only those are read, a few at a time, and the raw clips are turned
//! into Huss's small clip files as they come.

use crate::gamerig;
use crate::library;
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

const INDEX: &str = include_str!("zzz_rigs.json");

/// The AnimeStudio build Huss runs (framework-dependent: needs Microsoft's .NET 10 runtime).
const TOOL_URL: &str = "https://github.com/LegionInstaller/AnimeStudioUltimate/releases/download/v1.8.1/AnimeStudioUltimate-1.8.1-net10.zip";
const TOOL_EXE: &str = "AnimeStudio.CLI.exe";
const DOTNET_URL: &str = "https://dotnet.microsoft.com/download/dotnet/10.0";

#[derive(Debug, Deserialize)]
pub struct Entry {
    /// The game's name for the character (`Avatar_Female_Size03_JaneDoe`); its Animator is `<avatar>_Model`.
    pub avatar: String,
    /// For an outfit: the agent it is an outfit of (its clips are marked `^`).
    pub base: Option<String>,
    /// Blocks files holding the Animator.
    pub model: Vec<String>,
    /// Mesh name -> the Blocks file holding it.
    pub meshes: HashMap<String, String>,
    /// Blocks file -> the clips to take from it (after `<avatar>_`, or `^` + after `<base>_`).
    pub clips: HashMap<String, Vec<String>>,
    /// Blocks file -> the agent's materials in it (made by scripts/zzz-mat-index.py).
    #[serde(default)]
    pub materials: HashMap<String, Vec<String>>,
    /// Texture PathID -> (name, Blocks file): the agent's light maps and the face shadow maps.
    #[serde(default)]
    pub textures: HashMap<String, (String, String)>,
    /// Mesh name -> its submeshes as (first index, index count): what a mod's match_first_index and
    /// match_index_count point at (made by scripts/zzz-mesh-layouts.py).
    #[serde(default)]
    pub layouts: HashMap<String, Vec<[u32; 2]>>,
    /// Renderer -> the game mesh it draws as the game has it now: its vertex count and submeshes as (first index,
    /// index count, vertex count) (made by scripts/zzz-mesh-export.py). `layouts` keeps an older game version's.
    #[serde(default)]
    pub mesh_sizes: HashMap<String, MeshSize>,
    /// The agent's English names as the game shows them ("Phoenix", "Eldreda Sunbringer"), from the game's text
    /// (made by scripts/zzz-agent-names.py).
    #[serde(default)]
    pub names: Vec<String>,
    /// Every Blocks file holding one of the agent's materials (`materials` keeps the fewest): its textures sit in one
    /// of them (made by scripts/zzz-material-files.py).
    #[serde(default)]
    pub material_files: Vec<String>,
    /// The agent's weapon rig, when it has one: its Animator (`<avatar>_Weapon_Model`, a copy of the agent's
    /// skeleton plus the weapon's bones under the hands) and the Blocks files holding it
    /// (made by scripts/zzz-weapon-index.py).
    #[serde(default)]
    pub weapon: Option<Weapon>,
    /// The agent's round icon in the game (`IconRoleCircle1641`) and the Blocks file holding it
    /// (made by scripts/zzz-icon-index.py).
    #[serde(default)]
    pub icon: Option<Icon>,
}

#[derive(Debug, Deserialize)]
pub struct MeshSize {
    pub verts: u32,
    pub subs: Vec<[u32; 3]>,
}

#[derive(Debug, Deserialize)]
pub struct Icon {
    pub name: String,
    pub blk: String,
}

#[derive(Debug, Deserialize)]
pub struct Weapon {
    pub animator: String,
    pub blks: Vec<String>,
}

#[derive(Deserialize)]
struct Index {
    agents: HashMap<String, Entry>,
}

fn index() -> &'static Index {
    static I: OnceLock<Index> = OnceLock::new();
    I.get_or_init(|| serde_json::from_str(INDEX).expect("zzz_rigs.json"))
}

/// Every agent the game index knows.
pub fn agents() -> impl Iterator<Item = &'static str> {
    index().agents.keys().map(|k| k.as_str())
}

/// What the game holds for a library agent, when Huss knows.
pub fn entry(agent: &str) -> Option<&'static Entry> {
    index().agents.get(agent)
}

/// Every agent the game index knows, by Huss's name for it.
pub fn entries() -> impl Iterator<Item = (&'static str, &'static Entry)> {
    index().agents.iter().map(|(k, e)| (k.as_str(), e))
}

/// The game's Blocks folder: `HUSS_ZZZ_GAME` (the game folder), else the usual Steam and HoYoPlay places.
pub fn game_blocks() -> Option<PathBuf> {
    let blocks = |game: &Path| game.join("ZenlessZoneZero_Data").join("StreamingAssets").join("Blocks");
    let mut games: Vec<PathBuf> = Vec::new();
    if let Ok(g) = std::env::var("HUSS_ZZZ_GAME") {
        games.push(PathBuf::from(g));
    }
    // Steam: its library folders, from libraryfolders.vdf
    let mut steam_libs: Vec<PathBuf> = Vec::new();
    for steam in [r"C:\Program Files (x86)\Steam", r"C:\Program Files\Steam"] {
        let vdf = Path::new(steam).join("steamapps").join("libraryfolders.vdf");
        steam_libs.push(PathBuf::from(steam));
        if let Ok(text) = std::fs::read_to_string(&vdf) {
            for line in text.lines() {
                let l = line.trim();
                if let Some(rest) = l.strip_prefix("\"path\"") {
                    let p = rest.trim().trim_matches('"').replace("\\\\", "\\");
                    steam_libs.push(PathBuf::from(p));
                }
            }
        }
    }
    for lib in steam_libs {
        games.push(lib.join("steamapps").join("common").join("Zenless Zone Zero").join("games").join("ZenlessZoneZero Game"));
    }
    // HoYoPlay and the older launcher, on any drive
    for d in b'C'..=b'Z' {
        let root = PathBuf::from(format!("{}:\\", d as char));
        if !root.exists() {
            continue;
        }
        for rel in [
            r"Program Files\HoYoPlay\games\ZenlessZoneZero Game",
            r"HoYoPlay\games\ZenlessZoneZero Game",
            r"Program Files\Zenless Zone Zero\ZenlessZoneZero Game",
            r"Games\HoYoPlay\games\ZenlessZoneZero Game",
            r"SteamLibrary\steamapps\common\Zenless Zone Zero\games\ZenlessZoneZero Game",
        ] {
            games.push(root.join(rel));
        }
    }
    games.into_iter().map(|g| blocks(&g)).find(|b| b.is_dir())
}

/// What a mod says of one game mesh it draws over (one hash): the first indices and index counts it matches.
#[derive(Debug, Default, Clone)]
pub struct ModLayout {
    pub firsts: Vec<u32>,
    pub counts: Vec<u32>,
}

/// The game's codename part of an avatar (`Avatar_Female_Size02_Pheony_Illness` -> "Pheony").
pub fn code_of(avatar: &str) -> &str {
    let rest = avatar.splitn(4, '_').nth(3).unwrap_or(avatar);
    rest.split('_').next().unwrap_or(rest)
}

/// Whether Huss can pull this agent's rig from the game here.
pub fn can_extract(agent: &str) -> bool {
    entry(agent).is_some() && game_blocks().is_some()
}

pub(crate) fn no_window(c: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c
}

/// AnimeStudio's CLI, fetched into the cache the first time.
pub(crate) fn tool(step: &dyn Fn(&str)) -> Result<PathBuf, String> {
    let dir = library::cache_dir().join("tools").join("AnimeStudio");
    let find = |d: &Path| -> Option<PathBuf> {
        let direct = d.join(TOOL_EXE);
        if direct.is_file() {
            return Some(direct);
        }
        std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).find_map(|p| Some(p.join(TOOL_EXE)).filter(|x| x.is_file()))
    };
    if let Some(exe) = find(&dir) {
        return Ok(exe);
    }
    step("Getting the game file reader (once)");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let zip = dir.join("AnimeStudio.zip");
    let res = ureq::get(TOOL_URL).header("User-Agent", "Huss").call().map_err(|e| format!("Could not get the game file reader ({e}). Check the internet connection."))?;
    let mut body = res.into_body();
    let bytes = body.with_config().limit(200 * 1024 * 1024).read_to_vec().map_err(|e| format!("The game file reader came in cut short ({e}). Try again."))?;
    std::fs::write(&zip, bytes).map_err(|e| format!("{}: {e}", zip.display()))?;
    crate::zip::extract_all(&zip, &dir).map_err(|e| format!("Could not unpack the game file reader: {e}"))?;
    let _ = std::fs::remove_file(&zip);
    find(&dir).ok_or_else(|| "The game file reader's download did not have its program in it.".into())
}

/// Runs AnimeStudio on the files in `input`, writing into `output`.
fn run(exe: &Path, input: &Path, output: &Path, types: &str, names: &str, json: bool) -> Result<(), String> {
    let mut c = Command::new(exe);
    c.arg(input).arg(output).args(["--game", "ZZZ", "--types", types, "--names", names]);
    if json {
        c.args(["--export_type", "JSON"]);
    }
    let out = no_window(&mut c).output().map_err(|e| format!("Could not start the game file reader: {e}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if text.contains("You must install or update .NET") || text.contains("framework 'Microsoft.NETCore.App'") {
        return Err(format!("Reading the game files needs Microsoft .NET 10. Install the .NET 10 runtime from {DOTNET_URL}, then open this again."));
    }
    if !out.status.success() {
        let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
        return Err(format!("The game file reader stopped: {last}"));
    }
    Ok(())
}

/// Runs AnimeStudio on the files in `input` with any further arguments (`--types`, `--export_type Raw`,
/// `--map_op AssetMap`), writing into a fresh `output`.
pub(crate) fn run_args(exe: &Path, input: &Path, output: &Path, args: &[&str]) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(output);
    let mut c = Command::new(exe);
    c.arg(input).arg(output).args(["--game", "ZZZ"]).args(args).arg("--silent");
    let out = no_window(&mut c).output().map_err(|e| format!("Could not start the game file reader: {e}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if text.contains("You must install or update .NET") || text.contains("framework 'Microsoft.NETCore.App'") {
        return Err(format!("Reading the game files needs Microsoft .NET 10. Install the .NET 10 runtime from {DOTNET_URL}, then open this again."));
    }
    if !out.status.success() {
        let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
        return Err(format!("The game file reader stopped: {last}"));
    }
    Ok(())
}

/// Every file under `dir` with extension `ext`.
pub(crate) fn files_with(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Copies Blocks files (by number) into a fresh `dir`.
pub(crate) fn stage(blocks: &Path, numbers: &BTreeSet<&str>, dir: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for n in numbers {
        let from = blocks.join(format!("{n}.blk"));
        std::fs::copy(&from, dir.join(format!("{n}.blk"))).map_err(|e| format!("The game file {} is missing ({e}). The game may have updated since this Huss was made.", from.display()))?;
    }
    Ok(())
}

/// Pulls `agent`'s rig out of the game into its rig folder; returns that folder.
pub fn extract(agent: &str, step: &dyn Fn(&str)) -> Result<PathBuf, String> {
    let e = entry(agent).ok_or_else(|| format!("Huss does not know where {agent} is in the game files yet."))?;
    let blocks = game_blocks().ok_or("Zenless Zone Zero is not installed where Huss can find it.")?;
    let exe = tool(step)?;
    let work = library::cache_dir().join("work").join(agent);
    let rig = gamerig::rig_dir(agent);
    let part = rig.with_extension("part");
    let _ = std::fs::remove_dir_all(&work);
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(part.join("meshes")).map_err(|e| format!("{}: {e}", part.display()))?;
    std::fs::create_dir_all(part.join("anims")).map_err(|e| format!("{}: {e}", part.display()))?;
    // the materials (step 4) need nothing from the steps before: read side by side with them
    let materials = {
        let (agent, part) = (agent.to_string(), part.clone());
        std::thread::spawn(move || extract_materials(&agent, &part, &|_: &str| {}))
    };
    // only the clips the pose list shows (all of them for an agent that has none of those)
    let full_name = |n: &String| match n.strip_prefix('^') {
        Some(b) => format!("{}_{b}", base_avatar(e)),
        None => format!("{}_{n}", e.avatar),
    };
    let mut files: Vec<(&String, Vec<String>)> = e.clips.iter().map(|(f, names)| (f, names.iter().map(full_name).filter(|n| gamerig::wanted_clip(n)).collect::<Vec<_>>())).filter(|(_, n)| !n.is_empty()).collect();
    if files.is_empty() {
        files = e.clips.iter().map(|(f, names)| (f, names.iter().map(full_name).collect())).collect();
    }
    // the files with the most clips first (they take the longest): the four readers finish closer together
    files.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(b.0)));
    let total = 3;
    let say = |done: usize, what: &str| step(&format!("Reading {agent} from the game (once) · {}% · {what}", done * 100 / total));

    // 1. the Animator: the skeleton, and the renderers' names
    say(0, "skeleton");
    let (inp, out) = (work.join("in"), work.join("out"));
    stage(&blocks, &e.model.iter().map(|s| s.as_str()).collect(), &inp)?;
    run(&exe, &inp, &out, "Animator", &format!("^{}_Model$", e.avatar), false)?;
    let mut fbx = files_with(&out, "fbx").into_iter().next().ok_or("The game file reader found no skeleton for this agent.")?;
    // the game keeps some agents' Animator in several files, one of them a cutscene's copy with no renderers under
    // the agent (CampusLead): read the files one at a time then, and keep the one that draws the agent's meshes
    if e.model.len() > 1 && renderers_of(&fbx, e) < e.meshes.len().min(1) {
        let mut best = (0, None);
        for (k, blk) in e.model.iter().enumerate() {
            let (i2, o2) = (work.join(format!("m{k}")).join("in"), work.join(format!("m{k}")).join("out"));
            stage(&blocks, &[blk.as_str()].into_iter().collect(), &i2)?;
            if run(&exe, &i2, &o2, "Animator", &format!("^{}_Model$", e.avatar), false).is_err() {
                continue;
            }
            if let Some(f) = files_with(&o2, "fbx").into_iter().next() {
                let n = renderers_of(&f, e);
                if n > best.0 {
                    best = (n, Some(f));
                }
            }
        }
        if let (_, Some(f)) = best {
            fbx = f;
        }
    }
    std::fs::copy(&fbx, part.join("model.fbx")).map_err(|e| format!("{}: {e}", fbx.display()))?;
    let scene = crate::fbx::scene(&crate::fbx::parse(&std::fs::read(part.join("model.fbx")).map_err(|e| e.to_string())?)?)?;
    let root = scene.models.iter().find(|m| m.parent.is_none() && m.kind != "Mesh").map(|m| m.id);
    let renderers: Vec<&str> = scene.models.iter().filter(|m| m.parent == root && root.is_some()).map(|m| m.name.as_str()).filter(|n| e.meshes.contains_key(*n)).collect();

    // 2. the meshes those renderers draw, as the game has them
    say(1, "model");
    if !renderers.is_empty() {
        // an index value is the Blocks file, or `file|asset` when the game keeps the mesh under another name
        // (`SeparateMesh_<avatar>_Model_<renderer>`, as it does for most agents since 2.0)
        let at = |n: &str| e.meshes.get(n).map(|v| v.split_once('|').map_or((v.as_str(), n.to_string()), |(f, a)| (f, a.to_string())));
        let files: BTreeSet<&str> = renderers.iter().filter_map(|n| at(n)).map(|x| x.0).collect();
        let assets: Vec<String> = renderers.iter().filter_map(|n| at(n)).map(|x| exact(&x.1)).collect();
        stage(&blocks, &files, &inp)?;
        let _ = std::fs::remove_dir_all(&out);
        run(&exe, &inp, &out, "Mesh", &format!("^({})$", assets.join("|")), true)?;
        for f in files_with(&out, "json") {
            if let Some(name) = f.file_name() {
                std::fs::copy(&f, part.join("meshes").join(name)).map_err(|e| format!("{}: {e}", f.display()))?;
            }
        }
    }
    // 2b. the weapon: its bones (under the hands) and meshes, so a mod's weapon follows the hands
    if e.weapon.is_some() {
        say(1, "weapon");
        let _ = std::fs::remove_dir_all(&out);
        if let Err(err) = weapon_into(&exe, &blocks, e, &inp, &out, &part) {
            let _ = std::fs::write(part.join("weapon-error.txt"), err);
        }
    }
    let rig_now = gamerig::load_dir(&part)?;

    // 3. the clips: a Blocks file per run of the reader, four runs at a time, each clip turned into a small clip
    // file as it comes
    say(2, "animations");
    let bad = std::sync::atomic::AtomicUsize::new(0);
    let failed: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = 4;
    let (finished, running) = (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(workers));
    std::thread::scope(|s| {
        for w in 0..workers {
            let (finished, running) = (&finished, &running);
            let (files, bad, failed, next, rig_now, exe, blocks, work, part) = (&files, &bad, &failed, &next, &rig_now, &exe, &blocks, &work, &part);
            s.spawn(move || {
                let (inp, out) = (work.join(format!("clips{w}")).join("in"), work.join(format!("clips{w}")).join("out"));
                loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some((file, names)) = files.get(k) else { break };
                    let res = stage(blocks, &[file.as_str()].into_iter().collect(), &inp).and_then(|_| {
                        let _ = std::fs::remove_dir_all(&out);
                        run(exe, &inp, &out, "AnimationClip", &format!("^({})$", names.join("|")), false)
                    });
                    if let Err(err) = res {
                        failed.lock().unwrap().get_or_insert(err);
                        break;
                    }
                    finished.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    for a in files_with(&out, "anim") {
                        match gamerig::compact(&a, rig_now) {
                            Ok(_) => {
                                let h = a.with_extension("hclip");
                                if let Some(name) = h.file_name() {
                                    let _ = std::fs::rename(&h, part.join("anims").join(name)).or_else(|_| std::fs::copy(&h, part.join("anims").join(name)).map(|_| ()));
                                }
                            }
                            Err(_) => {
                                bad.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            }
                        }
                        let _ = std::fs::remove_file(&a);
                    }
                }
                running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            });
        }
        // how many of the clip files are read, from this thread (`step` stays here)
        let mut shown = usize::MAX;
        while running.load(std::sync::atomic::Ordering::SeqCst) > 0 {
            let f = finished.load(std::sync::atomic::Ordering::SeqCst);
            if f != shown {
                step(&format!("Reading {agent} from the game (once) · {}% · animations {f}/{}", (2 * files.len() + f) * 100 / (3 * files.len().max(1)), files.len()));
                shown = f;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });
    if let Some(err) = failed.into_inner().unwrap() {
        return Err(err);
    }
    let bad = bad.into_inner();
    let _ = std::fs::remove_dir_all(&work);
    // 4. the materials: the game's own shading colours and values for each part
    say(total, "materials");
    step(&format!("Reading {agent}'s materials from the game (once)"));
    if let Err(err) = materials.join().unwrap_or_else(|_| Err("reading the materials stopped".into())) {
        let _ = std::fs::write(part.join("materials-error.txt"), err);
    }
    if bad > 0 {
        let _ = std::fs::write(part.join("skipped.txt"), format!("{bad} clips did not fit this skeleton"));
    }
    let _ = std::fs::write(part.join("version.txt"), gamerig::RIG_VERSION);
    let _ = std::fs::remove_dir_all(&rig);
    std::fs::rename(&part, &rig).map_err(|e| format!("{}: {e}", rig.display()))?;
    Ok(rig)
}

/// How many of the agent's renderers (`meshes`) are under the root of an exported Animator.
pub(crate) fn renderers_in(fbx: &Path, agent: &str) -> usize {
    entry(agent).map_or(0, |e| renderers_of(fbx, e))
}

fn renderers_of(fbx: &Path, e: &Entry) -> usize {
    let Ok(scene) = std::fs::read(fbx).map_err(|e| e.to_string()).and_then(|b| crate::fbx::parse(&b)).and_then(|t| crate::fbx::scene(&t)) else { return 0 };
    let root = scene.models.iter().find(|m| m.parent.is_none() && m.kind != "Mesh").map(|m| m.id);
    scene.models.iter().filter(|m| root.is_some() && m.parent == root && e.meshes.contains_key(m.name.as_str())).count()
}

/// Exports `e`'s weapon Animator into `dir` as weapon.fbx and the meshes its renderers draw into dir\meshes.
fn weapon_into(exe: &Path, blocks: &Path, e: &Entry, inp: &Path, out: &Path, dir: &Path) -> Result<(), String> {
    let w = e.weapon.as_ref().ok_or("This agent has no weapon in the game.")?;
    stage(blocks, &w.blks.iter().map(|s| s.as_str()).collect(), inp)?;
    run(exe, inp, out, "Animator", &format!("^{}$", exact(&w.animator)), false)?;
    let fbx = files_with(out, "fbx").into_iter().next().ok_or("The game file reader found no weapon for this agent.")?;
    std::fs::copy(&fbx, dir.join(gamerig::WEAPON_FBX)).map_err(|e| format!("{}: {e}", fbx.display()))?;
    let scene = crate::fbx::scene(&crate::fbx::parse(&std::fs::read(dir.join(gamerig::WEAPON_FBX)).map_err(|e| e.to_string())?)?)?;
    let root = scene.models.iter().find(|m| m.parent.is_none() && m.kind != "Mesh").map(|m| m.id);
    let renderers: Vec<&str> = scene.models.iter().filter(|m| m.parent == root && root.is_some()).map(|m| m.name.as_str()).filter(|n| e.meshes.contains_key(*n)).collect();
    if renderers.is_empty() {
        return Ok(());
    }
    let at = |n: &str| e.meshes.get(n).map(|v| v.split_once('|').map_or((v.as_str(), n.to_string()), |(f, a)| (f, a.to_string())));
    let files: BTreeSet<&str> = renderers.iter().filter_map(|n| at(n)).map(|x| x.0).collect();
    stage(blocks, &files, inp)?;
    let _ = std::fs::remove_dir_all(out);
    run(exe, inp, out, "Mesh", &format!("^({})$", renderers.iter().filter_map(|n| at(n)).map(|x| exact(&x.1)).collect::<Vec<_>>().join("|")), true)?;
    std::fs::create_dir_all(dir.join("meshes")).map_err(|e| e.to_string())?;
    for f in files_with(out, "json") {
        if let Some(name) = f.file_name() {
            std::fs::copy(&f, dir.join("meshes").join(name)).map_err(|e| format!("{}: {e}", f.display()))?;
        }
    }
    Ok(())
}

/// Adds the weapon to a rig pulled before Huss read weapons (once; a failure is kept in weapon-error.txt).
pub fn extract_weapon(agent: &str, dir: &Path, step: &dyn Fn(&str)) -> Result<(), String> {
    let e = entry(agent).ok_or("Huss does not know this agent's game files.")?;
    let blocks = game_blocks().ok_or("Zenless Zone Zero is not installed where Huss can find it.")?;
    let exe = tool(step)?;
    step(&format!("Reading {agent}'s weapon from the game (once)"));
    let work = library::cache_dir().join("work").join(format!("{agent}-weapon"));
    let _ = std::fs::remove_dir_all(&work);
    let r = weapon_into(&exe, &blocks, e, &work.join("in"), &work.join("out"), dir);
    let _ = std::fs::remove_dir_all(&work);
    r
}

/// The agent's round icon from the game (read once, then kept in the cache's `icons` folder).
pub fn agent_icon(agent: &str) -> Result<huss_core::model::Image, String> {
    let icon = entry(agent).and_then(|e| e.icon.as_ref()).ok_or("Huss does not know this agent's icon.")?;
    let dir = library::cache_dir().join("icons");
    let png = dir.join(format!("{}.png", icon.name));
    if !png.is_file() {
        let blocks = game_blocks().ok_or("Zenless Zone Zero is not installed where Huss can find it.")?;
        let exe = tool(&|_: &str| {})?;
        let work = library::cache_dir().join("work").join(format!("{}-icon", icon.name));
        let (inp, out) = (work.join("in"), work.join("out"));
        stage(&blocks, &[icon.blk.as_str()].into_iter().collect(), &inp)?;
        run(&exe, &inp, &out, "Texture2D", &format!("^{}$", exact(&icon.name)), false)?;
        let got = files_with(&out, "png").into_iter().next().ok_or_else(|| "The game file reader found no icon for this agent.".to_string());
        let r = got.and_then(|f| {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            std::fs::copy(&f, &png).map(|_| ()).map_err(|e| format!("{}: {e}", png.display()))
        });
        let _ = std::fs::remove_dir_all(&work);
        r?;
    }
    crate::material::read_png(&png, false)
}

/// A regex alternative for an exact name.
pub(crate) fn exact(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c.to_string() } else { format!("\\{c}") }).collect()
}

/// Reads `agent`'s materials from the game into `dir` (its rig folder): `materials.json` and the face shadow map.
pub fn extract_materials(agent: &str, dir: &Path, step: &dyn Fn(&str)) -> Result<(), String> {
    use crate::material::{self, Mat, Set};
    let e = entry(agent).ok_or_else(|| format!("Huss does not know where {agent} is in the game files yet."))?;
    if e.materials.is_empty() {
        return Err("no materials in the index".into());
    }
    let blocks = game_blocks().ok_or("Zenless Zone Zero is not installed where Huss can find it.")?;
    let exe = tool(step)?;
    step(&format!("Reading {agent}'s materials from the game (once)"));
    let work = library::cache_dir().join("work").join(format!("{agent}-materials"));
    let (inp, out) = (work.join("in"), work.join("out"));
    let names: Vec<String> = e.materials.values().flatten().map(|n| exact(n)).collect();
    stage(&blocks, &e.materials.keys().map(|s| s.as_str()).collect(), &inp)?;
    let _ = std::fs::remove_dir_all(&out);
    run(&exe, &inp, &out, "Material", &format!("^({})$", names.join("|")), true)?;
    // each material, and the texture it takes its slots (or the face's shade line) from
    let mut mats: Vec<(Mat, Option<(String, String)>)> = Vec::new();
    for f in files_with(&out, "json") {
        let Ok(bytes) = std::fs::read(&f) else { continue };
        let Ok((mut m, shader, tex)) = material::read_material_json(&bytes) else { continue };
        m.shader = material::kind(&m.name, shader).to_string();
        let key = if m.shader == "face" { "_LightTex" } else { "_OtherDataTex" };
        let t = tex.get(key).and_then(|id| e.textures.get(&id.to_string())).cloned();
        if m.shader != "other" && !mats.iter().any(|(x, _)| x.name == m.name) {
            mats.push((m, t));
        }
    }
    // their textures, read as pictures
    let wanted: Vec<&(String, String)> = mats.iter().filter_map(|(_, t)| t.as_ref()).collect();
    if !wanted.is_empty() {
        stage(&blocks, &wanted.iter().map(|t| t.1.as_str()).collect(), &inp)?;
        let _ = std::fs::remove_dir_all(&out);
        let tn: BTreeSet<String> = wanted.iter().map(|t| exact(&t.0)).collect();
        run(&exe, &inp, &out, "Texture2D", &format!("^({})$", tn.into_iter().collect::<Vec<_>>().join("|")), false)?;
    }
    let pngs = files_with(&out, "png");
    let png_of = |name: &str| pngs.iter().find(|p| p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case(name)));
    let mut set = Set::default();
    for (mut m, t) in mats {
        if let Some((name, _)) = &t
            && let Some(png) = png_of(name)
        {
            // the game's pictures run bottom-up against the mods' textures
            if let Ok(img) = material::read_png(png, true) {
                if m.shader == "face" {
                    if !dir.join(material::FACE_MAP).exists() {
                        write_png(&dir.join(material::FACE_MAP), &img)?;
                    }
                } else {
                    m.fp = material::fingerprint(&img);
                }
                m.light_map = Some(name.clone());
            }
        }
        set.mats.push(m);
    }
    set.mats.sort_by(|a, b| a.name.cmp(&b.name));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::write(dir.join(material::FILE), serde_json::to_vec(&set).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", dir.display()))
}

/// Where `extract_textures` keeps the game's textures in a rig folder.
pub const TEXTURES: &str = "textures";
/// Written in `TEXTURES` once they were read from every file `extract_textures` reads now (an older Huss read fewer,
/// and missed the face's colour map of some agents).
pub const TEXTURES_DONE: &str = ".read-2";

/// Reads `agent`'s own colour, light and normal maps (`<Code>_Body_Map1_D`, `_M`, `_N`) from the game into
/// `dir`\textures, for drawing the game's meshes where a mod has none of its own. They sit in the Blocks files
/// that hold the agent's model, meshes, materials and light maps, so only those are read.
pub fn extract_textures(agent: &str, dir: &Path, step: &dyn Fn(&str)) -> Result<(), String> {
    let e = entry(agent).ok_or_else(|| format!("Huss does not know where {agent} is in the game files yet."))?;
    let blocks = game_blocks().ok_or("Zenless Zone Zero is not installed where Huss can find it.")?;
    let exe = tool(step)?;
    step(&format!("Reading {agent}'s textures from the game (once)"));
    let mut files: BTreeSet<&str> = e.model.iter().map(|s| s.as_str()).collect();
    files.extend(e.meshes.values().map(|v| v.split_once('|').map_or(v.as_str(), |(f, _)| f)));
    files.extend(e.materials.keys().map(|s| s.as_str()));
    files.extend(e.textures.values().filter(|(n, _)| !n.contains("Face_Lightmap")).map(|(_, b)| b.as_str()));
    let mut codes: Vec<&str> = vec![code_of(&e.avatar)];
    if let Some(b) = &e.base {
        codes.push(code_of(b));
    }
    let work = library::cache_dir().join("work").join(format!("{agent}-textures"));
    let (inp, out) = (work.join("in"), work.join("out"));
    // the other files holding its materials, those this install has (the face's colour map may be in one)
    let more: Vec<&str> = e.material_files.iter().map(|s| s.as_str()).filter(|f| !files.contains(f)).collect();
    let r = stage(&blocks, &files, &inp)
        .map(|_| {
            for n in &more {
                let _ = std::fs::copy(blocks.join(format!("{n}.blk")), inp.join(format!("{n}.blk")));
            }
        })
        .and_then(|_| run(&exe, &inp, &out, "Texture2D", &format!("^({})_.*_(D|M|N)$", codes.iter().map(|c| exact(c)).collect::<Vec<_>>().join("|")), false)).and_then(|_| {
        let to = dir.join(TEXTURES);
        std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
        for f in files_with(&out, "png") {
            if let Some(name) = f.file_name() {
                std::fs::copy(&f, to.join(name)).map_err(|e| format!("{}: {e}", f.display()))?;
            }
        }
        std::fs::write(to.join(TEXTURES_DONE), b"").map_err(|e| format!("{}: {e}", to.display()))
    });
    let _ = std::fs::remove_dir_all(&work);
    r
}

fn write_png(path: &Path, img: &huss_core::model::Image) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.width, img.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    w.write_image_data(&img.rgba).map_err(|e| e.to_string())
}

/// The base agent's game name for an outfit (`base` holds it).
fn base_avatar(e: &Entry) -> &str {
    e.base.as_deref().unwrap_or(&e.avatar)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_library_agent_is_in_the_game_index() {
        for name in crate::library::index().agents.keys() {
            let e = super::entry(name).unwrap_or_else(|| panic!("{name} missing from zzz_rigs.json"));
            assert!(e.avatar.starts_with("Avatar_"), "{name}: {}", e.avatar);
            assert!(!e.model.is_empty(), "{name} has no Animator file");
        }
        let jane = super::entry("Jane").unwrap();
        assert_eq!(jane.avatar, "Avatar_Female_Size03_JaneDoe");
        assert!(jane.meshes.contains_key("JaneDoe_Face"));
        assert!(jane.clips.values().flatten().any(|c| c == "Ani_Maincity_Idle"));
    }
}
