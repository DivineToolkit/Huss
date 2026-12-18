//! Source 2 Viewer's command-line tool (ValveResourceFormat, MIT) decodes Deadlock skins and maps. Only Deadlock
//! needs it, so it is downloaded once (a 68 MB zip from the tool's own GitHub release, pinned and checked by its
//! SHA-256) into %LOCALAPPDATA%\SkinShot Studio\tools, like 1.2.7. A copy in the app's own tools\s2v is used as is.

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const VERSION: &str = "21.2";
const URL: &str = "https://github.com/ValveResourceFormat/ValveResourceFormat/releases/download/21.2/cli-windows-x64.zip";
const SHA256: &str = "baf2c34a5d6a7b8424a9f67444823871bdf585f3a3be8d1bd1c2e92974da41ba";
const EXE: &str = "Source2Viewer-CLI.exe";

/// The download's state, polled by the page while a skin opens (`decoder_status`).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum Status {
    Idle,
    Downloading { percent: u32 },
    Installing,
    Error { message: String },
}

static STATUS: Mutex<Status> = Mutex::new(Status::Idle);
/// One download at a time: a second caller waits here and then finds the tool.
static DOWNLOAD: Mutex<()> = Mutex::new(());

pub fn status() -> Status {
    STATUS.lock().unwrap().clone()
}

fn set(s: Status) {
    *STATUS.lock().unwrap() = s;
}

fn tools_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("SkinShot Studio").join("tools")
}

fn local() -> PathBuf {
    tools_root().join(format!("s2v-{VERSION}")).join(EXE)
}

fn bundled() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(|d| d.join("tools").join("s2v").join(EXE))
}

/// The tool's path when it is there, else None (`SKINSHOT_S2V`, the app's tools\s2v, the downloaded copy).
pub fn find() -> Option<PathBuf> {
    [std::env::var_os("SKINSHOT_S2V").map(PathBuf::from), bundled(), Some(local())].into_iter().flatten().find(|p| p.is_file())
}

/// The tool's path, downloading it first when it is not there yet.
pub fn ensure() -> Result<PathBuf, String> {
    if let Some(p) = find() {
        return Ok(p);
    }
    let _one = DOWNLOAD.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = find() {
        return Ok(p);
    }
    download().map_err(|err| {
        let message = format!(
            "Deadlock needs Source 2 Viewer, which is downloaded once (68 MB), and {err}. Check the internet connection and try again."
        );
        set(Status::Error { message: message.clone() });
        message
    })
}

fn download() -> Result<PathBuf, String> {
    let root = tools_root();
    let tmp = root.join(format!("download-{}", std::process::id()));
    let zip = root.join(format!("download-{}.zip", std::process::id()));
    let result = (|| -> Result<PathBuf, String> {
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        set(Status::Downloading { percent: 0 });
        let res = ureq::get(URL).header("User-Agent", "Huss").call().map_err(|e| format!("the download failed ({e})"))?;
        let total: u64 = res.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(0);
        let mut body = res.into_body().into_reader();
        let mut out = std::io::BufWriter::new(std::fs::File::create(&zip).map_err(|e| e.to_string())?);
        let mut hash = Sha256::new();
        let mut buf = vec![0u8; 1 << 16];
        let mut got = 0u64;
        loop {
            let n = body.read(&mut buf).map_err(|e| format!("the download failed ({e})"))?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            got += n as u64;
            if total > 0 {
                set(Status::Downloading { percent: ((got as f64 / total as f64) * 100.0).floor() as u32 });
            }
        }
        out.flush().map_err(|e| e.to_string())?;
        drop(out);
        let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if digest != SHA256 {
            return Err("the downloaded file is not the expected one".into());
        }
        set(Status::Installing);
        let _ = std::fs::remove_dir_all(&tmp);
        crate::zip::extract_all(&zip, &tmp).map_err(|e| e.to_string())?;
        let exe = find_exe(&tmp).ok_or_else(|| format!("the download has no {EXE}"))?;
        let dest = local();
        let dest_dir = dest.parent().unwrap();
        let _ = std::fs::remove_dir_all(dest_dir);
        std::fs::rename(exe.parent().unwrap(), dest_dir).map_err(|e| e.to_string())?;
        set(Status::Idle);
        Ok(dest)
    })();
    let _ = std::fs::remove_file(&zip);
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

fn find_exe(dir: &Path) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        let ft = e.file_type().ok()?;
        if ft.is_file() && e.file_name().to_string_lossy().eq_ignore_ascii_case(EXE) {
            return Some(p);
        }
        if ft.is_dir() {
            if let Some(f) = find_exe(&p) {
                return Some(f);
            }
        }
    }
    None
}

/// What a failed run says: the last three lines of its error output (else its output), joined by spaces.
pub(crate) fn last_lines(stderr: &str, stdout: &str, fallback: &str) -> String {
    let src = if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        fallback
    };
    let lines: Vec<&str> = src.trim().split('\n').collect();
    lines[lines.len().saturating_sub(3)..].join(" ")
}

/// Runs the tool hidden (no console window) and returns what it printed; an error after `timeout`.
pub fn run(args: &[&str], timeout: Duration) -> Result<String, String> {
    let exe = ensure()?;
    run_exe(&exe, args, timeout)
}

pub(crate) fn run_exe(exe: &Path, args: &[&str], timeout: Duration) -> Result<String, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let t_out = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = so.read_to_end(&mut v);
        v
    });
    let t_err = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = se.read_to_end(&mut v);
        v
    });
    let start = Instant::now();
    let mut failure = None;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                failure = Some(format!("Command failed: timed out after {} s", timeout.as_secs()));
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                failure = Some(e.to_string());
                let _ = child.kill();
                break None;
            }
        }
    };
    let stdout = String::from_utf8_lossy(&t_out.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&t_err.join().unwrap_or_default()).into_owned();
    match status {
        Some(s) if s.success() => Ok(stdout),
        Some(s) => Err(last_lines(&stderr, &stdout, &format!("Command failed with {s}"))),
        None => Err(last_lines(&stderr, &stdout, failure.as_deref().unwrap_or("Command failed"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_lines() {
        assert_eq!(last_lines("a\nb\nc\nd\n", "x", "f"), "b c d");
        assert_eq!(last_lines("", "only\n", "f"), "only");
        assert_eq!(last_lines("", "", "failed"), "failed");
    }

    #[test]
    fn status_json() {
        assert_eq!(serde_json::to_string(&Status::Idle).unwrap(), r#"{"state":"idle"}"#);
        assert_eq!(serde_json::to_string(&Status::Downloading { percent: 5 }).unwrap(), r#"{"state":"downloading","percent":5}"#);
    }
}
