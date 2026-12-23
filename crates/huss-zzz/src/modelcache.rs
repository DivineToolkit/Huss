//! Built models kept on disk, so a mod opened again (or a look switched back to, in a new session) is read instead
//! of built: its capture decoded, the game's pictures and the mod's textures decoded, the rig fitted.
//!
//! A look's model is kept beside its capture (`<capture>\model.hwc`): the model without its large pictures, its
//! clips and notes, zstd-packed. The large pictures are kept once per mod, by content (`<mod>\pictures\<key>.hwp`,
//! in 4 MiB zstd pieces read side by side), since a mod's looks share nearly all of them. Both sit in the replay's
//! results, so the cache trim takes them with the mod. A kept model is used only while its stamp (what it was
//! built from: this build of Huss, the capture, the game's table and scene, the agent's rig and files) is the same.

use crate::mesh::Loaded;
use huss_core::wire::{Big, Key, Wire};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const MAGIC: &[u8; 4] = b"HUSC";
const PIC_MAGIC: &[u8; 4] = b"HUSP";
/// Bumped whenever what is kept changes shape.
const FORMAT: u32 = 1;
const PIECE: usize = 4 << 20;
const LEVEL: i32 = 1;

static ON: AtomicBool = AtomicBool::new(false);

/// Turns keeping and reading built models on (the app; tests and tools build every time).
pub fn enable(on: bool) {
    ON.store(on, Ordering::SeqCst);
}

pub fn enabled() -> bool {
    ON.load(Ordering::SeqCst)
}

/// Where a look's model is kept and what it must have been built from.
#[derive(Debug, Clone)]
pub struct Slot {
    /// the model file (beside the capture)
    pub file: PathBuf,
    /// the mod's picture store
    pub pictures: PathBuf,
    pub stamp: String,
}

fn put(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(&(b.len() as u64).to_le_bytes());
    out.extend_from_slice(b);
}

fn take<'a>(b: &'a [u8], p: &mut usize) -> Option<&'a [u8]> {
    let n = u64::from_le_bytes(b.get(*p..*p + 8)?.try_into().ok()?) as usize;
    let s = b.get(*p + 8..(*p + 8).checked_add(n)?)?;
    *p += 8 + n;
    Some(s)
}

/// A file's size and time.
pub(crate) fn file_stamp(p: &Path) -> String {
    std::fs::metadata(p)
        .map(|m| format!("{}:{}", m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())))
        .unwrap_or_else(|_| "-".into())
}

/// Every file under `dir` with its size and time, in name order ("-" when there is no such folder).
pub(crate) fn tree_stamp(dir: &Path) -> String {
    fn walk(d: &Path, out: &mut Vec<(PathBuf, String)>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                let s = file_stamp(&p);
                out.push((p, s));
            }
        }
    }
    if !dir.is_dir() {
        return "-".into();
    }
    let mut files = Vec::new();
    walk(dir, &mut files);
    files.sort();
    files.iter().map(|(p, s)| format!("{}={s}", p.strip_prefix(dir).unwrap_or(p).to_string_lossy())).collect::<Vec<_>>().join(";")
}

/// This build of Huss (a new build builds again) and the switches that change a model.
pub(crate) fn build_stamp() -> String {
    let exe = std::env::current_exe().map(|p| file_stamp(&p)).unwrap_or_default();
    let env: Vec<String> = ["HUSS_NO_GAME_RIG", "HUSS_TEX", "HUSS_PARTS", "HUSS_ZZZ_DIAG"].iter().map(|k| format!("{k}={:?}", std::env::var_os(k))).collect();
    format!("{FORMAT}|{}|{exe}|{}", env!("CARGO_PKG_VERSION"), env.join(","))
}

fn picture_path(dir: &Path, key: &Key) -> PathBuf {
    dir.join(format!("{}.hwp", huss_core::wire::key_hex(key)))
}

/// Writes `bytes` to `path` by way of a file of its own, then a rename (a reader never sees half a file).
fn write_atomic(path: &Path, bytes: &[u8]) -> bool {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let tmp = path.with_extension(format!("{}-{}.part", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, path).is_ok() {
        return true;
    }
    let _ = std::fs::remove_file(&tmp);
    false
}

fn compressor() -> Option<zstd::bulk::Compressor<'static>> {
    let mut c = zstd::bulk::Compressor::new(LEVEL).ok()?;
    c.set_parameter(zstd::stream::raw::CParameter::ChecksumFlag(true)).ok()?;
    Some(c)
}

/// The pieces of `px` compressed side by side.
fn pack_pieces(px: &[u8]) -> Option<Vec<Vec<u8>>> {
    let pieces: Vec<&[u8]> = px.chunks(PIECE).collect();
    // a few threads: this runs in the background while the next look may be building
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 4).clamp(1, 3).min(pieces.len().max(1));
    let out: Vec<Option<Vec<(usize, Vec<u8>)>>> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads)
            .map(|t| {
                let pieces = &pieces;
                s.spawn(move || {
                    let mut c = compressor()?;
                    pieces.iter().enumerate().skip(t).step_by(threads).map(|(i, p)| c.compress(p).ok().map(|z| (i, z))).collect::<Option<Vec<_>>>()
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().ok().flatten()).collect()
    });
    let mut all: Vec<(usize, Vec<u8>)> = out.into_iter().collect::<Option<Vec<_>>>()?.into_iter().flatten().collect();
    all.sort_by_key(|x| x.0);
    Some(all.into_iter().map(|x| x.1).collect())
}

fn write_picture(dir: &Path, b: &Big) {
    let path = picture_path(dir, &b.key);
    if path.is_file() {
        return;
    }
    let Some(pieces) = pack_pieces(&b.rgba) else { return };
    let mut out = Vec::with_capacity(pieces.iter().map(|p| p.len() + 8).sum::<usize>() + 32);
    out.extend_from_slice(PIC_MAGIC);
    out.extend_from_slice(&(b.rgba.len() as u64).to_le_bytes());
    out.extend_from_slice(&(pieces.len() as u32).to_le_bytes());
    for p in &pieces {
        out.extend_from_slice(&(p.len() as u64).to_le_bytes());
    }
    for p in &pieces {
        out.extend_from_slice(p);
    }
    write_atomic(&path, &out);
}

fn read_picture(dir: &Path, key: &Key, len: usize) -> Option<Vec<u8>> {
    let b = std::fs::read(picture_path(dir, key)).ok()?;
    if b.get(0..4)? != PIC_MAGIC || u64::from_le_bytes(b.get(4..12)?.try_into().ok()?) as usize != len {
        return None;
    }
    let n = u32::from_le_bytes(b.get(12..16)?.try_into().ok()?) as usize;
    if n != len.div_ceil(PIECE) {
        return None;
    }
    let mut at = 16 + n * 8;
    let mut src: Vec<&[u8]> = Vec::with_capacity(n);
    for i in 0..n {
        let l = u64::from_le_bytes(b.get(16 + i * 8..24 + i * 8)?.try_into().ok()?) as usize;
        src.push(b.get(at..at.checked_add(l)?)?);
        at += l;
    }
    let mut px = vec![0u8; len];
    let ok = {
        let dst: Vec<&mut [u8]> = px.chunks_mut(PIECE).collect();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8).min(n.max(1));
        let mut jobs: Vec<Vec<(&[u8], &mut [u8])>> = (0..threads).map(|_| Vec::new()).collect();
        for (i, (s, d)) in src.into_iter().zip(dst).enumerate() {
            jobs[i % threads].push((s, d));
        }
        std::thread::scope(|sc| {
            let hs: Vec<_> = jobs
                .into_iter()
                .map(|js| {
                    sc.spawn(move || {
                        let mut dz = zstd::bulk::Decompressor::new().ok()?;
                        for (s, d) in js {
                            let want = d.len();
                            if dz.decompress_to_buffer(s, d).ok()? != want {
                                return None;
                            }
                        }
                        Some(())
                    })
                })
                .collect();
            hs.into_iter().all(|h| h.join().ok().flatten().is_some())
        })
    };
    ok.then_some(px)
}

/// Keeps a built model: its pictures into the mod's store (those not there yet), then the model itself.
pub fn write(slot: &Slot, wire: &Wire, clips: &[huss_core::anim::Clip], agent: &Option<String>, warnings: &[String], links: &[(String, Option<String>, Option<String>)]) {
    // one model kept at a time (looks opened quickly one after another would otherwise share the disk)
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if std::fs::create_dir_all(&slot.pictures).is_err() {
        return;
    }
    for b in &wire.big {
        write_picture(&slot.pictures, b);
    }
    let mut body = Vec::new();
    put(&mut body, &wire.head);
    put(&mut body, &huss_core::pack::pack_clips(clips));
    put(&mut body, serde_json::json!({ "agent": agent, "warnings": warnings, "links": links }).to_string().as_bytes());
    let mut table = Vec::with_capacity(wire.big.len() * 28);
    for b in &wire.big {
        table.extend_from_slice(&b.index.to_le_bytes());
        table.extend_from_slice(&b.key);
        table.extend_from_slice(&(b.rgba.len() as u64).to_le_bytes());
    }
    put(&mut body, &table);
    let Some(z) = compressor().and_then(|mut c| c.compress(&body).ok()) else { return };
    let mut out = Vec::with_capacity(z.len() + slot.stamp.len() + 32);
    out.extend_from_slice(MAGIC);
    put(&mut out, slot.stamp.as_bytes());
    out.extend_from_slice(&(body.len() as u64).to_le_bytes());
    out.extend_from_slice(&z);
    write_atomic(&slot.file, &out);
}

/// The model kept in `slot`, when it was built from what the stamp says (and every picture of it reads back whole).
pub fn read(slot: &Slot) -> Option<Loaded> {
    let b = std::fs::read(&slot.file).ok()?;
    if b.get(0..4)? != MAGIC {
        return None;
    }
    let mut p = 4;
    if take(&b, &mut p)? != slot.stamp.as_bytes() {
        return None;
    }
    let len = u64::from_le_bytes(b.get(p..p + 8)?.try_into().ok()?) as usize;
    let body = zstd::bulk::decompress(b.get(p + 8..)?, len).ok()?;
    let mut q = 0;
    let head = take(&body, &mut q)?.to_vec();
    let clips = huss_core::pack::unpack_clips(take(&body, &mut q)?).ok()?;
    #[derive(serde::Deserialize)]
    struct Extra {
        agent: Option<String>,
        warnings: Vec<String>,
        links: Vec<(String, Option<String>, Option<String>)>,
    }
    let extra: Extra = serde_json::from_slice(take(&body, &mut q)?).ok()?;
    let table = take(&body, &mut q)?;
    let wanted: Vec<(u32, Key, usize)> = table
        .chunks_exact(28)
        .map(|e| (u32::from_le_bytes(e[0..4].try_into().unwrap()), e[4..20].try_into().unwrap(), u64::from_le_bytes(e[20..28].try_into().unwrap()) as usize))
        .collect();
    let mut big = Vec::with_capacity(wanted.len());
    for (index, key, len) in wanted {
        let px = read_picture(&slot.pictures, &key, len)?;
        big.push(Big { index, key, rgba: Arc::new(px) });
    }
    Some(Loaded { model: Default::default(), warnings: extra.warnings, clips, agent: extra.agent, links: extra.links, wire: Some(Wire { head, big }) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use huss_core::model::{Image, Model};

    #[test]
    fn kept_model_reads_back_the_same() {
        let dir = std::env::temp_dir().join(format!("huss-modelcache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // a picture a few pieces long (and not a whole number of them), one under the size kept apart
        let px = |w: u32, h: u32, s: u32| (0..w * h * 4).map(|i| (i.wrapping_mul(2654435761).wrapping_add(s) >> 13) as u8).collect::<Vec<u8>>();
        let m = Model {
            name: "kept".into(),
            positions: vec![[0.5, 1.0, 2.0]; 4],
            indices: vec![0, 1, 2, 2, 3, 0],
            images: vec![Image { width: 1500, height: 1100, rgba: px(1500, 1100, 1), ..Default::default() }, Image { width: 8, height: 8, rgba: px(8, 8, 2), ..Default::default() }, Image { width: 512, height: 512, linear: true, rgba: px(512, 512, 3), ..Default::default() }],
            ..Default::default()
        };
        let packed = huss_core::pack::pack(&m);
        let wire = Wire::from_model(m);
        let slot = Slot { file: dir.join("look").join("model.hwc"), pictures: dir.join("pictures"), stamp: "stamp 1".into() };
        std::fs::create_dir_all(dir.join("look")).unwrap();
        let clips = vec![huss_core::anim::Clip { name: "idle".into(), duration: 2.0, fps: 30.0, ..Default::default() }];
        write(&slot, &wire, &clips, &Some("Ellen".into()), &["a note".into()], &[("p".into(), None, Some("b".into()))]);
        let l = read(&slot).expect("kept model");
        let w2 = l.wire.as_ref().unwrap();
        assert!(l.model.positions.is_empty());
        assert_eq!(huss_core::pack::pack(&w2.to_model().unwrap()), packed);
        assert_eq!((l.agent.as_deref(), l.warnings.len(), l.clips.len(), l.links.len()), (Some("Ellen"), 1, 1, 1));
        // another stamp, or a picture gone or cut short: not used
        assert!(read(&Slot { stamp: "stamp 2".into(), ..slot.clone() }).is_none());
        let pic = picture_path(&slot.pictures, &w2.big[0].key);
        let bytes = std::fs::read(&pic).unwrap();
        std::fs::write(&pic, &bytes[..bytes.len() - 10]).unwrap();
        assert!(read(&slot).is_none());
        std::fs::remove_file(&pic).unwrap();
        assert!(read(&slot).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
