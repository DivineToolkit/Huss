//! Where things live on this PC (localpaths.js plus the folders 1.2.7 used).
//!
//! The folders keep their "SkinShot Studio" names so caches, resume pieces and paths.json from 1.2.7 are reused.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const HOME_NAME: &str = "SkinShot Studio";

/// Automated checks (SKINSHOT_TEST=1): a scratch profile and Footages folder, After Effects is never called.
pub fn test_mode() -> bool {
    std::env::var("SKINSHOT_TEST").as_deref() == Ok("1")
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn home_dir() -> PathBuf {
    env_dir("USERPROFILE").or_else(|| env_dir("HOME")).unwrap_or_else(std::env::temp_dir)
}

/// %APPDATA%\SkinShot Studio (Electron's userData in 1.2.7): paths.json, crash.log, deadlock-live.json, settings.
pub fn roaming() -> PathBuf {
    if test_mode() {
        return std::env::temp_dir().join("skinshot-test-profile");
    }
    env_dir("APPDATA").unwrap_or_else(|| home_dir().join("AppData").join("Roaming")).join(HOME_NAME)
}

/// %LOCALAPPDATA%\SkinShot Studio: resume pieces, thumbnail and Deadlock caches, tools. Falls back to the temp folder
/// like encoder.js does.
pub fn local() -> PathBuf {
    env_dir("LOCALAPPDATA").unwrap_or_else(std::env::temp_dir).join(HOME_NAME)
}

/// %TEMP%\SkinShot Studio: copies of the After Effects loader.
pub fn temp() -> PathBuf {
    std::env::temp_dir().join(HOME_NAME)
}

/// The paths.json file that names the templates folder, e.g. { "templates": "D:\\Work\\Templates" }.
pub fn paths_file() -> PathBuf {
    // paths.json is read from the real profile even in test mode, as localpaths.js does
    env_dir("APPDATA").unwrap_or_else(|| home_dir().join("AppData").join("Roaming")).join(HOME_NAME).join("paths.json")
}

/// Where the frontend's settings are kept (one JSON file per key).
pub fn settings_dir() -> PathBuf {
    roaming().join("settings")
}

pub fn crash_log() -> PathBuf {
    roaming().join("crash.log")
}

pub fn resume_root() -> PathBuf {
    local().join("resume")
}

/// Fallback folder for a video or picture written without a place picked (server.js EXPORT_DIR).
pub fn export_dir() -> PathBuf {
    env_dir("SKINSHOT_EXPORT_DIR").unwrap_or_else(|| local().join("exports"))
}

/// The templates root: SKINSHOT_TEMPLATES, then paths.json's "templates", then %APPDATA%\SkinShot Studio\Templates.
pub fn templates() -> PathBuf {
    let saved = std::fs::read_to_string(paths_file()).ok();
    let home = paths_file().parent().map(Path::to_path_buf).unwrap_or_default();
    templates_from(std::env::var("SKINSHOT_TEMPLATES").ok(), saved.as_deref(), &home)
}

/// templates() with its inputs given (for tests).
pub fn templates_from(env: Option<String>, paths_json: Option<&str>, home: &Path) -> PathBuf {
    if let Some(e) = env.filter(|e| !e.is_empty()) {
        return PathBuf::from(e);
    }
    if let Some(t) = paths_json
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s.trim_start_matches('\u{feff}')).ok())
        .and_then(|v| v.get("templates").and_then(|t| t.as_str()).map(str::to_owned))
        .filter(|t| !t.is_empty())
    {
        return PathBuf::from(t);
    }
    home.join("Templates")
}

/// Saves the templates root into paths.json (keeps any other keys there), the file 1.2.7 used too.
pub fn set_templates(root: &Path) -> std::io::Result<()> {
    let file = paths_file();
    let mut v = std::fs::read_to_string(&file)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s.trim_start_matches('\u{feff}')).ok())
        .filter(|v| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}));
    v["templates"] = serde_json::Value::String(root.to_string_lossy().into_owned());
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&v).unwrap_or_default())?;
    std::fs::rename(&tmp, &file)
}

/// The templates root a picked folder stands for: the folder itself, or its parent when the user picked one of the
/// template folders (Spotlight Template / Deadlock Template). None when neither project is there.
pub fn templates_root_of(picked: &Path) -> Option<PathBuf> {
    let has = |r: &Path| ae_league(r).project.exists() || ae_deadlock(r).project.exists();
    if has(picked) {
        return Some(picked.to_path_buf());
    }
    picked.parent().filter(|p| has(p)).map(Path::to_path_buf)
}

/// An After Effects template: its Footages folder, its project and the script that loads a skin into it.
#[derive(Clone, Debug)]
pub struct AeTemplate {
    pub footages: PathBuf,
    pub project: PathBuf,
    /// League: TEMPLATES\Tools\Ability Bar\Ability Bar.jsx. Deadlock: the app's own ae\Deadlock Loader.jsx.
    pub script: PathBuf,
}

pub fn ae_league(templates: &Path) -> AeTemplate {
    let mut t = AeTemplate {
        footages: templates.join("Spotlight Template").join("Footages"),
        project: templates.join("Spotlight Template").join("Spotlight Template.aep"),
        script: templates.join("Tools").join("Ability Bar").join("Ability Bar.jsx"),
    };
    if test_mode() {
        t.footages = test_footages();
    }
    t
}

pub fn ae_deadlock(templates: &Path) -> AeTemplate {
    let mut t = AeTemplate {
        footages: templates.join("Deadlock Template").join("Footages"),
        project: templates.join("Deadlock Template").join("Deadlock Source.aep"),
        script: deadlock_loader(),
    };
    if test_mode() {
        t.footages = test_footages();
    }
    t
}

pub fn ae_template(game: &str) -> AeTemplate {
    let root = templates();
    if game == "deadlock" { ae_deadlock(&root) } else { ae_league(&root) }
}

fn test_footages() -> PathBuf {
    env_dir("SKINSHOT_AE_FOOTAGES").unwrap_or_else(|| std::env::temp_dir().join("skinshot-test-footages"))
}

static LOADER: OnceLock<PathBuf> = OnceLock::new();

/// `\\?\D:\x` as `D:\x`: Tauri's resource folder comes in that form, which to After Effects' `new File(...)` is not a drive path.
pub fn plain(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(share) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{share}"));
    }
    s.strip_prefix(r"\\?\").map(PathBuf::from).unwrap_or_else(|| p.to_path_buf())
}

/// Called once at startup with the bundled resource's path.
pub fn set_deadlock_loader(p: PathBuf) {
    let _ = LOADER.set(plain(&p));
}

/// ae\Deadlock Loader.jsx: the bundled resource; the repo copy in dev builds and tests.
pub fn deadlock_loader() -> PathBuf {
    let bundled = LOADER.get().cloned();
    if cfg!(any(debug_assertions, test)) && !bundled.as_ref().is_some_and(|p| p.exists()) {
        return Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("ae").join("Deadlock Loader.jsx");
    }
    // an installed copy never looks at the PC it was built on: a missing file is reported by its real place
    bundled.unwrap_or_else(|| PathBuf::from("ae").join("Deadlock Loader.jsx"))
}

/// A skin's folder name: `\/:*?"<>|` become spaces, whitespace collapses, at most 80 characters (UTF-16 units, as JS).
pub fn safe_name(s: &str) -> String {
    let mut out = String::new();
    let mut last_space = false;
    for c in s.chars() {
        let c = if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_whitespace() { ' ' } else { c };
        if c == ' ' {
            if !last_space {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(c);
            last_space = false;
        }
    }
    let t = out.trim();
    // String.slice(0, 80) counts UTF-16 units
    let mut n = 0;
    let mut end = t.len();
    for (i, c) in t.char_indices() {
        if n + c.len_utf16() > 80 {
            end = i;
            break;
        }
        n += c.len_utf16();
    }
    t[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_root_from_pick() {
        let d = std::env::temp_dir().join(format!("huss-tpl-{}", std::process::id()));
        let spot = d.join("Spotlight Template");
        std::fs::create_dir_all(&spot).unwrap();
        std::fs::write(spot.join("Spotlight Template.aep"), b"x").unwrap();
        assert_eq!(templates_root_of(&d), Some(d.clone()));
        assert_eq!(templates_root_of(&spot), Some(d.clone()));
        assert_eq!(templates_root_of(&d.join("Tools")), Some(d.clone())); // any folder inside the root
        assert_eq!(templates_root_of(&std::env::temp_dir()), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn templates_order() {
        let home = Path::new("C:/Users/x/AppData/Roaming/SkinShot Studio");
        assert_eq!(templates_from(Some("E:/T".into()), Some(r#"{"templates":"D:/W"}"#), home), PathBuf::from("E:/T"));
        assert_eq!(templates_from(None, Some(r#"{"templates":"D:/W"}"#), home), PathBuf::from("D:/W"));
        assert_eq!(templates_from(Some(String::new()), Some("not json"), home), home.join("Templates"));
        assert_eq!(templates_from(None, None, home), home.join("Templates"));
    }

    #[test]
    fn plain_paths() {
        assert_eq!(plain(Path::new(r"\\?\D:\Huss\ae\Deadlock Loader.jsx")), PathBuf::from(r"D:\Huss\ae\Deadlock Loader.jsx"));
        assert_eq!(plain(Path::new(r"\\?\UNC\pc\share\ae")), PathBuf::from(r"\\pc\share\ae"));
        assert_eq!(plain(Path::new(r"D:\Huss")), PathBuf::from(r"D:\Huss"));
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_name("  Star Guardian: Jinx / v2?  "), "Star Guardian Jinx v2");
        assert_eq!(safe_name("a\t\tb"), "a b");
        assert_eq!(safe_name(&"x".repeat(100)).len(), 80);
        assert_eq!(safe_name("***"), "");
    }

    #[test]
    fn this_pc_templates() {
        // the real paths.json on this PC, when present, names a folder that has the Spotlight template
        if std::env::var("SKINSHOT_TEMPLATES").is_ok() || !paths_file().exists() {
            return;
        }
        let t = templates();
        assert!(t.join("Spotlight Template").exists(), "{t:?}");
    }
}
