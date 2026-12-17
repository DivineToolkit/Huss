//! Huss renderer.
//!
//! M0: brings up wgpu on the window's canvas (WebGPU) and draws a test frame.
//! The same crate builds natively for headless renders later.

mod gpu;

pub use gpu::{Caps, Gpu};

#[cfg(target_arch = "wasm32")]
mod web;
