//! Decoded textures, kept between loads: switching a mod's look (or opening another model of the same mod) reads
//! the same 4K maps again, and decoding one takes far longer than copying it. Keyed by the file's identity (its
//! path with size and date, see `Source::identity`), so an edited texture is read afresh. The cache holds at most
//! `BUDGET` bytes, the least recently used going first; a load keeps its own textures alive (`prefetch`) however
//! many there are.

use crate::dds;
use crate::source::Source;
use huss_core::model::Image;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// 1 GiB: sixteen 4K maps, about one mod's worth.
const BUDGET: usize = 1 << 30;

#[derive(Default)]
struct Cache {
    /// identity -> (image, last use)
    entries: HashMap<String, (Arc<Image>, u64)>,
    clock: u64,
    bytes: usize,
}

fn cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(Default::default)
}

impl Cache {
    fn get(&mut self, key: &str) -> Option<Arc<Image>> {
        self.clock += 1;
        let now = self.clock;
        self.entries.get_mut(key).map(|e| {
            e.1 = now;
            e.0.clone()
        })
    }

    fn put(&mut self, key: String, img: Arc<Image>, budget: usize) {
        self.clock += 1;
        let now = self.clock;
        let size = img.rgba.len();
        if size > budget {
            return;
        }
        if let Some(old) = self.entries.insert(key.clone(), (img, now)) {
            self.bytes -= old.0.rgba.len();
        }
        self.bytes += size;
        while self.bytes > budget {
            let Some(oldest) = self.entries.iter().filter(|(k, _)| **k != key).min_by_key(|(_, v)| v.1).map(|(k, _)| k.clone()) else { break };
            if let Some(e) = self.entries.remove(&oldest) {
                self.bytes -= e.0.rgba.len();
            }
        }
    }
}

fn get(key: &str) -> Option<Arc<Image>> {
    cache().lock().unwrap().get(key)
}

fn put(key: String, img: Arc<Image>) {
    cache().lock().unwrap().put(key, img, BUDGET);
}

/// Texture `rel` of `src` decoded with its alpha (as `dds::decode(_, true)`), from the cache when it is there.
pub(crate) fn decoded(src: &Source, rel: &str) -> Result<Arc<Image>, String> {
    let key = src.identity(rel);
    if let Some(i) = key.as_deref().and_then(get) {
        return Ok(i);
    }
    let bytes = src.read(rel).map_err(|e| e.to_string())?;
    let img = Arc::new(dds::decode(&bytes, true)?);
    drop(bytes);
    if let Some(k) = key {
        put(k, img.clone());
    }
    Ok(img)
}

/// Decodes the DDS textures among `rels` side by side (those already decoded come from the cache); `progress` gets
/// (done, total) on the calling thread. Returns them by identity, for the load to hold while it builds the model.
pub(crate) fn prefetch(src: &Source, rels: &[String], progress: &dyn Fn(usize, usize)) -> HashMap<String, Arc<Image>> {
    let mut todo: Vec<(String, String)> = Vec::new();
    for r in rels {
        if !r.to_lowercase().ends_with(".dds") {
            continue;
        }
        if let Some(id) = src.identity(r)
            && !todo.iter().any(|(i, _)| *i == id)
        {
            todo.push((id, r.clone()));
        }
    }
    let out: Mutex<HashMap<String, Arc<Image>>> = Mutex::new(HashMap::new());
    if todo.is_empty() {
        return out.into_inner().unwrap();
    }
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    // a few at once: each decode already splits its rows over the cores, this keeps the disk reads overlapped
    let workers = todo.len().min(3);
    std::thread::scope(|sc| {
        for _ in 0..workers {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((id, rel)) = todo.get(i) else { break };
                    if let Ok(img) = decoded(src, rel) {
                        out.lock().unwrap().insert(id.clone(), img);
                    }
                    done.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
        loop {
            let d = done.load(Ordering::Relaxed);
            progress(d, todo.len());
            if d >= todo.len() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });
    out.into_inner().unwrap()
}

/// A file's identity for the cache: what it is read as, its path, size and date. None when it is not there.
fn file_key(kind: &str, path: &std::path::Path) -> Option<String> {
    let m = std::fs::metadata(path).ok()?;
    let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    Some(format!("{kind}|{}|{}|{t}", path.to_string_lossy().to_lowercase(), m.len()))
}

/// A PNG file decoded (`flip`: bottom row first, see `material::png_from`), from the cache when it is there.
pub(crate) fn png(path: &std::path::Path, flip: bool) -> Result<Arc<Image>, String> {
    let key = file_key(if flip { "png-flip" } else { "png" }, path);
    if let Some(i) = key.as_deref().and_then(get) {
        return Ok(i);
    }
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let img = Arc::new(crate::material::png_from(std::io::BufReader::new(file), flip)?);
    if let Some(k) = key {
        put(k, img.clone());
    }
    Ok(img)
}

/// A texture file (DDS, or PNG / JPEG as `dds::decode` takes them) decoded with its alpha, from the cache when it is
/// there.
pub(crate) fn dds_file(path: &std::path::Path) -> Result<Arc<Image>, String> {
    let key = file_key("dds", path);
    if let Some(i) = key.as_deref().and_then(get) {
        return Ok(i);
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let img = Arc::new(dds::decode(&bytes, true)?);
    if let Some(k) = key {
        put(k, img.clone());
    }
    Ok(img)
}

/// Decodes texture files side by side into the cache ahead of a load that will ask for them one by one: (path,
/// PNG flipped) or (path, None) for a DDS. Returns them, for the load to hold while it builds the model.
pub(crate) fn prefetch_files(files: &[(std::path::PathBuf, Option<bool>)]) -> Vec<Arc<Image>> {
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<Arc<Image>>> = Mutex::new(Vec::new());
    let workers = files.len().min(std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 6));
    std::thread::scope(|sc| {
        for _ in 0..workers {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((p, flip)) = files.get(i) else { break };
                    let got = match flip {
                        Some(f) => png(p, *f),
                        None => dds_file(p),
                    };
                    if let Ok(img) = got {
                        out.lock().unwrap().push(img);
                    }
                }
            });
        }
    });
    out.into_inner().unwrap()
}

/// A colour map from a decoded texture: its alpha kept (`alpha`) or read as 255, as `dds::decode` gives it.
pub(crate) fn colour(raw: &Image, alpha: bool) -> Image {
    let mut img = raw.clone();
    if !alpha {
        for a in img.rgba.iter_mut().skip(3).step_by(4) {
            *a = 255;
        }
    }
    img.has_alpha = alpha;
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(n: usize) -> Arc<Image> {
        Arc::new(Image { width: 1, height: 1, has_alpha: true, linear: false, rgba: vec![0; n] })
    }

    #[test]
    fn keeps_to_the_budget_dropping_the_oldest() {
        let mut c = Cache::default();
        for k in ["a", "b", "c", "d"] {
            c.put(k.into(), img(25), 100);
        }
        assert!(c.get("a").is_some());
        c.put("e".into(), img(25), 100);
        // b was the least recently used
        assert!(c.get("b").is_none());
        assert!(c.get("a").is_some() && c.get("e").is_some());
        assert_eq!(c.bytes, 100);
        c.put("big".into(), img(101), 100);
        assert!(c.get("big").is_none());
    }

    #[test]
    fn colour_sets_alpha() {
        let raw = Image { width: 1, height: 1, has_alpha: true, linear: false, rgba: vec![1, 2, 3, 4] };
        assert_eq!(colour(&raw, false).rgba, vec![1, 2, 3, 255]);
        assert!(!colour(&raw, false).has_alpha);
        assert_eq!(colour(&raw, true).rgba, vec![1, 2, 3, 4]);
    }
}
