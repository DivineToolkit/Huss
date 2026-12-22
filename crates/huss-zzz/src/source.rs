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
    /// The same with every folder or file name that is not plain ASCII as "?" (None: two paths share it). A zip
    /// can name one folder two ways: some entries in UTF-8, others in the packer's own code page (GBK), which
    /// reads as other characters, so a file the ini names is found by the rest of its path.
    by_ascii: HashMap<String, Option<usize>>,
}

/// A path's "?" form for `Source::by_ascii`.
fn ascii_key(lower: &str) -> String {
    lower.split('/').map(|c| if c.is_ascii() { c } else { "?" }).collect::<Vec<_>>().join("/")
}

impl Source {
    /// A folder, or a .zip, .rar or .7z file. One that holds no ini but an archive (a mod zipped once more, with a
    /// readme beside it) is the archive inside.
    pub fn open(path: &Path) -> io::Result<Source> {
        Self::open_in(path, 0)
    }

    fn open_in(path: &Path, depth: u32) -> io::Result<Source> {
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
        let by_lower: HashMap<String, usize> = files.iter().enumerate().map(|(i, f)| (f.to_lowercase(), i)).collect();
        let mut by_ascii: HashMap<String, Option<usize>> = HashMap::new();
        for (l, &i) in &by_lower {
            if !l.is_ascii() {
                by_ascii.entry(ascii_key(l)).and_modify(|e| *e = None).or_insert(Some(i));
            }
        }
        let src = Source { kind, files, by_lower, by_ascii };
        // a mod packed twice (the archive holds only another archive, maybe with a readme): the inner one
        if depth < 2 && !src.files.iter().any(|f| f.to_lowercase().ends_with(".ini")) {
            let inner = src
                .files
                .iter()
                .filter(|f| [".zip", ".rar", ".7z"].iter().any(|e| f.to_lowercase().ends_with(e)))
                .max_by_key(|f| src.size(f).unwrap_or(0))
                .cloned();
            if let Some(inner) = inner {
                let bytes = src.read(&inner)?;
                let mut h: u64 = 0xcbf29ce484222325;
                for c in bytes.iter().step_by(4096).chain(inner.as_bytes()) {
                    h = (h ^ *c as u64).wrapping_mul(0x100000001b3);
                }
                let dir = crate::library::cache_dir().join("unpacked").join(format!("inner{h:016x}-{}", bytes.len()));
                std::fs::create_dir_all(&dir)?;
                let file = dir.join(inner.rsplit('/').next().unwrap_or("inner.zip"));
                if std::fs::metadata(&file).map(|m| m.len()).ok() != Some(bytes.len() as u64) {
                    std::fs::write(&file, &bytes)?;
                }
                if let Ok(s) = Self::open_in(&file, depth + 1) {
                    return Ok(s);
                }
            }
        }
        Ok(src)
    }

    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// The listed path for `rel` (any case, `\` or `/`), with `.` and `..` worked out.
    pub fn find(&self, rel: &str) -> Option<&str> {
        let norm = normalize(rel)?.to_lowercase();
        let i = match self.by_lower.get(&norm) {
            Some(&i) => i,
            None if !norm.is_ascii() => (*self.by_ascii.get(&ascii_key(&norm))?)?,
            None => return None,
        };
        Some(self.files[i].as_str())
    }

    /// The size in bytes of a listed file, without reading it.
    pub fn size(&self, rel: &str) -> io::Result<u64> {
        let listed = self.find(rel).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{rel} is not in the mod")))?;
        match &self.kind {
            Kind::Dir(root) => std::fs::metadata(root.join(listed)).map(|m| m.len()),
            Kind::Zip(_, map) => Ok(map[listed].usize),
        }
    }

    /// What tells this file's bytes apart from any other's (its path on disk with its size and date, or the
    /// zip's and the entry's place in it): the key of the decoded-texture cache. None when it is not listed.
    pub fn identity(&self, rel: &str) -> Option<String> {
        let listed = self.find(rel)?;
        let stamp = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())));
        match &self.kind {
            Kind::Dir(root) => {
                let p = root.join(listed);
                let (len, t) = stamp(&p)?;
                Some(format!("{}|{len}|{t}", p.to_string_lossy().to_lowercase()))
            }
            Kind::Zip(path, map) => {
                let (len, t) = stamp(path)?;
                let e = &map[listed];
                Some(format!("{}|{len}|{t}|{}|{}", path.to_string_lossy().to_lowercase(), e.local_offset, e.csize))
            }
        }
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
    fn folder_named_two_ways() {
        // the ini's entry names the folder in GBK (read as U+FFFD), the buffers' entries in UTF-8
        let d = std::env::temp_dir().join(format!("huss-src-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("德蕾琪娜_2")).unwrap();
        std::fs::write(d.join("德蕾琪娜_2").join("Body.ib"), b"x").unwrap();
        let src = Source::open(&d).unwrap();
        assert_eq!(src.find("\u{fffd}\u{fffd}_\u{fffd}2/body.IB"), Some("德蕾琪娜_2/Body.ib"));
        assert_eq!(src.find("other/body.ib"), None);
        let _ = std::fs::remove_dir_all(&d);
    }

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
    path.is_file() && !matches!(sniff(path), Packed::Zip)
}

/// What an archive really is, by its first bytes (a ".zip" is sometimes a tar or a rar renamed).
#[derive(PartialEq, Clone, Copy)]
enum Packed {
    Zip,
    Rar,
    SevenZ,
    /// Anything else: tar, gzip... (Windows' tar reads them)
    Other,
}

fn sniff(path: &Path) -> Packed {
    let mut head = [0u8; 8];
    let n = std::fs::File::open(path).and_then(|mut f| std::io::Read::read(&mut f, &mut head)).unwrap_or(0);
    let head = &head[..n];
    if head.starts_with(b"PK") {
        Packed::Zip
    } else if head.starts_with(b"Rar!") {
        Packed::Rar
    } else if head.starts_with(&[0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c]) {
        Packed::SevenZ
    } else if n == 0 {
        Packed::Zip
    } else {
        // (an extension is all there is to go by for an empty or odd file)
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ext == "zip" && head.len() < 4 { Packed::Zip } else { Packed::Other }
    }
}

// unrar's C++ reads the registry and process tokens (advapi32), which its crate does not link
#[cfg(windows)]
#[link(name = "advapi32")]
unsafe extern "system" {}

/// Where an archive entry goes under `dir`; None for a name that would leave it (`..`, a drive, a rooted path).
fn inside(dir: &Path, name: &str) -> Option<PathBuf> {
    let mut out = dir.to_path_buf();
    let mut any = false;
    for c in name.split(['/', '\\']) {
        match c {
            "" | "." => {}
            ".." => return None,
            c if c.contains(':') => return None,
            c => {
                out.push(c);
                any = true;
            }
        }
    }
    any.then_some(out)
}

/// Says how far unpacking has got (through `crate::progress`), when the percent changes.
struct Unpacking {
    name: String,
    total: u64,
    done: u64,
    shown: Option<u64>,
}

impl Unpacking {
    fn new(path: &Path, total: u64) -> Self {
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let u = Unpacking { name, total, done: 0, shown: None };
        crate::progress(&format!("Unpacking {} (once)", u.name));
        u
    }

    fn add(&mut self, n: u64) {
        self.done += n;
        if self.total > 0 {
            let pct = (self.done * 100 / self.total).min(99);
            if self.shown != Some(pct) {
                self.shown = Some(pct);
                crate::progress(&format!("Unpacking {} (once) · {pct}%", self.name));
            }
        }
    }
}

/// Unpacks a .rar (RarLab's unrar) or .7z (a Rust reader) into `dir`.
fn unpack_here(path: &Path, dir: &Path) -> Result<(), String> {
    let kind = sniff(path);
    if kind == Packed::Other {
        return Err("not a rar or 7z".into());
    }
    if kind == Packed::SevenZ {
        let total = sevenz_rust2::Archive::open(path).map(|a| a.files.iter().map(|f| f.size()).sum()).unwrap_or(0);
        let mut said = Unpacking::new(path, total);
        return sevenz_rust2::decompress_file_with_extract_fn(path, dir, |entry, reader, _| {
            said.add(entry.size());
            if let Some(to) = inside(dir, entry.name()) {
                sevenz_rust2::default_entry_extract_fn(entry, reader, &to)
            } else {
                std::io::copy(reader, &mut std::io::sink())?;
                Ok(true)
            }
        })
        .map_err(|e| e.to_string());
    }
    // the sizes first (the headers only), for the percent
    let total = unrar::Archive::new(path).open_for_listing().map(|l| l.flatten().filter(|h| h.is_file()).map(|h| h.unpacked_size).sum()).unwrap_or(0);
    let mut said = Unpacking::new(path, total);
    let mut a = unrar::Archive::new(path).open_for_processing().map_err(|e| e.to_string())?;
    while let Some(h) = a.read_header().map_err(|e| e.to_string())? {
        let name = h.entry().filename.to_string_lossy().into_owned();
        said.add(h.entry().unpacked_size);
        a = match inside(dir, &name).filter(|_| h.entry().is_file()) {
            Some(to) => {
                let (bytes, next) = h.read().map_err(|e| e.to_string())?;
                if let Some(p) = to.parent() {
                    std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                std::fs::write(&to, bytes).map_err(|e| e.to_string())?;
                next
            }
            None => h.skip().map_err(|e| e.to_string())?,
        };
    }
    Ok(())
}

/// Unpacks a .rar or .7z into the cache (once: the folder is named after its path, size and date).
/// Written in an unpacked folder once it is whole. Renamed when the unpacking changes: a folder an older Huss left
/// (tar, which skipped what it could not name) is unpacked again.
const UNPACKED: &str = ".done-2";

fn unpack(path: &Path) -> io::Result<PathBuf> {
    let meta = std::fs::metadata(path)?;
    let stamp = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let key = format!("{}|{}|{stamp}", path.to_string_lossy().to_lowercase(), meta.len());
    let mut h: u64 = 0xcbf29ce484222325;
    for c in key.bytes() {
        h = (h ^ c as u64).wrapping_mul(0x100000001b3);
    }
    let dir = crate::library::cache_dir().join("unpacked").join(format!("{h:016x}"));
    if dir.join(UNPACKED).is_file() {
        return Ok(dir);
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let r = unpack_into(path, dir);
    // the line is cleared when done
    crate::progress("");
    r
}

fn unpack_into(path: &Path, dir: PathBuf) -> io::Result<PathBuf> {
    // read here first: tar turns names through the system code page and cannot write Chinese or Japanese ones
    match unpack_here(path, &dir) {
        Ok(()) => {
            std::fs::write(dir.join(UNPACKED), b"")?;
            return Ok(dir);
        }
        Err(_) => {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir)?;
        }
    }
    // else Windows' own tar (libarchive), which reads more kinds of each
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
    std::fs::write(dir.join(UNPACKED), b"")?;
    Ok(dir)
}

#[cfg(test)]
mod archive_tests {
    use super::*;

    #[test]
    fn archive_names_stay_inside() {
        let d = Path::new("C:/x");
        assert_eq!(inside(d, "Mod/a.ini"), Some(Path::new("C:/x").join("Mod").join("a.ini")));
        assert_eq!(inside(d, "../evil.dll"), None);
        assert_eq!(inside(d, "C:\\Windows\\evil.dll"), None);
        assert_eq!(inside(d, "/"), None);
    }
}
