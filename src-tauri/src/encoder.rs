//! Turns rendered frames into a video file by piping them to ffmpeg (encoder.js).
//!
//! A video is written in pieces of SEG frames, each its own small file, and joined at the end without being encoded
//! again. A list of the finished pieces is kept next to them, so when the app (or the PC) stops mid-export, the same
//! export started again keeps them and only renders what is missing. `key` says what is being rendered (the page
//! hashes every setting that changes the picture); a different key starts over.

use serde::Serialize;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::procs;

pub const SEG: u64 = 120;
const IDLE_MS: u64 = 120_000;

pub struct Format {
    /// extension of the pieces written while rendering
    pub ext: &'static str,
    pub args: &'static [&'static str],
    /// extension of the finished file (the pieces' own unless they are converted at the end, as for a GIF)
    pub out: &'static str,
}

pub fn format(name: &str) -> Option<Format> {
    Some(match name {
        // H.264, visually lossless, plays everywhere
        "mp4" => Format {
            ext: ".mp4",
            out: ".mp4",
            args: &[
                "-vf", "premultiply=inplace=1,vflip,scale=out_color_matrix=bt709:out_range=tv,format=yuv420p", "-c:v", "libx264", "-preset", "slow", "-crf", "14",
                "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-movflags", "+faststart",
            ],
        },
        // ProRes 4444 keeps the transparency for editing apps
        "mov" => Format { ext: ".mov", out: ".mov", args: &["-vf", "vflip", "-c:v", "prores_ks", "-profile:v", "4444", "-pix_fmt", "yuva444p10le", "-vendor", "apl0", "-qscale:v", "9"] },
        // ProRes 422 for After Effects: every frame stands alone, so scrubbing and previews stay light
        "edit" => Format {
            ext: ".mov",
            out: ".mov",
            args: &[
                "-vf", "premultiply=inplace=1,vflip,scale=out_color_matrix=bt709:out_range=tv,format=yuv422p10le", "-c:v", "prores_ks", "-profile:v", "2", "-vendor", "apl0",
                "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709",
            ],
        },
        // looping GIF: rendered as ProRes 4444 pieces (keeps the transparency), turned into a GIF at the end
        "gif" => Format { ext: ".mov", out: ".gif", args: &["-vf", "vflip", "-c:v", "prores_ks", "-profile:v", "4444", "-pix_fmt", "yuva444p10le", "-vendor", "apl0", "-qscale:v", "6"] },
        _ => return None,
    })
}

static FFMPEG: OnceLock<Option<String>> = OnceLock::new();

/// Full path (or name on PATH) of ffmpeg, or None when it is not installed. Looked up once, like encoder.js.
pub fn find_ffmpeg() -> Option<String> {
    FFMPEG
        .get_or_init(|| {
            let mut tries: Vec<String> = Vec::new();
            if let Ok(e) = std::env::var("SKINSHOT_FFMPEG") {
                tries.push(e);
            }
            tries.push("ffmpeg".into());
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                tries.push(Path::new(&local).join("Microsoft").join("WinGet").join("Links").join("ffmpeg.exe").to_string_lossy().into_owned());
            }
            tries.push(r"C:\ffmpeg\bin\ffmpeg.exe".into());
            tries.push(r"C:\Program Files\ffmpeg\bin\ffmpeg.exe".into());
            tries.into_iter().filter(|t| !t.is_empty()).find(|t| {
                let mut c = Command::new(t);
                c.arg("-version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                procs::hidden(&mut c);
                match c.spawn() {
                    Ok(mut child) => procs::wait_timeout(&mut child, Duration::from_secs(8)).is_some_and(|s| s.success()),
                    Err(_) => false,
                }
            })
        })
        .clone()
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn hash_of(s: &str) -> String {
    Sha1::digest(s.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// JS toLowerCase for the resume folder name.
fn lower(s: &str) -> String {
    s.to_lowercase()
}

type Proc = Arc<Mutex<Option<Child>>>;

struct Job {
    file: PathBuf,
    dir: PathBuf,
    key: String,
    ext: &'static str,
    gif: bool,
    ff: String,
    args: &'static [&'static str],
    width: u32,
    height: u32,
    fps: f64,
    frame_bytes: usize,
    seg: u64,
    seg_frames: u64,
    frames: u64,
    resume_from: u64,
    stdin: Option<ChildStdin>,
    stderr: Option<JoinHandle<()>>,
    log: Arc<Mutex<String>>,
    error: Option<String>,
    proc: Proc,
}

#[derive(Clone)]
struct Entry {
    job: Arc<Mutex<Job>>,
    proc: Proc,
    touched: Arc<AtomicU64>,
    dir: PathBuf,
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    pub id: String,
    pub path: String,
    pub resume_from: u64,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum Ended {
    Cancelled { cancelled: bool },
    #[serde(rename_all = "camelCase")]
    Done { path: String, frames: u64, resumed_from: u64 },
}

#[derive(Serialize)]
struct Pieces<'a> {
    key: &'a str,
    file: &'a str,
    segments: u64,
    frames: u64,
}

pub struct Encoder {
    jobs: Mutex<HashMap<String, Entry>>,
    next: AtomicU64,
    root: PathBuf,
}

fn kill(proc: &Proc) {
    if let Some(c) = proc.lock().unwrap().as_mut() {
        let _ = c.kill();
        // its files are let go before anything looks at the pieces
        let _ = c.wait();
    }
}

fn tail(log: &Mutex<String>) -> String {
    log.lock().unwrap().trim().to_string()
}

impl Job {
    fn seg_file(&self, i: u64) -> PathBuf {
        self.dir.join(format!("seg_{i:05}{}", self.ext))
    }

    fn open_segment(&mut self) -> Result<(), String> {
        let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s"].iter().map(|s| s.to_string()).collect();
        args.push(format!("{}x{}", self.width, self.height));
        args.push("-r".into());
        args.push(format!("{}", self.fps));
        args.push("-i".into());
        args.push("pipe:0".into());
        // the format's args without "-movflags +faststart" (that is for the joined file)
        let a = self.args;
        for (i, x) in a.iter().enumerate() {
            if *x == "+faststart" || a.get(i + 1) == Some(&"+faststart") {
                continue;
            }
            args.push(x.to_string());
        }
        args.push(self.seg_file(self.seg).to_string_lossy().into_owned());
        let mut cmd = Command::new(&self.ff);
        cmd.args(&args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
        procs::hidden(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| format!("The video encoder stopped: {e}"))?;
        let stdin = child.stdin.take();
        let mut stderr = child.stderr.take().unwrap();
        let log = self.log.clone();
        self.stderr = Some(std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut l = log.lock().unwrap();
                l.push_str(&String::from_utf8_lossy(&buf[..n]));
                // keep the last 4000 characters
                let count = l.chars().count();
                if count > 4000 {
                    let cut = l.char_indices().nth(count - 4000).map(|(i, _)| i).unwrap_or(0);
                    l.drain(..cut);
                }
            }
        }));
        self.stdin = stdin;
        *self.proc.lock().unwrap() = Some(child);
        self.error = None;
        self.seg_frames = 0;
        Ok(())
    }

    /// Closes ffmpeg's input and waits for it; the exit code (-1 when it could not be waited for).
    fn finish_proc(&mut self) -> i32 {
        drop(self.stdin.take());
        let child = self.proc.lock().unwrap().take();
        let code = match child {
            Some(mut c) => c.wait().ok().and_then(|s| s.code()).unwrap_or(-1),
            None => -1,
        };
        if let Some(t) = self.stderr.take() {
            let _ = t.join();
        }
        code
    }

    fn close_segment(&mut self) -> Result<(), String> {
        if self.stdin.is_none() && self.proc.lock().unwrap().is_none() {
            return Ok(());
        }
        let code = self.finish_proc();
        if code != 0 {
            let log = tail(&self.log);
            return Err(format!("The video could not be written: {}", if log.is_empty() { format!("ffmpeg exited with code {code}") } else { log }));
        }
        self.seg += 1;
        let file = self.file.to_string_lossy();
        let json = serde_json::to_vec(&Pieces { key: &self.key, file: &file, segments: self.seg, frames: self.frames }).unwrap();
        std::fs::write(self.dir.join("pieces.json"), json).map_err(|e| e.to_string())?;
        Ok(())
    }
}

impl Encoder {
    /// Starts the encoder with its resume folder (pieces nobody came back for within a week are dropped) and the
    /// idle watchdog.
    pub fn new(root: PathBuf) -> Arc<Encoder> {
        if let Ok(rd) = std::fs::read_dir(&root) {
            for e in rd.flatten() {
                let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(7 * 86400));
                if old {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
        let enc = Arc::new(Encoder { jobs: Mutex::new(HashMap::new()), next: AtomicU64::new(1), root });
        // an export whose page went away (reloaded, crashed) leaves its ffmpeg waiting: stopped after 2 idle minutes.
        // The finished pieces stay, so exporting it again carries on from there.
        let weak = Arc::downgrade(&enc);
        std::thread::Builder::new()
            .name("encoder-idle".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(30));
                    let Some(enc) = weak.upgrade() else { return };
                    enc.reap(IDLE_MS);
                }
            })
            .ok();
        enc
    }

    fn reap(&self, idle_ms: u64) {
        let now = now_ms();
        let mut jobs = self.jobs.lock().unwrap();
        let stale: Vec<String> = jobs.iter().filter(|(_, e)| now.saturating_sub(e.touched.load(Ordering::Relaxed)) > idle_ms).map(|(k, _)| k.clone()).collect();
        for id in stale {
            if let Some(e) = jobs.remove(&id) {
                kill(&e.proc);
            }
        }
    }

    /// Start an encode. Frames are raw RGBA, bottom row first (as the GPU hands them back). `resume_from` is the
    /// first frame still needed (0 unless an earlier run of the same export left pieces).
    pub fn start(&self, width: f64, height: f64, fps: f64, format_name: &str, file: &Path, key: &str) -> Result<Started, String> {
        let ff = find_ffmpeg().ok_or("ffmpeg was not found on this PC. Install it (for example: winget install ffmpeg) and start the app again.")?;
        let f = format(format_name).ok_or_else(|| format!("Unknown video format {format_name}"))?;
        // width |= 0
        let (w, h) = (width.trunc(), height.trunc());
        if !(w >= 16.0 && w <= 8192.0 && h >= 16.0 && h <= 8192.0) || (w as i64) % 2 != 0 || (h as i64) % 2 != 0 {
            return Err("Video size must be even and at most 8192 px.".into());
        }
        if !(fps >= 1.0 && fps <= 240.0) {
            return Err("Unsupported frame rate.".into());
        }
        let (w, h) = (w as u32, h as u32);
        let file_s = file.to_string_lossy().into_owned();
        let full = format!("{key}|{file_s}|{format_name}|{w}|{h}|{fps}");
        let dir = self.root.join(hash_of(&lower(&file_s)));
        // the same file still being written by an earlier run (its page crashed): that run stops first
        {
            let mut jobs = self.jobs.lock().unwrap();
            let same: Vec<String> = jobs.iter().filter(|(_, e)| e.dir == dir).map(|(k, _)| k.clone()).collect();
            for id in same {
                if let Some(e) = jobs.remove(&id) {
                    kill(&e.proc);
                    // its writer lets go of the pieces before they are looked at
                    let _ = e.job.lock().map(|mut j| j.finish_proc());
                }
            }
        }
        let mut segments = 0u64;
        if let Some(m) = std::fs::read(dir.join("pieces.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) {
            if !key.is_empty() && m.get("key").and_then(|k| k.as_str()) == Some(full.as_str()) {
                let have = m.get("segments").and_then(|s| s.as_u64()).unwrap_or(0);
                while segments < have && dir.join(format!("seg_{segments:05}{}", f.ext)).exists() {
                    segments += 1;
                }
            }
        }
        if segments == 0 {
            let _ = std::fs::remove_dir_all(&dir);
        }
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let id = self.next.fetch_add(1, Ordering::Relaxed).to_string();
        let proc: Proc = Arc::new(Mutex::new(None));
        let job = Job {
            file: file.to_path_buf(),
            dir: dir.clone(),
            key: full,
            ext: f.ext,
            gif: f.out == ".gif",
            ff,
            args: f.args,
            width: w,
            height: h,
            fps,
            frame_bytes: w as usize * h as usize * 4,
            seg: segments,
            seg_frames: 0,
            frames: segments * SEG,
            resume_from: segments * SEG,
            stdin: None,
            stderr: None,
            log: Arc::new(Mutex::new(String::new())),
            error: None,
            proc: proc.clone(),
        };
        let started = Started { id: id.clone(), path: file_s, resume_from: job.resume_from };
        self.jobs.lock().unwrap().insert(id, Entry { job: Arc::new(Mutex::new(job)), proc, touched: Arc::new(AtomicU64::new(now_ms())), dir });
        Ok(started)
    }

    fn entry(&self, id: &str) -> Result<Entry, String> {
        self.jobs.lock().unwrap().get(id).cloned().ok_or_else(|| "That video export is no longer running.".to_string())
    }

    /// Writes one frame; returns once ffmpeg has taken it (back-pressure: frames never pile up in memory).
    pub fn add_frame(&self, id: &str, data: &[u8]) -> Result<(), String> {
        let e = self.entry(id)?;
        let mut job = e.job.lock().unwrap();
        if let Some(err) = &job.error {
            let log = tail(&job.log);
            return Err(format!("The video encoder stopped: {}", if log.is_empty() { err.clone() } else { log }));
        }
        if data.len() != job.frame_bytes {
            return Err("A frame of the wrong size was sent.".into());
        }
        if job.stdin.is_none() {
            job.open_segment()?;
        }
        e.touched.store(now_ms(), Ordering::Relaxed);
        // if ffmpeg dies meanwhile (disk full, bad output, the idle watchdog) the write fails instead of hanging
        let res = job.stdin.as_mut().unwrap().write_all(data).and_then(|_| job.stdin.as_mut().unwrap().flush());
        if let Err(err) = res {
            job.error = Some(err.to_string());
            drop(job.stdin.take());
            let code = job.finish_proc();
            let log = tail(&job.log);
            return Err(format!("The video encoder stopped: {}", if !log.is_empty() { log } else if code >= 0 { format!("ffmpeg exited with code {code}") } else { "ffmpeg exited".into() }));
        }
        job.frames += 1;
        job.seg_frames += 1;
        if job.seg_frames >= SEG {
            job.close_segment()?;
        }
        e.touched.store(now_ms(), Ordering::Relaxed);
        Ok(())
    }

    pub fn end(&self, id: &str, cancel: bool) -> Result<Ended, String> {
        let e = self.jobs.lock().unwrap().remove(id).ok_or_else(|| "That video export is no longer running.".to_string())?;
        if cancel {
            kill(&e.proc);
            let mut job = e.job.lock().unwrap();
            job.finish_proc();
            let _ = std::fs::remove_dir_all(&job.dir);
            return Ok(Ended::Cancelled { cancelled: true });
        }
        let mut job = e.job.lock().unwrap();
        if job.stdin.is_some() {
            job.close_segment()?;
        }
        if job.seg == 0 {
            return Err("No frames were rendered.".into());
        }
        // the pieces joined into the file as they are (no second encode)
        let list = job.dir.join("pieces.txt");
        let lines: Vec<String> = (0..job.seg).map(|i| format!("file '{}'", job.seg_file(i).to_string_lossy().replace('\\', "/").replace('\'', "'\\''"))).collect();
        std::fs::write(&list, lines.join("\n")).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(&job.ff);
        cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i"]).arg(&list);
        if job.gif {
            // one palette for the whole loop; see-through pixels stay see-through
            let fps = job.fps.min(30.0);
            let graph = format!("fps={fps},split[a][b];[a]palettegen=reserve_transparent=1:stats_mode=full[p];[b][p]paletteuse=dither=sierra2_4a:alpha_threshold=128");
            cmd.args(["-filter_complex", &graph, "-loop", "0"]);
        } else {
            cmd.args(["-c", "copy"]);
        }
        if job.ext == ".mp4" {
            cmd.args(["-movflags", "+faststart"]);
        }
        cmd.arg(&job.file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        procs::hidden(&mut cmd);
        let (code, log) = match cmd.output() {
            Ok(o) => {
                let s = String::from_utf8_lossy(&o.stderr).into_owned();
                let n = s.chars().count();
                (o.status.code().unwrap_or(-1), s.chars().skip(n.saturating_sub(4000)).collect::<String>())
            }
            Err(e) => (-1, e.to_string()),
        };
        if code != 0 {
            let l = log.trim();
            return Err(format!("The video pieces could not be joined: {}", if l.is_empty() { format!("ffmpeg exited with code {code}") } else { l.to_string() }));
        }
        let _ = std::fs::remove_dir_all(&job.dir);
        Ok(Ended::Done { path: job.file.to_string_lossy().into_owned(), frames: job.frames, resumed_from: job.resume_from })
    }

    /// Stops every running encode (the app quits, or its page crashed). Finished pieces are kept for a later run.
    pub fn stop_all(&self) {
        let all: Vec<Entry> = self.jobs.lock().unwrap().drain().map(|(_, e)| e).collect();
        for e in all {
            kill(&e.proc);
        }
    }

    #[cfg(test)]
    pub fn running(&self) -> usize {
        self.jobs.lock().unwrap().len()
    }
}

// ---- commands ----

pub type EncoderState = Arc<Encoder>;

#[derive(Serialize)]
pub struct Check {
    ffmpeg: bool,
}

/// { ffmpeg: bool }
#[tauri::command]
pub async fn video_check() -> Check {
    Check { ffmpeg: tauri::async_runtime::spawn_blocking(find_ffmpeg).await.ok().flatten().is_some() }
}

/// Mirrors server.js /api/video/start: `out` is a place picked in the save dialog (its extension must match the
/// format and its folder exist; only then `key` resumes), else the file goes to the exports folder under `name`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn video_start(
    w: f64,
    h: f64,
    fps: f64,
    format: Option<String>,
    name: Option<String>,
    key: Option<String>,
    out: Option<String>,
    enc: tauri::State<'_, EncoderState>,
) -> Result<Started, String> {
    let fmt = format.unwrap_or_else(|| "mp4".into());
    let ext = self::format(&fmt).ok_or("Unknown video format.")?.out;
    let enc = enc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (file, key) = match out.filter(|o| !o.is_empty()) {
            Some(o) => {
                let file = std::path::absolute(&o).map_err(|e| e.to_string())?;
                let ok_ext = file.extension().map(|x| format!(".{}", x.to_string_lossy().to_lowercase())).as_deref() == Some(ext);
                if !ok_ext || !file.parent().is_some_and(|p| p.is_dir()) {
                    return Err("That is not a place a video can be saved.".to_string());
                }
                (file, key.unwrap_or_default())
            }
            None => {
                let dir = crate::paths::export_dir();
                let stem = export_stem(name.as_deref().unwrap_or("video"));
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                (unique(&dir, &stem, ext), String::new())
            }
        };
        enc.start(w, h, fps, &fmt, &file, &key)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// server.js: basename, `[^a-z0-9._-]+` → "-", no .mp4/.mov, "video" when empty, at most 120 characters.
pub fn export_stem(name: &str) -> String {
    let base = Path::new(name).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut s = crate::export::dashes(&base);
    let low = s.to_lowercase();
    if low.ends_with(".mp4") || low.ends_with(".mov") || low.ends_with(".gif") {
        s.truncate(s.len() - 4);
    }
    if s.is_empty() {
        s = "video".into();
    }
    s.chars().take(120).collect()
}

/// `<stem><ext>`, else `<stem>-2<ext>`, `-3`… (never overwrites).
pub fn unique(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut f = dir.join(format!("{stem}{ext}"));
    let mut i = 2;
    while f.exists() {
        f = dir.join(format!("{stem}-{i}{ext}"));
        i += 1;
    }
    f
}

/// One frame as the raw body (RGBA, bottom row first) with header `x-id`. Resolves once ffmpeg took it.
#[tauri::command]
pub async fn video_frame(request: tauri::ipc::Request<'_>, enc: tauri::State<'_, EncoderState>) -> Result<(), String> {
    let id = procs::header(&request, "x-id").ok_or("That video export is no longer running.")?;
    let tauri::ipc::InvokeBody::Raw(data) = request.body() else {
        return Err("A frame of the wrong size was sent.".into());
    };
    let enc = enc.inner().clone();
    // the pipe write blocks until ffmpeg reads: done on this worker without copying the frame
    tokio::task::block_in_place(|| enc.add_frame(&id, data))
}

/// Finishes (joins the pieces) or cancels (removes them). → {path, frames, resumedFrom} | {cancelled: true}
#[tauri::command]
pub async fn video_end(id: String, cancel: Option<bool>, enc: tauri::State<'_, EncoderState>) -> Result<Ended, String> {
    let enc = enc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || enc.end(&id, cancel.unwrap_or(false))).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: u32, h: u32, i: u32) -> Vec<u8> {
        let mut v = vec![0u8; (w * h * 4) as usize];
        for (p, px) in v.chunks_mut(4).enumerate() {
            let x = p as u32 % w;
            px.copy_from_slice(&[((x + i * 3) % 256) as u8, (i * 2 % 256) as u8, 128, 255]);
        }
        v
    }

    fn probe_frames(file: &Path) -> u64 {
        let ffprobe = find_ffmpeg().unwrap().replace("ffmpeg", "ffprobe");
        let o = Command::new(ffprobe)
            .args(["-v", "error", "-count_frames", "-select_streams", "v:0", "-show_entries", "stream=nb_read_frames", "-of", "csv=p=0"])
            .arg(file)
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).trim().parse().unwrap_or(0)
    }

    #[test]
    fn validation() {
        let dir = tempfile::tempdir().unwrap();
        let enc = Encoder::new(dir.path().join("resume"));
        if find_ffmpeg().is_none() {
            return;
        }
        let f = dir.path().join("a.mp4");
        assert_eq!(enc.start(15.0, 16.0, 30.0, "mp4", &f, "").unwrap_err(), "Video size must be even and at most 8192 px.");
        assert_eq!(enc.start(17.0, 16.0, 30.0, "mp4", &f, "").unwrap_err(), "Video size must be even and at most 8192 px.");
        assert_eq!(enc.start(16.0, 16.0, 0.5, "mp4", &f, "").unwrap_err(), "Unsupported frame rate.");
        assert!(enc.start(16.0, 16.0, 30.0, "webm", &f, "").unwrap_err().starts_with("Unknown video format"));
        let s = enc.start(16.0, 16.0, 30.0, "mp4", &f, "").unwrap();
        assert_eq!(enc.add_frame(&s.id, &[0; 10]).unwrap_err(), "A frame of the wrong size was sent.");
        assert_eq!(enc.end(&s.id, false).unwrap_err(), "No frames were rendered.");
        assert_eq!(enc.end(&s.id, false).unwrap_err(), "That video export is no longer running.");
    }

    #[test]
    fn stems() {
        assert_eq!(export_stem("Jinx Star Guardian.mp4"), "Jinx-Star-Guardian");
        assert_eq!(export_stem(""), "video");
        assert_eq!(export_stem("a/b/c.MOV"), "c");
    }

    #[test]
    fn encode_all_formats_and_resume() {
        if find_ffmpeg().is_none() {
            eprintln!("ffmpeg not installed: skipped");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let enc = Encoder::new(dir.path().join("resume"));
        let (w, h) = (64, 48);
        for (fmt, name) in [("mp4", "a.mp4"), ("mov", "b.mov"), ("edit", "c.mov")] {
            let f = dir.path().join(name);
            let s = enc.start(w as f64, h as f64, 30.0, fmt, &f, "k").unwrap();
            assert_eq!(s.resume_from, 0);
            for i in 0..130 {
                enc.add_frame(&s.id, &frame(w, h, i)).unwrap();
            }
            let r = enc.end(&s.id, false).unwrap();
            assert_eq!(r, Ended::Done { path: f.to_string_lossy().into_owned(), frames: 130, resumed_from: 0 });
            assert!(f.metadata().unwrap().len() > 1000, "{fmt}");
            assert_eq!(probe_frames(&f), 130, "{fmt}");
        }

        // resume: 250 frames sent, the app goes away (stop_all), the same export again carries on from frame 240
        let f = dir.path().join("r.mp4");
        let s = enc.start(w as f64, h as f64, 30.0, "mp4", &f, "key1").unwrap();
        for i in 0..250 {
            enc.add_frame(&s.id, &frame(w, h, i)).unwrap();
        }
        enc.stop_all();
        assert_eq!(enc.add_frame(&s.id, &frame(w, h, 0)).unwrap_err(), "That video export is no longer running.");
        // another key starts over
        let s2 = enc.start(w as f64, h as f64, 30.0, "mp4", &f, "other").unwrap();
        assert_eq!(s2.resume_from, 0);
        enc.end(&s2.id, true).unwrap();
        // pieces of the first run are gone now (a different key wiped them); render 250 again and stop
        let s = enc.start(w as f64, h as f64, 30.0, "mp4", &f, "key1").unwrap();
        assert_eq!(s.resume_from, 0);
        for i in 0..250 {
            enc.add_frame(&s.id, &frame(w, h, i)).unwrap();
        }
        enc.stop_all();
        let s = enc.start(w as f64, h as f64, 30.0, "mp4", &f, "key1").unwrap();
        assert_eq!(s.resume_from, 240);
        for i in 240..300 {
            enc.add_frame(&s.id, &frame(w, h, i)).unwrap();
        }
        let r = enc.end(&s.id, false).unwrap();
        assert_eq!(r, Ended::Done { path: f.to_string_lossy().into_owned(), frames: 300, resumed_from: 240 });
        assert_eq!(probe_frames(&f), 300);
        assert!(!enc.root.join(hash_of(&lower(&f.to_string_lossy()))).exists());

        // cancel removes the pieces: nothing to resume afterwards
        let f = dir.path().join("x.mov");
        let s = enc.start(w as f64, h as f64, 24.0, "mov", &f, "kc").unwrap();
        for i in 0..125 {
            enc.add_frame(&s.id, &frame(w, h, i)).unwrap();
        }
        assert_eq!(enc.end(&s.id, true).unwrap(), Ended::Cancelled { cancelled: true });
        let s = enc.start(w as f64, h as f64, 24.0, "mov", &f, "kc").unwrap();
        assert_eq!(s.resume_from, 0);
        enc.end(&s.id, true).unwrap();
        assert!(!f.exists());
    }

    #[test]
    fn idle_jobs_are_stopped() {
        if find_ffmpeg().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let enc = Encoder::new(dir.path().join("resume"));
        let s = enc.start(32.0, 32.0, 30.0, "mp4", &dir.path().join("i.mp4"), "k").unwrap();
        enc.add_frame(&s.id, &frame(32, 32, 0)).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        enc.reap(10);
        assert_eq!(enc.running(), 0);
        assert!(enc.add_frame(&s.id, &frame(32, 32, 1)).is_err());
    }
}
