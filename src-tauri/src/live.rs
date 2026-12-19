//! Deadlock live: talks to a running Deadlock (Hero Sandbox) through its local console port, to hide the HUD and set
//! the camera while you record the game yourself. Port of 1.2.7's deadlocklive.js (itself from Deadlock Shot Studio
//! 1.4.7): the same console variables, the same echo-marker request, and every change read back to confirm it.
//! The game must run with: -dev -insecure -console -condebug -netconport 29090
//!
//! Commands: live_open, live_call, live_copy_launch, live_on_top, live_fit.
//! Events: `live-state` (to every window), `live-toast` (to the live window).
//!
//! Reviewed against deadlocklive.js / main.js (wave 2). Changes from the draft: the running game is found with a
//! ToolHelp snapshot and its command line read through CIM (as 1.2.7 did, no sysinfo crate); a second action while
//! one runs is refused atomically; the console port can be pointed at a stand-in only in test mode
//! (SKINSHOT_LIVE_PORT), so the tests never need 29090; the clipboard is written with clip.exe (no plugin); the
//! panel window gets the main window's navigation guard; the hotkey and the socket are let go on exit.

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

pub const PORT: u16 = 29090;
pub const LAUNCH: &str = "-dev -insecure -console -condebug -netconport 29090";

const HUD_KEYS: [&str; 6] = [
    "r_drawpanorama",
    "citadel_hud_visible",
    "citadel_hud_hide_own_health",
    "citadel_unit_status_enabled",
    "citadel_hero_testing_enabled",
    "citadel_hide_replay_hud",
];
const CAMERA_KEYS: [&str; 14] = [
    "cl_lock_camera",
    "citadel_camera_inspect_mode",
    "citadel_camera_overrides_enabled",
    "citadel_camera_override_x_offset",
    "citadel_camera_override_y_offset",
    "citadel_camera_override_z_offset",
    "citadel_camera_override_pivot_x_offset",
    "citadel_camera_override_pivot_y_offset",
    "citadel_camera_override_pivot_z_offset",
    "citadel_camera_override_fov",
    "citadel_camera_override_ads_x_offset",
    "citadel_camera_override_ads_y_offset",
    "citadel_camera_override_ads_z_offset",
    "citadel_camera_override_ads_fov",
];

/// Console variable values in the order they are sent.
type Values = Vec<(String, f64)>;

fn vals(pairs: &[(&str, f64)]) -> Values {
    pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

/// The HUD all on (visible) or all off: interface, own health, floating health bars, Testing Tools, the corner logo.
pub fn hud(visible: bool) -> Values {
    let (on, off) = if visible { (1.0, 0.0) } else { (0.0, 1.0) };
    vals(&[
        ("r_drawpanorama", on),
        ("citadel_hud_visible", on),
        ("citadel_hud_hide_own_health", off),
        ("citadel_unit_status_enabled", on),
        ("citadel_hero_testing_enabled", on),
        ("citadel_hide_replay_hud", off),
    ])
}

/// The third-person camera: distance behind, side offset, pivot height, field of view. inspect: free orbit.
pub fn camera(c: &Camera, inspect: bool) -> Values {
    vals(&[
        ("cl_lock_camera", 0.0),
        ("citadel_camera_inspect_mode", if inspect { 1.0 } else { 0.0 }),
        ("citadel_camera_overrides_enabled", 1.0),
        ("citadel_camera_override_x_offset", -c.distance),
        ("citadel_camera_override_y_offset", c.shoulder),
        ("citadel_camera_override_z_offset", 0.0),
        ("citadel_camera_override_pivot_x_offset", 0.0),
        ("citadel_camera_override_pivot_y_offset", 0.0),
        ("citadel_camera_override_pivot_z_offset", c.height),
        ("citadel_camera_override_fov", c.fov),
    ])
}

fn aim(c: &Camera) -> Values {
    vals(&[
        ("citadel_camera_override_ads_x_offset", -c.aim_distance),
        ("citadel_camera_override_ads_y_offset", -34.0),
        ("citadel_camera_override_ads_z_offset", 0.0),
        ("citadel_camera_override_ads_fov", c.aim_fov),
    ])
}

fn reset_camera() -> Values {
    vals(&[("cl_lock_camera", 0.0), ("citadel_camera_inspect_mode", 0.0), ("citadel_camera_overrides_enabled", 0.0)])
}

#[derive(Clone, Copy)]
struct Preset {
    distance: f64,
    fov: f64,
    shoulder: f64,
    height: f64,
    inspect: bool,
}

// Shot Studio's two presets. "Far" is "Gameplay · farther back", the one you use when recording yourself.
const PRESETS: [(&str, Preset); 2] = [
    ("far", Preset { distance: 170.0, fov: 90.0, shoulder: -34.0, height: 86.0, inspect: false }),
    ("showcase", Preset { distance: 230.0, fov: 60.0, shoulder: 0.0, height: 45.0, inspect: true }),
];

fn preset(name: &str) -> Option<Preset> {
    PRESETS.iter().find(|(n, _)| *n == name).map(|(_, p)| *p)
}

/// The camera numbers (1.2.7's DEFAULTS = far preset + aim; `inspect` rides along as it did there).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Camera {
    pub distance: f64,
    pub fov: f64,
    pub shoulder: f64,
    pub height: f64,
    pub inspect: bool,
    pub aim_distance: f64,
    pub aim_fov: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Camera { distance: 170.0, fov: 90.0, shoulder: -34.0, height: 86.0, inspect: false, aim_distance: 170.0, aim_fov: 75.0 }
    }
}

/// What the game shows now; None until read.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Game {
    pub hud: Option<bool>,
    pub bars: Option<bool>,
    pub testing: Option<bool>,
    /// "game" | "far" | "showcase" | "custom"
    pub view: Option<String>,
    /// 0 gameplay, 1 orbit, 2 hold
    pub mouse: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Original {
    pid: Option<u64>,
    values: serde_json::Map<String, Value>,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    camera: Option<Value>,
    #[serde(default)]
    original: Option<Original>,
}

/// Like JS `String(Math.round(n * 1e6) / 1e6)`.
pub fn num(n: f64) -> String {
    let r = (n * 1e6 + 0.5).floor() / 1e6;
    if r == 0.0 {
        return "0".into();
    }
    format!("{r}")
}

// The game's network console cuts every line off at 255 characters and silently drops what is past it.
// Commands are sent in lines that stay well under it.
const MAX_LINE: usize = 200;

pub fn lines<S: AsRef<str>>(commands: &[S]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in commands {
        let c = c.as_ref();
        match out.last_mut() {
            Some(last) if last.len() + 2 + c.len() <= MAX_LINE => {
                last.push_str("; ");
                last.push_str(c);
            }
            _ => out.push(c.to_string()),
        }
    }
    out
}

fn build(values: &Values) -> Vec<String> {
    lines(&values.iter().map(|(k, v)| format!("{k} {}", num(*v))).collect::<Vec<_>>())
}

/// The value of a console variable in the game's reply (as Core.cs TryValue), or None.
pub fn value_in(output: &str, name: &str) -> Option<f64> {
    let re = Regex::new(&format!(
        r#"(?i)(?:^|\n)\s*(?:\[[^\]\r\n]+\]\s*)?"?{}"?\s*(?:=|:)\s*"?(true|false|[-+]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][-+]?\d+)?)"#,
        regex::escape(name)
    ))
    .ok()?;
    let m = re.captures(output)?.get(1)?.as_str();
    if m.eq_ignore_ascii_case("true") {
        return Some(1.0);
    }
    if m.eq_ignore_ascii_case("false") {
        return Some(0.0);
    }
    m.parse::<f64>().ok().filter(|v| v.is_finite())
}

#[cfg(test)]
pub fn is_marker(line: &str, marker: &str) -> bool {
    Regex::new(&format!(r#"^(?:\[[^\]\r\n]+\]\s*)?"?{}"?$"#, regex::escape(marker)))
        .map(|re| re.is_match(line.trim()))
        .unwrap_or(false)
}

fn rejected(text: &str) -> bool {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)Unknown command:|Can't use cheat|Cannot change replicated|cheats are not enabled|requires sv_cheats|not allowed to run|Version Mismatch").unwrap()
    })
    .is_match(text)
}

/// The filming options the running game was started without.
pub fn missing_options(args: &str) -> Vec<String> {
    let mut missing = Vec::new();
    for o in ["-dev", "-insecure"] {
        let re = Regex::new(&format!(r"(?i)(?:^|\s){}(?:\s|$)", regex::escape(o))).unwrap();
        if !re.is_match(args) {
            missing.push(o.to_string());
        }
    }
    let re = Regex::new(r#"(?i)(?:^|\s)-netconport\s+"?(\d+)"#).unwrap();
    let port = re.captures(args).and_then(|m| m[1].parse::<u64>().ok());
    if port != Some(PORT as u64) {
        missing.push(format!("-netconport {PORT}"));
    }
    missing
}

/* ---------- the console connection ---------- */

#[derive(Default)]
struct Shared {
    pending: Vec<u8>,
    connected: bool,
    /// Bumped on every connect/close, so a reader of an old socket does not report a drop.
    generation: u64,
}

type Hook = Box<dyn Fn() + Send + Sync>;
type LogHook = Box<dyn Fn(String) + Send + Sync>;

pub struct Console {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    stream: Mutex<Option<TcpStream>>,
    queue: Mutex<()>,
    log: LogHook,
    /// Told when the connection drops on its own (the game closed).
    on_change: Arc<Hook>,
}

fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let r = std::collections::hash_map::RandomState::new().build_hasher().finish();
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    format!("{:x}{:x}", r & 0xffff_ffff_ffff, ms)
}

impl Console {
    pub fn new(log: LogHook, on_change: Hook) -> Self {
        Console {
            shared: Arc::new((Mutex::new(Shared::default()), Condvar::new())),
            stream: Mutex::new(None),
            queue: Mutex::new(()),
            log,
            on_change: Arc::new(on_change),
        }
    }

    pub fn connected(&self) -> bool {
        self.shared.0.lock().unwrap().connected
    }

    pub fn connect(&self, port: u16) -> Result<(), String> {
        self.close();
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let fail = |e: String| {
            format!("No console connection at 127.0.0.1:{port}. Start Deadlock with the launch options ({LAUNCH}), then try again. ({e})")
        };
        let s = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).map_err(|e| {
            fail(if e.kind() == std::io::ErrorKind::TimedOut { "timed out".into() } else { e.to_string() })
        })?;
        let _ = s.set_nodelay(true);
        let mut reader = s.try_clone().map_err(|e| fail(e.to_string()))?;
        let my_gen = {
            let mut sh = self.shared.0.lock().unwrap();
            sh.generation += 1;
            sh.connected = true;
            sh.pending.clear();
            sh.generation
        };
        *self.stream.lock().unwrap() = Some(s);
        let shared = self.shared.clone();
        let on_change = self.on_change.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        let mut sh = shared.0.lock().unwrap();
                        if sh.generation != my_gen {
                            return;
                        }
                        sh.pending.extend_from_slice(&buf[..n]);
                        if sh.pending.len() > 131072 {
                            let cut = sh.pending.len() - 65536;
                            sh.pending.drain(..cut);
                        }
                        shared.1.notify_all();
                    }
                    _ => {
                        let was = {
                            let mut sh = shared.0.lock().unwrap();
                            let was = sh.generation == my_gen && sh.connected;
                            if was {
                                sh.connected = false;
                                sh.pending.clear();
                            }
                            was
                        };
                        shared.1.notify_all();
                        if was {
                            (on_change)();
                        }
                        return;
                    }
                }
            }
        });
        Ok(())
    }

    pub fn close(&self) {
        if let Some(s) = self.stream.lock().unwrap().take() {
            let _ = s.shutdown(Shutdown::Both);
        }
        let mut sh = self.shared.0.lock().unwrap();
        sh.connected = false;
        sh.generation += 1;
        sh.pending.clear();
        self.shared.1.notify_all();
    }

    /// Runs one console line and returns what the game printed for it (between two echo markers).
    pub fn execute(&self, command: &str) -> Result<String, String> {
        let _q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if !self.connected() {
            return Err("Not connected to Deadlock.".into());
        }
        if command.contains(['\r', '\n', '\0']) {
            return Err("A console request must be one line.".into());
        }
        let t = token();
        let (begin, end) = (format!("SS_BEGIN_{t}"), format!("SS_END_{t}"));
        let (begin_re, end_re) = (marker_re(&begin), marker_re(&end));
        {
            let mut g = self.stream.lock().unwrap();
            let Some(s) = g.as_mut() else { return Err("Not connected to Deadlock.".into()) };
            if s.write_all(format!("echo {begin}\n{command}\necho {end}\n").as_bytes()).is_err() {
                drop(g);
                return Err("The game closed the connection.".into());
            }
        }
        let deadline = Instant::now() + Duration::from_millis(3500);
        let mut out: Vec<String> = Vec::new();
        let mut inside = false;
        let (lock, cv) = &*self.shared;
        let mut sh = lock.lock().unwrap();
        loop {
            while let Some(nl) = sh.pending.iter().position(|&b| b == b'\n') {
                let raw: Vec<u8> = sh.pending.drain(..=nl).collect();
                let mut line = String::from_utf8_lossy(&raw[..raw.len() - 1]).into_owned();
                if line.ends_with('\r') {
                    line.pop();
                }
                let trimmed = line.trim();
                if begin_re.is_match(trimmed) {
                    inside = true;
                    continue;
                }
                if end_re.is_match(trimmed) {
                    if !inside {
                        continue;
                    }
                    let result = out.join("\n");
                    drop(sh);
                    (self.log)(format!("> {command}\n{}", result.trim()));
                    if rejected(&result) {
                        return Err(format!("Deadlock refused a command:\n{}", result.trim()));
                    }
                    return Ok(result);
                }
                if inside && out.len() < 2000 {
                    out.push(line);
                }
            }
            if !sh.connected {
                return Err("The game closed the connection.".into());
            }
            let now = Instant::now();
            if now >= deadline {
                drop(sh);
                self.close();
                return Err("The game did not answer. Connect again.".into());
            }
            sh = cv.wait_timeout(sh, deadline - now).unwrap().0;
        }
    }

    pub fn read(&self, key: &str) -> Result<f64, String> {
        let out = self.execute(key)?;
        value_in(&out, key).ok_or_else(|| format!("Could not read {key}."))
    }

    pub fn read_many(&self, keys: &[&str]) -> serde_json::Map<String, Value> {
        let mut r = serde_json::Map::new();
        for k in keys {
            if let Ok(v) = self.read(k) {
                r.insert(k.to_string(), json!(v));
            }
        }
        r
    }

    /// Sets the values, then reads them back: a value the game did not take is an error.
    pub fn apply(&self, values: &Values) -> Result<(), String> {
        if values.is_empty() {
            return Ok(());
        }
        for line in build(values) {
            self.execute(&line)?;
        }
        let keys: Vec<&str> = values.iter().map(|(k, _)| k.as_str()).collect();
        let mut reply = String::new();
        for line in lines(&keys) {
            reply += &self.execute(&line)?;
            reply.push('\n');
        }
        for (k, want) in values {
            match value_in(&reply, k) {
                Some(v) if (v - want).abs() <= 0.005 => {}
                _ => {
                    return Err(format!(
                        "The game did not confirm {k} = {}. You need to be in a Hero Sandbox session.",
                        num(*want)
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn cheats(&self) -> Result<(), String> {
        self.apply(&vals(&[("sv_cheats", 1.0)]))
    }
}

fn marker_re(marker: &str) -> Regex {
    Regex::new(&format!(r#"^(?:\[[^\]\r\n]+\]\s*)?"?{}"?$"#, regex::escape(marker))).unwrap()
}

/* ---------- the running game ---------- */

struct Proc {
    pid: Option<u64>,
    args: String,
}

/// The running game's pid and command line; None when Deadlock is not running. The command line is empty when it
/// could not be read (then the launch options are not checked, as 1.2.7 off Windows).
fn game_command_line() -> Option<Proc> {
    let pid = deadlock_pid()?;
    Some(Proc { pid: Some(pid as u64), args: command_line_of(pid).unwrap_or_default() })
}

#[cfg(windows)]
fn deadlock_pid() -> Option<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    let mut found = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                if String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case("deadlock.exe") {
                    found.push(e.th32ProcessID);
                }
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    found.into_iter().min()
}
#[cfg(not(windows))]
fn deadlock_pid() -> Option<u32> {
    None
}

/// Another process's command line through CIM (deadlocklive.js gameCommandLine), hidden, at most 8 s.
fn command_line_of(pid: u32) -> Option<String> {
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        &format!("(Get-CimInstance Win32_Process -Filter \"ProcessId={pid}\").CommandLine"),
    ]);
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    crate::procs::hidden(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    crate::procs::wait_timeout(&mut child, Duration::from_secs(8))?;
    let s = reader.join().ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// The console port: 29090, or in test mode SKINSHOT_LIVE_PORT (a stand-in console).
fn live_port() -> u16 {
    if crate::paths::test_mode() {
        if let Some(p) = std::env::var("SKINSHOT_LIVE_PORT").ok().and_then(|v| v.parse().ok()) {
            return p;
        }
    }
    PORT
}

/* ---------- the controller ---------- */

struct Inner {
    cam: Camera,
    original: Option<Original>,
    pid: Option<u64>,
    game: Game,
}

pub struct Live {
    con: Console,
    /// 29090; a stand-in console's port in test mode (SKINSHOT_LIVE_PORT).
    port: u16,
    check_game: bool,
    inner: Mutex<Inner>,
    busy: AtomicBool,
    logs: Arc<Mutex<VecDeque<String>>>,
    store: PathBuf,
    on_state: Box<dyn Fn(Value) + Send + Sync>,
}

fn push_log(logs: &Mutex<VecDeque<String>>, s: String) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) % 86400;
    let mut l = logs.lock().unwrap();
    l.push_back(format!("{:02}:{:02}:{:02} {s}", secs / 3600, secs / 60 % 60, secs % 60));
    while l.len() > 200 {
        l.pop_front();
    }
}

fn ok(message: &str) -> Value {
    json!({ "ok": true, "message": message })
}
fn fail(message: &str) -> Value {
    json!({ "ok": false, "message": message })
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

fn get_num(m: &serde_json::Map<String, Value>, k: &str) -> Option<f64> {
    m.get(k).and_then(Value::as_f64)
}

impl Live {
    /// store: a JSON file for the camera numbers and the values read on connect (so "Restore" works across restarts
    /// while the same game is running).
    pub fn new(store: PathBuf, on_state: Box<dyn Fn(Value) + Send + Sync>) -> Arc<Live> {
        // (automated checks talk to a stand-in console, with no game process to look at)
        let nocheck = crate::paths::test_mode() && std::env::var("SKINSHOT_LIVE_NOCHECK").is_ok_and(|v| !v.is_empty());
        Self::build(store, live_port(), !nocheck, on_state)
    }

    /// The same, talking to the console at 127.0.0.1:`port`; `check_game`: look for deadlock.exe and its options first.
    fn build(store: PathBuf, port: u16, check_game: bool, on_state: Box<dyn Fn(Value) + Send + Sync>) -> Arc<Live> {
        let saved: Saved = std::fs::read_to_string(&store).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let cam = saved.camera.and_then(|c| serde_json::from_value(c).ok()).unwrap_or_default();
        let logs = Arc::new(Mutex::new(VecDeque::new()));
        Arc::new_cyclic(|weak: &Weak<Live>| {
            let l2 = logs.clone();
            let w = weak.clone();
            Live {
                con: Console::new(
                    Box::new(move |s| push_log(&l2, s)),
                    Box::new(move || {
                        if let Some(live) = w.upgrade() {
                            live.log("the game closed the connection");
                            live.emit();
                        }
                    }),
                ),
                inner: Mutex::new(Inner { cam, original: saved.original, pid: None, game: Game::default() }),
                port,
                check_game,
                busy: AtomicBool::new(false),
                logs,
                store,
                on_state,
            }
        })
    }

    fn log(&self, s: &str) {
        push_log(&self.logs, s.to_string());
    }

    pub fn close(&self) {
        self.con.close();
    }

    fn view_of(cam: &Camera, overrides: bool) -> String {
        if !overrides {
            return "game".into();
        }
        for (k, p) in PRESETS {
            if p.distance == cam.distance && p.fov == cam.fov && p.shoulder == cam.shoulder && p.height == cam.height {
                return k.into();
            }
        }
        "custom".into()
    }

    fn save(&self) {
        let i = self.inner.lock().unwrap();
        let body = json!({ "camera": i.cam, "original": i.original });
        if let Some(dir) = self.store.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&self.store, serde_json::to_string_pretty(&body).unwrap_or_default());
    }

    pub fn state(&self) -> Value {
        let connected = self.con.connected();
        let i = self.inner.lock().unwrap();
        let can_restore = connected && i.original.as_ref().is_some_and(|o| o.pid == i.pid);
        json!({
            "connected": connected,
            "busy": self.busy.load(Ordering::SeqCst),
            "camera": i.cam,
            "game": i.game,
            "canRestore": can_restore,
            "launch": LAUNCH,
            "port": self.port,
        })
    }

    fn emit(&self) {
        (self.on_state)(self.state());
    }

    fn run(&self, f: impl FnOnce() -> Result<(), String>, message: &str) -> Value {
        if !self.con.connected() {
            return json!({ "ok": false, "message": "Connect to Deadlock first.", "needsConnect": true });
        }
        if self.busy.swap(true, Ordering::SeqCst) {
            return fail("Still working on the last action.");
        }
        self.emit();
        let r = f();
        let out = match r {
            Ok(()) => ok(message),
            Err(e) => {
                self.log(&format!("error: {e}"));
                fail(&e)
            }
        };
        self.busy.store(false, Ordering::SeqCst);
        self.emit();
        out
    }

    fn set_game(&self, f: impl FnOnce(&mut Game, &Camera)) {
        let mut i = self.inner.lock().unwrap();
        let cam = i.cam.clone();
        f(&mut i.game, &cam);
    }

    fn connect(&self) -> Value {
        if self.busy.swap(true, Ordering::SeqCst) {
            return fail("Still working on the last action.");
        }
        self.emit();
        let r = self.connect_now();
        let out = match r {
            Ok(v) => v,
            Err(e) => {
                self.con.close();
                self.log(&format!("error: {e}"));
                fail(&e)
            }
        };
        self.busy.store(false, Ordering::SeqCst);
        self.emit();
        out
    }

    fn connect_now(&self) -> Result<Value, String> {
        let proc = if self.check_game { game_command_line() } else { Some(Proc { pid: Some(1), args: String::new() }) };
        let Some(proc) = proc else {
            return Ok(fail("Deadlock is not running. Start it with the launch options, enter Hero Sandbox, then connect."));
        };
        if !proc.args.is_empty() {
            let missing = missing_options(&proc.args);
            if !missing.is_empty() {
                return Ok(json!({
                    "ok": false,
                    "missing": missing,
                    "message": format!("The game was started without {}. Set the launch options in Steam and restart Deadlock.", missing.join(" ")),
                }));
            }
        }
        self.con.connect(self.port)?;
        let now = self.con.read_many(&[
            "citadel_hud_visible",
            "citadel_unit_status_enabled",
            "citadel_hero_testing_enabled",
            "citadel_camera_inspect_mode",
            "citadel_camera_overrides_enabled",
        ]);
        let Some(hud) = get_num(&now, "citadel_hud_visible") else {
            return Err("The game answered, but not as Deadlock. Check the port.".into());
        };
        let need_original = {
            let mut i = self.inner.lock().unwrap();
            let overrides = get_num(&now, "citadel_camera_overrides_enabled").is_some_and(|v| v != 0.0);
            let view = Self::view_of(&i.cam, overrides);
            i.game = Game {
                hud: Some(hud != 0.0),
                bars: Some(get_num(&now, "citadel_unit_status_enabled") != Some(0.0)),
                testing: Some(get_num(&now, "citadel_hero_testing_enabled") != Some(0.0)),
                mouse: Some(get_num(&now, "citadel_camera_inspect_mode").unwrap_or(0.0)),
                view: Some(view),
            };
            i.pid = proc.pid;
            i.original.as_ref().is_none_or(|o| o.pid != i.pid)
        };
        if need_original {
            let mut keys: Vec<&str> = CAMERA_KEYS.to_vec();
            keys.extend(HUD_KEYS);
            keys.push("sv_cheats");
            let values = self.con.read_many(&keys);
            {
                let mut i = self.inner.lock().unwrap();
                i.original = Some(Original { pid: i.pid, values });
            }
            self.save();
        }
        Ok(ok("Connected. Your current camera and HUD are saved, so Restore can bring them back."))
    }

    fn cam(&self) -> Camera {
        self.inner.lock().unwrap().cam.clone()
    }

    /// Runs one action by its 1.2.7 name, with the page's arguments.
    pub fn call(&self, name: &str, args: &[Value]) -> Value {
        let con = &self.con;
        match name {
            "state" => {
                let mut s = self.state();
                s["ok"] = json!(true);
                s
            }
            "log" => json!({ "ok": true, "log": self.logs.lock().unwrap().iter().cloned().collect::<Vec<_>>().join("\n") }),
            "connect" => self.connect(),
            "disconnect" => {
                con.close();
                self.emit();
                ok("Disconnected. The game keeps its current settings.")
            }
            "hideHud" => self.run(
                || {
                    con.cheats()?;
                    con.apply(&hud(false))?;
                    self.set_game(|g, _| {
                        g.hud = Some(false);
                        g.bars = Some(false);
                        g.testing = Some(false);
                    });
                    Ok(())
                },
                "HUD hidden. Ctrl+Alt+H brings it back.",
            ),
            "showHud" => self.run(
                || {
                    con.cheats()?;
                    con.apply(&hud(true))?;
                    self.set_game(|g, _| {
                        g.hud = Some(true);
                        g.bars = Some(true);
                        g.testing = Some(true);
                    });
                    Ok(())
                },
                "Everything on screen is back.",
            ),
            "hideBars" => self.run(
                || {
                    con.cheats()?;
                    con.apply(&vals(&[("citadel_unit_status_enabled", 0.0), ("citadel_hud_hide_own_health", 1.0)]))?;
                    self.set_game(|g, _| g.bars = Some(false));
                    Ok(())
                },
                "Health bars hidden.",
            ),
            "showBars" => self.run(
                || {
                    con.apply(&vals(&[("citadel_unit_status_enabled", 1.0), ("citadel_hud_hide_own_health", 0.0)]))?;
                    self.set_game(|g, _| g.bars = Some(true));
                    Ok(())
                },
                "Health bars shown.",
            ),
            "showTesting" => self.run(
                || {
                    con.apply(&vals(&[("r_drawpanorama", 1.0), ("citadel_hero_testing_enabled", 1.0)]))?;
                    self.set_game(|g, _| g.testing = Some(true));
                    Ok(())
                },
                "Testing Tools shown.",
            ),
            "hideTesting" => self.run(
                || {
                    con.cheats()?;
                    con.apply(&vals(&[("r_drawpanorama", 0.0), ("citadel_hero_testing_enabled", 0.0)]))?;
                    self.set_game(|g, _| g.testing = Some(false));
                    Ok(())
                },
                "Testing Tools hidden.",
            ),
            "removeBots" => self.run(
                || {
                    con.cheats()?;
                    con.execute("bot_kick_all").map(|_| ())
                },
                "Practice dummies removed. Spawn them again from Testing Tools.",
            ),
            "preset" => {
                let pname = args.first().and_then(Value::as_str).unwrap_or("").to_string();
                let Some(p) = preset(&pname) else { return fail("Unknown preset.") };
                {
                    let mut i = self.inner.lock().unwrap();
                    i.cam.distance = p.distance;
                    i.cam.fov = p.fov;
                    i.cam.shoulder = p.shoulder;
                    i.cam.height = p.height;
                }
                self.save();
                self.emit();
                self.run(
                    || {
                        con.cheats()?;
                        con.apply(&camera(&self.cam(), p.inspect))?;
                        self.set_game(|g, _| {
                            g.view = Some(pname.clone());
                            g.mouse = Some(if p.inspect { 1.0 } else { 0.0 });
                        });
                        Ok(())
                    },
                    if p.inspect { "Showcase camera: move the mouse to orbit around your hero." } else { "Far camera on." },
                )
            }
            "applyCamera" => {
                let values = args.first().and_then(Value::as_object).cloned().unwrap_or_default();
                let inspect = truthy(args.get(1));
                {
                    let mut i = self.inner.lock().unwrap();
                    let c = &mut i.cam;
                    for (k, slot) in [
                        ("distance", &mut c.distance),
                        ("fov", &mut c.fov),
                        ("shoulder", &mut c.shoulder),
                        ("height", &mut c.height),
                        ("aimDistance", &mut c.aim_distance),
                        ("aimFov", &mut c.aim_fov),
                    ] {
                        if let Some(v) = get_num(&values, k).filter(|v| v.is_finite()) {
                            *slot = v;
                        }
                    }
                }
                self.save();
                self.emit();
                self.run(
                    || {
                        con.cheats()?;
                        con.apply(&camera(&self.cam(), inspect))?;
                        self.set_game(|g, cam| {
                            g.view = Some(Self::view_of(cam, true));
                            g.mouse = Some(if inspect { 1.0 } else { 0.0 });
                        });
                        Ok(())
                    },
                    "Camera set.",
                )
            }
            "applyAim" => {
                let values = args.first().and_then(Value::as_object).cloned().unwrap_or_default();
                {
                    let mut i = self.inner.lock().unwrap();
                    let c = &mut i.cam;
                    for (k, slot) in [("aimDistance", &mut c.aim_distance), ("aimFov", &mut c.aim_fov)] {
                        if let Some(v) = get_num(&values, k).filter(|v| v.is_finite()) {
                            *slot = v;
                        }
                    }
                }
                self.save();
                self.emit();
                self.run(|| con.apply(&aim(&self.cam())), "Aiming camera set. It applies while the camera override is on.")
            }
            "mode" => {
                let m = args.first().and_then(Value::as_f64).unwrap_or(f64::NAN);
                let msg = if m == 1.0 {
                    "Orbit: move the mouse to frame your hero."
                } else if m == 2.0 {
                    "Camera angle held."
                } else {
                    "Gameplay camera."
                };
                self.run(
                    || {
                        con.cheats()?;
                        con.apply(&vals(&[("cl_lock_camera", 0.0), ("citadel_camera_inspect_mode", m)]))?;
                        self.set_game(|g, _| g.mouse = Some(m));
                        Ok(())
                    },
                    msg,
                )
            }
            "resetCamera" => self.run(
                || {
                    con.apply(&reset_camera())?;
                    self.set_game(|g, _| {
                        g.view = Some("game".into());
                        g.mouse = Some(0.0);
                    });
                    Ok(())
                },
                "The game's normal camera is back.",
            ),
            "restore" => self.run(
                || {
                    let original = {
                        let i = self.inner.lock().unwrap();
                        i.original.clone().filter(|o| o.pid == i.pid)
                    };
                    let Some(original) = original else { return Err("Nothing saved from this game session.".into()) };
                    let v = &original.values;
                    // in the order they were read (camera, then HUD), like the JS object
                    let copy: Values = CAMERA_KEYS
                        .iter()
                        .chain(HUD_KEYS.iter())
                        .filter_map(|k| get_num(v, k).map(|x| (k.to_string(), x)))
                        .collect();
                    let cheats = get_num(v, "sv_cheats");
                    con.cheats()?;
                    con.apply(&copy)?;
                    if let Some(c) = cheats {
                        con.apply(&vals(&[("sv_cheats", c)]))?;
                    }
                    self.set_game(|g, cam| {
                        g.hud = Some(get_num(v, "citadel_hud_visible") != Some(0.0));
                        g.bars = Some(get_num(v, "citadel_unit_status_enabled") != Some(0.0));
                        g.testing = Some(get_num(v, "citadel_hero_testing_enabled") != Some(0.0));
                        g.mouse = Some(get_num(v, "citadel_camera_inspect_mode").unwrap_or(0.0));
                        g.view = Some(Self::view_of(cam, get_num(v, "citadel_camera_overrides_enabled").is_some_and(|x| x != 0.0)));
                    });
                    Ok(())
                },
                "Camera and HUD are back to how they were when you connected.",
            ),
            _ => fail("Unknown action."),
        }
    }
}

/* ---------- Tauri glue ---------- */

use tauri::{AppHandle, Emitter, Manager};

const SHOW_HUD_KEY: &str = "Control+Alt+H";

/// %APPDATA%\SkinShot Studio\deadlock-live.json (1.2.7's file, so the saved camera and original values carry over;
/// the scratch profile in test mode).
fn store_path() -> PathBuf {
    crate::paths::roaming().join("deadlock-live.json")
}

/// Creates the controller and puts it in the app state. Call from `setup`.
pub fn init(app: &AppHandle) {
    let handle = app.clone();
    let live = Live::new(
        store_path(),
        Box::new(move |st: Value| {
            let _ = handle.emit("live-state", st.clone());
            shortcut_follow(&handle, st["connected"].as_bool().unwrap_or(false));
        }),
    );
    app.manage(live);
}

/// Ctrl+Alt+H shows the whole HUD again, even while the game has the focus (as in Shot Studio), while connected.
fn shortcut_follow(app: &AppHandle, connected: bool) {
    use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
    let gs = app.global_shortcut();
    let registered = gs.is_registered(SHOW_HUD_KEY);
    if connected && !registered {
        let r = gs.on_shortcut(SHOW_HUD_KEY, |app, _s, e| {
            if e.state != ShortcutState::Pressed {
                return;
            }
            let app = app.clone();
            std::thread::spawn(move || {
                let live = app.state::<Arc<Live>>().inner().clone();
                let r = live.call("showHud", &[]);
                let _ = app.emit_to("live", "live-toast", r);
            });
        });
        if r.is_err() {
            let _ = app.emit_to(
                "live",
                "live-toast",
                fail("Ctrl+Alt+H is taken by another app. Is Deadlock Shot Studio still open?"),
            );
        }
    } else if !connected && registered {
        let _ = gs.unregister(SHOW_HUD_KEY);
    }
}

/// Closes the console and frees the hotkey (app exit).
pub fn shutdown(app: &AppHandle) {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let _ = app.global_shortcut().unregister_all();
    if let Some(live) = app.try_state::<Arc<Live>>() {
        live.close();
    }
}

/// Opens (or brings forward) the floating Deadlock live panel.
#[tauri::command]
pub async fn live_open(app: AppHandle) -> Result<bool, String> {
    if let Some(w) = app.get_webview_window("live") {
        if w.is_minimized().unwrap_or(false) {
            let _ = w.unminimize();
        }
        let _ = w.set_focus();
        return Ok(true);
    }
    let w = tauri::WebviewWindowBuilder::new(&app, "live", tauri::WebviewUrl::App("live.html".into()))
        .title("Deadlock live")
        .inner_size(360.0, 520.0)
        .min_inner_size(320.0, 360.0)
        .always_on_top(true)
        .background_color(tauri::webview::Color(0x11, 0x11, 0x13, 0xff))
        // like the studio: only the panel itself is shown here, links open in the browser
        .on_navigation(|url| {
            if crate::shell::is_app_url(url) {
                return true;
            }
            if matches!(url.scheme(), "http" | "https") {
                let _ = tauri_plugin_opener::open_url(url.as_str(), None::<&str>);
            }
            false
        })
        .build()
        .map_err(|e| e.to_string())?;
    let _ = w.set_focus();
    Ok(true)
}

/// Runs a live action (state, log, connect, disconnect, hideHud, showHud, hideBars, showBars, showTesting,
/// hideTesting, removeBots, preset, applyCamera, applyAim, mode, resetCamera, restore); returns its result object.
#[tauri::command]
pub async fn live_call(name: String, args: Option<Vec<Value>>, live: tauri::State<'_, Arc<Live>>) -> Result<Value, String> {
    let live = live.inner().clone();
    let args = args.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || live.call(&name, &args)).await.map_err(|e| e.to_string())
}

/// Puts the launch options on the clipboard (clip.exe: the text is plain ASCII).
#[tauri::command]
pub async fn live_copy_launch() -> bool {
    tauri::async_runtime::spawn_blocking(|| {
        let mut cmd = std::process::Command::new("cmd.exe");
        cmd.args(["/d", "/c", "clip"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        crate::procs::hidden(&mut cmd);
        let Ok(mut child) = cmd.spawn() else { return false };
        if let Some(mut i) = child.stdin.take() {
            let _ = i.write_all(LAUNCH.as_bytes());
        }
        crate::procs::wait_timeout(&mut child, Duration::from_secs(5)).is_some_and(|s| s.success())
    })
    .await
    .unwrap_or(false)
}

#[tauri::command]
pub fn live_on_top(on: bool, app: AppHandle) -> bool {
    if let Some(w) = app.get_webview_window("live") {
        let _ = w.set_always_on_top(on);
    }
    on
}

/// The panel asks for exactly the height its content needs (CSS px), within the screen.
#[tauri::command]
pub fn live_fit(height: f64, app: AppHandle) -> bool {
    let Some(w) = app.get_webview_window("live") else { return false };
    if !(height > 0.0) {
        return false;
    }
    let scale = w.scale_factor().unwrap_or(1.0);
    let Ok(size) = w.inner_size() else { return false };
    let width = size.width as f64 / scale;
    let mut h = height.ceil();
    if let Ok(Some(m)) = w.current_monitor() {
        let area = m.work_area().size.height as f64 / scale;
        h = h.min(area - 40.0);
    }
    w.set_size(tauri::LogicalSize::new(width, h)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    #[test]
    fn value_in_reads_replies() {
        assert_eq!(value_in("  citadel_hud_visible = true", "citadel_hud_visible"), Some(1.0));
        assert_eq!(value_in("x\n[Console] \"sv_cheats\" = \"false\"", "sv_cheats"), Some(0.0));
        assert_eq!(value_in("citadel_camera_override_fov : 90.5", "citadel_camera_override_fov"), Some(90.5));
        assert_eq!(value_in("a_b = -1.5e2", "a_b"), Some(-150.0));
        assert_eq!(value_in("a_b = .5", "a_b"), Some(0.5));
        assert_eq!(value_in("xa_b = 1", "a_b"), None);
        assert_eq!(value_in("nothing", "a_b"), None);
        // the name is literal, not a pattern
        assert_eq!(value_in("aXb = 1", "a.b"), None);
    }

    #[test]
    fn lines_batch_under_200() {
        let cmds: Vec<String> = (0..10).map(|i| format!("citadel_camera_override_pivot_x_offset{i} 123.456")).collect();
        let out = lines(&cmds);
        assert!(out.iter().all(|l| l.len() <= 200));
        assert_eq!(out.join("; "), cmds.join("; "));
        assert_eq!(out.len(), 3); // 47-char commands: 4 per line (47*4+6 = 194; 5 would be 243)
        assert_eq!(lines(&["a", "b"]), vec!["a; b".to_string()]);
    }

    #[test]
    fn num_like_js() {
        assert_eq!(num(170.0), "170");
        assert_eq!(num(-34.0), "-34");
        assert_eq!(num(0.0), "0");
        assert_eq!(num(-0.0000001), "0");
        assert_eq!(num(1.23456789), "1.234568");
        assert_eq!(num(0.1 + 0.2), "0.3");
        assert_eq!(num(-2.5), "-2.5");
    }

    #[test]
    fn missing_options_port() {
        assert!(missing_options("deadlock.exe -dev -insecure -console -netconport 29090").is_empty());
        assert_eq!(missing_options("deadlock.exe -dev"), vec!["-insecure".to_string(), "-netconport 29090".into()]);
        assert_eq!(missing_options("x -DEV -insecure -netconport \"29091\""), vec!["-netconport 29090".to_string()]);
        assert_eq!(missing_options("x -developer -insecure -netconport 29090"), vec!["-dev".to_string()]);
    }

    #[test]
    fn markers() {
        assert!(is_marker("SS_BEGIN_ab12", "SS_BEGIN_ab12"));
        assert!(is_marker("  [Console] \"SS_BEGIN_ab12\"  ", "SS_BEGIN_ab12"));
        assert!(!is_marker("SS_BEGIN_ab123", "SS_BEGIN_ab12"));
        assert!(!is_marker("x SS_BEGIN_ab12", "SS_BEGIN_ab12"));
    }

    /// A stand-in console: echoes markers, stores `name value` sets, answers reads with `name = value`.
    fn fake_game(refuse: Option<&'static str>) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut w = s.try_clone().unwrap();
            let mut vars = std::collections::HashMap::<String, String>::new();
            for line in BufReader::new(s).lines() {
                let Ok(line) = line else { return };
                for cmd in line.split("; ") {
                    let mut it = cmd.split_whitespace();
                    let (Some(a), b) = (it.next(), it.next()) else { continue };
                    let reply = if a == "echo" {
                        format!("[Console] {}\n", b.unwrap_or(""))
                    } else if Some(a) == refuse {
                        "Unknown command: x\n".into()
                    } else if let Some(v) = b {
                        vars.insert(a.into(), v.into());
                        String::new()
                    } else {
                        format!("  {a} = {}\n", vars.get(a).cloned().unwrap_or("0".into()))
                    };
                    w.write_all(reply.as_bytes()).unwrap();
                }
            }
        });
        port
    }

    #[test]
    fn console_apply_reads_back() {
        let port = fake_game(None);
        let logs = Arc::new(Mutex::new(Vec::new()));
        let l2 = logs.clone();
        let con = Console::new(Box::new(move |s| l2.lock().unwrap().push(s)), Box::new(|| {}));
        con.connect(port).unwrap();
        assert!(con.connected());
        let c = Camera::default();
        con.apply(&camera(&c, true)).unwrap();
        assert_eq!(con.read("citadel_camera_override_x_offset").unwrap(), -170.0);
        assert_eq!(con.read("citadel_camera_override_fov").unwrap(), 90.0);
        let many = con.read_many(&["citadel_camera_inspect_mode", "cl_lock_camera"]);
        assert_eq!(many.len(), 2);
        assert!(!logs.lock().unwrap().is_empty());
        con.close();
        assert!(!con.connected());
        assert!(con.execute("x").is_err());
    }

    #[test]
    fn console_reports_refusal() {
        let port = fake_game(Some("sv_cheats"));
        let con = Console::new(Box::new(|_| {}), Box::new(|| {}));
        con.connect(port).unwrap();
        let e = con.cheats().unwrap_err();
        assert!(e.starts_with("Deadlock refused a command:"), "{e}");
    }

    #[test]
    fn live_actions_with_stand_in_game() {
        let store = std::env::temp_dir().join(format!("huss-live-test-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&store);
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let live = Live::build(store.clone(), l.local_addr().unwrap().port(), false, Box::new(|_| {}));
        assert_eq!(live.call("hideHud", &[])["needsConnect"], json!(true));
        fake_game_on(l);
        let r = live.call("connect", &[]);
        assert_eq!(r["ok"], json!(true), "{r}");
        assert_eq!(live.state()["canRestore"], json!(true));
        let r = live.call("preset", &[json!("showcase")]);
        assert_eq!(r["ok"], json!(true), "{r}");
        assert_eq!(live.state()["game"]["view"], json!("showcase"));
        let r = live.call("hideHud", &[]);
        assert_eq!(r["ok"], json!(true), "{r}");
        let r = live.call("restore", &[]);
        assert_eq!(r["ok"], json!(true), "{r}");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&store).unwrap()).unwrap();
        assert_eq!(saved["camera"]["distance"], json!(230.0));
        assert_eq!(saved["original"]["pid"], json!(1));
        assert!(live.call("log", &[])["log"].as_str().unwrap().contains("> "));
        live.close();
        let _ = std::fs::remove_file(&store);
    }

    fn fake_game_on(l: TcpListener) {
        std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut w = s.try_clone().unwrap();
            let mut vars = std::collections::HashMap::<String, String>::new();
            vars.insert("citadel_hud_visible".into(), "true".into());
            for line in BufReader::new(s).lines() {
                let Ok(line) = line else { return };
                for cmd in line.split("; ") {
                    let mut it = cmd.split_whitespace();
                    let (Some(a), b) = (it.next(), it.next()) else { continue };
                    let reply = if a == "echo" {
                        format!("{}\n", b.unwrap_or(""))
                    } else if let Some(v) = b {
                        vars.insert(a.into(), v.into());
                        String::new()
                    } else {
                        format!("{a} = {}\n", vars.get(a).cloned().unwrap_or("0".into()))
                    };
                    w.write_all(reply.as_bytes()).unwrap();
                }
            }
        });
    }

    /// A stand-in console with knobs: `deadlock` (knows citadel_hud_visible), `answer` (echoes the end marker),
    /// `drop_after` (closes after that many lines). Records the longest line it was sent.
    struct StandIn {
        deadlock: bool,
        answer: bool,
        drop_after: Option<usize>,
        longest: Arc<std::sync::atomic::AtomicUsize>,
        vars: Arc<Mutex<std::collections::HashMap<String, String>>>,
    }
    fn stand_in(l: TcpListener, cfg: StandIn) {
        std::thread::spawn(move || {
            for conn in l.incoming() {
                let Ok(s) = conn else { return };
                let mut w = s.try_clone().unwrap();
                let mut n = 0;
                for line in BufReader::new(s).lines() {
                    let Ok(line) = line else { break };
                    cfg.longest.fetch_max(line.len(), Ordering::SeqCst);
                    n += 1;
                    if cfg.drop_after.is_some_and(|d| n > d) {
                        let _ = w.shutdown(Shutdown::Both);
                        break;
                    }
                    // the real console cuts a line at 255 characters
                    let line: String = line.chars().take(255).collect();
                    for cmd in line.split("; ") {
                        let mut it = cmd.split_whitespace();
                        let (Some(a), b) = (it.next(), it.next()) else { continue };
                        let mut vars = cfg.vars.lock().unwrap();
                        let reply = if a == "echo" {
                            if !cfg.answer && b.is_some_and(|m| m.starts_with("SS_END_")) { String::new() } else { format!("{}\n", b.unwrap_or("")) }
                        } else if a == "citadel_hud_visible" && !cfg.deadlock {
                            "Unknown command: citadel_hud_visible\n".into()
                        } else if let Some(v) = b {
                            vars.insert(a.into(), v.into());
                            String::new()
                        } else {
                            format!("{a} = {}\n", vars.get(a).cloned().unwrap_or("0".into()))
                        };
                        let _ = w.write_all(reply.as_bytes());
                    }
                }
            }
        });
    }
    fn cfg() -> StandIn {
        let vars = Arc::new(Mutex::new(std::collections::HashMap::new()));
        vars.lock().unwrap().insert("citadel_hud_visible".to_string(), "1".to_string());
        StandIn { deadlock: true, answer: true, drop_after: None, longest: Arc::new(Default::default()), vars }
    }
    fn temp_store(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("huss-live-{tag}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    #[test]
    fn lines_stay_under_the_console_limit() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let c = cfg();
        let longest = c.longest.clone();
        let vars = c.vars.clone();
        stand_in(l, c);
        let store = temp_store("limit");
        let live = Live::build(store.clone(), port, false, Box::new(|_| {}));
        assert_eq!(live.call("connect", &[])["ok"], json!(true));
        let r = live.call("applyCamera", &[json!({ "distance": 255, "fov": 105, "height": 120, "shoulder": -40 }), json!(true)]);
        assert_eq!(r["ok"], json!(true), "{r}");
        assert!(longest.load(Ordering::SeqCst) <= 200, "a line of {} characters", longest.load(Ordering::SeqCst));
        // every value arrived (none cut off past 255 characters)
        let v = vars.lock().unwrap();
        assert_eq!(v["citadel_camera_override_x_offset"], "-255");
        assert_eq!(v["citadel_camera_override_pivot_z_offset"], "120");
        assert_eq!(v["citadel_camera_override_fov"], "105");
        assert_eq!(v["citadel_camera_inspect_mode"], "1");
        assert_eq!(live.state()["game"]["view"], json!("custom"));
        live.close();
        let _ = std::fs::remove_file(&store);
    }

    #[test]
    fn not_deadlock_is_refused() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        stand_in(l, StandIn { deadlock: false, ..cfg() });
        let store = temp_store("notdl");
        let live = Live::build(store.clone(), port, false, Box::new(|_| {}));
        let r = live.call("connect", &[]);
        assert_eq!(r["ok"], json!(false));
        assert!(r["message"].as_str().unwrap().contains("not as Deadlock") || r["message"].as_str().unwrap().contains("refused"), "{r}");
        assert_eq!(live.state()["connected"], json!(false));
        assert!(!store.exists(), "nothing saved from a console that is not the game");
    }

    #[test]
    fn nothing_listening() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        let live = Live::build(temp_store("none"), port, false, Box::new(|_| {}));
        let r = live.call("connect", &[]);
        assert_eq!(r["ok"], json!(false));
        assert!(r["message"].as_str().unwrap().starts_with("No console connection at 127.0.0.1:"), "{r}");
        assert_eq!(live.call("showHud", &[])["needsConnect"], json!(true));
    }

    #[test]
    fn silent_game_times_out_and_disconnects() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        stand_in(l, StandIn { answer: false, ..cfg() });
        let con = Console::new(Box::new(|_| {}), Box::new(|| {}));
        con.connect(port).unwrap();
        let t = Instant::now();
        let e = con.execute("citadel_hud_visible").unwrap_err();
        assert_eq!(e, "The game did not answer. Connect again.");
        assert!(t.elapsed() >= Duration::from_millis(3400) && t.elapsed() < Duration::from_secs(6));
        assert!(!con.connected());
    }

    #[test]
    fn game_closing_is_reported() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        // connect reads 5 values, then the 14 + 6 + 1 originals: 3 lines each; the next action is cut off
        stand_in(l, StandIn { drop_after: Some(3 * 26), ..cfg() });
        let states = Arc::new(Mutex::new(Vec::<Value>::new()));
        let s2 = states.clone();
        let store = temp_store("drop");
        let live = Live::build(store.clone(), port, false, Box::new(move |v| s2.lock().unwrap().push(v)));
        assert_eq!(live.call("connect", &[])["ok"], json!(true));
        let r = live.call("hideHud", &[]);
        assert_eq!(r["ok"], json!(false), "{r}");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(live.state()["connected"], json!(false));
        assert_eq!(live.state()["canRestore"], json!(false));
        assert_eq!(states.lock().unwrap().last().unwrap()["connected"], json!(false));
        assert!(live.call("log", &[])["log"].as_str().unwrap().contains("error:"));
        let _ = std::fs::remove_file(&store);
    }

    #[test]
    fn originals_survive_a_restart_of_huss() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let c = cfg();
        let vars = c.vars.clone();
        vars.lock().unwrap().insert("citadel_camera_override_fov".into(), "77".into());
        stand_in(l, c);
        let store = temp_store("restart");
        {
            let live = Live::build(store.clone(), port, false, Box::new(|_| {}));
            assert_eq!(live.call("connect", &[])["ok"], json!(true));
            assert_eq!(live.call("preset", &[json!("far")])["ok"], json!(true));
            live.close();
        }
        assert_eq!(vars.lock().unwrap()["citadel_camera_override_fov"], "90");
        // Huss starts again while the same game runs: the values from the first connect are kept, Restore uses them
        let live = Live::build(store.clone(), port, false, Box::new(|_| {}));
        assert_eq!(live.call("connect", &[])["ok"], json!(true));
        assert_eq!(live.state()["canRestore"], json!(true));
        assert_eq!(live.state()["camera"]["distance"], json!(170.0));
        assert_eq!(live.call("restore", &[])["ok"], json!(true));
        assert_eq!(vars.lock().unwrap()["citadel_camera_override_fov"], "77");
        live.close();
        let _ = std::fs::remove_file(&store);
    }
}
