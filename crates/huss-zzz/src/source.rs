//! Where a mod's files come from: a folder on disk or a .zip, read the same way (nothing is unpacked).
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
    /// A folder, or a .zip file.
    pub fn open(path: &Path) -> io::Result<Source> {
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
}
