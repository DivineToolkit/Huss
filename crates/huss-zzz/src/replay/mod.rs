//! The replay loader: runs the real XXMI on a mod in a hidden helper (huss-replay) that replays the game's draws for
//! the character, and reads back what XXMI drew. See table (what the game draws), host (the helper), keys (toggles).

pub mod table;
