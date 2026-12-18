//! Send to After Effects (main.js 181-479) and the app status.
//!
//! The app renders the intro into Footages\<Skin>\ next to the template project, writes the icons and a
//! skinshot.json there, and asks After Effects to load that folder through the Ability Bar script (League) or the
//! app's own ae\Deadlock Loader.jsx (Deadlock). Nothing in After Effects is opened or closed from here except
//! by the runner script itself.
//!
//! The skin folder, Footages\<Skin>\:
//!   <Skin>.aep     the skin's own project (After Effects saves it there after loading)
//!   Videos\        Intro.mov, Outro.mov
//!   Icons\         Q.png, W.png, E.png, R.png, Passive.png (League only)
//!   SkinShot\      skinshot.json, the loader script and its log (the app's own files)

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Runtime};

use crate::paths::{self, AeTemplate, safe_name, test_mode};
use crate::{procs, winproc};

const LOG: &str = "SkinShot log.txt";
const SUB_VIDEOS: &str = "Videos";
const SUB_ICONS: &str = "Icons";
const SUB_APP: &str = "SkinShot";

/// The folder this session may write into, and which template it belongs to.
pub struct AeSession {
    dir: Mutex<Option<PathBuf>>,
    game: Mutex<String>,
}

impl Default for AeSession {
    fn default() -> Self {
        AeSession { dir: Mutex::new(None), game: Mutex::new("league".into()) }
    }
}

fn game_of(game: Option<&str>) -> &'static str {
    if game == Some("deadlock") { "deadlock" } else { "league" }
}

/// AfterFX.exe of the newest After Effects in C:\Program Files\Adobe.
pub fn after_effects_exe() -> Option<PathBuf> {
    after_effects_exe_in(Path::new(r"C:\Program Files\Adobe"))
}

pub fn after_effects_exe_in(base: &Path) -> Option<PathBuf> {
    let mut dirs: Vec<String> = std::fs::read_dir(base)
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|d| d.to_lowercase().starts_with("adobe after effects"))
        .collect();
    // JS sort() compares UTF-16 code units; reverse puts the newest year first
    dirs.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    dirs.reverse();
    dirs.into_iter().map(|d| base.join(d).join("Support Files").join("AfterFX.exe")).find(|exe| exe.exists())
}

/// What After Effects shows right now, from its window.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AeWindow {
    pub running: bool,
    pub title: String,
    pub responding: bool,
    pub unsaved: bool,
}

/// Picks the window that stands for After Effects: the one titled "Adobe After Effects…", else the first.
/// Its title ends in " *" while the open project has unsaved changes.
pub fn classify(running: bool, windows: &[(String, bool)]) -> AeWindow {
    let mut best: Option<AeWindow> = None;
    for (title, hung) in windows {
        let row = AeWindow { running: true, title: title.clone(), responding: !hung, unsaved: title.trim_end().ends_with('*') };
        if best.is_none() || title.to_lowercase().contains("adobe after effects") {
            best = Some(row);
        }
    }
    best.unwrap_or(AeWindow { running, title: String::new(), responding: true, unsaved: false })
}

/// After Effects can run scripts once its main window is up: its title then names a project
/// ("Adobe After Effects 2024 - Untitled Project.aep"). While the splash still loads plug-ins a script is refused.
pub fn is_ready_title(title: &str) -> bool {
    let low = title.to_lowercase();
    let Some(i) = low.find("adobe after effects") else { return false };
    let rest = &title[i + "adobe after effects".len()..];
    // " - " followed by something
    rest.match_indices(" - ").any(|(j, _)| rest.len() > j + 3 && !rest[j + 3..].trim_end_matches(char::is_whitespace).is_empty())
}

pub fn ae_window() -> AeWindow {
    let wins = winproc::process_windows("AfterFX.exe");
    classify(wins.running, &wins.windows)
}

pub fn ae_running() -> bool {
    winproc::process_windows("AfterFX.exe").running
}

pub fn ae_ready() -> bool {
    winproc::process_windows("AfterFX.exe").windows.iter().any(|(t, _)| is_ready_title(t))
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Check {
    pub level: &'static str,
    pub text: String,
}

fn check(level: &'static str, text: impl Into<String>) -> Check {
    Check { level, text: text.into() }
}

/// Everything ae_check looks at, gathered first so the rules can be tested.
#[derive(Debug, Clone)]
pub struct Facts {
    pub deadlock: bool,
    pub test: bool,
    pub tpl: String,
    pub footages: bool,
    pub project: bool,
    pub script: bool,
    pub ffmpeg: bool,
    pub free_gb: Option<f64>,
    pub exe: bool,
    pub window: AeWindow,
    pub sent_before: bool,
}

/// The checks the Send dialog shows before anything is rendered. A 'stop' keeps the Send button off; the rest only
/// say what will happen.
pub fn rules(f: &Facts) -> Vec<Check> {
    let mut out = Vec::new();
    let tpl = &f.tpl;
    if !f.footages && !f.test {
        out.push(check("stop", format!("The Footages folder next to {tpl} was not found.")));
    }
    if !f.test && !f.project {
        out.push(check("stop", format!("{tpl} was not found in Templates.")));
    }
    if !f.script {
        out.push(check("stop", if f.deadlock { "The Deadlock loader script is missing from the app folder." } else { "Ability Bar.jsx was not found in Tools." }));
    }
    if !f.ffmpeg {
        out.push(check("stop", "ffmpeg is not installed, so the videos cannot be written. Install it with: winget install ffmpeg"));
    }
    // two ProRes videos at 4K can take a few GB
    if let Some(gb) = f.free_gb {
        if gb < 2.0 {
            out.push(check("stop", format!("Only {gb:.1} GB is free on that drive. The videos need about 2 GB.")));
        } else if gb < 6.0 {
            out.push(check("warn", format!("{gb:.1} GB free on that drive: enough, but it is getting full.")));
        }
    }
    if !f.exe {
        out.push(check("warn", "After Effects was not found on this PC. The files go to Footages only."));
    } else {
        let w = &f.window;
        let name = project_name(&w.title);
        if !w.running {
            out.push(check("info", "After Effects is closed. It will be started for you."));
        } else if !w.responding {
            out.push(check("warn", "After Effects is not responding. It loads the skin once it is free again."));
        } else if w.unsaved && name.to_lowercase() == tpl.to_lowercase() {
            out.push(check("warn", format!("{tpl} has unsaved changes. The send opens the template from disk, so save it first (Ctrl+S) or those changes are left out.")));
        } else if w.unsaved && !w.title.to_lowercase().contains("footages") {
            out.push(check(
                "warn",
                format!("{} has unsaved changes. After Effects will ask about them when the template opens.", if name.is_empty() { "The open project" } else { &name }),
            ));
        }
    }
    if f.sent_before {
        out.push(check("info", "Sent before. The earlier project is kept as SkinShot\\Previous project.aep."));
    }
    out
}

/// The project's file name from the window title: after the first " - ", without " *", last path part.
pub fn project_name(title: &str) -> String {
    let parts: Vec<&str> = title.split(" - ").collect();
    let rest = parts.get(1..).map(|p| p.join(" - ")).unwrap_or_default();
    let trimmed = rest.trim_end();
    let no_star = trimmed.strip_suffix('*').map(|s| s.trim_end()).unwrap_or(trimmed);
    no_star.rsplit(['\\', '/']).next().unwrap_or("").trim().to_string()
}

/// JS: (bavail * bsize) / 1024 ** 3 of the Footages drive (or the temp folder when Footages is missing).
fn free_gb(t: &AeTemplate) -> Option<f64> {
    let p = if t.footages.exists() { t.footages.clone() } else { std::env::temp_dir() };
    winproc::free_bytes(&p).map(|b| b as f64 / 1024f64.powi(3))
}

fn tpl_name(t: &AeTemplate) -> String {
    t.project.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn facts(game: &str, skin: &str) -> Facts {
    let dl = game == "deadlock";
    let t = paths::ae_template(game);
    let exe = after_effects_exe().is_some();
    let folder = safe_name(skin);
    Facts {
        deadlock: dl,
        test: test_mode(),
        tpl: tpl_name(&t),
        footages: t.footages.exists(),
        project: t.project.exists(),
        script: t.script.exists(),
        ffmpeg: crate::encoder::find_ffmpeg().is_some(),
        free_gb: free_gb(&t),
        exe,
        window: if exe { ae_window() } else { AeWindow::default() },
        sent_before: !folder.is_empty() && t.footages.join(&folder).join(format!("{folder}.aep")).exists(),
    }
}

// ---- the runner scripts (main.js 340-373 and deadlockRunner 382-415, byte for byte) ----

/// JSON.stringify of the path with backslashes as slashes.
fn js(p: &Path) -> String {
    js_str(&p.to_string_lossy())
}

fn js_str(s: &str) -> String {
    serde_json::to_string(&s.replace('\\', "/")).unwrap()
}

pub fn league_runner(dir: &Path, t: &AeTemplate) -> String {
    let lines: Vec<String> = vec![
        "// Written by Huss: opens the Spotlight template (unless it is already open), loads this skin into it".into(),
        "// through the Ability Bar (videos, names, colours, icons) and saves it as the skin's own project.".into(),
        r#"// To run it again by hand: File > Scripts > Run Script File, or "Load from SkinShot" in the Ability Bar panel."#.into(),
        "(function () {".into(),
        format!("    var dir = new Folder({});", js(dir)),
        format!(r#"    var log = new File(dir.fsName + "/{SUB_APP}/{LOG}");"#),
        "    if (log.exists) return;   // already running or done (the app may knock more than once while After Effects starts)".into(),
        r#"    log.encoding = "UTF-8"; if (log.open("w")) { log.write("working\n"); log.close(); }"#.into(),
        "    function done(ok, msg) {".into(),
        format!(r#"        var f = new File(dir.fsName + "/{SUB_APP}/{LOG}");"#),
        r#"        f.encoding = "UTF-8";"#.into(),
        r#"        if (f.open("w")) { f.write((ok ? "ok" : "error") + "\n" + msg); f.close(); }"#.into(),
        r#"        if (!ok) alert("Huss\n\n" + msg);"#.into(),
        "    }".into(),
        "    try {".into(),
        format!("        var project = new File({});", js(&t.project)),
        "        var open = app.project && app.project.file && app.project.file.fsName.toLowerCase() === project.fsName.toLowerCase();".into(),
        "        if (!open) {".into(),
        r#"            if (!project.exists) { done(false, "The Spotlight project was not found:\n" + project.fsName); return; }"#.into(),
        "            // another skin's own project is saved first, so opening the template asks nothing and loses nothing".into(),
        format!("            var foot = {};", js_str(&t.footages.to_string_lossy().to_lowercase())),
        "            var cur = app.project && app.project.file;".into(),
        r#"            if (cur && cur.fsName.replace(/\\/g, "/").toLowerCase().indexOf(foot + "/") === 0) app.project.save();"#.into(),
        "            app.open(project);".into(),
        "        }".into(),
        "        $.global.ABILITYBAR_HEADLESS = true;".into(),
        format!("        try {{ $.evalFile(new File({})); }} finally {{ $.global.ABILITYBAR_HEADLESS = false; }}", js(&t.script)),
        "        var r = $.global.AbilityBar.loadSkinShot(dir);".into(),
        "        done(r.ok, r.message);".into(),
        r#"    } catch (e) { done(false, (e.message || String(e)) + (e.line ? " (line " + e.line + ")" : "")); }"#.into(),
        "})();".into(),
        String::new(),
    ];
    lines.join("\r\n")
}

/// Opens "Deadlock Source.aep" unless it is the open project (another Deadlock skin's own project is saved first),
/// then loads the skin folder with ae\Deadlock Loader.jsx and writes the log.
pub fn deadlock_runner(dir: &Path, t: &AeTemplate) -> String {
    let lines: Vec<String> = vec![
        "// Written by Huss: opens the Deadlock template (unless it is already open), loads this skin into it".into(),
        "// (intro, gameplay recording, theme colour, names) and saves it as the skin's own project.".into(),
        "// To run it again by hand: File > Scripts > Run Script File.".into(),
        "(function () {".into(),
        format!("    var dir = new Folder({});", js(dir)),
        format!(r#"    var log = new File(dir.fsName + "/{SUB_APP}/{LOG}");"#),
        "    if (log.exists) return;   // already running or done (the app may knock more than once while After Effects starts)".into(),
        r#"    log.encoding = "UTF-8"; if (log.open("w")) { log.write("working\n"); log.close(); }"#.into(),
        "    function done(ok, msg) {".into(),
        format!(r#"        var f = new File(dir.fsName + "/{SUB_APP}/{LOG}");"#),
        r#"        f.encoding = "UTF-8";"#.into(),
        r#"        if (f.open("w")) { f.write((ok ? "ok" : "error") + "\n" + msg); f.close(); }"#.into(),
        r#"        if (!ok) alert("Huss\n\n" + msg);"#.into(),
        "    }".into(),
        "    try {".into(),
        format!("        var project = new File({});", js(&t.project)),
        "        var open = app.project && app.project.file && app.project.file.fsName.toLowerCase() === project.fsName.toLowerCase();".into(),
        "        if (!open) {".into(),
        r#"            if (!project.exists) { done(false, "The Deadlock project was not found:\n" + project.fsName); return; }"#.into(),
        format!("            var foot = {};", js_str(&t.footages.to_string_lossy().to_lowercase())),
        "            var cur = app.project && app.project.file;".into(),
        r#"            if (cur && cur.fsName.replace(/\\/g, "/").toLowerCase().indexOf(foot + "/") === 0) app.project.save();"#.into(),
        "            app.open(project);".into(),
        "        }".into(),
        format!("        $.evalFile(new File({}));", js(&t.script)),
        "        var r = $.global.SkinShotDeadlock.load(dir);".into(),
        "        done(r.ok, r.message);".into(),
        r#"    } catch (e) { done(false, (e.message || String(e)) + (e.line ? " (line " + e.line + ")" : "")); }"#.into(),
        "})();".into(),
        String::new(),
    ];
    lines.join("\r\n")
}

/// Files this app left loose in a skin folder before it had subfolders: the renders (talon_hero-rise_1920x1080.mov),
/// the icons, skinshot.json, the loader and its log. Every send makes them again in their new places.
pub fn is_old_layout_file(f: &str) -> bool {
    let low = f.to_lowercase();
    if matches!(low.as_str(), "q.png" | "w.png" | "e.png" | "r.png" | "p.png" | "skinshot.json" | "load into after effects.jsx" | "skinshot log.txt") {
        return true;
    }
    // ^[a-z0-9]+_[a-z0-9-]+_\d{3,4}x\d{3,4}\.(mp4|mov)$  (case-insensitive)
    let Some(stem) = low.strip_suffix(".mp4").or_else(|| low.strip_suffix(".mov")) else { return false };
    let parts: Vec<&str> = stem.split('_').collect();
    if parts.len() != 3 {
        return false;
    }
    let alnum = |s: &str, dash: bool| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || (dash && b == b'-'));
    let Some((w, h)) = parts[2].split_once('x') else { return false };
    let digits = |s: &str| (3..=4).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    alnum(parts[0], false) && alnum(parts[1], true) && digits(w) && digits(h)
}

fn tidy_old_layout(dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_file()) && is_old_layout_file(&e.file_name().to_string_lossy()) {
                let _ = std::fs::remove_file(e.path()); // in use: left as it is
            }
        }
    }
}

// ---- delivering the runner to After Effects ----

/// The one-line script holds no double quotes: Windows passes those on as \" and After Effects then stops with
/// "Syntax error at line 1". It loads a copy of the loader from a plain path, in single quotes (an apostrophe in
/// that path, as in a user name, is written as \x27).
pub fn knock_script(copy: &Path) -> String {
    format!("$.evalFile(new File('{}'))", copy.to_string_lossy().replace('\\', "/").replace('\'', "\\x27"))
}

/// AfterFX.exe -s "<script>" (the quotes added by hand: no escaping of anything inside).
pub fn knock_command(exe: &Path, script: &str) -> Command {
    let mut c = Command::new(exe);
    c.arg("-s");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.raw_arg(format!("\"{script}\""));
    }
    #[cfg(not(windows))]
    c.arg(script);
    procs::detached(&mut c);
    c
}

/// How often deliver looks and knocks (main.js timings).
#[derive(Clone, Copy)]
pub struct Timing {
    pub first: Duration,
    pub poll: Duration,
    pub settle: Duration,
    pub again: Duration,
    pub give_up_started: Duration,
    pub give_up_running: Duration,
}

pub const TIMING: Timing = Timing {
    first: Duration::from_millis(3000),
    poll: Duration::from_millis(1500),
    settle: Duration::from_millis(4000),
    again: Duration::from_millis(8000),
    give_up_started: Duration::from_secs(300),
    give_up_running: Duration::from_secs(60),
};

/// Knocks only once the main window is up (a knock during the splash pops an error), then a few seconds more for
/// the start-up to settle when it was just started; again every 8 s until the loader's log appears. Gives up after
/// 5 min (just started) or 1 min. Returns how many times it knocked.
pub fn deliver_loop(log: &Path, start_first: bool, tm: Timing, ready: impl Fn() -> bool, knock: impl Fn()) -> u32 {
    let until = Instant::now() + if start_first { tm.give_up_started } else { tm.give_up_running };
    if start_first {
        std::thread::sleep(tm.first);
    }
    let mut ready_since: Option<Instant> = None;
    let mut knocks = 0;
    loop {
        if log.exists() || Instant::now() > until {
            return knocks;
        }
        if ready() {
            let since = *ready_since.get_or_insert_with(Instant::now);
            if !start_first || since.elapsed() >= tm.settle {
                knock();
                knocks += 1;
                std::thread::sleep(tm.again);
                continue;
            }
        } else {
            ready_since = None;
        }
        std::thread::sleep(tm.poll);
    }
}

fn deliver(exe: PathBuf, runner: &Path, log: PathBuf, start_first: bool) -> Result<(), String> {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let copy = paths::temp().join(format!("load-{ts}.jsx"));
    std::fs::create_dir_all(copy.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::copy(runner, &copy).map_err(|e| e.to_string())?;
    let script = knock_script(&copy);
    if start_first {
        let mut c = Command::new(&exe);
        procs::detached(&mut c);
        c.spawn().map_err(|e| format!("After Effects could not be started: {e}"))?;
    }
    std::thread::Builder::new()
        .name("ae-deliver".into())
        .spawn(move || {
            deliver_loop(&log, start_first, TIMING, ae_ready, || {
                let _ = knock_command(&exe, &script).spawn();
            });
            let _ = std::fs::remove_file(&copy); // in use or gone: left
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// What After Effects said: { done: false } while it works ({working: true} once it started), then
/// { done: true, ok, message }.
pub fn parse_log(text: &str) -> serde_json::Value {
    let mut it = text.split('\n');
    let status = it.next().unwrap_or("").trim();
    if status == "working" {
        return serde_json::json!({ "done": false, "working": true });
    }
    let rest: Vec<&str> = it.collect();
    serde_json::json!({ "done": true, "ok": status == "ok", "message": rest.join("\n").trim() })
}

/// The thumbnail goes to Footages\<Skin Champion>\Thumbnail.png; an earlier one is kept as "Thumbnail (previous).png".
pub fn save_thumbnail_into(footages: &Path, name: &str, data: &[u8]) -> Result<PathBuf, String> {
    let dir = footages.join(name);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("Thumbnail.png");
    if file.exists() {
        let _ = std::fs::copy(&file, dir.join("Thumbnail (previous).png")); // in use: overwritten anyway
    }
    std::fs::write(&file, data).map_err(|e| e.to_string())?;
    Ok(file)
}

// ---- commands ----

#[derive(Serialize)]
pub struct Info {
    footages: String,
    project: String,
    exe: bool,
    running: bool,
    ready: bool,
}

/// { footages, project, exe, running, ready } for "league" (default) or "deadlock".
#[tauri::command]
pub async fn ae_info(game: Option<String>) -> Result<Info, String> {
    let game = game_of(game.as_deref());
    tauri::async_runtime::spawn_blocking(move || {
        let t = paths::ae_template(game);
        let ready = if game == "deadlock" {
            t.footages.exists() && t.script.exists() && (test_mode() || t.project.exists())
        } else {
            t.footages.exists() && t.script.exists()
        };
        Info { footages: t.footages.to_string_lossy().into(), project: t.project.to_string_lossy().into(), exe: after_effects_exe().is_some(), running: ae_running(), ready }
    })
    .await
    .map_err(|e| e.to_string())
}

/// [{ level: "stop" | "warn" | "info", text }]
#[tauri::command]
pub async fn ae_check(game: Option<String>, skin: Option<String>) -> Result<Vec<Check>, String> {
    let game = game_of(game.as_deref());
    tauri::async_runtime::spawn_blocking(move || rules(&facts(game, skin.as_deref().unwrap_or(""))))
        .await
        .map_err(|e| e.to_string())
}

/// Makes Footages\<safeName>\ with Videos\, SkinShot\ (+ Icons\ for League) and returns it.
#[tauri::command]
pub fn ae_prepare(skin: String, game: Option<String>, session: tauri::State<'_, AeSession>) -> Result<String, String> {
    prepare(&session, &skin, game.as_deref())
}

pub fn prepare(session: &AeSession, skin: &str, game: Option<&str>) -> Result<String, String> {
    let name = safe_name(skin);
    if name.is_empty() {
        return Err("The skin needs a name.".into());
    }
    let game = game_of(game);
    *session.game.lock().unwrap() = game.into();
    let footages = paths::ae_template(game).footages;
    if test_mode() {
        let _ = std::fs::create_dir_all(&footages);
    }
    if !footages.exists() {
        return Err(format!("The Footages folder was not found: {}", footages.to_string_lossy()));
    }
    let dir = footages.join(&name);
    for sub in [SUB_VIDEOS, SUB_ICONS, SUB_APP] {
        if game != "deadlock" || sub != SUB_ICONS {
            std::fs::create_dir_all(dir.join(sub)).map_err(|e| e.to_string())?;
        }
    }
    *session.dir.lock().unwrap() = Some(dir.clone());
    Ok(dir.to_string_lossy().into_owned())
}

/// "Icons/Q.png" or "SkinShot/skinshot.json": only into the skin folder's own subfolders.
pub fn write_into(dir: Option<&Path>, name: &str, data: &[u8]) -> Result<PathBuf, String> {
    let dir = dir.ok_or("Prepare the folder first.")?;
    let (sub, file) = name.split_once(['\\', '/']).ok_or("Only icons and the settings file are written here.")?;
    let sub_ok = sub.eq_ignore_ascii_case("Icons") || sub.eq_ignore_ascii_case("SkinShot");
    let low = file.to_lowercase();
    let file_ok = !file.is_empty() && !file.contains(['\\', '/']) && (low.ends_with(".png") || low.ends_with(".json")) && low.len() > 4 && !(low == ".png" || low == ".json");
    if !sub_ok || !file_ok {
        return Err("Only icons and the settings file are written here.".into());
    }
    let path = dir.join(sub).join(file);
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Raw body = the file's bytes (or a JSON string), header `x-name` ("Icons/Q.png", "SkinShot/skinshot.json").
#[tauri::command]
pub async fn ae_write(request: tauri::ipc::Request<'_>, session: tauri::State<'_, AeSession>) -> Result<String, String> {
    let name = procs::arg(&request, "name").unwrap_or_default();
    let dir = session.dir.lock().unwrap().clone();
    write_into(dir.as_deref(), &name, &procs::body_bytes(&request)).map(|p| p.to_string_lossy().into_owned())
}

#[derive(Serialize, Debug)]
pub struct Sent {
    ran: bool,
    folder: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    started: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exe: Option<bool>,
}

/// Writes the runner into SkinShot\ and runs it in After Effects (starting it when it is closed).
/// → { ran: false, folder, exe } (no After Effects, or test mode) | { ran: true, started, folder }
#[tauri::command]
pub async fn ae_send(session: tauri::State<'_, AeSession>) -> Result<Sent, String> {
    let dir = session.dir.lock().unwrap().clone().ok_or("Prepare the folder first.")?;
    let game = session.game.lock().unwrap().clone();
    tauri::async_runtime::spawn_blocking(move || send(&dir, &game)).await.map_err(|e| e.to_string())?
}

pub fn write_runner(dir: &Path, game: &str) -> Result<PathBuf, String> {
    let runner = dir.join(SUB_APP).join("Load into After Effects.jsx");
    let _ = std::fs::remove_file(dir.join(SUB_APP).join(LOG));
    let t = paths::ae_template(game);
    let text = if game == "deadlock" {
        deadlock_runner(dir, &t)
    } else {
        tidy_old_layout(dir);
        league_runner(dir, &t)
    };
    std::fs::write(&runner, text).map_err(|e| e.to_string())?;
    Ok(runner)
}

fn send(dir: &Path, game: &str) -> Result<Sent, String> {
    let runner = write_runner(dir, game)?;
    let folder = dir.to_string_lossy().into_owned();
    let exe = after_effects_exe();
    let Some(exe) = exe.filter(|_| !test_mode()) else {
        return Ok(Sent { ran: false, folder, started: None, exe: Some(after_effects_exe().is_some()) });
    };
    let started = !ae_running();
    deliver(exe, &runner, dir.join(SUB_APP).join(LOG), started)?;
    Ok(Sent { ran: true, folder, started: Some(started), exe: None })
}

#[tauri::command]
pub fn ae_result(session: tauri::State<'_, AeSession>) -> serde_json::Value {
    let dir = session.dir.lock().unwrap().clone();
    match dir.and_then(|d| std::fs::read_to_string(d.join(SUB_APP).join(LOG)).ok()) {
        Some(text) => parse_log(&text),
        None => serde_json::json!({ "done": false }),
    }
}

/// Opens After Effects with the template project (only when the user asks for it).
#[tauri::command]
pub fn ae_open(session: tauri::State<'_, AeSession>) -> Result<bool, String> {
    let exe = after_effects_exe().ok_or("After Effects was not found.")?;
    let game = session.game.lock().unwrap().clone();
    let mut c = Command::new(exe);
    c.arg(paths::ae_template(&game).project);
    procs::detached(&mut c);
    c.spawn().map_err(|e| e.to_string())?;
    Ok(true)
}

/// Opens the skin folder in Explorer.
#[tauri::command]
pub fn ae_show(session: tauri::State<'_, AeSession>) {
    if let Some(d) = session.dir.lock().unwrap().clone().filter(|d| d.exists()) {
        let _ = tauri_plugin_opener::open_path(d, None::<&str>);
    }
}

/// The thumbnail editor's PNG: Footages\<Skin Champion>\Thumbnail.png (Deadlock: the Deadlock template's Footages).
/// Without that Footages folder a save dialog asks where. Raw body = PNG, headers `x-skin`, `x-game`.
/// → path | null (cancelled)
#[tauri::command]
pub async fn ae_save_thumbnail(
    request: tauri::ipc::Request<'_>,
    app: AppHandle,
    session: tauri::State<'_, crate::export::Session>,
) -> Result<Option<String>, String> {
    let skin = procs::arg(&request, "skin").unwrap_or_default();
    let game = game_of(procs::arg(&request, "game").as_deref());
    let data = procs::body_bytes(&request);
    save_thumbnail(&app, &session, &skin, game, &data).await
}

async fn save_thumbnail<R: Runtime>(app: &AppHandle<R>, session: &crate::export::Session, skin: &str, game: &str, data: &[u8]) -> Result<Option<String>, String> {
    let name = safe_name(skin);
    if name.is_empty() {
        return Err("The thumbnail needs the skin and champion names.".into());
    }
    let footages = paths::ae_template(game).footages;
    let no_ae = std::env::var("SKINSHOT_NO_AE").as_deref() == Ok("1");
    if test_mode() && !no_ae {
        let _ = std::fs::create_dir_all(&footages);
    }
    // a PC without the template: the thumbnail is saved where the user picks
    if !footages.exists() {
        if test_mode() {
            let f = std::env::temp_dir().join(format!("{name} Thumbnail.png"));
            std::fs::write(&f, data).map_err(|e| e.to_string())?;
            return Ok(Some(f.to_string_lossy().into_owned()));
        }
        let dir = session.last_save_dir.lock().unwrap().clone().unwrap_or_else(|| crate::export::pictures(app));
        let d = crate::export::dialog(app, "Save the thumbnail").set_directory(dir).set_file_name(format!("{name} Thumbnail.png")).add_filter("PNG picture", &["png"]);
        let picked = tauri::async_runtime::spawn_blocking(move || d.blocking_save_file()).await.map_err(|e| e.to_string())?;
        let Some(file) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
        *session.last_save_dir.lock().unwrap() = file.parent().map(Path::to_path_buf);
        std::fs::write(&file, data).map_err(|e| e.to_string())?;
        return Ok(Some(file.to_string_lossy().into_owned()));
    }
    save_thumbnail_into(&footages, &name, data).map(|p| Some(p.to_string_lossy().into_owned()))
}

#[derive(Serialize)]
pub struct AeStatus {
    found: bool,
    name: String,
}
#[derive(Serialize)]
pub struct TemplateStatus {
    found: bool,
    path: String,
}
#[derive(Serialize)]
pub struct Status {
    version: String,
    ae: AeStatus,
    template: TemplateStatus,
    ffmpeg: bool,
    video: bool,
}

/// What this PC has for Video mode: { version, ae: {found, name}, template: {found, path}, ffmpeg, video }.
/// Video renders into the Spotlight project, so it needs After Effects and that project. SKINSHOT_NO_AE=1 acts as a
/// PC without them.
#[tauri::command]
pub async fn status(app: AppHandle) -> Result<Status, String> {
    let version = app.package_info().version.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let none = std::env::var("SKINSHOT_NO_AE").as_deref() == Ok("1");
        let exe = if none { None } else { after_effects_exe() };
        let project = paths::ae_template("league").project;
        let deadlock = paths::ae_template("deadlock").project;
        let template = !none && (project.exists() || deadlock.exists());
        let name = exe.as_ref().and_then(|e| e.parent()?.parent()?.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Status {
            version,
            ae: AeStatus { found: exe.is_some(), name },
            template: TemplateStatus { found: template, path: project.to_string_lossy().into_owned() },
            ffmpeg: crate::encoder::find_ffmpeg().is_some(),
            // the Video tab only needs the After Effects templates folder; sending to After Effects checks the rest
            video: template,
        }
    })
    .await
    .map_err(|e| e.to_string())
}

/// Folder dialog for the After Effects templates folder (the one holding "Spotlight Template" and/or "Deadlock
/// Template"); saves it into paths.json. → the new status, or null when cancelled.
#[tauri::command]
pub async fn templates_pick(app: AppHandle) -> Result<Option<Status>, String> {
    use tauri_plugin_dialog::DialogExt;
    let start = paths::templates();
    let mut d = app.dialog().file().set_title("Choose your After Effects templates folder");
    if start.exists() {
        d = d.set_directory(&start);
    }
    let picked = tauri::async_runtime::spawn_blocking(move || d.blocking_pick_folder())
        .await
        .map_err(|e| e.to_string())?
        .and_then(|p| p.into_path().ok());
    let Some(folder) = picked else { return Ok(None) };
    let Some(root) = paths::templates_root_of(&folder) else {
        return Err(format!(
            "No After Effects template in {}. Pick the folder that holds \"Spotlight Template\" or \"Deadlock Template\".",
            folder.display()
        ));
    };
    paths::set_templates(&root).map_err(|e| format!("Couldn't save the templates folder: {e}"))?;
    status(app).await.map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn base_facts() -> Facts {
        Facts {
            deadlock: false,
            test: false,
            tpl: "Spotlight Template.aep".into(),
            footages: true,
            project: true,
            script: true,
            ffmpeg: true,
            free_gb: Some(100.0),
            exe: true,
            window: AeWindow { running: true, title: "Adobe After Effects 2024 - D:\\x\\Spotlight Template.aep".into(), responding: true, unsaved: false },
            sent_before: false,
        }
    }

    #[test]
    fn check_rules() {
        assert!(rules(&base_facts()).is_empty());
        let mut f = base_facts();
        f.footages = false;
        f.project = false;
        f.script = false;
        f.ffmpeg = false;
        f.free_gb = Some(1.04);
        let r = rules(&f);
        assert_eq!(r.iter().filter(|c| c.level == "stop").count(), 5);
        assert_eq!(r[0].text, "The Footages folder next to Spotlight Template.aep was not found.");
        assert_eq!(r[1].text, "Spotlight Template.aep was not found in Templates.");
        assert_eq!(r[2].text, "Ability Bar.jsx was not found in Tools.");
        assert_eq!(r[4].text, "Only 1.0 GB is free on that drive. The videos need about 2 GB.");
        f.deadlock = true;
        assert_eq!(rules(&f)[2].text, "The Deadlock loader script is missing from the app folder.");

        let mut f = base_facts();
        f.free_gb = Some(5.55);
        assert_eq!(rules(&f), vec![check("warn", "5.5 GB free on that drive: enough, but it is getting full.")]);

        let mut f = base_facts();
        f.exe = false;
        assert_eq!(rules(&f)[0].text, "After Effects was not found on this PC. The files go to Footages only.");

        let mut f = base_facts();
        f.window = AeWindow { running: false, ..Default::default() };
        assert_eq!(rules(&f)[0], check("info", "After Effects is closed. It will be started for you."));
        f.window = AeWindow { running: true, title: "x".into(), responding: false, unsaved: true };
        assert_eq!(rules(&f)[0].level, "warn");
        assert!(rules(&f)[0].text.starts_with("After Effects is not responding"));

        f.window = AeWindow { running: true, title: "Adobe After Effects 2024 - D:\\T\\Spotlight Template.aep *".into(), responding: true, unsaved: true };
        assert!(rules(&f)[0].text.starts_with("Spotlight Template.aep has unsaved changes. The send opens"));
        f.window.title = "Adobe After Effects 2024 - D:\\Work\\Promo.aep *".into();
        assert_eq!(rules(&f)[0].text, "Promo.aep has unsaved changes. After Effects will ask about them when the template opens.");
        f.window.title = "Adobe After Effects 2024 - D:\\T\\Footages\\Jinx\\Jinx.aep *".into();
        assert!(rules(&f).is_empty());
        f.window.title = "Adobe After Effects 2024 *".into();
        assert!(rules(&f)[0].text.starts_with("The open project has unsaved changes."));

        let mut f = base_facts();
        f.sent_before = true;
        assert_eq!(rules(&f)[0].text, "Sent before. The earlier project is kept as SkinShot\\Previous project.aep.");
        // test mode skips the template checks
        let mut f = base_facts();
        f.test = true;
        f.footages = false;
        f.project = false;
        assert!(rules(&f).is_empty());
    }

    #[test]
    fn windows_and_titles() {
        assert!(is_ready_title("Adobe After Effects 2024 - Untitled Project.aep"));
        assert!(is_ready_title("Adobe After Effects 2024 - D:\\a - b.aep *"));
        assert!(!is_ready_title("Adobe After Effects 2024"));
        assert!(!is_ready_title("Adobe After Effects 2024 - "));
        assert!(!is_ready_title("Untitled - Notepad"));
        let w = classify(true, &[("Splash".into(), false), ("Adobe After Effects 2024 - x.aep *".into(), true)]);
        assert_eq!(w, AeWindow { running: true, title: "Adobe After Effects 2024 - x.aep *".into(), responding: false, unsaved: true });
        assert_eq!(classify(true, &[]), AeWindow { running: true, title: String::new(), responding: true, unsaved: false });
        assert_eq!(classify(false, &[]).running, false);
        assert_eq!(project_name("Adobe After Effects 2024 - D:\\Work\\Promo.aep *"), "Promo.aep");
        assert_eq!(project_name("Adobe After Effects 2024"), "");
    }

    #[test]
    fn runners_match_main_js() {
        let t = "D:\\Only Edit\\Tëmplates";
        let lt = AeTemplate {
            footages: format!("{t}\\Spotlight Template\\Footages").into(),
            project: format!("{t}\\Spotlight Template\\Spotlight Template.aep").into(),
            script: format!("{t}\\Tools\\Ability Bar\\Ability Bar.jsx").into(),
        };
        let dir = lt.footages.join("Jinx's Star Guardian");
        assert_eq!(league_runner(&dir, &lt), include_str!("../tests/fixtures/runner-league.jsx"));
        let dt = AeTemplate {
            footages: format!("{t}\\Deadlock Template\\Footages").into(),
            project: format!("{t}\\Deadlock Template\\Deadlock Source.aep").into(),
            script: "C:\\Program Files\\Huss\\ae\\Deadlock Loader.jsx".into(),
        };
        let dir = dt.footages.join("Haze Ниндзя");
        assert_eq!(deadlock_runner(&dir, &dt), include_str!("../tests/fixtures/runner-deadlock.jsx"));
    }

    #[test]
    fn knock_line() {
        let s = knock_script(Path::new("C:\\Users\\O'Brien\\AppData\\Local\\Temp\\SkinShot Studio\\load-1.jsx"));
        assert_eq!(s, "$.evalFile(new File('C:/Users/O\\x27Brien/AppData/Local/Temp/SkinShot Studio/load-1.jsx'))");
        assert!(!s.contains('"'));
        let c = knock_command(Path::new("C:\\AE\\AfterFX.exe"), &s);
        let args: Vec<String> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args[0], "-s");
        #[cfg(windows)]
        assert_eq!(args[1], format!("\"{s}\""));
    }

    #[test]
    fn old_layout() {
        for f in ["talon_hero-rise_1920x1080.mov", "Q.png", "p.png", "skinshot.json", "Load into After Effects.jsx", "SkinShot log.txt", "a1_b-c_720x1280.MP4"] {
            assert!(is_old_layout_file(f), "{f}");
        }
        for f in ["Thumbnail.png", "Jinx.aep", "talon_hero_rise_1920x1080.mov", "talon_hero-rise_19x1080.mov", "x.png", "Intro.mov"] {
            assert!(!is_old_layout_file(f), "{f}");
        }
    }

    #[test]
    fn log_results() {
        assert_eq!(parse_log("working\n"), serde_json::json!({"done": false, "working": true}));
        assert_eq!(parse_log("ok\nLoaded Jinx"), serde_json::json!({"done": true, "ok": true, "message": "Loaded Jinx"}));
        assert_eq!(parse_log("error\nline 1\nline 2\n"), serde_json::json!({"done": true, "ok": false, "message": "line 1\nline 2"}));
    }

    #[test]
    fn delivery_cadence() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("SkinShot log.txt");
        let ms = Duration::from_millis;
        let tm = Timing { first: ms(30), poll: ms(10), settle: ms(40), again: ms(50), give_up_started: ms(400), give_up_running: ms(150) };
        // running and ready: knocks straight away, then every `again` until the log appears
        let n = Cell::new(0);
        let start = Instant::now();
        let knocks = deliver_loop(&log, false, tm, || true, || {
            n.set(n.get() + 1);
            if n.get() == 2 {
                std::fs::write(&log, "working\n").unwrap();
            }
        });
        assert_eq!(knocks, 2);
        assert!(start.elapsed() < ms(150));
        std::fs::remove_file(&log).unwrap();
        // just started: waits `first`, needs `settle` of readiness, never knocks while not ready
        let calls = Cell::new(0);
        let knocked_at = Cell::new(None);
        let start = Instant::now();
        let knocks = deliver_loop(&log, true, tm, || { calls.set(calls.get() + 1); calls.get() > 3 }, || {
            if knocked_at.get().is_none() {
                knocked_at.set(Some(start.elapsed()));
            }
            std::fs::write(&log, "ok\n").unwrap();
        });
        assert_eq!(knocks, 1);
        assert!(knocked_at.get().unwrap() >= ms(30 + 30 + 40), "{:?}", knocked_at.get());
        std::fs::remove_file(&log).unwrap();
        // never ready: gives up
        let start = Instant::now();
        assert_eq!(deliver_loop(&log, false, tm, || false, || {}), 0);
        assert!(start.elapsed() >= ms(150));
    }

    #[test]
    fn prepare_write_send_in_test_mode() {
        let tmp = tempfile::tempdir().unwrap();
        // the write guard
        let dir = tmp.path().join("Jinx");
        std::fs::create_dir_all(dir.join("Icons")).unwrap();
        std::fs::create_dir_all(dir.join("SkinShot")).unwrap();
        assert_eq!(write_into(None, "Icons/Q.png", b"x").unwrap_err(), "Prepare the folder first.");
        assert!(write_into(Some(&dir), "Icons/Q.png", b"x").is_ok());
        assert!(write_into(Some(&dir), "skinshot\\skinshot.json", b"{}").is_ok());
        for bad in ["Videos/Intro.mov", "Icons/../x.png", "Icons/a/b.png", "Q.png", "Icons/run.jsx", "Icons/.png", "../Icons/Q.png"] {
            assert!(write_into(Some(&dir), bad, b"x").is_err(), "{bad}");
        }
        // tidy + runner (League) and the Deadlock one
        std::fs::write(dir.join("talon_hero-rise_1920x1080.mov"), b"").unwrap();
        std::fs::write(dir.join("Thumbnail.png"), b"").unwrap();
        std::fs::write(dir.join("SkinShot").join(LOG), b"ok\n").unwrap();
        let r = write_runner(&dir, "league").unwrap();
        assert!(!dir.join("talon_hero-rise_1920x1080.mov").exists());
        assert!(dir.join("Thumbnail.png").exists());
        assert!(!dir.join("SkinShot").join(LOG).exists());
        let text = std::fs::read_to_string(&r).unwrap();
        assert!(text.contains("AbilityBar.loadSkinShot(dir)") && text.contains("\r\n"));
        let r = write_runner(&dir, "deadlock").unwrap();
        assert!(std::fs::read_to_string(&r).unwrap().contains("SkinShotDeadlock.load(dir)"));
        // thumbnails keep the previous one
        let f = save_thumbnail_into(tmp.path(), "Jinx", b"one").unwrap();
        save_thumbnail_into(tmp.path(), "Jinx", b"two").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"two");
        assert_eq!(std::fs::read(tmp.path().join("Jinx").join("Thumbnail (previous).png")).unwrap(), b"one");
    }

    #[test]
    fn finds_after_effects() {
        let tmp = tempfile::tempdir().unwrap();
        for y in ["Adobe After Effects 2023", "Adobe After Effects 2024", "Adobe After Effects 2025"] {
            std::fs::create_dir_all(tmp.path().join(y).join("Support Files")).unwrap();
        }
        std::fs::write(tmp.path().join("Adobe After Effects 2024").join("Support Files").join("AfterFX.exe"), b"").unwrap();
        std::fs::write(tmp.path().join("Adobe After Effects 2023").join("Support Files").join("AfterFX.exe"), b"").unwrap();
        // 2025 has no exe: the newest that has one
        assert_eq!(after_effects_exe_in(tmp.path()).unwrap(), tmp.path().join("Adobe After Effects 2024").join("Support Files").join("AfterFX.exe"));
        assert!(after_effects_exe_in(&tmp.path().join("none")).is_none());
    }

    #[test]
    fn this_pc() {
        // read-only look at the real install: AfterFX.exe found, window state does not panic, disk space known
        if let Some(exe) = after_effects_exe() {
            assert!(exe.ends_with("Support Files\\AfterFX.exe"));
            let _ = ae_window();
        }
        assert!(winproc::free_bytes(&std::env::temp_dir()).is_some_and(|b| b > 0));
        let f = facts("league", "Jinx");
        assert_eq!(f.tpl, "Spotlight Template.aep");
        eprintln!("{f:#?}\n{:#?}\n{:#?}", rules(&f), rules(&facts("deadlock", "Haze")));
    }
}
