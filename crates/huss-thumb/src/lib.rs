//! Huss thumbnails (1.2.7 thumbtemplate.js + thumbcomp.js + thumbextras.js + the drawing half of thumbnail.js).

pub mod adjust;
pub mod color;
pub mod compositor;
pub mod edits;
pub mod editor;
pub mod extras;
pub mod fonts;
pub mod image;
pub mod raster;
pub mod template;
pub mod text;
pub mod model;
pub mod psd;

pub use image::Rgba;
pub use model::Model;

/// JSON values equal with numbers compared as numbers (1 == 1.0).
pub fn json_eq(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    use serde_json::Value as V;
    match (a, b) {
        (V::Number(x), V::Number(y)) => x.as_f64() == y.as_f64(),
        (V::Array(x), V::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| json_eq(a, b)),
        (V::Object(x), V::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w))),
        _ => a == b,
    }
}
