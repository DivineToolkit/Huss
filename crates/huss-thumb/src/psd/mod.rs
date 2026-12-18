//! A PSD reader for the thumbnail templates: enough of ag-psd 34 (readPsd with useImageData) to give what
//! 1.2.7's thumbtemplate.js load() writes: model.json and the pictures (layers, masks, text references,
//! Photoshop's composite). 8-bit RGB / grayscale documents, PSD and PSB.

mod descriptor;
mod engine_data;
mod layers;
mod reader;

pub use layers::{read_psd, Psd, PsdLayer};

/// The template read out of a PSD: the model and its pictures (file name, picture).
pub struct Extracted {
    pub model: crate::model::Model,
    pub files: Vec<(String, crate::image::Rgba)>,
}

/// Reads a PSD the way 1.2.7's thumbtemplate.js does (ag-psd). `psd_name` is the file name stored in model.psd.
pub fn extract(bytes: &[u8], psd_name: &str) -> Result<Extracted, String> {
    let psd = read_psd(bytes)?;
    layers::to_model(psd, psd_name)
}
