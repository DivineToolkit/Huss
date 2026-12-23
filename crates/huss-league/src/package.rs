//! A skin package read straight from disk, without unpacking (archive.js + the folder scan in server.js):
//!   .modpkg            League Toolkit / Celestial Launcher mod package
//!   .fantome / .zip    zip with RAW/ files and/or WAD/*.wad.client archives
//!   .wad / .wad.client League WAD archive
//!   folder             an unpacked skin

use crate::reader::{err, u16_at, u32_at, u64_at, Error, Result};
use crate::wad::{self, FileSource, Wad};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// One file in a package. Packed WAD entries have no name, only `hash`.
#[derive(Debug, Clone)]
pub struct FileEntry {
    /// Name within the package ("wad.client#hash" for nameless WAD entries).
    pub path: String,
    pub size: u64,
    pub hash: Option<u64>,
    pub wad: Option<String>,
}

struct ZipEntry {
    method: u16,
    csize: u32,
    usize: u32,
    local: u32,
}

struct ModpkgChunk {
    offset: u64,
    compression: u8,
    csize: u64,
}

enum Kind {
    Folder,
    Zip { file: File, entries: HashMap<String, ZipEntry>, wads: HashMap<String, Wad> },
    Modpkg { file: File, chunks: HashMap<String, ModpkgChunk> },
    Wad { name: String, wad: Wad },
}

pub struct Package {
    pub root: PathBuf,
    pub files: Vec<FileEntry>,
    kind: Kind,
}

const ASSET_EXT: [&str; 11] = [".skn", ".skl", ".anm", ".tex", ".dds", ".bin", ".png", ".jpg", ".jpeg", ".webp", ".json"];

fn read_range(f: &File, offset: u64, len: usize) -> Result<Vec<u8>> {
    let mut out = vec![0u8; len];
    let mut done = 0;
    while done < len {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(f, &mut out[done..], offset + done as u64)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(f, &mut out[done..], offset + done as u64)?;
        if n == 0 {
            return err("unexpected end of file");
        }
        done += n;
    }
    Ok(out)
}

fn lower_name(p: &Path) -> String {
    p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase()
}

pub fn is_archive(p: &Path) -> bool {
    let n = lower_name(p);
    [".modpkg", ".fantome", ".zip", ".wad", ".wad.client"].iter().any(|e| n.ends_with(e))
}

impl Package {
    pub fn open(path: &Path) -> Result<Self> {
        if path.is_dir() {
            return Self::open_folder(path);
        }
        let n = lower_name(path);
        if n.ends_with(".modpkg") {
            Self::open_modpkg(path)
        } else if n.ends_with(".fantome") || n.ends_with(".zip") {
            Self::open_zip(path)
        } else if n.ends_with(".wad") || n.ends_with(".wad.client") {
            Self::open_wad(path)
        } else {
            err("This is not a League skin file (.fantome, .modpkg, .zip, .wad.client) or folder.")
        }
    }

    fn open_folder(root: &Path) -> Result<Self> {
        let mut files = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir)?.flatten() {
                if files.len() >= 60_000 {
                    break;
                }
                let p = e.path();
                let Ok(ft) = e.file_type() else { continue };
                if ft.is_dir() {
                    stack.push(p);
                } else if ASSET_EXT.iter().any(|x| lower_name(&p).ends_with(x)) {
                    let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                    let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                    files.push(FileEntry { path: rel, size, hash: None, wad: None });
                }
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(Self { root: root.to_path_buf(), files, kind: Kind::Folder })
    }

    fn open_wad(path: &Path) -> Result<Self> {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("mod.wad.client").to_string();
        let full = path.to_string_lossy().replace('\\', "/");
        let game_path = {
            let lower = full.to_lowercase();
            lower.find("/game/data/").map(|i| {
                let rest = &lower[i + "/game/".len()..];
                rest.strip_suffix(".client").unwrap_or(rest).to_string()
            })
        };
        let wad = Wad::open(Box::new(FileSource::open(path)?), &name, game_path)?;
        let files = wad
            .list()
            .map(|(h, s)| FileEntry { path: format!("{name}#{}", wad::hash_hex(h)), size: s as u64, hash: Some(h), wad: Some(name.clone()) })
            .collect();
        Ok(Self { root: path.to_path_buf(), files, kind: Kind::Wad { name, wad } })
    }

    fn open_zip(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        let tail_len = size.min(65557) as usize;
        let tail = read_range(&file, size - tail_len as u64, tail_len)?;
        let eocd = (0..tail.len().saturating_sub(21)).rev().find(|&i| u32_at(&tail, i) == 0x0605_4b50);
        let Some(eocd) = eocd else { return err("Not a zip / .fantome file") };
        let count = u16_at(&tail, eocd + 10) as usize;
        let (dir_size, dir_off) = (u32_at(&tail, eocd + 12) as usize, u32_at(&tail, eocd + 16) as u64);
        let dir = read_range(&file, dir_off, dir_size)?;
        let mut entries = HashMap::new();
        let mut names = Vec::new();
        let mut p = 0usize;
        for _ in 0..count {
            if p + 46 > dir.len() || u32_at(&dir, p) != 0x0201_4b50 {
                break;
            }
            let method = u16_at(&dir, p + 10);
            let (csize, usize) = (u32_at(&dir, p + 20), u32_at(&dir, p + 24));
            let (nl, xl, cl) = (u16_at(&dir, p + 28) as usize, u16_at(&dir, p + 30) as usize, u16_at(&dir, p + 32) as usize);
            let local = u32_at(&dir, p + 42);
            let name = String::from_utf8_lossy(&dir[p + 46..p + 46 + nl]).replace('\\', "/");
            if !name.ends_with('/') {
                names.push(name.clone());
                entries.insert(name, ZipEntry { method, csize, usize, local });
            }
            p += 46 + nl + xl + cl;
        }

        let mut files = Vec::new();
        let mut wads = HashMap::new();
        for name in names {
            let lower = name.to_lowercase();
            let e = &entries[&name];
            if lower.ends_with(".wad") || lower.ends_with(".wad.client") {
                // a packed WAD inside the zip: unpack it to memory once and index it by path hash
                let data = zip_extract(&file, e)?;
                let wad_name = name.rsplit('/').next().unwrap_or(&name).to_string();
                let wad = Wad::open(Box::new(data), &wad_name, None)?;
                for (h, s) in wad.list() {
                    files.push(FileEntry { path: format!("{wad_name}#{}", wad::hash_hex(h)), size: s as u64, hash: Some(h), wad: Some(wad_name.clone()) });
                }
                wads.insert(wad_name, wad);
            } else {
                files.push(FileEntry { path: name, size: e.usize as u64, hash: None, wad: None });
            }
        }
        Ok(Self { root: path.to_path_buf(), files, kind: Kind::Zip { file, entries, wads } })
    }

    fn open_modpkg(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut head = read_range(&file, 0, size.min(1 << 20) as usize)?;
        if head.len() < 8 || &head[0..8] != b"_modpkg_" {
            return err("Not a .modpkg file");
        }
        let need = |head: &mut Vec<u8>, n: usize| -> Result<()> {
            if n > head.len() {
                let want = (n.max(head.len() * 4) as u64).min(size) as usize;
                *head = read_range(&file, 0, want)?;
                if n > head.len() {
                    return err(".modpkg is cut short");
                }
            }
            Ok(())
        };
        let mut p = 8usize;
        macro_rules! u32v {
            () => {{
                need(&mut head, p + 4)?;
                let v = u32_at(&head, p);
                p += 4;
                v
            }};
        }
        let cstr = |head: &mut Vec<u8>, p: &mut usize| -> Result<String> {
            loop {
                if let Some(e) = head[*p..].iter().position(|&c| c == 0) {
                    let s = String::from_utf8_lossy(&head[*p..*p + e]).into_owned();
                    *p += e + 1;
                    return Ok(s);
                }
                if head.len() as u64 >= size {
                    return err(".modpkg is cut short");
                }
                let n = head.len() * 4;
                need(head, n.min(size as usize))?;
            }
        };
        let _version = u32v!();
        let sig = u32v!() as usize;
        let chunk_count = u32v!() as usize;
        p += sig;
        let mut layers = Vec::new();
        for _ in 0..u32v!() {
            let len = u32v!() as usize;
            need(&mut head, p + len + 4)?;
            layers.push(String::from_utf8_lossy(&head[p..p + len]).into_owned());
            p += len + 4; // + priority
        }
        let mut paths = Vec::new();
        for _ in 0..u32v!() {
            paths.push(cstr(&mut head, &mut p)?);
        }
        let mut wads = Vec::new();
        for _ in 0..u32v!() {
            wads.push(cstr(&mut head, &mut p)?);
        }
        p = p.div_ceil(8) * 8;
        need(&mut head, p + chunk_count * 61)?;

        let mut chunks: HashMap<String, ModpkgChunk> = HashMap::new();
        let mut order = Vec::new();
        let mut sizes = HashMap::new();
        for _ in 0..chunk_count {
            let rel = paths.get(u32_at(&head, p + 49) as usize);
            let layer = layers.get(u32_at(&head, p + 53) as usize).map(String::as_str).unwrap_or("base");
            let wad = wads.get(u32_at(&head, p + 57) as usize).or(wads.first()).map(String::as_str).unwrap_or("mod.wad.client");
            if let Some(rel) = rel.filter(|r| !r.is_empty() && !r.starts_with("_meta_/")) {
                let name = format!("{wad}/{rel}");
                let chunk = ModpkgChunk { offset: u64_at(&head, p + 8), compression: head[p + 16], csize: u64_at(&head, p + 17) };
                let usize = u64_at(&head, p + 25);
                // the base layer wins when several layers ship the same file
                if !chunks.contains_key(&name) || layer == "base" {
                    if !chunks.contains_key(&name) {
                        order.push(name.clone());
                    }
                    sizes.insert(name.clone(), usize);
                    chunks.insert(name, chunk);
                }
            }
            p += 61;
        }
        let files = order.into_iter().map(|n| FileEntry { size: sizes[&n], path: n, hash: None, wad: None }).collect();
        Ok(Self { root: path.to_path_buf(), files, kind: Kind::Modpkg { file, chunks } })
    }

    /// Bytes of one file.
    pub fn read(&self, f: &FileEntry) -> Result<Vec<u8>> {
        let missing = || Error(format!("Could not read {}", f.path));
        match &self.kind {
            Kind::Folder => {
                let p = self.root.join(&f.path);
                // never read outside the opened folder
                if f.path.split('/').any(|s| s == "..") {
                    return Err(missing());
                }
                Ok(std::fs::read(p)?)
            }
            Kind::Wad { wad, .. } => wad.get(f.hash.ok_or_else(missing)?)?.ok_or_else(missing),
            Kind::Zip { file, entries, wads } => {
                if let (Some(h), Some(w)) = (f.hash, &f.wad) {
                    return wads.get(w).ok_or_else(missing)?.get(h)?.ok_or_else(missing);
                }
                zip_extract(file, entries.get(&f.path).ok_or_else(missing)?)
            }
            Kind::Modpkg { file, chunks } => {
                let c = chunks.get(&f.path).ok_or_else(missing)?;
                let raw = read_range(file, c.offset, c.csize as usize)?;
                if c.compression == 1 { wad::unzstd(&raw) } else { Ok(raw) }
            }
        }
    }

    /// Where a file's bytes sit in the package file (0 when that means nothing: folders, WADs unpacked to memory).
    fn disk_offset(&self, f: &FileEntry) -> u64 {
        match &self.kind {
            Kind::Wad { wad, .. } => f.hash.and_then(|h| wad.offset(h)).unwrap_or(0),
            Kind::Zip { entries, .. } if f.hash.is_none() => entries.get(&f.path).map_or(0, |e| e.local as u64),
            Kind::Modpkg { chunks, .. } => chunks.get(&f.path).map_or(0, |c| c.offset),
            _ => 0,
        }
    }

    /// Several files at once, read in the order they sit on disk (one sweep instead of a seek per file on a hard
    /// drive); the results come back in the order asked.
    pub fn read_many(&self, files: &[&FileEntry]) -> Vec<Result<Vec<u8>>> {
        let mut order: Vec<usize> = (0..files.len()).collect();
        order.sort_by_key(|&i| self.disk_offset(files[i]));
        let mut out: Vec<Option<Result<Vec<u8>>>> = (0..files.len()).map(|_| None).collect();
        for i in order {
            out[i] = Some(self.read(files[i]));
        }
        out.into_iter().map(|r| r.expect("every file read")).collect()
    }

    /// Reads files in disk order and drops them: only to have them in the system's file cache for later.
    pub fn read_ahead(&self, files: &[&FileEntry]) {
        let mut order: Vec<&FileEntry> = files.to_vec();
        order.sort_by_key(|f| self.disk_offset(f));
        for f in order {
            let _ = self.read(f);
        }
    }

    /// The WAD names in the package, lowercased ("ezreal.wad.client").
    pub fn wad_names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for f in &self.files {
            let w = match &f.wad {
                Some(w) => Some(w.to_lowercase()),
                None => {
                    // a named file inside a "<name>.wad.client/" folder
                    let l = f.path.to_lowercase();
                    let dirs = l.rsplit_once('/').map_or("", |(d, _)| d);
                    dirs.split('/').find(|s| s.ends_with(".wad.client") || s.ends_with(".wad")).map(str::to_string)
                }
            };
            if let Some(w) = w {
                if !out.contains(&w) {
                    out.push(w);
                }
            }
        }
        out
    }

    pub fn is_wad(&self) -> bool {
        matches!(self.kind, Kind::Wad { .. })
    }

    pub fn wad_name(&self) -> Option<&str> {
        match &self.kind {
            Kind::Wad { name, .. } => Some(name),
            _ => None,
        }
    }
}

fn zip_extract(file: &File, e: &ZipEntry) -> Result<Vec<u8>> {
    let lh = read_range(file, e.local as u64, 30)?;
    let start = e.local as u64 + 30 + u16_at(&lh, 26) as u64 + u16_at(&lh, 28) as u64;
    let raw = read_range(file, start, e.csize as usize)?;
    match e.method {
        0 => Ok(raw),
        8 => {
            let mut out = Vec::with_capacity(e.usize as usize);
            flate2::read::DeflateDecoder::new(&raw[..]).read_to_end(&mut out)?;
            Ok(out)
        }
        m => err(format!("Unsupported zip compression method {m}")),
    }
}
