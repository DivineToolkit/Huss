//! Every adjustable value of a shot (1.2.7 settings.js): the defaults, the preset tables
//! (LOOKS, LIGHTING, HIGHLIGHTS, EFFECTS, ANGLES) and the merge rules, plus a typed view
//! the renderer reads.
//!
//! The tables live in `settings/tables.json`, generated once from 1.2.7's settings.js with
//! `JSON.stringify` so they are verbatim (key order kept: it is the order the UI lists them).
//! Settings travel as JSON (`serde_json::Value`): the UI and the settings store keep the plain
//! object, exactly like 1.2.7 did, and [`Settings::from_value`] gives the renderer typed values.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::OnceLock;

const TABLES: &str = include_str!("settings/tables.json");

fn tables() -> &'static Value {
    static T: OnceLock<Value> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str(TABLES).expect("settings tables"))
}

/// 1.2.7 DEFAULTS (a fresh copy). The defaults ARE the "Cinematic" look.
pub fn defaults() -> Value {
    tables()["defaults"].clone()
}

/// `LOOKS`: complete looks (light + highlights + grade + fx), in UI order.
pub fn looks() -> &'static Map<String, Value> {
    tables()["looks"].as_object().unwrap()
}
/// `LIGHTING`: presets of the `light` group.
pub fn lighting() -> &'static Map<String, Value> {
    tables()["lighting"].as_object().unwrap()
}
/// `HIGHLIGHTS`: presets of the `highlights` group.
pub fn highlights() -> &'static Map<String, Value> {
    tables()["highlights"].as_object().unwrap()
}
/// `EFFECTS`: presets of the `fx` group (each sets every value).
pub fn effects() -> &'static Map<String, Value> {
    tables()["effects"].as_object().unwrap()
}
/// `ANGLES`: camera angles, `[turn, height]` in degrees.
pub fn angles() -> &'static Map<String, Value> {
    tables()["angles"].as_object().unwrap()
}
/// All tables in one object: `{ defaults, looks, lighting, highlights, effects, angles }`.
pub fn all_tables() -> &'static Value {
    tables()
}

/// JS `typeof` as far as JSON goes (null, arrays and objects are all "object").
fn js_type(v: &Value) -> u8 {
    match v {
        Value::Bool(_) => 0,
        Value::Number(_) => 1,
        Value::String(_) => 2,
        Value::Null | Value::Array(_) | Value::Object(_) => 3,
    }
}

/// settings.js `merge`: recursively copy the keys `dst` already has from `src`; a value only
/// replaces one of the same JS type, so `dst` keeps its shape.
pub fn merge(dst: &mut Value, src: &Value) {
    match dst {
        Value::Object(d) => {
            let Some(s) = src.as_object() else {
                // JS walks Object.keys(dst) and reads src[k]: nothing of a non-object matches
                return;
            };
            for (k, dv) in d.iter_mut() {
                let Some(sv) = s.get(k) else { continue };
                merge_value(dv, sv);
            }
        }
        Value::Array(d) => {
            // arrays are objects too: their indices are the keys
            let s: Option<Vec<&Value>> = match src {
                Value::Array(a) => Some(a.iter().collect()),
                Value::Object(o) => {
                    Some((0..d.len()).filter_map(|i| o.get(&i.to_string())).collect())
                }
                _ => None,
            };
            if let (Value::Array(a), Some(_)) = (src, &s) {
                for (i, dv) in d.iter_mut().enumerate() {
                    if let Some(sv) = a.get(i) {
                        merge_value(dv, sv);
                    }
                }
            }
        }
        _ => {}
    }
}

fn merge_value(dv: &mut Value, sv: &Value) {
    let is_obj = matches!(dv, Value::Object(_) | Value::Array(_));
    if is_obj {
        merge(dv, sv);
    } else if js_type(sv) == js_type(dv) {
        *dv = sv.clone();
    }
}

/// Defaults with `saved` merged over them (settings.js loadSettings).
pub fn load(saved: Option<&Value>) -> Value {
    let mut s = defaults();
    if let Some(v) = saved {
        merge(&mut s, v);
    }
    s
}

const LOOK_GROUPS: [&str; 4] = ["light", "highlights", "grade", "fx"];
/// The groups each skin keeps its own copy of (settings.js SKIN_GROUPS).
pub const SKIN_GROUPS: [&str; 8] = [
    "light",
    "highlights",
    "toon",
    "grade",
    "fx",
    "camera",
    "dof",
    "model",
];
/// Video keys every skin shares (settings.js SHARED_VIDEO).
pub const SHARED_VIDEO: [&str; 6] = ["size", "fps", "quality", "format", "mapDetail", "gameDir"];

/// A look replaces lighting, highlights, colour and finish; pose, camera and export stay.
pub fn apply_look(settings: &mut Value, name: &str) {
    let d = defaults();
    let look = looks().get(name);
    for g in LOOK_GROUPS {
        if let Some(group) = settings.get_mut(g) {
            merge(group, &d[g]);
            if let Some(l) = look.and_then(|l| l.get(g)) {
                merge(group, l);
            }
        }
    }
}

/// True when `settings` is exactly the look `name` (defaults + the look's values) in all four groups.
pub fn is_look(settings: &Value, name: &str) -> bool {
    let d = defaults();
    let look = looks().get(name);
    LOOK_GROUPS.iter().all(|g| {
        let mut want = d[*g].as_object().cloned().unwrap_or_default();
        if let Some(Value::Object(l)) = look.and_then(|l| l.get(*g)) {
            for (k, v) in l {
                want.insert(k.clone(), v.clone());
            }
        }
        want.iter()
            .all(|(k, v)| settings[*g].get(k).is_some_and(|s| js_eq(s, v)))
    })
}

/// JS `===` on JSON scalars (numbers compare as numbers).
fn js_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

/// Presets of a single group only touch the keys they name (`Object.assign`).
pub fn apply_preset(group: &mut Value, preset: &Value) {
    if let (Value::Object(g), Value::Object(p)) = (group, preset) {
        for (k, v) in p {
            g.insert(k.clone(), v.clone());
        }
    }
}

pub fn is_preset(group: &Value, preset: &Value) -> bool {
    preset.as_object().is_some_and(|p| {
        p.iter()
            .all(|(k, v)| group.get(k).is_some_and(|g| js_eq(g, v)))
    })
}

/// FNV-1a over the lowercased skin root, base 36: the per-skin settings key ("skinshot.skin." + this).
pub fn skin_key(root: &str) -> String {
    let mut h: u32 = 2166136261;
    // JS iterates UTF-16 code units of the lowercased string
    for c in root.to_lowercase().encode_utf16() {
        h = (h ^ c as u32).wrapping_mul(16777619);
    }
    let mut n = h;
    let mut s = Vec::new();
    loop {
        let d = (n % 36) as u8;
        s.push(if d < 10 { b'0' + d } else { b'a' + d - 10 });
        n /= 36;
        if n == 0 {
            break;
        }
    }
    s.reverse();
    format!("skinshot.skin.{}", String::from_utf8(s).unwrap())
}

/// What a skin keeps of `s` (settings.js skinPart): the SKIN_GROUPS and the video keys that are not shared.
pub fn skin_part(s: &Value, saved_ms: f64) -> Value {
    let mut part = Map::new();
    part.insert("saved".into(), saved_ms.into());
    for g in SKIN_GROUPS {
        part.insert(g.into(), s[g].clone());
    }
    let video: Map<String, Value> = s["video"]
        .as_object()
        .map(|v| {
            v.iter()
                .filter(|(k, _)| !SHARED_VIDEO.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default();
    part.insert("video".into(), Value::Object(video));
    Value::Object(part)
}

/// A skin's saved part back into `s` (settings.js useSkinSettings after reading it).
pub fn use_skin_part(s: &mut Value, saved: &Value) {
    for g in SKIN_GROUPS {
        if let Some(v) = saved.get(g) {
            if !v.is_null() {
                merge(&mut s[g], v);
            }
        }
    }
    if let Some(Value::Object(v)) = saved.get("video") {
        let mut v = v.clone();
        for k in SHARED_VIDEO {
            v.remove(k);
        }
        let vv = Value::Object(v.clone());
        merge(&mut s["video"], &vv);
        for k in ["introPlace", "outroPlace"] {
            if let Some(p) = v.get(k) {
                s["video"][k] = p.clone();
            }
        }
    }
}

// ---------------------------------------------------------------- typed view

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub backdrop: String,
    pub guides: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Camera {
    pub focal: f32,
    pub roll: f32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dof {
    pub enabled: bool,
    pub blur: f32,
    /// "face", "point" or anything else (= the orbit target)
    pub focus: String,
    /// metres, for focus "point"
    pub distance: f32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Light {
    pub relight: f32,
    pub key: f32,
    pub key_color: String,
    pub key_az: f32,
    pub key_el: f32,
    pub follow: bool,
    pub fill: f32,
    pub fill_color: String,
    pub ambient: f32,
    pub ambient_color: String,
    pub soft: f32,
    pub shadows: bool,
    pub shadow_soft: f32,
    pub ground: f32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Highlights {
    pub amount: f32,
    pub width: f32,
    pub shine: f32,
    pub color_a: String,
    pub angle_a: f32,
    pub strength_a: f32,
    pub color_b: String,
    pub angle_b: f32,
    pub strength_b: f32,
}
/// Anime shading: cel shading (a sharp light/shadow edge, tinted shadows) with outlines and a thin light line
/// round the silhouette, for any game's model. Off: the model is lit as usual.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Toon {
    pub on: bool,
    /// The light line round the silhouette, 0..1.
    pub edge: f32,
    /// Outline width, 0..2 (1: about a pixel at 1080 tall).
    pub outline: f32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Grade {
    pub exposure: f32,
    pub tone: String,
    pub contrast: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub tint: f32,
    pub split: f32,
    pub shadow_tint: String,
    pub highlight_tint: String,
    pub bleach: f32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fx {
    pub bloom: f32,
    pub bloom_threshold: f32,
    pub mist: f32,
    pub detail: f32,
    pub grain: f32,
    pub fade: f32,
    pub fringe: f32,
    pub outline: f32,
    pub outline_color: String,
    pub glow: f32,
    pub glow_color: String,
    pub glow_size: f32,
    pub halation: f32,
    pub streak: f32,
    pub leak: f32,
    pub bars: f32,
    pub scan: f32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOpts {
    pub double_sided: bool,
    pub smooth: f32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quality {
    pub samples: f32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Export {
    pub size: String,
    pub samples: f32,
    pub trim: bool,
}

/// Typed copy of a settings object. `video` stays JSON (the video studio reads it).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub view: View,
    pub camera: Camera,
    pub dof: Dof,
    pub light: Light,
    pub highlights: Highlights,
    pub toon: Toon,
    pub grade: Grade,
    pub fx: Fx,
    pub model: ModelOpts,
    pub quality: Quality,
    pub export: Export,
    pub video: Value,
}

macro_rules! from_defaults {
    ($($t:ident => $g:literal),*) => {$(
        impl Default for $t {
            fn default() -> Self {
                serde_json::from_value(tables()["defaults"][$g].clone()).expect($g)
            }
        }
    )*};
}
from_defaults!(View => "view", Camera => "camera", Dof => "dof", Light => "light", Highlights => "highlights", Toon => "toon", Grade => "grade", Fx => "fx", ModelOpts => "model", Quality => "quality", Export => "export");

impl Default for Settings {
    fn default() -> Self {
        Self::from_value(&defaults())
    }
}

impl Settings {
    /// Typed view of a settings object: merged over the defaults first, so missing or
    /// mistyped keys read as their defaults (as 1.2.7's loadSettings).
    pub fn from_value(v: &Value) -> Self {
        let merged = load(Some(v));
        let g = |k: &str| merged.get(k).cloned().unwrap_or(Value::Null);
        Settings {
            view: serde_json::from_value(g("view")).unwrap_or_default(),
            camera: serde_json::from_value(g("camera")).unwrap_or_default(),
            dof: serde_json::from_value(g("dof")).unwrap_or_default(),
            light: serde_json::from_value(g("light")).unwrap_or_default(),
            highlights: serde_json::from_value(g("highlights")).unwrap_or_default(),
            toon: serde_json::from_value(g("toon")).unwrap_or_default(),
            grade: serde_json::from_value(g("grade")).unwrap_or_default(),
            fx: serde_json::from_value(g("fx")).unwrap_or_default(),
            model: serde_json::from_value(g("model")).unwrap_or_default(),
            quality: serde_json::from_value(g("quality")).unwrap_or_default(),
            export: serde_json::from_value(g("export")).unwrap_or_default(),
            video: g("video"),
        }
    }

    pub fn from_json(s: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(s).map_err(|e| e.to_string())?;
        Ok(Self::from_value(&v))
    }

    /// `export.size` "1920x1080" as numbers (1920x1080 if unreadable).
    pub fn export_size(&self) -> (u32, u32) {
        let mut it = self
            .export
            .size
            .split(['x', 'X'])
            .map(|n| n.trim().parse::<u32>().ok());
        match (it.next().flatten(), it.next().flatten()) {
            (Some(w), Some(h)) if w > 0 && h > 0 => (w, h),
            _ => (1920, 1080),
        }
    }
}

/// `#rrggbb` as 0..1 display values (cine.js `display`).
pub fn hex_display(hex: &str) -> [f32; 3] {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    [
        ((n >> 16) & 255) as f32 / 255.0,
        ((n >> 8) & 255) as f32 / 255.0,
        (n & 255) as f32 / 255.0,
    ]
}

/// `#rrggbb` as linear working colour (three.js `new Color(hex)` with colour management on).
pub fn hex_linear(hex: &str) -> [f32; 3] {
    hex_display(hex).map(srgb_to_linear)
}

/// three.js SRGBToLinear.
pub fn srgb_to_linear(c: f32) -> f32 {
    if c < 0.04045 {
        c * 0.0773993808
    } else {
        (c * 0.9478672986 + 0.0521327014).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_parse() {
        let s = Settings::default();
        assert_eq!(s.camera.focal, 70.0);
        assert_eq!(s.light.key_color, "#fff4ea");
        // no glow on the model by default (user choice for 2.0; 1.2.7 had bloom 0.25, mist 0.18)
        assert_eq!(s.fx.bloom, 0.0);
        assert_eq!(s.fx.mist, 0.0);
        assert_eq!(s.quality.samples, 192.0);
        assert_eq!(s.export_size(), (1920, 1080));
        assert_eq!(looks().len(), 38);
        assert_eq!(looks().keys().next().unwrap(), "Cinematic");
        assert_eq!(effects().len(), 19);
    }

    #[test]
    fn merge_keeps_shape() {
        let mut s = defaults();
        merge(
            &mut s,
            &serde_json::json!({ "light": { "key": 2, "keyColor": 5, "bogus": 1 }, "camera": "x" }),
        );
        assert_eq!(s["light"]["key"], 2);
        assert_eq!(s["light"]["keyColor"], "#fff4ea");
        assert!(s["light"].get("bogus").is_none());
        assert_eq!(s["camera"]["focal"], 70);
        // null place takes an object (typeof null === 'object')
        merge(
            &mut s,
            &serde_json::json!({ "video": { "introPlace": { "x": 1 } } }),
        );
        assert_eq!(s["video"]["introPlace"]["x"], 1);
    }

    #[test]
    fn looks_apply() {
        let mut s = defaults();
        apply_look(&mut s, "Noir");
        assert_eq!(s["grade"]["saturation"], 0.06);
        assert_eq!(s["fx"]["grain"], 0.6);
        assert_eq!(s["fx"]["mist"], 0); // Noir keeps the default finish (no glow)
        assert!(is_look(&s, "Noir"));
        assert!(!is_look(&s, "Cinematic"));
        apply_look(&mut s, "Cinematic");
        assert!(is_look(&s, "Cinematic"));
    }

    #[test]
    fn skin_keys() {
        // FNV-1a 32 of "abc" = 0x1a47e90b
        assert_eq!(skin_key("ABC"), format!("skinshot.skin.{}", "7aigaz"));
    }

    #[test]
    fn colours() {
        let c = hex_linear("#ffffff");
        assert!((c[0] - 1.0).abs() < 1e-6);
        assert!((hex_display("#808080")[0] - 128.0 / 255.0).abs() < 1e-6);
    }
}
