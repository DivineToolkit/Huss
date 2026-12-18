//! A small BC1 / BC3 encoder (bounding-box endpoints with inset, nearest palette entry): Deadlock map textures go to
//! the GPU compressed like League's, about 1/8 (BC1) or 1/4 (BC3) of RGBA8.

fn to565(c: [f32; 3]) -> u16 {
    let r = (c[0].clamp(0.0, 255.0) * 31.0 / 255.0).round() as u16;
    let g = (c[1].clamp(0.0, 255.0) * 63.0 / 255.0).round() as u16;
    let b = (c[2].clamp(0.0, 255.0) * 31.0 / 255.0).round() as u16;
    (r << 11) | (g << 5) | b
}

fn from565(c: u16) -> [i32; 3] {
    let r = ((c >> 11) & 31) as i32;
    let g = ((c >> 5) & 63) as i32;
    let b = (c & 31) as i32;
    [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]
}

/// The 8 colour bytes of a block (always 4-colour mode).
fn color_block(px: &[[u8; 4]; 16]) -> [u8; 8] {
    let mut lo = [255f32; 3];
    let mut hi = [0f32; 3];
    for p in px {
        for c in 0..3 {
            lo[c] = lo[c].min(p[c] as f32);
            hi[c] = hi[c].max(p[c] as f32);
        }
    }
    // pick the box diagonal the colours run along: a channel that falls while the widest one rises swaps its ends
    let big = (0..3).max_by(|&a, &b| (hi[a] - lo[a]).total_cmp(&(hi[b] - lo[b]))).unwrap();
    let mean: Vec<f32> = (0..3).map(|c| px.iter().map(|p| p[c] as f32).sum::<f32>() / 16.0).collect();
    for c in 0..3 {
        if c == big {
            continue;
        }
        let cov: f32 = px.iter().map(|p| (p[c] as f32 - mean[c]) * (p[big] as f32 - mean[big])).sum();
        if cov < 0.0 {
            std::mem::swap(&mut lo[c], &mut hi[c]);
        }
    }
    // inset the box a little: the extremes are rarely worth an endpoint each
    for c in 0..3 {
        let inset = (hi[c] - lo[c]) / 16.0;
        lo[c] += inset;
        hi[c] -= inset;
    }
    let (mut c0, mut c1) = (to565(hi), to565(lo));
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    let mut out = [0u8; 8];
    out[0..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    if c0 == c1 {
        return out; // every index 0
    }
    let (a, b) = (from565(c0), from565(c1));
    let pal = [a, b, [(2 * a[0] + b[0]) / 3, (2 * a[1] + b[1]) / 3, (2 * a[2] + b[2]) / 3], [(a[0] + 2 * b[0]) / 3, (a[1] + 2 * b[1]) / 3, (a[2] + 2 * b[2]) / 3]];
    let mut bits = 0u32;
    for (i, p) in px.iter().enumerate() {
        let mut best = (i32::MAX, 0u32);
        for (k, q) in pal.iter().enumerate() {
            let d = (p[0] as i32 - q[0]).pow(2) + (p[1] as i32 - q[1]).pow(2) + (p[2] as i32 - q[2]).pow(2);
            if d < best.0 {
                best = (d, k as u32);
            }
        }
        bits |= best.1 << (2 * i);
    }
    out[4..8].copy_from_slice(&bits.to_le_bytes());
    out
}

/// The 8 alpha bytes of a BC3 block (8-value mode).
fn alpha_block(px: &[[u8; 4]; 16]) -> [u8; 8] {
    let lo = px.iter().map(|p| p[3]).min().unwrap();
    let hi = px.iter().map(|p| p[3]).max().unwrap();
    let mut out = [0u8; 8];
    out[0] = hi;
    out[1] = lo;
    if hi == lo {
        return out;
    }
    let (a0, a1) = (hi as i32, lo as i32);
    let pal: Vec<i32> = (0..8).map(|k| match k {
        0 => a0,
        1 => a1,
        k => ((8 - k) * a0 + (k - 1) * a1) / 7,
    }).collect();
    let mut bits = 0u64;
    for (i, p) in px.iter().enumerate() {
        let a = p[3] as i32;
        let (mut bd, mut bk) = (i32::MAX, 0u64);
        for (k, q) in pal.iter().enumerate() {
            let d = (a - q).abs();
            if d < bd {
                bd = d;
                bk = k as u64;
            }
        }
        bits |= bk << (3 * i);
    }
    out[2..8].copy_from_slice(&bits.to_le_bytes()[0..6]);
    out
}

/// Encodes RGBA8 (`w` x `h`, any size) as BC1 (`alpha` false) or BC3 blocks; edges repeat into partial blocks.
pub fn encode(rgba: &[u8], w: u32, h: u32, alpha: bool) -> Vec<u8> {
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    let mut out = Vec::with_capacity((bw * bh) as usize * if alpha { 16 } else { 8 });
    let mut px = [[0u8; 4]; 16];
    for by in 0..bh {
        for bx in 0..bw {
            for y in 0..4 {
                for x in 0..4 {
                    let sx = (bx * 4 + x).min(w - 1);
                    let sy = (by * 4 + y).min(h - 1);
                    let i = ((sy * w + sx) * 4) as usize;
                    px[(y * 4 + x) as usize] = [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]];
                }
            }
            if alpha {
                out.extend_from_slice(&alpha_block(&px));
            }
            out.extend_from_slice(&color_block(&px));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_bc1_color(b: &[u8]) -> Vec<[i32; 3]> {
        let c0 = u16::from_le_bytes([b[0], b[1]]);
        let c1 = u16::from_le_bytes([b[2], b[3]]);
        let (a, c) = (from565(c0), from565(c1));
        let pal = [a, c, [(2 * a[0] + c[0]) / 3, (2 * a[1] + c[1]) / 3, (2 * a[2] + c[2]) / 3], [(a[0] + 2 * c[0]) / 3, (a[1] + 2 * c[1]) / 3, (a[2] + 2 * c[2]) / 3]];
        let bits = u32::from_le_bytes(b[4..8].try_into().unwrap());
        (0..16).map(|i| pal[((bits >> (2 * i)) & 3) as usize]).collect()
    }

    #[test]
    fn gradient_round_trips_closely() {
        let mut rgba = Vec::new();
        for i in 0..16u32 {
            rgba.extend_from_slice(&[(i * 16) as u8, 100, (255 - i * 16) as u8, (i * 16) as u8]);
        }
        let b = encode(&rgba, 4, 4, true);
        assert_eq!(b.len(), 16);
        let px = decode_bc1_color(&b[8..]);
        for (i, p) in px.iter().enumerate() {
            assert!((p[0] - (i as i32 * 16)).abs() <= 48, "{i} {p:?}");
        }
        assert_eq!(b[0], 240);
        assert_eq!(b[1], 0);
        let flat = encode(&[9u8; 4 * 6 * 5], 6, 5, false);
        assert_eq!(flat.len(), 2 * 2 * 8);
    }
}
