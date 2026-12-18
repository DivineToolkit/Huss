//! League of Legends adapter.

pub mod anm;
pub mod bin;
pub mod game;
pub mod mapgeo;
pub mod package;
pub mod reader;
pub mod skin;
pub mod skl;
pub mod skn;
pub mod tex;
pub mod text;
pub mod wad;

use huss_core::adapter::{Claim, GameAdapter};
use std::path::Path;

pub struct League;

impl GameAdapter for League {
    fn id(&self) -> &'static str {
        "league"
    }

    fn name(&self) -> &'static str {
        "League of Legends"
    }

    fn claim(&self, path: &Path) -> Claim {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
        if name.ends_with(".fantome") || name.ends_with(".modpkg") || name.ends_with(".wad.client") || name.ends_with(".wad") {
            Claim::Yes
        } else if name.ends_with(".zip") || path.is_dir() {
            // A zip may hold a Deadlock .vpk instead; folders are unpacked League skins.
            Claim::Maybe
        } else {
            Claim::No
        }
    }
}
