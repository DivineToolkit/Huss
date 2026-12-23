//! A model as sent to the page, with its large pictures kept apart from the rest: the page's renderer copies only
//! the small part (the `pack` of the model with those pictures left empty) into its own memory and hands each
//! picture to the GPU straight from the reply, and a picture the page already holds (by its content key) is not
//! sent again (a ZZZ toggle changes a few parts, rarely a picture).
//!
//! Layout (little-endian):
//! ```text
//! "HUSW"  u32 version  u32 head length  u32 picture count
//! head    a pack::pack of the model, each large picture's pixels left out (its size and flags kept)
//!         zero bytes to a multiple of 8
//! per picture, 40 bytes: u32 image index, u32 flags (1: pixels are in this reply), 16-byte content key,
//!         u64 offset of its pixels in the reply, u64 their length
//! pixels  each at a multiple of 8
//! ```

use crate::model::{Image, Model};
use std::sync::Arc;

const MAGIC: &[u8; 4] = b"HUSW";
pub const VERSION: u32 = 1;
/// Pictures with more pixel bytes than this go apart (128 x 128 and smaller stay in the head).
pub const BIG: usize = 64 << 10;
const ENTRY: usize = 40;

/// What a picture holds: a hash of its size and pixels.
pub type Key = [u8; 16];

pub fn key_hex(k: &Key) -> String {
    k.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn key_from_hex(s: &str) -> Option<Key> {
    if s.len() != 32 {
        return None;
    }
    let mut k = [0u8; 16];
    for (i, b) in k.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(k)
}

/// A large picture of a wire model.
#[derive(Clone)]
pub struct Big {
    pub index: u32,
    pub key: Key,
    pub rgba: Arc<Vec<u8>>,
}

/// A model split for sending: the head (packed, without the large pictures' pixels) and those pictures.
#[derive(Clone)]
pub struct Wire {
    pub head: Vec<u8>,
    pub big: Vec<Big>,
}

fn pad8(n: usize) -> usize {
    n.div_ceil(8) * 8
}

fn mix(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^ (x >> 33)
}

/// Two independent 64-bit hashes of `b` (seeded by its place in the picture).
fn hash_chunk(b: &[u8], seed: u64) -> (u64, u64) {
    let (mut h1, mut h2) = (mix(seed ^ 0x9e37_79b9_7f4a_7c15), mix(seed ^ 0xc2b2_ae3d_27d4_eb4f));
    let mut words = b.chunks_exact(8);
    for w in &mut words {
        let v = u64::from_le_bytes(w.try_into().unwrap());
        h1 = (h1 ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
        h2 = (h2.wrapping_add(v)).wrapping_mul(0xff51_afd7_ed55_8ccd).rotate_left(31) ^ v;
    }
    let mut tail = [0u8; 8];
    let r = words.remainder();
    tail[..r.len()].copy_from_slice(r);
    let v = u64::from_le_bytes(tail) ^ ((r.len() as u64) << 59);
    h1 = (h1 ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
    h2 = (h2.wrapping_add(v)).wrapping_mul(0xff51_afd7_ed55_8ccd).rotate_left(31) ^ v;
    (mix(h1 ^ b.len() as u64), mix(h2.wrapping_add(b.len() as u64)))
}

const CHUNK: usize = 1 << 20;

/// The content key of a picture: its size and pixels (`chunk_hashes` from `hash_chunk` over 1 MiB pieces in order).
fn key_of(img_w: u32, img_h: u32, chunk_hashes: &[(u64, u64)]) -> Key {
    let (mut a, mut b) = (mix(((img_w as u64) << 32) | img_h as u64), mix((img_h as u64) << 32 | img_w as u64 ^ 0x5bd1_e995));
    for &(x, y) in chunk_hashes {
        a = mix(a ^ x).wrapping_add(0x9e37_79b9_7f4a_7c15);
        b = mix(b.wrapping_add(y)) ^ 0x2545_f491_4f6c_dd1d;
    }
    let mut k = [0u8; 16];
    k[..8].copy_from_slice(&mix(a ^ b.rotate_left(7)).to_le_bytes());
    k[8..].copy_from_slice(&mix(b ^ a.rotate_left(13)).to_le_bytes());
    k
}

/// The content key of one picture (single-threaded; `Wire::from_model` hashes side by side).
pub fn key(img: &Image) -> Key {
    let hs: Vec<(u64, u64)> = img.rgba.chunks(CHUNK).enumerate().map(|(i, c)| hash_chunk(c, i as u64)).collect();
    key_of(img.width, img.height, &hs)
}

/// Whether picture `t` of `m` is drawn: Deadlock's placeholders (1x1, clear black) are left out, other 1x1 images
/// are a skin's solid colours. (The renderer's rule, here so the backend sends only what it draws.)
pub fn usable(m: &Model, t: Option<u32>) -> Option<u32> {
    t.filter(|&t| m.images.get(t as usize).is_some_and(|i| !(m.lit && i.width <= 1 && i.height <= 1 && i.rgba.iter().all(|&v| v == 0))))
}

/// Every (picture, as sRGB colour) the renderer puts on the GPU for `m`, in the order its parts first use them:
/// colour maps as sRGB; normal, ORM and the game's light and material maps as data.
pub fn wanted_views(m: &Model) -> Vec<(u32, bool)> {
    let mut out: Vec<(u32, bool)> = Vec::new();
    let mut add = |t: Option<u32>, srgb: bool| {
        if let Some(t) = usable(m, t)
            && !out.contains(&(t, srgb))
        {
            out.push((t, srgb));
        }
    };
    for p in &m.parts {
        add(p.texture, true);
        add(p.normal_tex, false);
        add(p.orm_tex, false);
        if let Some(g) = p.game_material.as_deref().filter(|_| m.toon) {
            add(g.light_tex, false);
            add(g.material_tex, false);
        }
    }
    out
}

/// The header fields of a wire reply's first 16 bytes: (head length, picture count).
pub fn header(b: &[u8]) -> Result<(usize, usize), String> {
    if b.len() < 16 || &b[0..4] != MAGIC {
        return Err("not a Huss wire model".into());
    }
    let v = u32::from_le_bytes(b[4..8].try_into().unwrap());
    if v != VERSION {
        return Err(format!("wire model version {v}, expected {VERSION}"));
    }
    Ok((u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize, u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize))
}

/// Where the picture table starts, after a head of `head_len` bytes.
pub fn table_at(head_len: usize) -> usize {
    16 + pad8(head_len)
}

pub fn table_len(count: usize) -> usize {
    count * ENTRY
}

/// One picture of a reply, as its table says.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub index: u32,
    pub inline: bool,
    pub key: Key,
    pub offset: usize,
    pub len: usize,
}

pub fn entries(table: &[u8]) -> Vec<Entry> {
    table
        .chunks_exact(ENTRY)
        .map(|e| Entry {
            index: u32::from_le_bytes(e[0..4].try_into().unwrap()),
            inline: u32::from_le_bytes(e[4..8].try_into().unwrap()) & 1 != 0,
            key: e[8..24].try_into().unwrap(),
            offset: u64::from_le_bytes(e[24..32].try_into().unwrap()) as usize,
            len: u64::from_le_bytes(e[32..40].try_into().unwrap()) as usize,
        })
        .collect()
}

impl Wire {
    /// Splits `m`: its large pictures' pixels move out (not copied) and are hashed side by side.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_model(mut m: Model) -> Wire {
        let mut big: Vec<(u32, u32, u32, Vec<u8>)> = Vec::new();
        for (i, img) in m.images.iter_mut().enumerate() {
            if img.rgba.len() > BIG {
                big.push((i as u32, img.width, img.height, std::mem::take(&mut img.rgba)));
            }
        }
        // 1 MiB pieces of every picture, hashed by a few threads
        let jobs: Vec<(usize, usize)> = big.iter().enumerate().flat_map(|(b, x)| (0..x.3.len().div_ceil(CHUNK)).map(move |c| (b, c))).collect();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16).min(jobs.len().max(1));
        let mut hashes: Vec<Vec<(u64, u64)>> = big.iter().map(|x| vec![(0, 0); x.3.len().div_ceil(CHUNK)]).collect();
        let done: Vec<Vec<(usize, usize, (u64, u64))>> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..threads)
                .map(|t| {
                    let (jobs, big) = (&jobs, &big);
                    s.spawn(move || jobs.iter().skip(t).step_by(threads).map(|&(b, c)| (b, c, hash_chunk(&big[b].3[c * CHUNK..((c + 1) * CHUNK).min(big[b].3.len())], c as u64))).collect())
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for (b, c, h) in done.into_iter().flatten() {
            hashes[b][c] = h;
        }
        let head = crate::pack::pack(&m);
        let big = big.into_iter().zip(hashes).map(|((index, w, h, rgba), hs)| Big { index, key: key_of(w, h, &hs), rgba: Arc::new(rgba) }).collect();
        Wire { head, big }
    }

    /// The model again, pictures and all (copies the pixels).
    pub fn to_model(&self) -> Result<Model, String> {
        let mut m = crate::pack::unpack(&self.head)?;
        for b in &self.big {
            let img = m.images.get_mut(b.index as usize).ok_or("wire picture out of range")?;
            img.rgba = (*b.rgba).clone();
        }
        Ok(m)
    }

    /// Bytes of the reply leaving out the pictures `have` says the page holds.
    pub fn len(&self, have: &dyn Fn(&Key) -> bool) -> usize {
        let mut n = table_at(self.head.len()) + table_len(self.big.len());
        for b in &self.big {
            if !have(&b.key) {
                n = pad8(n) + b.rgba.len();
            }
        }
        n
    }

    /// Writes the reply into `dst` (exactly `len(have)` bytes); the pixels are copied by a few threads.
    pub fn write(&self, have: &dyn Fn(&Key) -> bool, dst: &mut [u8]) {
        let total = dst.len();
        dst[0..4].copy_from_slice(MAGIC);
        dst[4..8].copy_from_slice(&VERSION.to_le_bytes());
        dst[8..12].copy_from_slice(&(self.head.len() as u32).to_le_bytes());
        dst[12..16].copy_from_slice(&(self.big.len() as u32).to_le_bytes());
        dst[16..16 + self.head.len()].copy_from_slice(&self.head);
        let t = table_at(self.head.len());
        dst[16 + self.head.len()..t].fill(0);
        let mut at = t + table_len(self.big.len());
        let mut copies: Vec<(usize, &[u8])> = Vec::new();
        for (i, b) in self.big.iter().enumerate() {
            let e = &mut dst[t + i * ENTRY..t + (i + 1) * ENTRY];
            let inline = !have(&b.key);
            let (off, len) = if inline {
                let start = pad8(at);
                at = start + b.rgba.len();
                copies.push((start, &b.rgba[..]));
                (start, b.rgba.len())
            } else {
                (0, 0)
            };
            e[0..4].copy_from_slice(&b.index.to_le_bytes());
            e[4..8].copy_from_slice(&(inline as u32).to_le_bytes());
            e[8..24].copy_from_slice(&b.key);
            e[24..32].copy_from_slice(&(off as u64).to_le_bytes());
            e[32..40].copy_from_slice(&(len as u64).to_le_bytes());
        }
        assert_eq!(at, total, "wire length");
        // the gaps before each picture (padding) are zeroed, then the pixels copied in 4 MiB pieces side by side
        let mut prev = t + table_len(self.big.len());
        for &(start, px) in &copies {
            dst[prev..start].fill(0);
            prev = start + px.len();
        }
        copy_parallel(dst, &copies);
    }
}

/// Copies each `(offset, bytes)` into `dst`, in pieces spread over a few threads.
fn copy_parallel(dst: &mut [u8], copies: &[(usize, &[u8])]) {
    const PIECE: usize = 4 << 20;
    let mut pieces: Vec<(&mut [u8], &[u8])> = Vec::new();
    // split dst into the disjoint target ranges, in order
    let mut order: Vec<&(usize, &[u8])> = copies.iter().collect();
    order.sort_by_key(|c| c.0);
    let mut rest: &mut [u8] = dst;
    let mut base = 0usize;
    for &&(start, px) in &order {
        let (_, tail) = std::mem::take(&mut rest).split_at_mut(start - base);
        let (target, after) = tail.split_at_mut(px.len());
        for (d, s) in target.chunks_mut(PIECE).zip(px.chunks(PIECE)) {
            pieces.push((d, s));
        }
        rest = after;
        base = start + px.len();
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8).min(pieces.len().max(1));
        if threads > 1 {
            let per = pieces.len().div_ceil(threads);
            std::thread::scope(|s| {
                for group in pieces.chunks_mut(per) {
                    s.spawn(move || {
                        for (d, src) in group.iter_mut() {
                            d.copy_from_slice(src);
                        }
                    });
                }
            });
            return;
        }
    }
    for (d, s) in pieces {
        d.copy_from_slice(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        let img = |w: u32, h: u32, seed: u8| Image { width: w, height: h, has_alpha: seed % 2 == 0, linear: seed % 3 == 0, rgba: (0..w * h * 4).map(|i| (i as u8).wrapping_mul(seed).wrapping_add(seed)).collect() };
        Model { name: "t".into(), positions: vec![[1.0, 2.0, 3.0]; 5], indices: vec![0, 1, 2], images: vec![img(256, 256, 3), img(1, 1, 7), img(300, 200, 5), img(64, 64, 9), img(256, 256, 3)], ..Default::default() }
    }

    fn reader(b: &[u8]) -> (Model, Vec<Entry>) {
        let (hl, n) = header(b).unwrap();
        let head = crate::pack::unpack(&b[16..16 + hl]).unwrap();
        let t = table_at(hl);
        (head, entries(&b[t..t + table_len(n)]))
    }

    #[test]
    fn round_trip_with_and_without_pictures() {
        let m = model();
        let packed = crate::pack::pack(&m);
        let w = Wire::from_model(m.clone());
        // the small pictures stay in the head; equal pictures get equal keys
        assert_eq!(w.big.iter().map(|b| b.index).collect::<Vec<_>>(), vec![0, 2, 4]);
        assert_eq!(w.big[0].key, w.big[2].key);
        assert_ne!(w.big[0].key, w.big[1].key);
        assert_eq!(w.big[0].key, key(&m.images[0]));
        assert_eq!(crate::pack::pack(&w.to_model().unwrap()), packed);
        let none = |_: &Key| false;
        let mut b = vec![0xaau8; w.len(&none)];
        w.write(&none, &mut b);
        let (head, es) = reader(&b);
        assert_eq!(head.images[1].rgba, m.images[1].rgba);
        assert!(head.images[0].rgba.is_empty() && head.images[0].width == 256);
        for e in &es {
            assert!(e.inline && e.offset % 8 == 0);
            assert_eq!(&b[e.offset..e.offset + e.len], &m.images[e.index as usize].rgba[..]);
        }
        // the page holding picture 0 (and so 4): only picture 2's pixels come
        let k0 = w.big[0].key;
        let have = move |k: &Key| *k == k0;
        let mut b2 = vec![0u8; w.len(&have)];
        w.write(&have, &mut b2);
        let (_, es2) = reader(&b2);
        assert_eq!(es2.iter().map(|e| e.inline).collect::<Vec<_>>(), vec![false, true, false]);
        assert_eq!(b2.len(), table_at(header(&b2).unwrap().0) + table_len(3) + 300 * 200 * 4);
        assert_eq!(key_from_hex(&key_hex(&k0)), Some(k0));
    }

    #[test]
    fn keys_tell_one_byte_apart() {
        let mut m = model();
        let a = key(&m.images[2]);
        m.images[2].rgba[123_457] ^= 1;
        assert_ne!(a, key(&m.images[2]));
        // the same pixels at another size are another picture
        let mut i = m.images[0].clone();
        (i.width, i.height) = (128, 512);
        assert_ne!(key(&i), key(&m.images[0]));
    }
}
