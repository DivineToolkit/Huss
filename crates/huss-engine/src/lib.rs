//! Huss renderer: runs in the window as WebAssembly (WebGPU); the same crate builds natively.

pub mod camera;
pub mod cine;
mod dfg_lut;
pub mod env;
pub mod envmap;
pub mod pose;
mod gpu;
pub mod jobs;
pub mod look;
pub mod mipgen;
pub mod post;
pub mod readback;
pub mod scene;
pub mod video_render;

pub use gpu::{Caps, Gpu};

#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
mod web_video;
#[cfg(target_arch = "wasm32")]
mod web_pose;
#[cfg(target_arch = "wasm32")]
mod web_env;
