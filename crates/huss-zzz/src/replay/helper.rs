//! The helper process (huss-replay.exe in the sandbox), kept warm: started once, then it takes one request at a time.
//! A request that times out, or a helper that dies, ends that helper (only ever the one Huss started); the next
//! request starts a new one.

use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct Running {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    /// The mod (and its look) the helper has open: (mod key, presses made since it opened).
    open: Option<(String, Vec<Vec<u8>>)>,
}

static HELPER: Mutex<Option<Running>> = Mutex::new(None);

/// The helper exe Huss ships: `HUSS_REPLAY_EXE`, else beside Huss's own exe (installed, or the build folder).
pub fn exe() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("HUSS_REPLAY_EXE").map(PathBuf::from) {
        return p.is_file().then_some(p);
    }
    let me = std::env::current_exe().ok()?;
    let dir = me.parent()?;
    // tests run from target\<profile>\deps
    [dir.join(super::xxmi::HELPER), dir.join("resources").join(super::xxmi::HELPER), dir.parent()?.join(super::xxmi::HELPER)].into_iter().find(|p| p.is_file())
}

fn log_path() -> PathBuf {
    super::table::replay_dir().join("helper.log")
}

fn start(sandbox: &Path) -> Result<Running, String> {
    let t = Instant::now();
    let exe = sandbox.join(super::xxmi::HELPER);
    let log = std::fs::OpenOptions::new().create(true).append(true).open(log_path()).map_err(|e| format!("helper log: {e}"))?;
    let mut cmd = Command::new(&exe);
    cmd.current_dir(sandbox).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::from(log));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
    let stdin = child.stdin.take().ok_or("helper stdin")?;
    let stdout = child.stdout.take().ok_or("helper stdout")?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(l) = line else { break };
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    let mut r = Running { child, stdin, lines: rx, open: None };
    let ready = wait(&mut r, Duration::from_secs(60))?;
    if ready["ready"] != true {
        let _ = r.child.kill();
        return Err(format!("the replay helper did not start: {}", ready["error"].as_str().unwrap_or("?")));
    }
    super::note(&format!("helper started (pid {}) in {} ms", r.child.id(), t.elapsed().as_millis()));
    Ok(r)
}

fn wait(r: &mut Running, timeout: Duration) -> Result<Value, String> {
    match r.lines.recv_timeout(timeout) {
        Ok(l) => serde_json::from_str(&l).map_err(|e| format!("helper said {l:?}: {e}")),
        Err(RecvTimeoutError::Timeout) => {
            let _ = r.child.kill();
            let _ = r.child.wait();
            Err(format!("the replay helper did not answer within {} s", timeout.as_secs()))
        }
        Err(RecvTimeoutError::Disconnected) => {
            let _ = r.child.wait();
            Err("the replay helper stopped".into())
        }
    }
}

/// Runs `f` with the warm helper (started when there is none). A helper that failed is dropped.
pub fn with<T>(sandbox: &Path, f: impl FnOnce(&mut Session) -> Result<T, String>) -> Result<T, String> {
    let mut g = HELPER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(r) = g.as_mut()
        && let Some(st) = r.child.try_wait().ok().flatten()
    {
        super::note(&format!("the helper had stopped ({st})"));
        *g = None;
    }
    if g.is_none() {
        *g = Some(start(sandbox)?);
    }
    let mut s = Session { r: g.as_mut().unwrap(), dead: false };
    let out = f(&mut s);
    if s.dead {
        if let Some(mut r) = g.take() {
            let _ = r.child.kill();
            let _ = r.child.wait();
        }
    }
    out
}

/// Starts the helper ahead of the first mod (nothing happens when it runs already).
pub fn warm(sandbox: &Path) {
    let _ = with(sandbox, |_| Ok(()));
}

/// Ends the helper (when Huss closes).
pub fn stop() {
    if let Some(mut r) = HELPER.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = writeln!(r.stdin, "{{\"op\":\"quit\"}}");
        std::thread::sleep(Duration::from_millis(200));
        let _ = r.child.kill();
        let _ = r.child.wait();
    }
}

pub struct Session<'a> {
    r: &'a mut Running,
    dead: bool,
}

impl Session<'_> {
    pub fn call(&mut self, req: Value, timeout: Duration) -> Result<Value, String> {
        if writeln!(self.r.stdin, "{req}").and_then(|_| self.r.stdin.flush()).is_err() {
            self.dead = true;
            return Err("the replay helper stopped".into());
        }
        match wait(self.r, timeout) {
            Ok(v) if v["ok"] == true => Ok(v),
            Ok(v) => {
                if v["fatal"] == true {
                    self.dead = true;
                }
                Err(v["error"].as_str().unwrap_or("the replay helper failed").to_string())
            }
            Err(e) => {
                self.dead = true;
                Err(e)
            }
        }
    }

    pub fn open_mod(&self) -> Option<&(String, Vec<Vec<u8>>)> {
        self.r.open.as_ref()
    }

    pub fn set_open(&mut self, v: Option<(String, Vec<Vec<u8>>)>) {
        self.r.open = v;
    }
}
