//! Saving pictures and picking places (main.js save-png, pick-export-folder, write-png, pick-save, show-file,
//! ae-pick-clip).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder};

use crate::procs;

/// What this session remembers: the last folder something was saved in, and the one folder write_png may use.
#[derive(Default)]
pub struct Session {
    pub last_save_dir: Mutex<Option<PathBuf>>,
    pub export_dir: Mutex<Option<PathBuf>>,
}

/// `[^a-z0-9._-]+` (case-insensitive) → "-".
pub fn dashes(s: &str) -> String {
    let mut out = String::new();
    let mut run = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
            run = false;
        } else if !run {
            out.push('-');
            run = true;
        }
    }
    out
}

/// write-png's file stem: basename, dashes, without ".png", "shot" when empty.
pub fn png_stem(name: &str) -> String {
    let name = if name.is_empty() { "shot.png" } else { name };
    let base = Path::new(name).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut s = dashes(&base);
    for ext in [".png", ".jpg", ".jpeg", ".webp"] {
        if s.to_lowercase().ends_with(ext) {
            s.truncate(s.len() - ext.len());
            break;
        }
    }
    if s.is_empty() { "shot".into() } else { s }
}

fn basename(name: &str) -> String {
    Path::new(name).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn dialog<R: Runtime>(app: &AppHandle<R>, title: &str) -> FileDialogBuilder<R> {
    let d = app.dialog().file().set_title(title);
    match app.get_webview_window("main") {
        Some(w) => d.set_parent(&w),
        None => d,
    }
}

pub fn pictures<R: Runtime>(app: &AppHandle<R>) -> PathBuf {
    app.path().picture_dir().unwrap_or_else(|_| std::env::temp_dir())
}

pub fn videos<R: Runtime>(app: &AppHandle<R>) -> PathBuf {
    app.path().video_dir().unwrap_or_else(|_| std::env::temp_dir())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())
}

/// SKINSHOT_SAVE_DIR in test mode (SKINSHOT_TEST=1): save_png and pick_export_folder use it without a dialog.
fn test_save_dir() -> Option<PathBuf> {
    if !crate::paths::test_mode() {
        return None;
    }
    std::env::var("SKINSHOT_SAVE_DIR").ok().filter(|d| !d.is_empty()).map(PathBuf::from).filter(|d| d.is_dir())
}

/// Save dialog for a PNG (default: last folder or Pictures). Raw body = PNG bytes, header `x-name`.
/// → the saved path, or null when cancelled.
#[tauri::command]
pub async fn save_png(request: tauri::ipc::Request<'_>, app: AppHandle, session: tauri::State<'_, Session>) -> Result<Option<String>, String> {
    let name = procs::arg(&request, "name").filter(|n| !n.is_empty()).unwrap_or_else(|| "export.png".into());
    let dir = session.last_save_dir.lock().unwrap().clone().unwrap_or_else(|| pictures(&app));
    // header `x-ext`: png (default), jpg or webp
    let (ext, label) = match procs::arg(&request, "ext").as_deref() { Some("jpg") => ("jpg", "JPEG image"), Some("webp") => ("webp", "WebP image"), _ => ("png", "PNG image") };
    let d = dialog(&app, "Save picture").set_directory(&dir).set_file_name(basename(&name)).add_filter(label, &[ext]);
    // automated checks only (SKINSHOT_TEST=1 + SKINSHOT_SAVE_DIR): no dialog, the file goes into that folder
    let test_file = test_save_dir().map(|d| crate::encoder::unique(&d, &png_stem(&name), &format!(".{ext}")));
    let picked = match test_file {
        Some(f) => Some(f),
        None => blocking(move || d.blocking_save_file()).await?.and_then(|p| p.into_path().ok()),
    };
    let Some(file) = picked else {
        return Ok(None);
    };
    std::fs::write(&file, procs::body_bytes(&request)).map_err(|e| e.to_string())?;
    *session.last_save_dir.lock().unwrap() = file.parent().map(Path::to_path_buf);
    Ok(Some(file.to_string_lossy().into_owned()))
}

/// Folder dialog for several shots; only the folder picked here can be written to by write_png. → path | null
#[tauri::command]
pub async fn pick_export_folder(app: AppHandle, session: tauri::State<'_, Session>) -> Result<Option<String>, String> {
    let dir = session.last_save_dir.lock().unwrap().clone().unwrap_or_else(|| pictures(&app));
    let d = dialog(&app, "Choose a folder for the shots").set_directory(&dir);
    let picked = match test_save_dir() {
        Some(f) => Some(f),
        None => blocking(move || d.blocking_pick_folder()).await?.and_then(|p| p.into_path().ok()),
    };
    let Some(folder) = picked else {
        return Ok(None);
    };
    *session.export_dir.lock().unwrap() = Some(folder.clone());
    *session.last_save_dir.lock().unwrap() = Some(folder.clone());
    Ok(Some(folder.to_string_lossy().into_owned()))
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| std::path::absolute(p).map(|p| p.to_string_lossy().trim_end_matches(['\\', '/']).to_string()).unwrap_or_default();
    norm(a) == norm(b)
}

/// Writes a PNG into the chosen export folder, never overwriting (name-2.png, name-3.png…).
pub fn write_unique_png(export_dir: Option<&Path>, dir: &str, name: &str, data: &[u8]) -> Result<PathBuf, String> {
    let Some(ex) = export_dir.filter(|ex| same_dir(Path::new(dir), ex)) else {
        return Err("Choose the folder first.".into());
    };
    let file = crate::encoder::unique(ex, &png_stem(name), ".png");
    std::fs::write(&file, data).map_err(|e| e.to_string())?;
    Ok(file)
}

/// Raw body = PNG bytes, headers `x-dir` (must be the folder from pick_export_folder) and `x-name`. → the path
#[tauri::command]
pub async fn write_png(request: tauri::ipc::Request<'_>, session: tauri::State<'_, Session>) -> Result<String, String> {
    let dir = procs::arg(&request, "dir").unwrap_or_default();
    let name = procs::arg(&request, "name").unwrap_or_default();
    let ex = session.export_dir.lock().unwrap().clone();
    write_unique_png(ex.as_deref(), &dir, &name, &procs::body_bytes(&request)).map(|p| p.to_string_lossy().into_owned())
}

/// Save dialog for a video; only the place is chosen (the encoder writes it). ext "mov", "gif" or anything else = mp4.
#[tauri::command]
pub async fn pick_save(name: Option<String>, ext: Option<String>, app: AppHandle, session: tauri::State<'_, Session>) -> Result<Option<String>, String> {
    let ext = match ext.as_deref() { Some("mov") => "mov", Some("gif") => "gif", _ => "mp4" };
    let name = name.filter(|n| !n.is_empty()).unwrap_or_else(|| format!("video.{ext}"));
    let dir = session.last_save_dir.lock().unwrap().clone().unwrap_or_else(|| videos(&app));
    let d = dialog(&app, "Save video")
        .set_directory(&dir)
        .set_file_name(basename(&name))
        .add_filter(match ext { "mov" => "QuickTime video", "gif" => "GIF animation", _ => "MP4 video" }, &[ext]);
    let Some(file) = blocking(move || d.blocking_save_file()).await?.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    *session.last_save_dir.lock().unwrap() = file.parent().map(Path::to_path_buf);
    Ok(Some(file.to_string_lossy().into_owned()))
}

/// Shows the file selected in Explorer (only when it exists).
#[tauri::command]
pub fn show_file(path: String) {
    if Path::new(&path).exists() {
        let _ = tauri_plugin_opener::reveal_item_in_dir(&path);
    }
}

/// The gameplay recording for a Deadlock video (its path goes into skinshot.json; the file is not copied).
#[tauri::command]
pub async fn pick_clip(app: AppHandle) -> Result<Option<String>, String> {
    let d = dialog(&app, "Choose the gameplay recording").set_directory(videos(&app)).add_filter("Videos", &["mp4", "mov", "mkv", "avi"]);
    Ok(blocking(move || d.blocking_pick_file()).await?.and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems() {
        assert_eq!(png_stem("Jinx — Star Guardian.png"), "Jinx-Star-Guardian");
        assert_eq!(png_stem(""), "shot");
        assert_eq!(png_stem("..\\..\\evil.PNG"), "evil");
        assert_eq!(png_stem("?.png"), "-");
    }

    #[test]
    fn never_overwrites() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        assert_eq!(write_unique_png(None, &d.to_string_lossy(), "a.png", b"x").unwrap_err(), "Choose the folder first.");
        let other = d.join("other");
        assert!(write_unique_png(Some(&other), &d.to_string_lossy(), "a.png", b"x").is_err());
        let a = write_unique_png(Some(d), &format!("{}\\", d.to_string_lossy()), "a b.png", b"1").unwrap();
        let b = write_unique_png(Some(d), &d.to_string_lossy(), "a b.png", b"2").unwrap();
        let c = write_unique_png(Some(d), &d.to_string_lossy(), "a b", b"3").unwrap();
        assert_eq!(a.file_name().unwrap(), "a-b.png");
        assert_eq!(b.file_name().unwrap(), "a-b-2.png");
        assert_eq!(c.file_name().unwrap(), "a-b-3.png");
        assert_eq!(std::fs::read(&a).unwrap(), b"1");
    }
}
