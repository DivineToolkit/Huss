//! Where the replay's XXMI comes from, and the sandbox folder the helper runs in.
//!
//! Huss does not ship XXMI. 3DMigoto, XXMI-Libs and the ZZMI package are GPLv3; Huss is MIT, and the helper only loads
//! the DLL at run time on the user's machine, from a separate process. So the files come from:
//! 1. the user's own XXMI install (the ZZMI folder the XXMI Launcher sets up: d3d11.dll, d3dcompiler_47.dll, d3dx.ini,
//!    Core\ZZMI), found in the usual places, or named by `HUSS_XXMI`;
//! 2. else the official releases, downloaded once at first use: XXMI-Libs-Package (d3d11.dll, d3dcompiler_47.dll) from
//!    SpectrumQT and ZZMI-Package (d3dx.ini, Core\ZZMI, ShaderFixes) from leotorrez, on GitHub.
//!
//! The user's install is only read: its files are copied into the sandbox (`<replay>\xxmi`), whose d3dx.ini is
//! changed to load into the helper, never into the game. Its Mods folder holds only the mod being opened.

use std::path::{Path, PathBuf};

const LIBS_REPO: &str = "SpectrumQT/XXMI-Libs-Package";
const ZZMI_REPO: &str = "leotorrez/ZZMI-Package";
/// The helper's file name in the sandbox (d3dx.ini's `target`).
pub const HELPER: &str = "huss-replay.exe";

/// A folder with everything the sandbox copies.
fn complete(d: &Path) -> bool {
    ["d3d11.dll", "d3dcompiler_47.dll", "d3dx.ini"].iter().all(|f| d.join(f).is_file()) && d.join("Core").join("ZZMI").join("main.ini").is_file()
}

/// The user's ZZMI folder, when XXMI is installed.
pub fn installed() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("HUSS_XXMI").map(PathBuf::from) {
        return complete(&p).then_some(p);
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    for v in ["APPDATA", "LOCALAPPDATA"] {
        if let Some(d) = std::env::var_os(v) {
            roots.push(PathBuf::from(&d).join("XXMI Launcher").join("ZZMI"));
        }
    }
    if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        // C:\Users\<me>\<any>\XXMI*\ZZMI and one level deeper (Tools\XXMI\ZZMI, Games\Mods\XXMI Launcher\ZZMI)
        let kids = |d: &Path| -> Vec<PathBuf> { std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect() };
        let xxmi = |p: &Path| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_lowercase().starts_with("xxmi"));
        for a in kids(&home) {
            if xxmi(&a) {
                roots.push(a.join("ZZMI"));
            }
            for b in kids(&a) {
                if xxmi(&b) {
                    roots.push(b.join("ZZMI"));
                }
            }
        }
    }
    roots.into_iter().find(|r| complete(r))
}

fn latest_asset(repo: &str, prefix: &str) -> Result<(String, String), String> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let mut res = ureq::get(&url).header("User-Agent", "Huss").call().map_err(|e| format!("{repo}: {e}"))?;
    let v: serde_json::Value = serde_json::from_reader(res.body_mut().as_reader()).map_err(|e| format!("{repo}: {e}"))?;
    let tag = v["tag_name"].as_str().unwrap_or("").to_string();
    v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["name"].as_str().is_some_and(|n| n.starts_with(prefix) && n.ends_with(".zip")))
        .and_then(|a| a["browser_download_url"].as_str().map(|u| (u.to_string(), tag.clone())))
        .ok_or_else(|| format!("{repo} {tag} has no {prefix}*.zip"))
}

/// The folder (under `root`) that holds `file`, found anywhere in an unpacked package.
fn holding(root: &Path, file: &str, depth: u32) -> Option<PathBuf> {
    if root.join(file).exists() {
        return Some(root.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    std::fs::read_dir(root).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).find_map(|p| holding(&p, file, depth - 1))
}

/// XXMI and ZZMI from their official releases, into `<replay>\xxmi-download\ZZMI` (once).
pub fn download(step: &dyn Fn(&str)) -> Result<PathBuf, String> {
    let base = super::table::replay_dir().join("xxmi-download");
    let out = base.join("ZZMI");
    if complete(&out) {
        return Ok(out);
    }
    let work = base.join("work");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let fetch = |repo: &str, prefix: &str, name: &str| -> Result<PathBuf, String> {
        let (url, tag) = latest_asset(repo, prefix)?;
        step(&format!("Getting {name} {tag} (once)"));
        let mut res = ureq::get(&url).header("User-Agent", "Huss").call().map_err(|e| format!("{name}: {e}"))?;
        let bytes = res.body_mut().with_config().limit(256 << 20).read_to_vec().map_err(|e| format!("{name}: {e}"))?;
        let zip = work.join(format!("{prefix}.zip"));
        std::fs::write(&zip, bytes).map_err(|e| format!("{}: {e}", zip.display()))?;
        let dir = work.join(prefix.trim_end_matches('-'));
        crate::zip::extract_all(&zip, &dir).map_err(|e| format!("Could not unpack {name}: {e}"))?;
        Ok(dir)
    };
    let zzmi = fetch(ZZMI_REPO, "ZZMI-PACKAGE-", "ZZMI")?;
    let libs = fetch(LIBS_REPO, "XXMI-PACKAGE-", "XXMI")?;
    let ini_dir = holding(&zzmi, "d3dx.ini", 3).ok_or("The ZZMI package has no d3dx.ini")?;
    let dll_dir = holding(&libs, "d3d11.dll", 3).ok_or("The XXMI package has no d3d11.dll")?;
    let _ = std::fs::remove_dir_all(&out);
    copy_tree(&ini_dir, &out)?;
    for f in ["d3d11.dll", "d3dcompiler_47.dll"] {
        std::fs::copy(dll_dir.join(f), out.join(f)).map_err(|e| format!("{f}: {e}"))?;
    }
    let _ = std::fs::remove_dir_all(&work);
    if !complete(&out) {
        return Err("The downloaded XXMI is missing files".into());
    }
    Ok(out)
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for e in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?.flatten() {
        let p = e.path();
        let name = e.file_name();
        // what the install wrote while running, and the user's own mods, stay behind
        let n = name.to_string_lossy().to_lowercase();
        if matches!(n.as_str(), "mods" | "shadercache" | "frameanalysisdeduped" | "d3dx_user.ini" | "d3d11_log.txt" | "com_log.txt") || n.starts_with("frameanalysis") {
            continue;
        }
        if p.is_dir() {
            copy_tree(&p, &to.join(&name))?;
        } else {
            std::fs::copy(&p, to.join(&name)).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    Ok(())
}

/// d3dx.ini for the helper: loads into it (not the game), hunting off as in the game (with it on, 3DMigoto takes the
/// numpad keys mods use for toggles to step through and skip shaders; its reload keys work either way), no
/// foreground check (its window is never shown), a log; and in [Include] one `exclude_recursive` per name in
/// `exclude`. Everything else stays as the user's XXMI has it.
pub fn sandbox_ini(text: &str, exclude: &[String]) -> String {
    let mut out = String::with_capacity(text.len() + 256);
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_lowercase();
            out += raw;
            out.push('\n');
            if section == "include" {
                for x in exclude {
                    out += &format!("exclude_recursive = {x}\n");
                }
            }
            continue;
        }
        let key = line.split_once('=').map(|(k, _)| k.trim().to_lowercase());
        let set = match (section.as_str(), key.as_deref()) {
            ("loader", Some("target")) => Some(format!("target = {HELPER}")),
            ("hunting", Some("hunting")) => Some("hunting = 0".into()),
            ("system", Some("check_foreground_window")) | (_, Some("check_foreground_window")) => Some("check_foreground_window = 0".into()),
            (_, Some("log_level")) => Some("log_level = info".into()),
            // the helper loads d3d11.dll itself; hooking would be for injected loading
            (_, Some("hook")) if !line.starts_with(';') => Some(format!(";{line}")),
            _ => None,
        };
        match set {
            Some(s) if !line.starts_with(';') => out += &s,
            _ => out += raw,
        }
        out.push('\n');
    }
    out
}

/// The sandbox, set up (once per XXMI and helper build): returns its folder.
pub fn sandbox(helper_exe: &Path, step: &dyn Fn(&str)) -> Result<PathBuf, String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let src = match installed() {
        Some(p) => p,
        None => download(step)?,
    };
    let dir = super::table::replay_dir().join("xxmi");
    let stamp_of = |p: &Path| std::fs::metadata(p).map(|m| format!("{}:{:?}", m.len(), m.modified().ok())).unwrap_or_default();
    let stamp = format!("{}\n{}\n{}\n{}", src.display(), stamp_of(&src.join("d3d11.dll")), stamp_of(&src.join("d3dx.ini")), stamp_of(helper_exe));
    let stamp_file = dir.join("huss-sandbox.txt");
    if std::fs::read_to_string(&stamp_file).is_ok_and(|s| s == stamp) && dir.join(HELPER).is_file() {
        return Ok(dir);
    }
    step("Setting up XXMI for the mod preview (once)");
    super::note(&format!("setting up the sandbox from {}", src.display()));
    // a helper running from the old sandbox holds its files
    super::helper::stop();
    // a helper left running from before holds its files
    let _ = std::fs::remove_dir_all(dir.join("Core"));
    let _ = std::fs::remove_dir_all(dir.join("ShaderFixes"));
    copy_tree(&src, &dir)?;
    let ini = std::fs::read_to_string(src.join("d3dx.ini")).map_err(|e| format!("d3dx.ini: {e}"))?;
    std::fs::write(dir.join("d3dx.base.ini"), &ini).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("d3dx.ini"), sandbox_ini(&ini, &[])).map_err(|e| e.to_string())?;
    std::fs::copy(helper_exe, dir.join(HELPER)).map_err(|e| format!("{}: {e}", helper_exe.display()))?;
    std::fs::create_dir_all(dir.join("Mods")).map_err(|e| e.to_string())?;
    std::fs::write(&stamp_file, stamp).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Points the sandbox's Mods\huss at `mod_dir` (a junction, no copying) and leaves out `exclude` (file or folder names).
pub fn install_mod(sandbox: &Path, mod_dir: &Path, exclude: &[String]) -> Result<(), String> {
    let link = sandbox.join("Mods").join("huss");
    clear_link(&link)?;
    junction(&link, mod_dir)?;
    let base = std::fs::read_to_string(sandbox.join("d3dx.base.ini")).map_err(|e| format!("d3dx.base.ini: {e}"))?;
    std::fs::write(sandbox.join("d3dx.ini"), sandbox_ini(&base, exclude)).map_err(|e| e.to_string())
}

/// Links the shared libraries `libs` (folders of the player's own XXMI Mods) into the sandbox's Mods as
/// `huss-lib-<n>`, and takes away the ones linked for the mod before.
pub fn link_libs(sandbox: &Path, libs: &[PathBuf]) -> Result<(), String> {
    let mods = sandbox.join("Mods");
    for e in std::fs::read_dir(&mods).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with("huss-lib-") {
            clear_link(&e.path())?;
        }
    }
    for (n, lib) in libs.iter().enumerate() {
        junction(&mods.join(format!("huss-lib-{n}")), lib)?;
    }
    Ok(())
}

fn junction(link: &Path, target: &Path) -> Result<(), String> {
    // cmd wants backslashes
    let win = |p: &Path| p.to_string_lossy().replace('/', "\\");
    let st = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(win(link))
        .arg(win(target))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags_no_window()
        .status()
        .map_err(|e| format!("mklink: {e}"))?;
    if !st.success() {
        return Err(format!("could not link {} into the sandbox", target.display()));
    }
    Ok(())
}

/// Empties the sandbox's Mods\huss: a junction is removed as a link, a view (`install_view`) as its own folders,
/// links and copies, never touching what they point at.
fn clear_link(link: &Path) -> Result<(), String> {
    let Ok(m) = std::fs::symlink_metadata(link) else { return Ok(()) };
    #[cfg(windows)]
    let reparse = {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let reparse = m.file_type().is_symlink();
    if reparse {
        std::fs::remove_dir(link).map_err(|e| format!("{}: {e}", link.display()))
    } else {
        // std's remove_dir_all does not go into junctions: it removes them as links
        std::fs::remove_dir_all(link).map_err(|e| format!("{}: {e}", link.display()))
    }
}

/// Points the sandbox's Mods\huss at `mod_dir` with the inis `hide` (paths under it, `/`) left out, when names
/// cannot leave them out (`exclude_recursive` matches names, and a pack can repeat its folder and file names): the
/// folders that hold a hidden ini are made anew, every other folder linked (a junction), every other file of theirs
/// linked (a hard link) or, on another drive, copied.
pub fn install_view(sandbox: &Path, mod_dir: &Path, hide: &[String]) -> Result<(), String> {
    let link = sandbox.join("Mods").join("huss");
    clear_link(&link)?;
    let low = |s: &str| s.replace('\\', "/").to_lowercase();
    let hidden: std::collections::HashSet<String> = hide.iter().map(|h| low(h)).collect();
    // every folder above a hidden ini ("" the mod's own)
    let mut dirty: std::collections::HashSet<String> = std::collections::HashSet::new();
    for h in &hidden {
        let mut d = h.as_str();
        while let Some((parent, _)) = d.rsplit_once('/') {
            dirty.insert(parent.to_string());
            d = parent;
        }
        dirty.insert(String::new());
    }
    fn mirror(src: &Path, dst: &Path, rel: &str, hidden: &std::collections::HashSet<String>, dirty: &std::collections::HashSet<String>) -> Result<(), String> {
        std::fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        for e in std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let r_low = r.to_lowercase();
            let (from, to) = (e.path(), dst.join(&name));
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if dirty.contains(&r_low) {
                    mirror(&from, &to, &r, hidden, dirty)?;
                } else {
                    junction(&to, &from)?;
                }
            } else if !hidden.contains(&r_low) && std::fs::hard_link(&from, &to).is_err() {
                std::fs::copy(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
            }
        }
        Ok(())
    }
    mirror(mod_dir, &link, "", &hidden, &dirty)?;
    let base = std::fs::read_to_string(sandbox.join("d3dx.base.ini")).map_err(|e| format!("d3dx.base.ini: {e}"))?;
    std::fs::write(sandbox.join("d3dx.ini"), sandbox_ini(&base, &[])).map_err(|e| e.to_string())
}

trait NoWindow {
    fn creation_flags_no_window(&mut self) -> &mut Self;
}

impl NoWindow for std::process::Command {
    fn creation_flags_no_window(&mut self) -> &mut Self {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            self.creation_flags(0x0800_0000)
        }
        #[cfg(not(windows))]
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_view_leaves_out_inis_whose_names_repeat() {
        let t = std::env::temp_dir().join(format!("huss-view-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (m, sb) = (t.join("mod"), t.join("sandbox"));
        for (f, b) in [("Pack/Mic/Robin.ini", "a"), ("Pack/Other/Mic/Robin.ini", "b"), ("Pack/Other/Mic/Mic.buf", "c"), ("Pack/Other/Other/Robin.ini", "d")] {
            std::fs::create_dir_all(m.join(f).parent().unwrap()).unwrap();
            std::fs::write(m.join(f), b).unwrap();
        }
        std::fs::create_dir_all(sb.join("Mods")).unwrap();
        std::fs::write(sb.join("d3dx.base.ini"), "[Include]\n").unwrap();
        install_view(&sb, &m, &["Pack/Other/Mic/Robin.ini".to_string()]).unwrap();
        let v = sb.join("Mods").join("huss");
        assert_eq!(std::fs::read_to_string(v.join("Pack/Mic/Robin.ini")).unwrap(), "a");
        assert!(!v.join("Pack/Other/Mic/Robin.ini").exists());
        assert_eq!(std::fs::read_to_string(v.join("Pack/Other/Mic/Mic.buf")).unwrap(), "c");
        assert_eq!(std::fs::read_to_string(v.join("Pack/Other/Other/Robin.ini")).unwrap(), "d");
        // made again over the last view, and taken down, the mod's own files stay
        install_view(&sb, &m, &["Pack/Mic/Robin.ini".to_string()]).unwrap();
        assert!(!v.join("Pack/Mic/Robin.ini").exists() && v.join("Pack/Other/Mic/Robin.ini").exists());
        install_mod(&sb, &m, &[]).unwrap();
        clear_link(&v).unwrap();
        assert!(m.join("Pack/Mic/Robin.ini").exists() && m.join("Pack/Other/Mic/Robin.ini").exists() && m.join("Pack/Other/Mic/Mic.buf").exists());
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn sandbox_ini_targets_the_helper() {
        let base = "[Loader]\ntarget = ZenlessZoneZero.exe\nloader = XXMI Launcher.exe\n[Include]\ninclude = Core\\ZZMI\\main.ini\ninclude_recursive = Mods\n\
                    [Hunting]\nhunting = 1\n[System]\n;hook=recommended\nhook = except_set_rasterizer_state\ncheck_foreground_window = 1\n[Logging]\nlog_level = disabled\n";
        let s = sandbox_ini(base, &["Other.ini".into()]);
        assert!(s.contains("target = huss-replay.exe\n"));
        assert!(s.contains("hunting = 0\n") && s.contains("check_foreground_window = 0\n") && s.contains("log_level = info\n"));
        assert!(s.contains(";hook = except_set_rasterizer_state\n") && s.contains(";hook=recommended\n"));
        assert!(s.contains("[Include]\nexclude_recursive = Other.ini\ninclude = Core"));
    }
}
