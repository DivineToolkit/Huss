//! Child processes: hidden console, timeouts, percent-encoded IPC headers.

use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const DETACHED_PROCESS: u32 = 0x0000_0008;
pub const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// No console window pops up for this child.
pub fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// Runs on its own, outliving the app (Node's `detached: true`).
pub fn detached(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    cmd
}

/// Waits for the child at most `limit`, killing it after that.
pub fn wait_timeout(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let until = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return Some(s),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// A header of a raw-body IPC call, sent by the page as encodeURIComponent(value).
pub fn header(req: &tauri::ipc::Request<'_>, name: &str) -> Option<String> {
    let v = req.headers().get(name)?.to_str().ok()?;
    Some(percent_decode(v))
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = ((b[i + 1] as char).to_digit(16), (b[i + 2] as char).to_digit(16)) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The raw bytes of a call: the body as sent (ArrayBuffer / Uint8Array), or a JSON string / number array.
pub fn body_bytes<'a>(req: &'a tauri::ipc::Request<'_>) -> std::borrow::Cow<'a, [u8]> {
    use tauri::ipc::InvokeBody;
    match req.body() {
        InvokeBody::Raw(b) => std::borrow::Cow::Borrowed(b.as_slice()),
        InvokeBody::Json(v) => match v {
            serde_json::Value::String(s) => std::borrow::Cow::Owned(s.as_bytes().to_vec()),
            serde_json::Value::Array(a) => std::borrow::Cow::Owned(a.iter().map(|x| x.as_u64().unwrap_or(0) as u8).collect()),
            serde_json::Value::Object(o) => match o.get("data") {
                Some(serde_json::Value::String(s)) => std::borrow::Cow::Owned(s.as_bytes().to_vec()),
                Some(serde_json::Value::Array(a)) => std::borrow::Cow::Owned(a.iter().map(|x| x.as_u64().unwrap_or(0) as u8).collect()),
                _ => std::borrow::Cow::Owned(Vec::new()),
            },
            _ => std::borrow::Cow::Owned(Vec::new()),
        },
    }
}

/// A header, or for a JSON call the same-named field (without the "x-").
pub fn arg(req: &tauri::ipc::Request<'_>, name: &str) -> Option<String> {
    if let Some(h) = header(req, &format!("x-{name}")) {
        return Some(h);
    }
    if let tauri::ipc::InvokeBody::Json(serde_json::Value::Object(o)) = req.body() {
        return o.get(name).and_then(|v| v.as_str()).map(str::to_owned);
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn decode() {
        assert_eq!(super::percent_decode("Star%20Guardian%20%D0%90%3A%25"), "Star Guardian А:%");
        assert_eq!(super::percent_decode("bad%zz%4"), "bad%zz%4");
        assert_eq!(super::percent_decode("%41"), "A");
    }
}
