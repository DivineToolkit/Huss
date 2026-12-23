//! League WAD archives (archive.js parseWad). Files are known only by the xxh64 of their path.

use crate::reader::{err, u16_at, u32_at, u64_at, Result};
use std::collections::HashMap;
use std::io::Read;
use std::sync::OnceLock;

/// xxh64 (seed 0) of a lowercased, forward-slashed game path.
pub fn path_hash(path: &str) -> u64 {
    let p = path.to_lowercase().replace('\\', "/");
    xxhash_rust::xxh64::xxh64(p.as_bytes(), 0)
}

pub fn hash_hex(h: u64) -> String {
    format!("{h:016x}")
}

/// Random access to the bytes of a WAD (a file on disk or a buffer in memory).
pub trait Source: Send + Sync {
    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>>;
    fn size(&self) -> u64;
}

impl Source for Vec<u8> {
    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>> {
        let s = offset as usize;
        match self.get(s..s + len) {
            Some(b) => Ok(b.to_vec()),
            None => err("WAD entry runs past the end of the archive"),
        }
    }
    fn size(&self) -> u64 {
        self.len() as u64
    }
}

/// A WAD file kept open on disk; reads are positioned and need no seek state.
pub struct FileSource {
    file: std::fs::File,
    size: u64,
}

impl FileSource {
    pub fn open(path: &std::path::Path) -> Result<Self> {
        let file = std::fs::File::open(path)?;
        let size = file.metadata()?.len();
        Ok(Self { file, size })
    }
}

impl Source for FileSource {
    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>> {
        let mut out = vec![0u8; len];
        let mut done = 0;
        while done < len {
            #[cfg(windows)]
            let n = std::os::windows::fs::FileExt::seek_read(&self.file, &mut out[done..], offset + done as u64)?;
            #[cfg(unix)]
            let n = std::os::unix::fs::FileExt::read_at(&self.file, &mut out[done..], offset + done as u64)?;
            if n == 0 {
                return err("unexpected end of file");
            }
            done += n;
        }
        Ok(out)
    }
    fn size(&self) -> u64 {
        self.size
    }
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    offset: u32,
    csize: u32,
    usize: u32,
    kind: u8,
    pieces: u8,
    first: u16,
}

pub struct Wad {
    src: Box<dyn Source>,
    entries: HashMap<u64, Entry>,
    /// Table order, so listings are stable.
    order: Vec<u64>,
    game_path: Option<String>,
    piece_table: OnceLock<Option<Vec<u8>>>,
}

pub fn unzstd(raw: &[u8]) -> Result<Vec<u8>> {
    zstd::stream::decode_all(raw).map_err(|e| crate::reader::Error(format!("zstd: {e}")))
}

impl Wad {
    /// `game_path`: where the archive sits in the game folder ("data/final/maps/shipping/map11.wad"),
    /// which names its table of pieces.
    pub fn open(src: Box<dyn Source>, name: &str, game_path: Option<String>) -> Result<Self> {
        let head = src.read(0, src.size().min(272) as usize)?;
        if head.len() < 12 || &head[0..2] != b"RW" {
            return err(format!("{name} is not a WAD archive"));
        }
        let major = head[2];
        let (toc, entry_size) = match major {
            1 => (12usize, 24usize),
            2 => (104, 32),
            _ => (272, 32),
        };
        if head.len() < toc {
            return err(format!("{name} is cut short"));
        }
        let count = u32_at(&head, toc - 4) as usize;
        let table = src.read(toc as u64, count * entry_size)?;
        let mut entries = HashMap::with_capacity(count);
        let mut order = Vec::with_capacity(count);
        for i in 0..count {
            let p = i * entry_size;
            let hash = u64_at(&table, p);
            let e = Entry {
                offset: u32_at(&table, p + 8),
                csize: u32_at(&table, p + 12),
                usize: u32_at(&table, p + 16),
                kind: table[p + 20] & 0x0f,
                pieces: table[p + 20] >> 4,
                first: if entry_size >= 32 { u16_at(&table, p + 22) } else { 0 },
            };
            if entries.insert(hash, e).is_none() {
                order.push(hash);
            }
        }
        Ok(Self { src, entries, order, game_path, piece_table: OnceLock::new() })
    }

    /// (hash, unpacked size) of every file.
    pub fn list(&self) -> impl Iterator<Item = (u64, u32)> + '_ {
        self.order.iter().map(|h| (*h, self.entries[h].usize))
    }

    pub fn has(&self, hash: u64) -> bool {
        self.entries.contains_key(&hash)
    }

    /// Where a file's data starts in the archive (for reading several files in disk order).
    pub fn offset(&self, hash: u64) -> Option<u64> {
        self.entries.get(&hash).map(|e| e.offset as u64)
    }

    fn plain(&self, e: &Entry) -> Result<Vec<u8>> {
        let raw = self.src.read(e.offset as u64, e.csize as usize)?;
        match e.kind {
            0 => Ok(raw),
            1 => {
                let mut out = Vec::with_capacity(e.usize as usize);
                flate2::read::GzDecoder::new(&raw[..]).read_to_end(&mut out)?;
                Ok(out)
            }
            _ => match unzstd(&raw) {
                Ok(v) => Ok(v),
                Err(_) if e.csize == e.usize => Ok(raw),
                Err(x) => Err(x),
            },
        }
    }

    /// The table of pieces (16 bytes each: packed size, unpacked size, checksum) that type-4 entries refer to.
    /// Found by name, else by trying small files until one describes the pieces correctly (as 1.2.7 does).
    fn pieces(&self) -> Option<&Vec<u8>> {
        self.piece_table
            .get_or_init(|| {
                let fits = |table: &[u8], e: &Entry| {
                    let (mut c, mut u) = (0u64, 0u64);
                    for k in 0..e.pieces as usize {
                        let p = (e.first as usize + k) * 16;
                        if p + 16 > table.len() {
                            return false;
                        }
                        c += u32_at(table, p) as u64;
                        u += u32_at(table, p + 4) as u64;
                    }
                    c == e.csize as u64 && u == e.usize as u64
                };
                let samples: Vec<&Entry> =
                    self.order.iter().map(|h| &self.entries[h]).filter(|e| e.kind == 4 && e.pieces > 0).take(12).collect();
                let mut candidates: Vec<u64> = Vec::new();
                if let Some(gp) = &self.game_path {
                    let h = path_hash(&format!("{gp}.subchunktoc"));
                    if self.entries.contains_key(&h) {
                        candidates.push(h);
                    }
                }
                for h in &self.order {
                    let e = &self.entries[h];
                    if e.kind != 4 && e.usize % 16 == 0 && e.usize >= 16 && e.usize < (64 << 20) && !candidates.contains(h) {
                        candidates.push(*h);
                    }
                }
                for h in candidates.into_iter().take(400) {
                    let Ok(table) = self.plain(&self.entries[&h]) else { continue };
                    if !samples.is_empty() && samples.iter().all(|s| fits(&table, s)) {
                        return Some(table);
                    }
                }
                None
            })
            .as_ref()
    }

    pub fn get(&self, hash: u64) -> Result<Option<Vec<u8>>> {
        let Some(e) = self.entries.get(&hash) else { return Ok(None) };
        match e.kind {
            0 | 1 | 3 => self.plain(e).map(Some),
            4 => {
                let table = if e.pieces > 0 { self.pieces() } else { None };
                let Some(table) = table else { return self.plain(e).map(Some) };
                let raw = self.src.read(e.offset as u64, e.csize as usize)?;
                let mut out = Vec::with_capacity(e.usize as usize);
                let mut from = 0usize;
                for k in 0..e.pieces as usize {
                    let p = (e.first as usize + k) * 16;
                    let (c, u) = (u32_at(table, p) as usize, u32_at(table, p + 4) as usize);
                    let part = raw.get(from..from + c).ok_or_else(|| crate::reader::Error("WAD piece runs past its entry".into()))?;
                    // a piece that did not shrink is stored as it is
                    if c == u {
                        out.extend_from_slice(part);
                    } else {
                        out.extend_from_slice(&unzstd(part)?);
                    }
                    from += c;
                }
                Ok(Some(out))
            }
            k => err(format!("unsupported WAD entry type {k}")),
        }
    }
}
