//! The template model (model.json), exactly as 1.2.7's thumbtemplate.js writes it: layers bottom first, ids
//! `L<n>` depth-first (a group before its children), each layer's pixels in a PNG beside model.json.
//! Field order follows the JS objects so a written model.json reads the same as 1.2.7's.

use serde::{Deserialize, Serialize};

/// An RGB colour 0..255 (kept as numbers: JSON from older versions may carry fractions).
pub type Rgb = [f64; 3];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Model {
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub psd: String,
    pub layers: Vec<Layer>,
    /// The cache key the bundled copy was made from (bundled model.json only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// A picture in the template folder, placed in the document.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ImageRef {
    pub file: String,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// A layer mask: grey picture (in red, alpha 255) plus the value outside its rectangle.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MaskRef {
    pub file: String,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    #[serde(default = "full")]
    pub outside: f64,
}
fn full() -> f64 {
    255.0
}
fn one() -> f64 {
    1.0
}
fn normal() -> String {
    "normal".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Layer {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default = "one")]
    pub opacity: f64,
    #[serde(default = "normal")]
    pub blend: String,
    #[serde(default)]
    pub clip: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<MaskRef>,
    #[serde(flatten)]
    pub kind: Kind,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind")]
pub enum Kind {
    #[serde(rename = "group")]
    Group { children: Vec<Layer> },
    #[serde(rename = "hue")]
    Hue {
        #[serde(default)]
        hue: f64,
        #[serde(default)]
        saturation: f64,
        #[serde(default)]
        lightness: f64,
        #[serde(default)]
        colorize: bool,
    },
    #[serde(rename = "levels")]
    Levels {
        #[serde(rename = "inBlack", default)]
        in_black: f64,
        #[serde(rename = "inWhite", default = "full")]
        in_white: f64,
        #[serde(default = "one")]
        gamma: f64,
        #[serde(rename = "outBlack", default)]
        out_black: f64,
        #[serde(rename = "outWhite", default = "full")]
        out_white: f64,
    },
    #[serde(rename = "curves")]
    Curves {
        #[serde(default)]
        rgb: Option<Vec<f64>>,
        #[serde(default)]
        r: Option<Vec<f64>>,
        #[serde(default)]
        g: Option<Vec<f64>>,
        #[serde(default)]
        b: Option<Vec<f64>>,
    },
    #[serde(rename = "balance")]
    Balance {
        shadows: [f64; 3],
        midtones: [f64; 3],
        highlights: [f64; 3],
        #[serde(rename = "keepLight", default)]
        keep_light: bool,
    },
    #[serde(rename = "adjust-unsupported")]
    AdjustUnsupported {
        #[serde(rename = "type", default)]
        kind: String,
    },
    #[serde(rename = "text")]
    Text(TextLayer),
    #[serde(rename = "smart")]
    Smart(Picture),
    #[serde(rename = "fill")]
    Fill(Picture),
    #[serde(rename = "pixel")]
    Pixel(Picture),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Picture {
    pub image: Option<ImageRef>,
    #[serde(default)]
    pub effects: Option<Effects>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TextLayer {
    #[serde(default)]
    pub text: String,
    /// Photoshop's text transform [a, b, c, d, e, f] (a DOMMatrix 2D).
    #[serde(default)]
    pub transform: Option<[f64; 6]>,
    #[serde(default)]
    pub font: Option<String>,
    #[serde(default)]
    pub size: f64,
    #[serde(default)]
    pub caps: bool,
    #[serde(default)]
    pub tracking: f64,
    #[serde(default = "white")]
    pub color: Rgb,
    #[serde(default = "left")]
    pub justify: String,
    #[serde(default)]
    pub effects: Option<Effects>,
    /// How Photoshop drew it.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<ImageRef>,
}
fn white() -> Rgb {
    [255.0, 255.0, 255.0]
}
fn left() -> String {
    "left".into()
}

/// Layer styles in plain numbers (thumbtemplate.js effectsOf). Also the shape of an edit's `fx` (a title style).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Effects {
    #[serde(rename = "dropShadow", default, skip_serializing_if = "Option::is_none")]
    pub drop_shadow: Option<Vec<Shadow>>,
    #[serde(rename = "innerShadow", default, skip_serializing_if = "Option::is_none")]
    pub inner_shadow: Option<Vec<Shadow>>,
    #[serde(rename = "outerGlow", default, skip_serializing_if = "Option::is_none")]
    pub outer_glow: Option<Vec<Glow>>,
    #[serde(rename = "innerGlow", default, skip_serializing_if = "Option::is_none")]
    pub inner_glow: Option<Vec<Glow>>,
    #[serde(rename = "solidFill", default, skip_serializing_if = "Option::is_none")]
    pub solid_fill: Option<Vec<SolidFill>>,
    #[serde(rename = "gradientOverlay", default, skip_serializing_if = "Option::is_none")]
    pub gradient_overlay: Option<Vec<GradientOverlay>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<Vec<Stroke>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Shadow {
    #[serde(default)]
    pub color: Option<Rgb>,
    #[serde(default)]
    pub opacity: Option<f64>,
    #[serde(default)]
    pub blend: Option<String>,
    #[serde(default)]
    pub angle: Option<f64>,
    #[serde(default)]
    pub distance: f64,
    #[serde(default)]
    pub size: f64,
    #[serde(default)]
    pub choke: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Glow {
    #[serde(default)]
    pub color: Option<Rgb>,
    #[serde(default)]
    pub opacity: Option<f64>,
    #[serde(default)]
    pub blend: Option<String>,
    #[serde(default)]
    pub size: f64,
    #[serde(default)]
    pub choke: f64,
    /// innerGlow only ("edge" / "center").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default)]
    pub range: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SolidFill {
    #[serde(default)]
    pub color: Option<Rgb>,
    #[serde(default)]
    pub opacity: Option<f64>,
    #[serde(default)]
    pub blend: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Offset {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GradientOverlay {
    #[serde(default)]
    pub opacity: Option<f64>,
    #[serde(default)]
    pub blend: Option<String>,
    #[serde(default)]
    pub angle: Option<f64>,
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub reverse: Option<bool>,
    #[serde(default)]
    pub scale: Option<f64>,
    #[serde(default)]
    pub offset: Option<Offset>,
    #[serde(default)]
    pub stops: Vec<ColorStop>,
    #[serde(default)]
    pub alpha: Vec<AlphaStop>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ColorStop {
    pub at: f64,
    pub color: Option<Rgb>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AlphaStop {
    pub at: f64,
    pub opacity: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Stroke {
    #[serde(default)]
    pub color: Option<Rgb>,
    #[serde(default)]
    pub opacity: Option<f64>,
    #[serde(default)]
    pub size: f64,
    #[serde(default)]
    pub position: Option<String>,
    #[serde(default)]
    pub blend: Option<String>,
}

impl Layer {
    pub fn children(&self) -> Option<&[Layer]> {
        match &self.kind {
            Kind::Group { children } => Some(children),
            _ => None,
        }
    }
    /// Hue/Saturation, Levels, Curves or Color Balance (thumbcomp.js isAdjustment).
    pub fn is_adjustment(&self) -> bool {
        matches!(self.kind, Kind::Hue { .. } | Kind::Levels { .. } | Kind::Curves { .. } | Kind::Balance { .. })
    }
    pub fn picture(&self) -> Option<&Picture> {
        match &self.kind {
            Kind::Smart(p) | Kind::Fill(p) | Kind::Pixel(p) => Some(p),
            _ => None,
        }
    }
    pub fn text(&self) -> Option<&TextLayer> {
        match &self.kind {
            Kind::Text(t) => Some(t),
            _ => None,
        }
    }
    /// "group", "hue", "smart"... as in model.json.
    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            Kind::Group { .. } => "group",
            Kind::Hue { .. } => "hue",
            Kind::Levels { .. } => "levels",
            Kind::Curves { .. } => "curves",
            Kind::Balance { .. } => "balance",
            Kind::AdjustUnsupported { .. } => "adjust-unsupported",
            Kind::Text(_) => "text",
            Kind::Smart(_) => "smart",
            Kind::Fill(_) => "fill",
            Kind::Pixel(_) => "pixel",
        }
    }
}

impl Model {
    /// Every layer, depth first (the order of their ids).
    pub fn flat(&self) -> Vec<&Layer> {
        fn walk<'a>(l: &'a [Layer], out: &mut Vec<&'a Layer>) {
            for x in l {
                out.push(x);
                if let Some(c) = x.children() {
                    walk(c, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.layers, &mut out);
        out
    }
    /// Every picture file the model refers to (images, masks, text refs).
    pub fn files(&self) -> Vec<String> {
        let mut out = Vec::new();
        for l in self.flat() {
            if let Some(m) = &l.mask {
                out.push(m.file.clone());
            }
            if let Some(p) = l.picture().and_then(|p| p.image.as_ref()) {
                out.push(p.file.clone());
            }
            if let Some(r) = l.text().and_then(|t| t.reference.as_ref()) {
                out.push(r.file.clone());
            }
        }
        out
    }
}
