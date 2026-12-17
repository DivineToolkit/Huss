//! Huss renderer: runs in the window as WebAssembly (WebGPU); the same crate builds natively.

pub mod camera;
mod gpu;
pub mod viewport;

pub use gpu::{Caps, Gpu};

#[cfg(target_arch = "wasm32")]
mod web;
