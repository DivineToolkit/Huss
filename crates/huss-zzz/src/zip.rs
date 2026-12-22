//! A small zip reader: the central directory, and stored or deflated entries (zip64 sizes and offsets included).
//! The same reader as huss-deadlock's (adapters do not depend on each other): ZZZ mods mostly come as a .zip.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct Entry {
    /// Path inside the zip, `\` turned into `/`.
    pub name: String,
    pub method: u16,
    pub csize: u64,
    pub usize: u64,
    pub local_offset: u64,
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// The entries of a zip file, read from its central directory.
pub fn entries(f: &mut File) -> io::Result<Vec<Entry>> {
    let len = f.seek(SeekFrom::End(0))?;
    let tail_len = len.min(65_557);
    let mut tail = vec![0u8; tail_len as usize];
    f.seek(SeekFrom::Start(len - tail_len))?;
    f.read_exact(&mut tail)?;
    let eocd = (0..tail.len().saturating_sub(21)).rev().find(|&i| u32_at(&tail, i) == 0x0605_4b50).ok_or_else(|| bad("not a zip file"))?;
    let mut count = u16_at(&tail, eocd + 10) as u64;
    let mut cd_size = u32_at(&tail, eocd + 12) as u64;
    let mut cd_off = u32_at(&tail, eocd + 16) as u64;
    // zip64: the end record's locator sits right before it
    if eocd >= 20 && u32_at(&tail, eocd - 20) == 0x0706_4b50 {
        let rec = u64_at(&tail, eocd - 20 + 8);
        let mut r = [0u8; 56];
        f.seek(SeekFrom::Start(rec))?;
        f.read_exact(&mut r)?;
        if u32_at(&r, 0) == 0x0606_4b50 {
            count = u64_at(&r, 32);
            cd_size = u64_at(&r, 40);
            cd_off = u64_at(&r, 48);
        }
    }
    let mut cd = vec![0u8; cd_size as usize];
    f.seek(SeekFrom::Start(cd_off))?;
    f.read_exact(&mut cd)?;
    let mut out = Vec::with_capacity(count as usize);
    let mut o = 0usize;
    while o + 46 <= cd.len() && u32_at(&cd, o) == 0x0201_4b50 {
        let method = u16_at(&cd, o + 10);
        let mut csize = u32_at(&cd, o + 20) as u64;
        let mut usize_ = u32_at(&cd, o + 24) as u64;
        let nlen = u16_at(&cd, o + 28) as usize;
        let xlen = u16_at(&cd, o + 30) as usize;
        let clen = u16_at(&cd, o + 32) as usize;
        let mut local = u32_at(&cd, o + 42) as u64;
        let flags = u16_at(&cd, o + 8);
        let raw = &cd[o + 46..(o + 46 + nlen).min(cd.len())];
        let mut name = file_name(raw, flags & 0x0800 != 0).replace('\\', "/");
        // zip64 extra field: the sizes and offset that did not fit, in this order
        let mut x = o + 46 + nlen;
        let xend = (x + xlen).min(cd.len());
        while x + 4 <= xend {
            let (id, sz) = (u16_at(&cd, x), u16_at(&cd, x + 2) as usize);
            if id == 1 {
                let mut p = x + 4;
                if usize_ == 0xffff_ffff && p + 8 <= xend {
                    usize_ = u64_at(&cd, p);
                    p += 8;
                }
                if csize == 0xffff_ffff && p + 8 <= xend {
                    csize = u64_at(&cd, p);
                    p += 8;
                }
                if local == 0xffff_ffff && p + 8 <= xend {
                    local = u64_at(&cd, p);
                }
            }
            // Info-ZIP unicode path: the name in UTF-8 when the plain one is in the packer's code page (a Chinese
            // folder in GBK beside entries already in UTF-8), kept only while it still describes that plain name
            if id == 0x7075 && sz > 5 && x + 4 + sz <= xend && cd[x + 4] == 1 {
                let mut crc = flate2::Crc::new();
                crc.update(raw);
                if crc.sum() == u32_at(&cd, x + 5) {
                    if let Ok(u) = std::str::from_utf8(&cd[x + 9..x + 4 + sz]) {
                        name = u.replace('\\', "/");
                    }
                }
            }
            x += 4 + sz;
        }
        out.push(Entry { name, method, csize, usize: usize_, local_offset: local });
        o += 46 + nlen + xlen + clen;
    }
    Ok(out)
}

/// A zip entry's name: UTF-8 when flagged or valid, else the code page of the Windows that zipped it. Chinese
/// (GBK) and Japanese (Shift-JIS) mods are common; the one that reads cleanly wins.
fn file_name(raw: &[u8], utf8: bool) -> String {
    if utf8 || raw.is_ascii() {
        return String::from_utf8_lossy(raw).into_owned();
    }
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_string();
    }
    for enc in [encoding_rs::GBK, encoding_rs::SHIFT_JIS, encoding_rs::BIG5] {
        let (s, _, bad) = enc.decode(raw);
        if !bad {
            return s.into_owned();
        }
    }
    String::from_utf8_lossy(raw).into_owned()
}

/// Lists a zip by path.
pub fn list(path: &Path) -> io::Result<Vec<Entry>> {
    entries(&mut File::open(path)?)
}

/// Streams one entry's bytes into `out`.
pub fn extract_to(f: &mut File, e: &Entry, out: &mut dyn Write) -> io::Result<()> {
    let mut lh = [0u8; 30];
    f.seek(SeekFrom::Start(e.local_offset))?;
    f.read_exact(&mut lh)?;
    if u32_at(&lh, 0) != 0x0403_4b50 {
        return Err(bad(format!("{}: damaged zip entry", e.name)));
    }
    let skip = u16_at(&lh, 26) as u64 + u16_at(&lh, 28) as u64;
    f.seek(SeekFrom::Start(e.local_offset + 30 + skip))?;
    let raw = (&mut *f).take(e.csize);
    let n = match e.method {
        0 => io::copy(&mut io::BufReader::new(raw), out)?,
        8 => io::copy(&mut flate2::read::DeflateDecoder::new(io::BufReader::new(raw)), out)?,
        m => return Err(bad(format!("{}: unsupported zip compression {m}", e.name))),
    };
    if n != e.usize {
        return Err(bad(format!("{}: the zip entry is cut short", e.name)));
    }
    Ok(())
}

/// One entry's bytes.
pub fn read(path: &Path, e: &Entry) -> io::Result<Vec<u8>> {
    let mut f = File::open(path)?;
    let mut out = Vec::with_capacity(e.usize as usize);
    extract_to(&mut f, e, &mut out)?;
    Ok(out)
}

/// Unpacks a whole zip into `dir` (entries that would leave it are skipped).
pub fn extract_all(path: &Path, dir: &Path) -> io::Result<()> {
    let mut f = File::open(path)?;
    for e in entries(&mut f)? {
        let rel = e.name.trim_start_matches('/');
        if rel.split('/').any(|c| c == ".." || c.contains(':')) {
            continue;
        }
        let target = dir.join(rel);
        if e.name.ends_with('/') {
            std::fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(p) = target.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut out = io::BufWriter::new(File::create(&target)?);
        extract_to(&mut f, &e, &mut out)?;
        out.flush()?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn names_in_old_code_pages() {
        // "新建文件夹" in GBK, as Chinese Windows zips it without the UTF-8 flag
        let gbk = [0xd0, 0xc2, 0xbd, 0xa8, 0xce, 0xc4, 0xbc, 0xfe, 0xbc, 0xd0];
        assert_eq!(file_name(&gbk, false), "新建文件夹");
        assert_eq!(file_name("新建".as_bytes(), true), "新建");
        assert_eq!(file_name(b"Mod/a.ini", false), "Mod/a.ini");
    }

    /// A minimal zip with stored and deflated entries.
    pub fn make_zip(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
        use flate2::write::DeflateEncoder;
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data, deflate) in files {
            let body = if *deflate {
                let mut e = DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            } else {
                data.to_vec()
            };
            let off = out.len() as u32;
            let method: u16 = if *deflate { 8 } else { 0 };
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&[20, 0, 0, 0]);
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&[0; 8]); // time, date, crc
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&body);
            cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            cd.extend_from_slice(&[20, 0, 20, 0, 0, 0]);
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&[0; 8]);
            cd.extend_from_slice(&(body.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&[0; 12]); // extra, comment, disk, attrs
            cd.extend_from_slice(&off.to_le_bytes());
            cd.extend_from_slice(name.as_bytes());
        }
        let cd_off = out.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&[0; 2]);
        out
    }

    #[test]
    fn reads_entries() {
        let dir = std::env::temp_dir().join(format!("huss-zip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.zip");
        let big = vec![7u8; 100_000];
        std::fs::write(&p, make_zip(&[("a\\b.txt", b"hello", false), ("skin/pak05_dir.vpk", &big, true)])).unwrap();
        let es = list(&p).unwrap();
        assert_eq!(es.len(), 2);
        assert_eq!(es[0].name, "a/b.txt");
        assert_eq!(read(&p, &es[0]).unwrap(), b"hello");
        assert_eq!(read(&p, &es[1]).unwrap(), big);
        let out = dir.join("x");
        extract_all(&p, &out).unwrap();
        assert_eq!(std::fs::read(out.join("a/b.txt")).unwrap(), b"hello");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A name in a Chinese code page with the UTF-8 one beside it (as 7-Zip and WinRAR write it) reads as UTF-8.
    #[test]
    fn reads_the_unicode_name() {
        let gbk: &[u8] = &[0xb5, 0xc2, b'/', b'a', b'.', b'i', b'n', b'i'];
        let utf = "德/a.ini";
        let mut crc = flate2::Crc::new();
        crc.update(gbk);
        let mut extra = vec![0x75, 0x70];
        extra.extend_from_slice(&((5 + utf.len()) as u16).to_le_bytes());
        extra.push(1);
        extra.extend_from_slice(&crc.sum().to_le_bytes());
        extra.extend_from_slice(utf.as_bytes());
        let mut out = Vec::new();
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&[20, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(gbk.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(gbk);
        out.extend_from_slice(b"hi");
        let mut cd = Vec::new();
        cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        cd.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0]);
        cd.extend_from_slice(&[0; 8]);
        cd.extend_from_slice(&2u32.to_le_bytes());
        cd.extend_from_slice(&2u32.to_le_bytes());
        cd.extend_from_slice(&(gbk.len() as u16).to_le_bytes());
        cd.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        cd.extend_from_slice(&[0; 10]);
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(gbk);
        cd.extend_from_slice(&extra);
        let cd_off = out.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&[0; 2]);
        let dir = std::env::temp_dir().join(format!("huss-zip-u-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("u.zip");
        std::fs::write(&p, out).unwrap();
        let es = list(&p).unwrap();
        assert_eq!(es[0].name, utf);
        assert_eq!(read(&p, &es[0]).unwrap(), b"hi");
        std::fs::remove_dir_all(&dir).ok();
    }
}
