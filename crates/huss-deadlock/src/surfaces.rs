//! Valve's layered world surfaces (environment_blend / _layer / _simple / _parallax_layered) as
//! `huss_core::scene::Surface`: 1.2.7 gamesurfaces.js `layeredSurface`, with the colour matrices worked out here
//! (VfxEval MatrixColorCorrect2 / MatrixColorTint3). The slot and parameter layout is the engine's
//! (crates/huss-engine/src/env/surface.rs, `Surf` in shaders/env/surface.wgsl): keep the three in step.
//!
//! Texture slots: blend/layer 0 C1, 1 N1, 2 P1, 3 C2, 4 P2, 5 R2, 6 C3, 7 P3, 8 R3, 9 CO, 10 RO, 11 WO;
//! parallax 0 C1, 1 N1, 2 M1, 3 C2, 4 M2, 5 C3, 6 RO; simple 0 C1.
//!
//! Parameters (vec4 index): blend/layer, per layer n at (n-1)*16: +0..3 colour correct matrix, +4..7 tint matrix,
//! +8 SRT, +9 (roughness cb, tint mask cb), +10 (metalness cb, self illum scale, biplanar tiling), +11 (self illum
//! tint, normal strength), +12 flags (mask colour tint, mask vertex tint, model tint, vertex colour strength),
//! +13 reveal SRT, +14 reveal (offset, softness, invert, use uv2), +15 border (width xy, softness xy);
//! 48/51 border tint 2/3, 49/52 border amounts 2/3, 50/53 border mode 2/3 (mode, on, roughness, strength),
//! 54 overlay SRT, 55 overlay (darkness contrast, brightness contrast, use uv2, reveal invert), 56 overlay strengths
//! (w: reveal overlay strength), 57 overlay tint masks, 58 world overlay (tiling, brightness, darkness),
//! 59 world overlay strengths, 60 world overlay tint masks; 61 model tint (all kinds).
//! Parallax: 0..3 / 4..7 / 8..11 colour correct 1/2/3, 12 vertex colour strengths, 13 P2, 14 P3, 15 PRO,
//! 16 emissive tint 2, 17 emissive tint 3 (w: glow gain).

use glam::{Mat4, Vec3};
use huss_core::scene::{SURFACE_BLACK, SURFACE_PARAMS, SURFACE_WHITE, Surface};
use regex::Regex;
use serde_json::Value;

/// How bright the windows' rooms glow, per unit of the shader's emissive level (gamesurfaces.js WINDOW_GLOW).
const WINDOW_GLOW: f32 = 2.0;

pub fn is_layered(shader: &str) -> bool {
    Regex::new(r"^environment_(blend|layer|simple|parallax_layered)\.vfx$").unwrap().is_match(shader)
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn lum() -> Vec3 {
    Vec3::new(0.2125, 0.7154, 0.0721).normalize()
}

struct Frame {
    e1: Vec3,
    e2: Vec3,
    e3: Vec3,
    l: Vec3,
}

fn frame() -> Frame {
    let l = lum();
    let e3 = l;
    let e1 = (Vec3::X - l * l.x).normalize();
    let e2 = e3.cross(e1);
    Frame { e1, e2, e3, l }
}

impl Frame {
    fn coords(&self, v: Vec3) -> Vec3 {
        let t = v * self.l;
        Vec3::new(t.dot(self.e1), t.dot(self.e2), t.dot(self.e3))
    }
    fn back(&self, p: Vec3) -> Vec3 {
        (self.e1 * p.x + self.e2 * p.y + self.e3 * p.z) / self.l
    }
}

/// An affine colour function as a matrix for (M * vec4(rgb, 1)).
fn affine(f: impl Fn(Vec3) -> Vec3) -> Mat4 {
    let o = f(Vec3::ZERO);
    Mat4::from_cols((f(Vec3::X) - o).extend(0.0), (f(Vec3::Y) - o).extend(0.0), (f(Vec3::Z) - o).extend(0.0), o.extend(1.0))
}

/// MatrixColorCorrect2: contrast about the texture's average colour, brightness, then saturation about luminance.
pub fn color_correct(csb: [f32; 3], offset: [f32; 3]) -> Mat4 {
    let fr = frame();
    let off = Vec3::from(offset);
    let [c, s, b] = csb;
    affine(|v| {
        let x = ((v - off) * c + off) * b;
        let mut p = fr.coords(x);
        p.x *= s;
        p.y *= s;
        fr.back(p)
    })
}

/// MatrixColorTint3: the layer's tint by its mode (0 multiply, 1 recolour keeping luminance, 2 double multiply).
pub fn color_tint(rgb: [f32; 3], mode: i64, strength: f32) -> Mat4 {
    let lin = Vec3::new(srgb_to_linear(rgb[0]), srgb_to_linear(rgb[1]), srgb_to_linear(rgb[2]));
    if mode == 2 {
        return affine(|v| v * lin * 2.0);
    }
    if mode != 1 {
        return affine(|v| v * lin);
    }
    let fr = frame();
    let (max, min) = (lin.max_element(), lin.min_element());
    let sat = if max == 0.0 { 0.0 } else { (max - min) / max };
    let gray = fr.coords(lin);
    let desat = 1.0 - sat;
    let sat_factor = 1.0 - sat * sat * strength;
    affine(|v| {
        let mut p = fr.coords(v);
        p.x = (p.x - gray.x) * desat + gray.x;
        p.y = (p.y - gray.y) * desat + gray.y;
        p.z = p.z * sat_factor + (1.0 - sat_factor) * gray.z;
        fr.back(p)
    })
}

/// A colour correct matrix waiting for its texture's average colour.
pub struct PendingCorrect {
    pub material: usize,
    pub param: usize,
    pub csb: [f32; 3],
    /// The scene texture whose average colour is the contrast pivot (None: 0.5 grey).
    pub texture: Option<u32>,
}

fn put_mat(params: &mut [[f32; 4]], at: usize, m: Mat4) {
    for (i, c) in m.to_cols_array_2d().iter().enumerate() {
        params[at + i] = *c;
    }
}

/// The surface of a layered material. `tex(ref, colour)` gives the scene texture of a .vtex (None when its picture
/// is missing); `model_tint` is the glTF base colour (the draw call tint, linear). Colour correct matrices are left
/// in `pending` until the texture averages are known (`finish_correct`).
pub fn surface(vm: &Value, model_tint: [f32; 3], material: usize, tex: &mut dyn FnMut(&str, bool) -> Option<u32>, pending: &mut Vec<PendingCorrect>) -> Option<Surface> {
    let shader = vm["ShaderName"].as_str().unwrap_or("");
    if !is_layered(shader) {
        return None;
    }
    let (ip, fp, vp, tp) = (&vm["IntParams"], &vm["FloatParams"], &vm["VectorParams"], &vm["TextureParams"]);
    let i = |k: &str, d: f64| ip[k].as_f64().unwrap_or(d);
    let f = |k: &str, d: f64| fp[k].as_f64().or(ip[k].as_f64()).unwrap_or(d) as f32;
    let v = |k: &str, d: &[f32]| -> Vec<f32> {
        match vp[k].as_array() {
            Some(a) => a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect(),
            None => d.to_vec(),
        }
    };
    let at = |a: &[f32], k: usize, d: f32| a.get(k).copied().unwrap_or(d);
    let mut textures = [SURFACE_WHITE; 12];
    let mut slot = |s: usize, key: &str, colour: bool, textures: &mut [i32; 12]| -> Option<u32> {
        let dark = key.contains("Packed") || key.contains("Reveal") || key.contains("Mask");
        let t = tp[key].as_str().filter(|r| !r.is_empty()).and_then(|r| tex(r, colour));
        textures[s] = t.map_or(if dark { SURFACE_BLACK } else { SURFACE_WHITE }, |t| t as i32);
        t
    };
    let mut params = vec![[0f32; 4]; SURFACE_PARAMS];
    params[61] = [model_tint[0], model_tint[1], model_tint[2], 1.0];
    let mut correct = |n: &str, param: usize, texture: Option<u32>, params: &mut Vec<[f32; 4]>| {
        let c = v(&format!("g_vAlbedoContrastSaturationBrightness{n}"), &[1.0, 1.0, 1.0]);
        let csb = [at(&c, 0, 1.0), at(&c, 1, 1.0), at(&c, 2, 1.0)];
        put_mat(params, param, color_correct(csb, [0.5; 3]));
        pending.push(PendingCorrect { material, param, csb, texture });
    };
    let (kind, mut flags) = if shader.contains("simple") {
        slot(0, "g_tColor", true, &mut textures);
        (1u8, 0u32)
    } else if shader.contains("parallax") {
        let c1 = slot(0, "g_tColor", true, &mut textures);
        slot(1, "g_tNormalRoughness", false, &mut textures);
        slot(2, "g_tMask", false, &mut textures);
        let c2 = slot(3, "g_tColor2", true, &mut textures);
        slot(4, "g_tMask2", false, &mut textures);
        let c3 = slot(5, "g_tColor3", true, &mut textures);
        slot(6, "g_tReflectionOcclusionMask", false, &mut textures);
        correct("1", 0, c1, &mut params);
        correct("2", 4, c2, &mut params);
        correct("3", 8, c3, &mut params);
        params[12] = [f("g_fVertexColorStrength1", 1.0), f("g_fVertexColorStrength2", 1.0), f("g_fVertexColorStrength3", 1.0), 0.0];
        params[13] = [f("g_flLayer2Offset", 0.0), f("g_flParallaxViewAngleLimit2", 0.5), f("g_flEmissiveLevel2", 0.0), i("g_bLayer2UseSecondaryUV", 0.0) as f32];
        params[14] = [f("g_flLayer3Offset", 0.0), f("g_flParallaxViewAngleLimit3", 0.5), f("g_flEmissiveLevel3", 0.0), i("g_bLayer3UseSecondaryUV", 0.0) as f32];
        params[15] = [
            f("g_flReflectionOcclusionOffset", 0.0),
            f("g_flReflectionOcclusionViewAngleLimit", 0.5),
            i("g_bReflectionOcclusionUseSecondaryUV", 0.0) as f32,
            f("g_bLayer2ShadingBlendStrength", 1.0),
        ];
        let lin3 = |a: Vec<f32>| [srgb_to_linear(at(&a, 0, 1.0)), srgb_to_linear(at(&a, 1, 1.0)), srgb_to_linear(at(&a, 2, 1.0))];
        let e2 = lin3(v("g_vEmissiveTint2", &[1.0; 3]));
        let e3 = lin3(v("g_vEmissiveTint3", &[1.0; 3]));
        params[16] = [e2[0], e2[1], e2[2], 0.0];
        params[17] = [e3[0], e3[1], e3[2], WINDOW_GLOW];
        (2, 0)
    } else {
        let blend = shader.contains("blend");
        let layers = if blend { if i("F_LAYER_COUNT", 0.0) == 1.0 { 3 } else { 2 } } else { 1 };
        for n in 1..=layers {
            let b = (n - 1) * 16;
            let ns = n.to_string();
            let k = |s: &str| format!("{s}{ns}");
            let (c, p) = match n {
                1 => (0, 2),
                2 => (3, 4),
                _ => (6, 7),
            };
            let ct = slot(c, &k("g_tColor"), true, &mut textures);
            slot(p, &k("g_tPacked"), false, &mut textures);
            if n == 1 {
                slot(1, "g_tNormalRoughness1", false, &mut textures);
            }
            correct(&ns, b, ct, &mut params);
            let tint = v(&k("g_vColorTint"), &[1.0, 1.0, 1.0]);
            put_mat(&mut params, b + 4, color_tint([at(&tint, 0, 1.0), at(&tint, 1, 1.0), at(&tint, 2, 1.0)], i(&k("g_nTextureColorTintMode"), 0.0) as i64, 0.85));
            let srt = v(&k("g_vScaleRotationTranslation"), &[1.0, 0.0, 0.0, 0.0]);
            params[b + 8] = [at(&srt, 0, 1.0), at(&srt, 1, 0.0), at(&srt, 2, 0.0), at(&srt, 3, 0.0)];
            let cb = |s: &str| {
                let x = v(&k(s), &[1.0, 0.0]);
                [at(&x, 0, 1.0), at(&x, 1, 0.0)]
            };
            let (rcb, tcb, mcb) = (cb("g_vLayerRoughnessContrastBrightness"), cb("g_vLayerTintMaskContrastBrightness"), cb("g_vLayerMetalnessContrastBrightness"));
            let bi = if i(&format!("F_LAYER{ns}_BIPLANAR"), 0.0) != 0.0 { f(&k("g_flBiPlanarTiling"), f("g_flBiPlanarTiling", 196.0) as f64) } else { 0.0 };
            params[b + 9] = [rcb[0], rcb[1], tcb[0], tcb[1]];
            params[b + 10] = [mcb[0], mcb[1], f(&k("g_fLayerSelfIllumScale"), 1.0), bi];
            let sit = v(&k("g_vLayerSelfIllumTint"), &[1.0; 3]);
            params[b + 11] = [at(&sit, 0, 1.0), at(&sit, 1, 1.0), at(&sit, 2, 1.0), if n == 1 { f("g_fLayerNormalStrength1", 1.0) } else { 0.0 }];
            params[b + 12] = [i(&k("g_bMaskColorTint"), 1.0) as f32, i(&k("g_bMaskVertexColorTint"), 1.0) as f32, i(&k("g_bModelTint"), 1.0) as f32, f(&k("g_fVertexColorStrength"), 1.0)];
            if n > 1 {
                let r = if n == 2 { 5 } else { 8 };
                slot(r, &k("g_tRevealMask"), false, &mut textures);
                let rs = v(&k("g_vRevealScaleRotationTranslation"), &[1.0, 0.0, 0.0, 0.0]);
                params[b + 13] = [at(&rs, 0, 1.0), at(&rs, 1, 0.0), at(&rs, 2, 0.0), at(&rs, 3, 0.0)];
                params[b + 14] = [f(&k("g_flRevealOffset"), 0.0), f(&k("g_flRevealSoftness"), 0.125), i(&k("g_bRevealInvert"), 0.0) as f32, i(&k("g_bRevealUseSecondaryUv"), 0.0) as f32];
                let (bw, bs, ba) = (v(&k("g_vBorderWidth"), &[0.125, 0.125]), v(&k("g_vBorderSoftness"), &[0.5, 0.5]), v(&k("g_vBorderLayerAmount"), &[1.0, 1.0, 1.0]));
                params[b + 15] = [at(&bw, 0, 0.0), at(&bw, 1, 0.0), at(&bs, 0, 0.0), at(&bs, 1, 0.0)];
                let mut bt = v(&k("g_vBorderTint"), &[0.5, 0.5, 0.5, 1.0]);
                bt.push(1.0);
                let o = if n == 2 { 48 } else { 51 };
                params[o] = [at(&bt, 0, 0.0), at(&bt, 1, 0.0), at(&bt, 2, 0.0), at(&bt, 3, 1.0)];
                params[o + 1] = [at(&ba, 0, 1.0), at(&ba, 1, 1.0), if n == 2 { 0.0 } else { at(&ba, 2, 1.0) }, 0.0];
                params[o + 2] = [i(&k("g_nBorderBlendMode"), 0.0) as f32, i(&k("g_bBorderEffects"), 0.0) as f32, f(&k("g_flBorderRoughness"), 0.5), f(&k("g_flBorderRoughnessStrength"), 0.0)];
            }
        }
        let mut flags = 0u32;
        if layers >= 2 {
            flags |= 1;
        }
        if layers >= 3 {
            flags |= 2;
        }
        if layers >= 2 && i("F_UV_OVERLAY", 0.0) == 1.0 {
            flags |= 4;
            slot(9, "g_tColorOverlay", true, &mut textures);
            slot(10, "g_tRevealOverlay", false, &mut textures);
            let o = v("g_vOverlayScaleRotationTranslation", &[1.0, 0.0, 0.0, 0.0]);
            params[54] = [at(&o, 0, 1.0), at(&o, 1, 0.0), at(&o, 2, 0.0), at(&o, 3, 0.0)];
            params[55] = [f("g_flOverlayDarknessContrast", 1.0), f("g_flOverlayBrightnessContrast", 1.0), i("g_bUseSecondaryUvForOverlay", 1.0) as f32, i("g_bRevealOverlayInvert2", 0.0) as f32];
            params[56] = [f("g_flOverlayStrength1", 1.0), f("g_flOverlayStrength2", 1.0), f("g_flOverlayStrength3", 1.0), f("g_flRevealOverlayStrength2", 1.0)];
            params[57] = [i("g_nOverlayTintMask1", 0.0) as f32, i("g_nOverlayTintMask2", 0.0) as f32, i("g_nOverlayTintMask3", 0.0) as f32, 0.0];
        }
        if i("F_WORLD_OVERLAY", 0.0) > 0.0 && tp["g_tColorWorldOverlay"].is_string() {
            flags |= 8;
            slot(11, "g_tColorWorldOverlay", true, &mut textures);
            params[58] = [f("g_flWorldOverlayTiling", 512.0), f("g_flWorldOverlayBrightnessContrast", 1.0), f("g_flWorldOverlayDarknessContrast", 1.0), 0.0];
            params[59] = [f("g_flWorldOverlayStrength1", 1.0), f("g_flWorldOverlayStrength2", 1.0), f("g_flWorldOverlayStrength3", 1.0), 0.0];
            params[60] = [i("g_nWorldOverlayTintMask1", 1.0) as f32, i("g_nWorldOverlayTintMask2", 1.0) as f32, i("g_nWorldOverlayTintMask3", 1.0) as f32, 0.0];
        }
        (0, flags)
    };
    if kind != 0 {
        flags = 0;
    }
    Some(Surface { kind, flags, textures, params })
}

/// Average linear colour of a picture as 1.2.7 measured it: drawn into 8 x 8, each pixel sRGB -> linear.
pub fn average_linear(rgba: &[u8], w: u32, h: u32) -> [f32; 3] {
    let img = image::RgbaImage::from_raw(w, h, rgba.to_vec());
    let Some(img) = img else { return [0.5; 3] };
    let small = image::imageops::resize(&img, 8, 8, image::imageops::FilterType::Triangle);
    let mut s = [0f32; 3];
    for p in small.pixels() {
        for k in 0..3 {
            s[k] += srgb_to_linear(p[k] as f32 / 255.0);
        }
    }
    s.map(|x| x / 64.0)
}

/// Fills the colour correct matrices once the texture averages are known.
pub fn finish_correct(pending: &[PendingCorrect], averages: &[Option<[f32; 3]>], materials: &mut [huss_core::scene::SceneMaterial]) {
    for p in pending {
        let avg = p.texture.and_then(|t| averages.get(t as usize).copied().flatten()).unwrap_or([0.5; 3]);
        if let Some(s) = materials.get_mut(p.material).and_then(|m| m.surface.as_mut()) {
            put_mat(&mut s.params, p.param, color_correct(p.csb, avg));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec4;

    #[test]
    fn identity_correct_and_tint() {
        let m = color_correct([1.0, 1.0, 1.0], [0.3, 0.4, 0.5]);
        let c = m * Vec4::new(0.2, 0.6, 0.9, 1.0);
        assert!((c.truncate() - Vec3::new(0.2, 0.6, 0.9)).length() < 1e-5, "{c}");
        // saturation 0 keeps only luminance: grey in, same grey out
        let g = color_correct([1.0, 0.0, 1.0], [0.5; 3]) * Vec4::new(0.4, 0.4, 0.4, 1.0);
        assert!((g.truncate() - Vec3::splat(0.4)).length() < 1e-5, "{g}");
        let t = color_tint([1.0, 1.0, 1.0], 2, 0.85) * Vec4::new(0.25, 0.5, 1.0, 1.0);
        assert!((t.truncate() - Vec3::new(0.5, 1.0, 2.0)).length() < 1e-5);
        // mode 1 with a grey tint changes nothing
        let r = color_tint([0.5, 0.5, 0.5], 1, 0.85) * Vec4::new(0.1, 0.7, 0.3, 1.0);
        assert!((r.truncate() - Vec3::new(0.1, 0.7, 0.3)).length() < 1e-4, "{r}");
    }
}
