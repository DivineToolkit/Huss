//! Where a mod's files come from: a folder on disk or a .zip, read the same way (nothing is unpacked). A .rar or
//! .7z (a quarter of the mods out there) is unpacked once into the cache by Windows' own tar, then read as a folder.
//! Paths inside are relative, with `/`, and are matched without regard to case (the game's loader is on Windows).

use crate::zip;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

/// Folders this deep below the root are not looked into, and no more than this many files are listed:
/// a folder dropped by mistake (a whole drive) stays quick to turn down.
const MAX_DEPTH: usize = 6;
const MAX_FILES: usize = 20_000;

enum Kind {
    Dir(PathBuf),
    Zip(PathBuf, HashMap<String, zip::Entry>),
}

pub struct Source {
    kind: Kind,
    /// Every file, relative, with `/`.
    files: Vec<String>,
    /// Lower-case path -> the path as listed.
    by_lower: HashMap<String, usize>,
}

impl Source {
    /// A folder, or a .zip, .rar or .7z file. One that holds no ini but an archive (a mod zipped once more, with a
    /// readme beside it) is the archive inside.
    pub fn open(path: &Path) -> io::Result<Source> {
        let mut src = Source::open_one(path)?;
        for _ in 0..3 {
            let has = |end: &str| src.files.iter().any(|f| f.to_lowercase().ends_with(end));
            if has(".ini") || (has("-vb0=") && has(".txt")) {
                break;
            }
            let packed = |f: &&String| {
                let l = f.to_lowercase();
                l.ends_with(".zip") || l.ends_with(".rar") || l.ends_with(".7z")
            };
            // the biggest one (the mod, not a bonus)
            let Some(inner) = src.files.iter().filter(packed).max_by_key(|f| src.size(f)).cloned() else { break };
            let path = match &src.kind {
                Kind::Dir(root) => root.join(&inner),
                Kind::Zip(..) => src.cached_copy(&inner)?,
            };
            match Source::open_one(&path) {
                Ok(s) => src = s,
                Err(_) => break,
            }
        }
        Ok(src)
    }

    /// A file's size in bytes (0 when unknown).
    fn size(&self, rel: &str) -> u64 {
        match &self.kind {
            Kind::Dir(root) => std::fs::metadata(root.join(rel)).map(|m| m.len()).unwrap_or(0),
            Kind::Zip(_, map) => map.get(rel).map_or(0, |e| e.usize),
        }
    }

    /// A file of a zip copied into the cache (once), keeping its name's extension.
    fn cached_copy(&self, rel: &str) -> io::Result<PathBuf> {
        let Kind::Zip(path, map) = &self.kind else { return Err(io::Error::other("not a zip")) };
        let e = &map[rel];
        let key = format!("{}|{}|{rel}|{}", path.to_string_lossy().to_lowercase(), std::fs::metadata(path)?.len(), e.usize);
        let mut h: u64 = 0xcbf29ce484222325;
        for c in key.bytes() {
            h = (h ^ c as u64).wrapping_mul(0x100000001b3);
        }
        let ext = rel.rsplit_once('.').map_or("zip", |(_, x)| x).to_lowercase();
        let dir = crate::library::cache_dir().join("unpacked");
        std::fs::create_dir_all(&dir)?;
        let out = dir.join(format!("{h:016x}.{ext}"));
        if std::fs::metadata(&out).map(|m| m.len()).ok() != Some(e.usize) {
            let part = out.with_extension("part");
            std::fs::write(&part, zip::read(path, e)?)?;
            std::fs::rename(&part, &out)?;
        }
        Ok(out)
    }

    fn open_one(path: &Path) -> io::Result<Source> {
        let unpacked;
        let path = if is_packed(path) {
            unpacked = unpack(path)?;
            unpacked.as_path()
        } else {
            path
        };
        let (kind, files) = if path.is_dir() {
            let mut files = Vec::new();
            walk(path, path, 0, &mut files);
            (Kind::Dir(path.to_path_buf()), files)
        } else {
            let entries = zip::list(path)?;
            let files: Vec<String> = entries.iter().filter(|e| !e.name.ends_with('/')).map(|e| e.name.trim_start_matches('/').to_string()).collect();
            let map = entries.into_iter().filter(|e| !e.name.ends_with('/')).map(|e| (e.name.trim_start_matches('/').to_string(), e)).collect();
            (Kind::Zip(path.to_path_buf(), map), files)
        };
        let by_lower = files.iter().enumerate().map(|(i, f)| (f.to_lowercase(), i)).collect();
        Ok(Source { kind, files, by_lower })
    }

    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// The listed path for `rel` (any case, `\` or `/`), with `.` and `..` worked out.
    pub fn find(&self, rel: &str) -> Option<&str> {
        let norm = normalize(rel)?;
        self.by_lower.get(&norm.to_lowercase()).map(|&i| self.files[i].as_str())
    }

    /// The bytes of a listed file.
    pub fn read(&self, rel: &str) -> io::Result<Vec<u8>> {
        let listed = self.find(rel).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{rel} is not in the mod")))?;
        match &self.kind {
            Kind::Dir(root) => std::fs::read(root.join(listed)),
            Kind::Zip(path, map) => zip::read(path, &map[listed]),
        }
    }
}

/// `a/./b/../c` -> `a/c`; None when it climbs out of the root.
pub fn normalize(rel: &str) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    for c in rel.split(['/', '\\']) {
        match c {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            c => out.push(c),
        }
    }
    Some(out.join("/"))
}

/// The folder part of a relative path ("" at the root).
pub fn parent(rel: &str) -> &str {
    rel.rfind('/').map_or("", |i| &rel[..i])
}

/// `dir` + `name`, relative.
pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") }
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<String>) {
    if depth > MAX_DEPTH || out.len() >= MAX_FILES {
        return;
    }
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = read.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if out.len() >= MAX_FILES {
            return;
        }
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            walk(root, &p, depth + 1, out);
        } else if ft.is_file()
            && let Ok(rel) = p.strip_prefix(root)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(normalize("a\\.\\b/../c.dds").as_deref(), Some("a/c.dds"));
        assert_eq!(normalize("../x"), None);
        assert_eq!(parent("a/b/c.ini"), "a/b");
        assert_eq!(parent("c.ini"), "");
        assert_eq!(join("", "x"), "x");
    }

    #[test]
    fn opens_a_mod_zipped_inside_a_folder() {
        let dir = std::env::temp_dir().join(format!("huss-nested-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("readme.txt"), b"thanks").unwrap();
        let inner = zip::tests::make_zip(&[("Mod.ini", b"[TextureOverrideX]\nhash = 1\n", true), ("ModPosition.buf", &[0u8; 40], false)]);
        std::fs::write(dir.join("mod.zip"), inner).unwrap();
        let src = Source::open(&dir).unwrap();
        assert!(src.files().iter().any(|f| f == "Mod.ini"), "{:?}", src.files());
        assert_eq!(src.read("modposition.buf").unwrap().len(), 40);
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// A .rar or .7z.
pub fn is_packed(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    path.is_file() && (name.ends_with(".rar") || name.ends_with(".7z"))
}

/// Unpacks a .rar or .7z into the cache (once: the folder is named after its path, size and date).
fn unpack(path: &Path) -> io::Result<PathBuf> {
    let meta = std::fs::metadata(path)?;
    let stamp = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let key = format!("{}|{}|{stamp}", path.to_string_lossy().to_lowercase(), meta.len());
    let mut h: u64 = 0xcbf29ce484222325;
    for c in key.bytes() {
        h = (h ^ c as u64).wrapping_mul(0x100000001b3);
    }
    let dir = crate::library::cache_dir().join("unpacked").join(format!("{h:016x}"));
    if dir.join(".done").is_file() {
        return Ok(dir);
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    // Windows 10 and 11 ship tar (libarchive), which reads both
    let tar = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("System32").join("tar.exe")).filter(|t| t.is_file()).unwrap_or_else(|| PathBuf::from("tar"));
    let mut cmd = std::process::Command::new(tar);
    cmd.arg("-xf").arg(path).arg("-C").arg(&dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let out = cmd.output()?;
    // tar skips an entry whose name it cannot read (a name in an old Chinese or Japanese code page) and fails at the
    // end: what it did unpack is kept
    let got = std::fs::read_dir(&dir).map(|mut d| d.next().is_some()).unwrap_or(false);
    if !out.status.success() && !got {
        let _ = std::fs::remove_dir_all(&dir);
        let why = String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("").to_string();
        return Err(io::Error::other(format!("could not unpack it ({why})")));
    }
    std::fs::write(dir.join(".done"), b"")?;
    Ok(dir)
}
