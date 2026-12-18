//! A PSD reader for the thumbnail templates (see extract.rs). Owned by the PSD work; placeholder.

/// The template read out of a PSD: the model and its pictures (file name, picture).
pub struct Extracted {
    pub model: crate::model::Model,
    pub files: Vec<(String, crate::image::Rgba)>,
}

/// Reads a PSD the way 1.2.7's thumbtemplate.js does (ag-psd). `psd_name` is the file name stored in model.psd.
pub fn extract(_bytes: &[u8], _psd_name: &str) -> Result<Extracted, String> {
    Err("PSD reading is not built yet".into())
}
