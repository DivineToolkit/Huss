//! What the editor changes, in 1.2.7's saved shape: `{ edits, accent }` where `edits` maps a layer id (or an added
//! thing's id) to its settings, plus the special keys `__dark`, `__extras`, `__text` and `__finish`
//! (thumbnail.js). Unknown keys are ignored, missing ones mean "as the template has it".

use crate::model::Effects;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A layer's settings (thumbnail.js `T.edits[id]`). Every field is optional.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LayerEdit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flip: Option<bool>,
    /// Blur in px (a CSS blur: Gaussian sigma = px).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// "#rrggbb" for a plain title's letters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// A title style name (TITLE_STYLES), "template" = the PSD's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// Layer styles in place of the PSD's (set from `style` when drawing).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fx: Option<Effects>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hue: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lightness: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gamma: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<PicShadow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glow: Option<PicGlow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline: Option<PicOutline>,
    #[serde(rename = "noMask", skip_serializing_if = "Option::is_none")]
    pub no_mask: Option<bool>,
    /// Another font for the words: a PostScript or full font name (any installed font, as `thumb_fonts` lists).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// The letters filled with a gradient of the user's own colours (drawn over the style's fill, never recoloured
    /// by the accent).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient: Option<FreeGradient>,
    /// Width the words are fitted into (set from `__text` when drawing).
    #[serde(rename = "fitW", skip_serializing_if = "Option::is_none")]
    pub fit_w: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FreeGradient {
    /// "#rrggbb" stops, spread evenly (two or more).
    pub colors: Vec<String>,
    /// Degrees, as Photoshop: 90 runs bottom to top.
    pub angle: Option<f64>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PicShadow {
    pub amount: Option<f64>,
    pub size: Option<f64>,
    pub drop: Option<f64>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PicGlow {
    pub amount: Option<f64>,
    pub size: Option<f64>,
    pub color: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PicOutline {
    pub size: Option<f64>,
    pub color: Option<String>,
}

/// The dark shape behind the character (`__dark`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DarkEdit {
    /// "oval" (the template's) or "follow" (the character's outline); default follow when there is a render.
    pub mode: Option<String>,
    pub hidden: Option<bool>,
    pub amount: Option<f64>,
    pub soft: Option<f64>,
    pub spread: Option<f64>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub scale: Option<f64>,
}

/// `__text`: long names fitted (default on) into maxW px (default 1150).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TextFit {
    pub fit: Option<bool>,
    #[serde(rename = "maxW")]
    pub max_w: Option<f64>,
}

/// `__finish`: the grade over the whole picture.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Finish {
    pub contrast: Option<f64>,
    pub saturation: Option<f64>,
    pub brightness: Option<f64>,
    pub vignette: Option<f64>,
    pub warmth: Option<f64>,
}

/// Something the editor adds (`__extras[]`, thumbextras.js ADDS): text, badge, icon, arrow or circle.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ExtraDef {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// "#rrggbb" or "accent".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(rename = "textColor", skip_serializing_if = "Option::is_none")]
    pub text_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ring: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rot: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub len: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,
}

/// The whole edit state (the saved `edits` object), split into per-layer settings and the special keys.
#[derive(Debug, Clone, Default)]
pub struct Edits {
    pub layers: HashMap<String, LayerEdit>,
    pub dark: Option<DarkEdit>,
    pub extras: Vec<ExtraDef>,
    pub text: TextFit,
    pub finish: Option<Finish>,
}

impl Edits {
    /// From the saved `edits` JSON object (null or anything not an object = no edits).
    pub fn from_json(v: &serde_json::Value) -> Edits {
        let mut out = Edits::default();
        let Some(map) = v.as_object() else { return out };
        for (k, val) in map {
            match k.as_str() {
                "__dark" => out.dark = serde_json::from_value(val.clone()).ok(),
                "__extras" => out.extras = serde_json::from_value(val.clone()).unwrap_or_default(),
                "__text" => out.text = serde_json::from_value(val.clone()).unwrap_or_default(),
                "__finish" => out.finish = serde_json::from_value(val.clone()).ok(),
                _ => {
                    if let Ok(e) = serde_json::from_value::<LayerEdit>(val.clone()) {
                        out.layers.insert(k.clone(), e);
                    }
                }
            }
        }
        out
    }
    pub fn get(&self, id: &str) -> LayerEdit {
        self.layers.get(id).cloned().unwrap_or_default()
    }
}

/// The saved per-skin state (thumbnail.js save(): `{ edits, accent }`, accent "#rrggbb" or null).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Saved {
    #[serde(default)]
    pub edits: serde_json::Value,
    #[serde(default)]
    pub accent: Option<String>,
}
