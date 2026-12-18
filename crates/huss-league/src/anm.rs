//! League animations (.anm) of every flavour (formats/anm.js): compressed `r3d2canm`, and
//! `r3d2anmd` v5, v4 and legacy. The result is a [`huss_core::anim::Clip`] in model space
//! (X mirrored: t = (-x, y, z), q = (x, -y, -z, w)); the mirror commutes with every interpolation.
//!
//! Compressed clips keep their keys and use the League curve ([`Interp::LeagueCurve`], or
//! [`Interp::LeagueCurveParam`] when flags & 4). Palette clips (v5/v4/legacy) are sampled per frame
//! in anm.js; here every frame becomes a key at f / fps, so [`Interp::Linear`] reproduces
//! paletteClip exactly. Jump caches are ignored, as anm.js does.

use crate::reader::{err, u16_at, Reader, Result};
use huss_core::anim::{Clip, Interp, Keys, Track};
use huss_core::hash::elf;

const SQRT2: f32 = std::f32::consts::SQRT_2;
const INV_SQRT2: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Riot's 48-bit "smallest three" quaternion (x, y, z, w).
fn decode_quat(w0: u16, w1: u16, w2: u16) -> [f32; 4] {
    let (w0, w1, w2) = (w0 as u32, w1 as u32, w2 as u32);
    let bits_lo = w0 | (w1 << 16);
    let max_index = (w2 >> 13) & 3;
    let va = ((w2 & 0x1fff) << 2) | (w1 >> 14);
    let vb = (bits_lo >> 15) & 0x7fff;
    let vc = w0 & 0x7fff;
    // anm.js computes in doubles and stores into a Float32Array
    let f = |v: u32| (v as f64 / 32767.0) * SQRT2 as f64 - INV_SQRT2 as f64;
    let (a, b, c) = (f(va), f(vb), f(vc));
    let d = (1.0 - (a * a + b * b + c * c)).max(0.0).sqrt();
    let q = match max_index {
        0 => [d, a, b, c],
        1 => [a, d, b, c],
        2 => [a, b, d, c],
        _ => [a, b, c, d],
    };
    [q[0] as f32, q[1] as f32, q[2] as f32, q[3] as f32]
}

fn mirror_t(v: [f32; 3]) -> [f32; 3] {
    [-v[0], v[1], v[2]]
}

fn mirror_q(q: [f32; 4]) -> [f32; 4] {
    [q[0], -q[1], -q[2], q[3]]
}

/// Parses an .anm. `name`/`path` are copied into the clip.
pub fn parse(data: &[u8]) -> Result<Clip> {
    let mut r = Reader::new(data);
    let magic = r.fixed_str(8)?;
    let version = r.u32()?;
    match magic.as_str() {
        "r3d2canm" => parse_compressed(&mut r),
        "r3d2anmd" => match version {
            5 => parse_v5(&mut r),
            4 => parse_v4(&mut r),
            _ => parse_legacy(&mut r),
        },
        _ => err(format!("Not an .anm file (unknown magic \"{magic}\")")),
    }
}

fn parse_compressed(r: &mut Reader) -> Result<Clip> {
    r.u32()?; // resource size
    r.u32()?; // format token
    let flags = r.u32()?;
    let joint_count = r.i32()?.max(0) as usize;
    let frame_count = r.i32()?.max(0) as usize;
    r.i32()?; // jump cache count
    let duration = r.f32()?;
    let fps = r.f32()?;
    r.skip(6 * 4);
    let t_min = r.floats::<3>()?;
    let t_max = r.floats::<3>()?;
    let s_min = r.floats::<3>()?;
    let s_max = r.floats::<3>()?;
    let frames_offset = r.i32()?;
    r.i32()?; // jump caches
    let hashes_offset = r.i32()?;
    if frames_offset <= 0 || hashes_offset <= 0 {
        return err("Compressed animation has no frame data");
    }
    let buf = r.buf;
    let mut hr = Reader::new(buf);
    hr.seek(hashes_offset as usize + 12);
    let mut tracks: Vec<Track> = Vec::with_capacity(joint_count);
    for _ in 0..joint_count {
        tracks.push(Track { bone_hash: hr.u32()?, ..Default::default() });
    }
    let base = frames_offset as usize + 12;
    if base + frame_count * 10 > buf.len() {
        return err("Compressed animation is cut short");
    }
    let dur = duration as f64;
    for i in 0..frame_count {
        let p = base + i * 10;
        let bits = u16_at(buf, p + 2);
        let joint = (bits & 0x3fff) as usize;
        let kind = bits >> 14;
        if joint >= joint_count || kind > 2 {
            continue;
        }
        // times are float32 in anm.js (Float32Array)
        let time = ((u16_at(buf, p) as f64 / 65535.0) * dur) as f32;
        let (a, b, c) = (u16_at(buf, p + 4), u16_at(buf, p + 6), u16_at(buf, p + 8));
        let tr = &mut tracks[joint];
        match kind {
            0 => {
                tr.r.times.push(time);
                tr.r.values.push(mirror_q(decode_quat(a, b, c)));
            }
            _ => {
                let (mn, mx) = if kind == 1 { (t_min, t_max) } else { (s_min, s_max) };
                let q = |k: usize, v: u16| (mn[k] as f64 + (mx[k] as f64 - mn[k] as f64) * (v as f64 / 65535.0)) as f32;
                let v = [q(0, a), q(1, b), q(2, c)];
                if kind == 1 {
                    tr.t.times.push(time);
                    tr.t.values.push(mirror_t(v));
                } else {
                    tr.s.times.push(time);
                    tr.s.values.push(v);
                }
            }
        }
    }
    for tr in &mut tracks {
        sort_keys(&mut tr.t);
        sort_keys(&mut tr.r);
        sort_keys(&mut tr.s);
    }
    Ok(Clip {
        duration,
        fps,
        interp: if flags & 4 != 0 { Interp::LeagueCurveParam } else { Interp::LeagueCurve },
        tracks,
        ..Default::default()
    })
}

/// anm.js ensureSorted: stable sort by time when out of order.
fn sort_keys<T: Copy>(k: &mut Keys<T>) {
    if k.times.windows(2).all(|w| w[1] >= w[0]) {
        return;
    }
    let mut order: Vec<usize> = (0..k.times.len()).collect();
    order.sort_by(|&a, &b| k.times[a].partial_cmp(&k.times[b]).unwrap_or(std::cmp::Ordering::Equal));
    k.times = order.iter().map(|&i| k.times[i]).collect();
    k.values = order.iter().map(|&i| k.values[i]).collect();
}

struct Header {
    track_count: usize,
    frame_count: usize,
    fps: f32,
    hashes_offset: i32,
    vectors_offset: i32,
    quats_offset: i32,
    frames_offset: i32,
}

fn read_header(r: &mut Reader) -> Result<Header> {
    for _ in 0..4 {
        r.u32()?;
    }
    let track_count = r.i32()?.max(0) as usize;
    let frame_count = r.i32()?.max(0) as usize;
    let frame_duration = r.f32()?;
    let hashes_offset = r.i32()?;
    r.i32()?;
    r.i32()?;
    let vectors_offset = r.i32()?;
    let quats_offset = r.i32()?;
    let frames_offset = r.i32()?;
    Ok(Header {
        track_count,
        frame_count,
        // anm.js: 1 / frameDuration in doubles
        fps: if frame_duration > 0.0 { (1.0 / frame_duration as f64) as f32 } else { 30.0 },
        hashes_offset,
        vectors_offset,
        quats_offset,
        frames_offset,
    })
}

fn count(a: i32, b: i32, size: i32) -> usize {
    ((b - a) as f64 / size as f64).floor().max(0.0) as usize
}

/// Palette frames (vector T, vector S, quat R per track per frame) → one key per frame.
fn palette_clip(h: &Header, hashes: &[u32], vectors: &[[f32; 3]], quats: &[[f32; 4]], frames: &[[u16; 3]]) -> Result<Clip> {
    let (fc, tc) = (h.frame_count, h.track_count);
    let duration = if fc > 1 { ((fc - 1) as f64 / h.fps as f64) as f32 } else { 0.0 };
    let times: Vec<f32> = (0..fc).map(|f| (f as f64 / h.fps as f64) as f32).collect();
    let vec = |i: u16| vectors.get(i as usize).copied().ok_or_else(|| crate::reader::Error("animation frame points past its data".into()));
    let quat = |i: u16| quats.get(i as usize).copied().ok_or_else(|| crate::reader::Error("animation frame points past its data".into()));
    // anm.js samples hashes.length tracks, reading frames by track index
    let n = tc.min(hashes.len());
    let mut tracks = Vec::with_capacity(n);
    for t in 0..n {
        let mut tr = Track { bone_hash: hashes[t], ..Default::default() };
        for f in 0..fc {
            let [ti, si, ri] = frames[f * tc + t];
            tr.t.values.push(mirror_t(vec(ti)?));
            tr.s.values.push(vec(si)?);
            tr.r.values.push(mirror_q(quat(ri)?));
        }
        tr.t.times = times.clone();
        tr.s.times = times.clone();
        tr.r.times = times.clone();
        tracks.push(tr);
    }
    Ok(Clip { duration, fps: h.fps, interp: Interp::Linear, tracks, ..Default::default() })
}

fn parse_v5(r: &mut Reader) -> Result<Clip> {
    let h = read_header(r)?;
    let hash_count = count(h.hashes_offset, h.frames_offset, 4);
    let vec_count = count(h.vectors_offset, h.quats_offset, 12);
    let quat_count = count(h.quats_offset, h.hashes_offset, 6);
    r.seek(h.hashes_offset as usize + 12);
    let mut hashes = Vec::with_capacity(hash_count);
    for _ in 0..hash_count {
        hashes.push(r.u32()?);
    }
    r.seek(h.vectors_offset as usize + 12);
    let mut vectors = Vec::with_capacity(vec_count);
    for _ in 0..vec_count {
        vectors.push(r.floats::<3>()?);
    }
    r.seek(h.quats_offset as usize + 12);
    let mut quats = Vec::with_capacity(quat_count);
    for _ in 0..quat_count {
        let (a, b, c) = (r.u16()?, r.u16()?, r.u16()?);
        quats.push(decode_quat(a, b, c));
    }
    r.seek(h.frames_offset as usize + 12);
    let mut frames = Vec::with_capacity(h.frame_count * h.track_count);
    for _ in 0..h.frame_count * h.track_count {
        frames.push([r.u16()?, r.u16()?, r.u16()?]);
    }
    palette_clip(&h, &hashes, &vectors, &quats, &frames)
}

fn parse_v4(r: &mut Reader) -> Result<Clip> {
    let h = read_header(r)?;
    let vec_count = count(h.vectors_offset, h.quats_offset, 12);
    let quat_count = count(h.quats_offset, h.frames_offset, 16);
    r.seek(h.vectors_offset as usize + 12);
    let mut vectors = Vec::with_capacity(vec_count);
    for _ in 0..vec_count {
        vectors.push(r.floats::<3>()?);
    }
    r.seek(h.quats_offset as usize + 12);
    let mut quats = Vec::with_capacity(quat_count);
    for _ in 0..quat_count {
        quats.push(r.floats::<4>()?);
    }
    let mut hashes = vec![0u32; h.track_count];
    let mut frames = vec![[0u16; 3]; h.frame_count * h.track_count];
    r.seek(h.frames_offset as usize + 12);
    for f in 0..h.frame_count {
        for t in 0..h.track_count {
            let hash = r.u32()?;
            if f == 0 {
                hashes[t] = hash;
            }
            frames[f * h.track_count + t] = [r.u16()?, r.u16()?, r.u16()?];
            r.u16()?;
        }
    }
    palette_clip(&h, &hashes, &vectors, &quats, &frames)
}

fn parse_legacy(r: &mut Reader) -> Result<Clip> {
    r.u32()?; // skeleton id
    let track_count = r.i32()?.max(0) as usize;
    let frame_count = r.i32()?.max(0) as usize;
    let fps = match r.i32()? {
        0 => 30.0,
        f => f as f32,
    };
    let times: Vec<f32> = (0..frame_count).map(|f| (f as f64 / fps as f64) as f32).collect();
    let mut tracks = Vec::with_capacity(track_count);
    for _ in 0..track_count {
        let mut tr = Track { bone_hash: elf(&r.fixed_str(32)?), ..Default::default() };
        r.u32()?; // flags
        for _ in 0..frame_count {
            tr.r.values.push(mirror_q(r.floats::<4>()?));
            tr.t.values.push(mirror_t(r.floats::<3>()?));
        }
        tr.r.times = times.clone();
        tr.t.times = times.clone();
        tracks.push(tr);
    }
    let duration = if frame_count > 1 { ((frame_count - 1) as f64 / fps as f64) as f32 } else { 0.0 };
    Ok(Clip { duration, fps, interp: Interp::Linear, tracks, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quant(q: [f32; 4]) -> (u16, u16, u16) {
        // inverse of decode_quat for tests: drop the largest component
        let (mut mi, mut mv) = (0, -1.0f32);
        for (i, v) in q.iter().enumerate() {
            if v.abs() > mv {
                mv = v.abs();
                mi = i;
            }
        }
        let s = if q[mi] < 0.0 { -1.0 } else { 1.0 };
        let rest: Vec<f32> = (0..4).filter(|&i| i != mi).map(|i| q[i] * s).collect();
        let enc = |v: f32| (((v + INV_SQRT2) / SQRT2) * 32767.0).round() as u64;
        let (a, b, c) = (enc(rest[0]), enc(rest[1]), enc(rest[2]));
        let bits: u64 = c | (b << 15) | (a << 30) | ((mi as u64) << 45);
        ((bits & 0xffff) as u16, ((bits >> 16) & 0xffff) as u16, ((bits >> 32) & 0xffff) as u16)
    }

    #[test]
    fn quat_round_trip() {
        for q in [[0.0, 0.0, 0.0, 1.0], [0.5, 0.5, 0.5, 0.5], [0.1825742, 0.3651484, 0.5477226, 0.7302967]] {
            let (a, b, c) = quant(q);
            let d = decode_quat(a, b, c);
            for k in 0..4 {
                assert!((d[k] - q[k]).abs() < 1e-3, "{q:?} -> {d:?}");
            }
        }
    }

    fn put_u32(b: &mut Vec<u8>, v: u32) {
        b.extend_from_slice(&v.to_le_bytes());
    }
    fn put_f32(b: &mut Vec<u8>, v: f32) {
        b.extend_from_slice(&v.to_le_bytes());
    }

    #[test]
    fn legacy_two_frames() {
        let mut b = b"r3d2anmd".to_vec();
        put_u32(&mut b, 3); // version
        put_u32(&mut b, 0); // skeleton id
        put_u32(&mut b, 1); // tracks
        put_u32(&mut b, 2); // frames
        put_u32(&mut b, 10); // fps
        let mut name = b"Root".to_vec();
        name.resize(32, 0);
        b.extend_from_slice(&name);
        put_u32(&mut b, 0);
        for (q, t) in [([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0]), ([0.0, 1.0, 0.0, 0.0], [2.0, 4.0, 6.0])] {
            for v in q {
                put_f32(&mut b, v);
            }
            for v in t {
                put_f32(&mut b, v);
            }
        }
        let c = parse(&b).unwrap();
        assert_eq!(c.tracks.len(), 1);
        assert_eq!(c.tracks[0].bone_hash, elf("Root"));
        assert!((c.duration - 0.1).abs() < 1e-6);
        let s = c.sample(0, 0.05);
        assert_eq!(s.t, Some([-1.0, 2.0, 3.0]));
        assert!(s.s.is_none());
        let r = s.r.unwrap();
        // nlerp halfway between identity and (0,-1,0,0) after mirroring
        assert!((r[1] + std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5 && (r[3] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5, "{r:?}");
    }

    #[test]
    fn compressed_minimal() {
        // header up to the offsets, then hashes, then frames
        let mut b = b"r3d2canm".to_vec();
        put_u32(&mut b, 3);
        put_u32(&mut b, 0); // resource size
        put_u32(&mut b, 0); // format token
        put_u32(&mut b, 0); // flags
        put_u32(&mut b, 1); // joints
        put_u32(&mut b, 2); // frames
        put_u32(&mut b, 0); // jump caches
        put_f32(&mut b, 1.0); // duration
        put_f32(&mut b, 30.0); // fps
        for _ in 0..6 {
            put_f32(&mut b, 0.0);
        }
        for v in [0.0, 0.0, 0.0, 10.0, 10.0, 10.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0] {
            put_f32(&mut b, v);
        }
        let offsets_at = b.len();
        put_u32(&mut b, 0);
        put_u32(&mut b, 0);
        put_u32(&mut b, 0);
        let hashes = b.len();
        put_u32(&mut b, 1234);
        let frames = b.len();
        for (time, x) in [(0u16, 0u16), (65535, 65535)] {
            b.extend_from_slice(&time.to_le_bytes());
            b.extend_from_slice(&((1u16 << 14) | 0).to_le_bytes()); // translation of joint 0
            for v in [x, 0, 0] {
                b.extend_from_slice(&v.to_le_bytes());
            }
        }
        b[offsets_at..offsets_at + 4].copy_from_slice(&((frames - 12) as i32).to_le_bytes());
        b[offsets_at + 8..offsets_at + 12].copy_from_slice(&((hashes - 12) as i32).to_le_bytes());
        let c = parse(&b).unwrap();
        assert_eq!(c.interp, Interp::LeagueCurve);
        assert_eq!(c.tracks[0].bone_hash, 1234);
        assert_eq!(c.tracks[0].t.times, vec![0.0, 1.0]);
        let s = c.sample(0, 0.5);
        // two keys: i0 = i1 and i3 = i2, so the curve gives the midpoint
        assert!((s.t.unwrap()[0] + 5.0).abs() < 1e-4, "{:?}", s.t);
        assert!(s.r.is_none() && s.s.is_none());
    }
}
