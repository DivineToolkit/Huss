//! Animations (placeholder while the decoder is written).
use crate::gltfw::Writer;
use crate::vmdl::Model;
use crate::vpkfs::Loader;
use serde_json::Value;

pub fn export(_loader: &Loader, _model: &Model, _w: &mut Writer) -> Result<Vec<Value>, String> {
    Ok(Vec::new())
}
