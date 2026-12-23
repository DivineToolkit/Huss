//! Huss shared, game-agnostic types.
//!
//! Every game is a [`adapter::GameAdapter`]. The renderer and every export only
//! ever see the types in this crate, never a game's own formats.

pub mod adapter;
pub mod bc6h;
pub mod anim;
pub mod hash;
pub mod model;
pub mod pack;
pub mod scene;
pub mod baked;
pub mod settings;
pub mod wire;
