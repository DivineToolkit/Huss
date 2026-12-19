//! Adjustment layers on straight-alpha RGBA8 (an ImageData in thumbcomp.js): Hue/Saturation, Levels, Curves,
//! Color Balance, each with its opacity mixed back; and the 33³ colour cube the JS GPU path uses for adjustments
//! that are not clipped (they change everything under them).

use crate::color::{clamp_u8, hsl_to_rgb, rgb_to_hsl};
use crate::edits::LayerEdit;
use crate::model::{Kind, Layer};

fn hue_sat(d: &mut [u8], hue: f64, saturation: f64, lightness: f64) {
    let v = saturation / 100.0;
    let lt = lightness / 100.0;
    let k = if v > 0.0 { if v >= 0.99 { 99.0 } else { 1.0 / (1.0 - v) - 1.0 } } else { v };
    each_colour(d, |p| {
        let mut c = [p[0] as f64, p[1] as f64, p[2] as f64];
        if hue != 0.0 {
            let mut h = rgb_to_hsl(c);
            h[0] = (h[0] + hue + 360.0) % 360.0;
            c = hsl_to_rgb(h);
        }
        if k != 0.0 {
            let g = (c[0].max(c[1]).max(c[2]) + c[0].min(c[1]).min(c[2])) / 2.0;
            for x in &mut c {
                *x += (*x - g) * k;
            }
        }
        if lt > 0.0 {
            for x in &mut c {
                *x += (255.0 - *x) * lt;
            }
        } else if lt < 0.0 {
            for x in &mut c {
                *x *= 1.0 + lt;
            }
        }
        [clamp_u8(c[0]), clamp_u8(c[1]), clamp_u8(c[2])]
    });
}

/// Every pixel that shows put through `f`, which is asked once for a colour that keeps coming back.
fn each_colour(d: &mut [u8], f: impl Fn([u8; 3]) -> [u8; 3]) {
    const N: usize = 4096;
    let mut seen = vec![(u32::MAX, [0u8; 3]); N];
    for p in d.chunks_exact_mut(4) {
        if p[3] == 0 {
            continue;
        }
        let c = [p[0], p[1], p[2]];
        let key = u32::from_le_bytes([c[0], c[1], c[2], 0]);
        let at = &mut seen[(key.wrapping_mul(0x9E37_79B1) >> 20) as usize];
        if at.0 != key {
            *at = (key, f(c));
        }
        p[..3].copy_from_slice(&at.1);
    }
}

fn levels(d: &mut [u8], in_black: f64, in_white: f64, gamma: f64, out_black: f64, out_white: f64) {
    let g = 1.0 / gamma.max(0.01);
    let mut lut = [0u8; 256];
    for (v, o) in lut.iter_mut().enumerate() {
        let t = ((v as f64 - in_black) / (in_white - in_black).max(1.0)).clamp(0.0, 1.0);
        *o = clamp_u8(out_black + (out_white - out_black) * t.powf(g));
    }
    for p in d.chunks_exact_mut(4) {
        p[0] = lut[p[0] as usize];
        p[1] = lut[p[1] as usize];
        p[2] = lut[p[2] as usize];
    }
}

fn table(t: &Option<Vec<f64>>) -> Option<[u8; 256]> {
    let t = t.as_ref()?;
    let mut out = [0u8; 256];
    for (i, o) in out.iter_mut().enumerate() {
        *o = clamp_u8(*t.get(i).unwrap_or(&(i as f64)));
    }
    Some(out)
}

fn curves(d: &mut [u8], rgb: &Option<Vec<f64>>, r: &Option<Vec<f64>>, g: &Option<Vec<f64>>, b: &Option<Vec<f64>>) {
    let (tr, tg, tb, all) = (table(r), table(g), table(b), table(rgb));
    for p in d.chunks_exact_mut(4) {
        let (mut rr, mut gg, mut bb) = (p[0], p[1], p[2]);
        if let Some(t) = &tr {
            rr = t[rr as usize];
        }
        if let Some(t) = &tg {
            gg = t[gg as usize];
        }
        if let Some(t) = &tb {
            bb = t[bb as usize];
        }
        if let Some(t) = &all {
            rr = t[rr as usize];
            gg = t[gg as usize];
            bb = t[bb as usize];
        }
        p[0] = rr;
        p[1] = gg;
        p[2] = bb;
    }
}

/// Color Balance as GIMP rebuilt Photoshop's (thumbcomp.js balance).
fn balance(d: &mut [u8], sh: [f64; 3], mid: [f64; 3], hi: [f64; 3], keep_light: bool) {
    let (a, b, scale) = (0.25, 0.333, 0.7);
    let cl = |v: f64| v.clamp(0.0, 1.0);
    each_colour(d, |p| {
        let c = [p[0] as f64, p[1] as f64, p[2] as f64];
        let l = (c[0].max(c[1]).max(c[2]) + c[0].min(c[1]).min(c[2])) / 510.0;
        let ws = cl((l - b) / -a + 0.5) * scale;
        let wm = cl((l - b) / a + 0.5) * cl((l + b - 1.0) / -a + 0.5) * scale;
        let wh = cl((l + b - 1.0) / a + 0.5) * scale;
        let mut n = [0.0; 3];
        for k in 0..3 {
            n[k] = cl(c[k] / 255.0 + (sh[k] * ws + mid[k] * wm + hi[k] * wh) / 100.0) * 255.0;
        }
        if keep_light {
            let mut h = rgb_to_hsl(n);
            h[2] = l;
            n = hsl_to_rgb(h);
        }
        [clamp_u8(n[0]), clamp_u8(n[1]), clamp_u8(n[2])]
    });
}

/// One adjustment on straight RGBA, its opacity (edit, else the layer's) mixed back over the pixels before it
/// (thumbcomp.js adjustImage). Other kinds do nothing.
///
/// The pixels do not depend on one another: a picture can be given in parts.
pub fn adjust_image(d: &mut [u8], l: &Layer, e: &LayerEdit) {
    let op = e.opacity.unwrap_or(l.opacity);
    let before = if op < 0.999 { Some(d.to_vec()) } else { None };
    match &l.kind {
        Kind::Hue { hue, saturation, lightness, .. } => {
            hue_sat(d, e.hue.unwrap_or(*hue), e.saturation.unwrap_or(*saturation), e.lightness.unwrap_or(*lightness))
        }
        Kind::Levels { in_black, in_white, gamma, out_black, out_white } => {
            levels(d, *in_black, *in_white, e.gamma.unwrap_or(*gamma), *out_black, *out_white)
        }
        Kind::Curves { rgb, r, g, b } => curves(d, rgb, r, g, b),
        Kind::Balance { shadows, midtones, highlights, keep_light } => balance(d, *shadows, *midtones, *highlights, *keep_light),
        _ => return,
    }
    if let Some(before) = before {
        for (i, v) in d.iter_mut().enumerate() {
            if i & 3 != 3 {
                let b = before[i] as f64;
                *v = clamp_u8(b + (*v as f64 - b) * op);
            }
        }
    }
}

pub const LUT_N: usize = 33;

/// A run of adjustments as a colour cube: the grid colours (r fastest) put through each one (thumbcomp.js lutFor).
pub fn lut_for(run: &[(&Layer, LayerEdit)]) -> Vec<u8> {
    let n = LUT_N;
    let mut d = vec![0u8; n * n * n * 4];
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let i = ((b * n + g) * n + r) * 4;
                let v = |x: usize| crate::color::js_round(x as f64 * 255.0 / (n - 1) as f64) as u8;
                d[i] = v(r);
                d[i + 1] = v(g);
                d[i + 2] = v(b);
                d[i + 3] = 255;
            }
        }
    }
    for (l, e) in run {
        adjust_image(&mut d, l, e);
    }
    d
}

/// Every pixel (straight RGBA) looked up in the cube with trilinear filtering, as the WebGL shader samples it
/// (`texture(lut, c * (n-1)/n + .5/n)`, RGBA8 storage, alpha kept).
pub fn apply_lut(d: &mut [u8], lut: &[u8]) {
    let n = LUT_N;
    let f = (n - 1) as f32 / 255.0;
    // per-channel lattice index and weight for every byte value
    let mut idx = [0usize; 256];
    let mut w = [0f32; 256];
    for v in 0..256 {
        let p = v as f32 * f;
        let i = (p.floor() as usize).min(n - 2);
        idx[v] = i;
        w[v] = p - i as f32;
    }
    let at = |r: usize, g: usize, b: usize, c: usize| lut[((b * n + g) * n + r) * 4 + c] as f32;
    for p in d.chunks_exact_mut(4) {
        let (r0, g0, b0) = (idx[p[0] as usize], idx[p[1] as usize], idx[p[2] as usize]);
        let (wr, wg, wb) = (w[p[0] as usize], w[p[1] as usize], w[p[2] as usize]);
        for c in 0..3 {
            let c00 = at(r0, g0, b0, c) * (1.0 - wr) + at(r0 + 1, g0, b0, c) * wr;
            let c10 = at(r0, g0 + 1, b0, c) * (1.0 - wr) + at(r0 + 1, g0 + 1, b0, c) * wr;
            let c01 = at(r0, g0, b0 + 1, c) * (1.0 - wr) + at(r0 + 1, g0, b0 + 1, c) * wr;
            let c11 = at(r0, g0 + 1, b0 + 1, c) * (1.0 - wr) + at(r0 + 1, g0 + 1, b0 + 1, c) * wr;
            let c0 = c00 * (1.0 - wg) + c10 * wg;
            let c1 = c01 * (1.0 - wg) + c11 * wg;
            let v = c0 * (1.0 - wb) + c1 * wb;
            p[c] = (v + 0.5).clamp(0.0, 255.0) as u8;
        }
    }
}
