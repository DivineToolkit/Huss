//! The game's own materials for an agent (its shading colours and values), read from the user's install by
//! extract.rs into the rig folder as `materials.json`, and matched to the parts Huss draws.
//!
//! A part finds its material by its light map: mods and the asset repo carry the game's light map (`_M`) for each
//! part, so the material whose light map looks the same is the part's. The face is always the game's own.

use huss_core::model::{GameMaterial, GameShader, Image, GAME_PARAMS};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// The file extract.rs writes into an agent's rig folder.
pub const FILE: &str = "materials.json";
/// The face's shadow map, next to it (rows as the mods' textures run).
pub const FACE_MAP: &str = "face_lightmap.png";

/// Light-map fingerprint size (cells a side).
const FP: usize = 16;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Mat {
    pub name: String,
    /// "standard", "face" or "other"
    pub shader: String,
    pub floats: HashMap<String, f32>,
    pub colors: HashMap<String, [f32; 4]>,
    /// Its light map's name (`<Code>_..._M`) and fingerprint: FP x FP cells of red, green, blue, rows as the mods' run.
    #[serde(default)]
    pub light_map: Option<String>,
    #[serde(default)]
    pub fp: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Set {
    pub mats: Vec<Mat>,
}

impl Set {
    pub fn load(dir: &Path) -> Option<Set> {
        serde_json::from_slice(&std::fs::read(dir.join(FILE)).ok()?).ok()
    }

    pub fn face(&self) -> Option<&Mat> {
        let faces = || self.mats.iter().filter(|m| m.shader == "face");
        faces().find(|m| m.name.to_lowercase().ends_with("_face")).or_else(|| faces().find(|m| !m.name.to_lowercase().contains("brow"))).or_else(|| faces().next())
    }

    /// The material for a part: by its light map when it has one, else by its name (hair, else the first body).
    pub fn for_part(&self, part_name: &str, light: Option<&Image>) -> Option<&Mat> {
        let mut std: Vec<&Mat> = self.mats.iter().filter(|m| m.shader == "standard").collect();
        // by its light map; several materials can share one (Jane's hair and Body 2): then by the part's name
        if let Some(img) = light {
            let fp = fingerprint(img);
            let scored: Vec<(f32, &Mat)> = std.iter().filter(|m| m.fp.len() == fp.len()).map(|m| (distance(&m.fp, &fp), *m)).collect();
            let best = scored.iter().map(|x| x.0).fold(f32::INFINITY, f32::min);
            if best < 0.2 {
                std = scored.into_iter().filter(|x| x.0 <= best + 0.01).map(|x| x.1).collect();
                if std.len() == 1 {
                    return Some(std[0]);
                }
            }
        }
        let hair = part_name.to_lowercase().contains("hair");
        let named = |want: &str| std.iter().copied().find(|m| m.name.to_lowercase().contains(want));
        if !hair && let Some(m) = std.iter().copied().find(|m| !m.name.to_lowercase().contains("_hair")) && std.len() > 1 && std.iter().any(|m| m.name.to_lowercase().contains("_hair")) {
            return Some(m);
        }
        if hair && let Some(m) = named("_hair") {
            return Some(m);
        }
        named("_body_1").or_else(|| named("_body")).or_else(|| std.first().copied())
    }
}

/// Mean absolute difference (0..1) of two fingerprints.
fn distance(a: &[u8], b: &[u8]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (*x as f32 - *y as f32).abs()).sum::<f32>() / (a.len().max(1) as f32 * 255.0)
}

/// FP x FP cell means of red, green and blue.
pub fn fingerprint(img: &Image) -> Vec<u8> {
    let (w, h) = (img.width as usize, img.height as usize);
    let mut sum = vec![0f64; FP * FP * 3];
    let mut n = vec![0u32; FP * FP];
    if w == 0 || h == 0 || img.rgba.len() < w * h * 4 {
        return Vec::new();
    }
    // every pixel would be slow on 4K maps: a few per cell row and column are plenty
    let step = (w.max(h) / (FP * 32)).max(1);
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let c = (y * FP / h) * FP + x * FP / w;
            let o = (y * w + x) * 4;
            for k in 0..3 {
                sum[c * 3 + k] += img.rgba[o + k] as f64;
            }
            n[c] += 1;
        }
    }
    sum.iter().enumerate().map(|(i, s)| (s / n[i / 3].max(1) as f64).round() as u8).collect()
}

impl Mat {
    fn f(&self, k: &str, d: f32) -> f32 {
        self.floats.get(k).copied().unwrap_or(d)
    }

    fn c(&self, k: &str, d: [f32; 4]) -> [f32; 4] {
        self.colors.get(k).copied().unwrap_or(d)
    }

    /// The game's name for slot `s` (0..4) of a numbered value: `_ShadowColor`, `_ShadowColor2`, ...
    fn slot_name(k: &str, s: usize) -> String {
        if s == 0 { k.to_string() } else { format!("{k}{}", s + 1) }
    }

    /// The values as the shader reads them (see huss_core::model::GameMaterial).
    pub fn params(&self) -> Vec<[f32; 4]> {
        let mut p = vec![[0.0f32; 4]; GAME_PARAMS];
        p[0] = self.c("_Color", [1.0; 4]);
        p[1] = [self.f("_SpecIntensity", 0.0), self.f("_Metallic", 0.0), self.f("_Glossiness", 1.0), self.f("_BumpScale", 1.0)];
        p[2] = [self.f("_SkinMatId", -1.0), self.f("_HairMatId", -1.0), self.f("_NoseLineHoriDisp", 0.92), self.f("_NoseLineLkDnDisp", 0.62)];
        // the face's facing comes from the root bone (index + 1)
        // outline: `_Outline` switches it, `_OutlineWidth` scales it; `_MaxOutlineZOffset` (game metres) kept but unused
        let outline = if self.f("_Outline", 1.0) > 0.0 { self.f("_OutlineWidth", 1.0) } else { 0.0 };
        p[3] = [self.f("_ShadowColorFadeByZ", 0.0), 1.0, outline, self.f("_MaxOutlineZOffset", 0.0)];
        let white = [1.0f32; 4];
        p[GameMaterial::LERP] = [self.f("_LerpPosition", 0.5), self.f("_UseMatCapMask", 1.0), (self.f("_MatCap", 1.0) > 0.0) as u32 as f32, 0.0];
        for s in 0..5 {
            let n = |k: &str| Self::slot_name(k, s);
            let rgb = |k: &str, d: [f32; 4]| {
                let c = self.c(&n(k), d);
                [c[0], c[1], c[2]]
            };
            let at = 4 + 6 * s;
            let [r, g, b] = rgb("_ShallowColor", white);
            p[at] = [r, g, b, self.f(&n("_AlbedoSmoothness"), 0.05)];
            let [r, g, b] = rgb("_ShadowColor", white);
            p[at + 1] = [r, g, b, self.f(&n("_ToonSpecular"), 0.0)];
            let [r, g, b] = rgb("_SpecularColor", [0.0; 4]);
            p[at + 2] = [r, g, b, self.f(&n("_SpecularRange"), 1.0)];
            let [r, g, b] = rgb("_RimGlowLightColor", [0.0; 4]);
            p[at + 3] = [r, g, b, self.f(&n("_HighlightShape"), 0.0)];
            p[at + 4] = self.c(&n("_OutlineColor"), [0.0, 0.0, 0.0, 1.0]);
            p[at + 5] = [self.f(&n("_ShapeSoftness"), 0.1), self.f(&n("_ModelSize"), 1.0), 0.0, 0.0];
            // emission: the slot's colour, only where the material turns `_Emission` on
            let e = rgb("_EmissionColor", [0.0; 4]);
            p[GameMaterial::matcap(s)] = [self.f(&n("_MatCapBlendMode"), 2.0), self.f(&n("_MatCapColorBurst"), 0.5), self.f(&n("_MatCapAlphaBurst"), 1.0), 0.0];
            let t = rgb("_MatCapColorTint", white);
            p[GameMaterial::matcap_tint(s)] = [t[0], t[1], t[2], 0.0];
            let rs = rgb("_RimGlowShadowColor", white);
            p[GameMaterial::rim_shadow(s)] = [rs[0], rs[1], rs[2], self.f(&n("_ShapeFresnelScale"), 0.9)];
            p[GameMaterial::shape_extra(s)] = [self.f(&n("_ShapeFresnelOffset"), 1.0), self.f(&n("_PerObjectShadowIntensity"), 1.0), 0.0, 0.0];
            p[GameMaterial::emission(s)] = [e[0], e[1], e[2], (self.f("_Emission", 0.0) > 0.5) as u32 as f32];
        }
        p
    }

    pub fn game_material(&self, light_tex: Option<u32>, material_tex: Option<u32>) -> GameMaterial {
        GameMaterial { shader: if self.shader == "face" { GameShader::Face } else { GameShader::Standard }, light_tex, material_tex, params: self.params() }
    }
}

/// Reads a Material AnimeStudio dumped as JSON: its floats, colours and (PathID of) each texture.
pub fn read_material_json(bytes: &[u8]) -> Result<(Mat, i64, HashMap<String, i64>), String> {
    let d: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| format!("material JSON: {e}"))?;
    let name = d["m_Name"].as_str().or(d["Name"].as_str()).unwrap_or_default().to_string();
    let shader = d["m_Shader"]["m_PathID"].as_i64().unwrap_or(0);
    let sp = &d["m_SavedProperties"];
    // a map {name: value}, or a list of [name, value] / {first, second} pairs
    let pairs = |v: &serde_json::Value| -> Vec<(String, serde_json::Value)> {
        if let Some(o) = v.as_object() {
            return o.iter().map(|(k, x)| (k.clone(), x.clone())).collect();
        }
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| {
                if let Some(a) = e.as_array() {
                    return Some((a.first()?.as_str()?.to_string(), a.get(1)?.clone()));
                }
                let k = e.get("first").or(e.get("Key"))?.as_str()?.to_string();
                Some((k, e.get("second").or(e.get("Value"))?.clone()))
            })
            .collect()
    };
    let mut m = Mat { name, ..Default::default() };
    for (k, v) in pairs(&sp["m_Floats"]) {
        if let Some(x) = v.as_f64() {
            m.floats.insert(k, x as f32);
        }
    }
    for (k, v) in pairs(&sp["m_Colors"]) {
        let g = |c: &str| v[c].as_f64().unwrap_or(0.0) as f32;
        m.colors.insert(k, [g("r"), g("g"), g("b"), g("a")]);
    }
    let mut tex = HashMap::new();
    for (k, v) in pairs(&sp["m_TexEnvs"]) {
        if let Some(id) = v["m_Texture"]["m_PathID"].as_i64().filter(|&i| i != 0) {
            tex.insert(k, id);
        }
    }
    Ok((m, shader, tex))
}

/// The game's character shaders by PathID: (body and hair, face).
pub const STANDARD_SHADER: i64 = 3888839570379262989;
pub const FACE_SHADER: i64 = 8174284373312262851;

/// What kind of material it is, by its shader (or its name when the shader is another).
pub fn kind(name: &str, shader: i64) -> &'static str {
    let l = name.to_lowercase();
    if shader == FACE_SHADER || (l.ends_with("_face") && shader != STANDARD_SHADER) {
        "face"
    } else if shader == STANDARD_SHADER || !(l.contains("_eye") || l.contains("_face")) {
        "standard"
    } else {
        "other"
    }
}

/// Reads a PNG as RGBA8; `flip` turns it upside down (the game's PNGs run bottom-up against the mods' textures).
/// Kept decoded between loads (texcache): the game's pictures are read again for every look and mod of an agent.
pub fn read_png(path: &Path, flip: bool) -> Result<Image, String> {
    crate::texcache::png(path, flip).map(|i| (*i).clone())
}

/// A PNG's pixels from any reader (`flip`: bottom row first).
pub fn png_from<R: std::io::BufRead + std::io::Seek>(reader: R, flip: bool) -> Result<Image, String> {
    let mut dec = png::Decoder::new(reader);
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; r.output_buffer_size().ok_or("png too large")?];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        _ => 1,
    };
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        let sy = if flip { h - 1 - y } else { y };
        for x in 0..w {
            let s = &buf[(sy * info.line_size) + x * ch..][..ch];
            let o = (y * w + x) * 4;
            let px = match ch {
                4 => [s[0], s[1], s[2], s[3]],
                3 => [s[0], s[1], s[2], 255],
                2 => [s[0], s[0], s[0], s[1]],
                _ => [s[0], s[0], s[0], 255],
            };
            rgba[o..o + 4].copy_from_slice(&px);
        }
    }
    Ok(Image { width: w as u32, height: h as u32, rgba, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_lay_out_the_slots() {
        let mut m = Mat { name: "MAT_X_Body_1".into(), shader: "standard".into(), ..Default::default() };
        m.colors.insert("_ShadowColor3".into(), [0.5, 0.6, 0.7, 1.0]);
        m.colors.insert("_OutlineColor".into(), [1.0, 0.5, 0.5, 0.8]);
        m.floats.insert("_HighlightShape5".into(), 1.0);
        m.floats.insert("_SkinMatId".into(), 0.0);
        let p = m.params();
        assert_eq!(p.len(), GAME_PARAMS);
        assert_eq!(p[GameMaterial::slot(2, 1)][..3], [0.5, 0.6, 0.7]);
        assert_eq!(p[GameMaterial::slot(0, 4)], [1.0, 0.5, 0.5, 0.8]);
        assert_eq!(p[GameMaterial::slot(4, 3)][3], 1.0);
        assert_eq!(p[2][0], 0.0);
        // emission: off unless `_Emission` is on; outline: scaled by `_OutlineWidth`, zero when `_Outline` is 0
        assert_eq!(p[GameMaterial::emission(0)][3], 0.0);
        assert_eq!(p[3][2], 1.0);
        m.floats.insert("_Emission".into(), 1.0);
        m.colors.insert("_EmissionColor4".into(), [2.0, 3.0, 4.0, 1.0]);
        m.floats.insert("_Outline".into(), 0.0);
        m.floats.insert("_MaxOutlineZOffset".into(), 0.18);
        let p = m.params();
        assert_eq!(p[GameMaterial::emission(3)], [2.0, 3.0, 4.0, 1.0]);
        assert_eq!(p[GameMaterial::emission(0)][3], 1.0);
        assert_eq!((p[3][2], p[3][3]), (0.0, 0.18));
        assert_eq!(p[GameMaterial::slot(1, 0)], [1.0, 1.0, 1.0, 0.05]);
    }

    #[test]
    fn reads_both_json_forms() {
        let a = br#"{"m_Name":"MAT_A","m_Shader":{"m_PathID":3888839570379262989},"m_SavedProperties":{"m_Floats":{"_Metallic":1.0},"m_Colors":{"_Color":{"r":1,"g":0.5,"b":0,"a":1}},"m_TexEnvs":{"_OtherDataTex":{"m_Texture":{"m_PathID":42}}}}}"#;
        let (m, sh, tex) = read_material_json(a).unwrap();
        assert_eq!((m.name.as_str(), sh, tex["_OtherDataTex"]), ("MAT_A", STANDARD_SHADER, 42));
        assert_eq!(m.colors["_Color"], [1.0, 0.5, 0.0, 1.0]);
        let b = br#"{"m_Name":"MAT_B","m_Shader":{"m_PathID":1},"m_SavedProperties":{"m_Floats":[["_Metallic",0.5]],"m_Colors":[{"first":"_Color","second":{"r":1,"g":1,"b":1,"a":1}}],"m_TexEnvs":[]}}"#;
        let (m, _, _) = read_material_json(b).unwrap();
        assert_eq!(m.floats["_Metallic"], 0.5);
        assert_eq!(kind("MAT_B_Face", 1), "face");
        assert_eq!(kind("MAT_B_Eye", 1), "other");
        assert_eq!(kind("MAT_B_Hair_T", 1), "standard");
    }

    #[test]
    fn matches_by_light_map() {
        let img = |v: u8| Image { width: 32, height: 32, rgba: (0..32 * 32).flat_map(|i| [if i % 32 < 16 { v } else { 0 }, 0, 0, 255]).collect(), ..Default::default() };
        let a = Mat { name: "MAT_X_Body_1".into(), shader: "standard".into(), fp: fingerprint(&img(200)), ..Default::default() };
        let b = Mat { name: "MAT_X_Hair_T".into(), shader: "standard".into(), fp: fingerprint(&img(40)), ..Default::default() };
        let set = Set { mats: vec![a, b] };
        assert_eq!(set.for_part("Body", Some(&img(45))).unwrap().name, "MAT_X_Hair_T");
        assert_eq!(set.for_part("Hair A", None).unwrap().name, "MAT_X_Hair_T");
        assert_eq!(set.for_part("Legs", None).unwrap().name, "MAT_X_Body_1");
    }

    #[test]
    fn shared_light_map_goes_by_name() {
        let img = Image { width: 16, height: 16, rgba: vec![90; 16 * 16 * 4], ..Default::default() };
        let m = |n: &str| Mat { name: n.into(), shader: "standard".into(), fp: fingerprint(&img), ..Default::default() };
        let set = Set { mats: vec![m("MAT_X_Body_2"), m("MAT_X_Hair_T"), m("MAT_X_Eyebrows")] };
        assert_eq!(set.for_part("X Hair A", Some(&img)).unwrap().name, "MAT_X_Hair_T");
        assert_eq!(set.for_part("X Body", Some(&img)).unwrap().name, "MAT_X_Body_2");
        let faces = Set { mats: vec![Mat { name: "MAT_X_Eyebrows".into(), shader: "face".into(), ..Default::default() }, Mat { name: "MAT_X_Face".into(), shader: "face".into(), ..Default::default() }] };
        assert_eq!(faces.face().unwrap().name, "MAT_X_Face");
    }
}

/// A PNG's bytes as RGBA8 (see `read_png`).
pub fn decode_png(bytes: &[u8], flip: bool) -> Result<Image, String> {
    png_from(std::io::Cursor::new(bytes), flip)
}
