//! Huss's ZZZ replay helper. It loads XXMI's d3d11.dll (3DMigoto, from a sandbox folder Huss sets up next to this exe)
//! and replays the game's draws for one character from a draw table (huss-zzz `replay::table`), so XXMI runs a mod's
//! ini exactly as in game: hash matches, ZZMI's shared command lists, keys, custom shaders. Underneath XXMI it watches
//! the real context's draw calls and reads back what was drawn: buffers, index ranges and textures per draw.
//!
//! It stays alive and takes one JSON request per line on stdin, answering one JSON line on stdout:
//!   {"op":"open","scene":"<scene.json>","reload":true}   new scene; `reload` makes XXMI read its inis again (F10)
//!   {"op":"keys","presses":[[vk,...],...]}               each press held during one frame (a key and its modifiers)
//!   {"op":"capture","out":"<dir>","tex_dir":"<dir>"}     next frame's draws into <dir>/capture.json + buffers; the mod's
//!                                                        textures into tex_dir, named by content (written once)
//!   {"op":"shot","out":"<file.png>"}                     a picture (debug: game textures have no content here)
//!   {"op":"quit"}
//! Nothing in here is per agent or per mod. The window is never shown, and the user's real keyboard never reaches the
//! hosted XXMI: its GetAsyncKeyState import is replaced and answers only the keys a request holds.

#[cfg(not(windows))]
fn main() {
    eprintln!("huss-replay runs on Windows only");
}

#[cfg(windows)]
mod host;

#[cfg(windows)]
fn main() {
    host::main();
}
