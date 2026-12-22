//! Deadlock adapter: VPK, KV3, Source 2 Viewer, glb heroes with their bone constraints, and maps.

pub mod bkv3;
pub mod game;
pub mod glb;
mod gltfw;
pub mod hero;
pub mod kv3;
mod lz4;
mod meshopt;
mod m4;
pub mod maps;
pub mod map_scene;
mod bc;
pub use huss_core::bc6h;
pub mod mapglb;
pub mod mapmat;
pub mod mapnative;
pub mod vbib;
pub mod vtexf;
pub mod native;
pub mod resource;
pub mod s2v;
pub mod skin;
pub mod labels;
pub mod surfaces;
pub mod vpk;
pub mod vpkfs;
mod vanim;
mod vdecode;
mod vmat;
mod vmdl;
mod vmesh;
pub mod vtex;
pub mod zip;

use huss_core::adapter::{Claim, GameAdapter};
use std::path::Path;

pub struct Deadlock;

impl GameAdapter for Deadlock {
    fn id(&self) -> &'static str {
        "deadlock"
    }

    fn name(&self) -> &'static str {
        "Deadlock"
    }

    fn claim(&self, path: &Path) -> Claim {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
        if name.ends_with(".vpk") {
            Claim::Yes
        } else if name.ends_with(".zip") && skin::is_deadlock_skin(path) {
            // a zip holding a .vpk (read from its central directory); League only says Maybe to zips
            Claim::Yes
        } else {
            Claim::No
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_zips_with_a_vpk() {
        let dir = std::env::temp_dir().join(format!("huss-claim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let with = dir.join("skin.zip");
        let without = dir.join("other.zip");
        std::fs::write(&with, zip::tests::make_zip(&[("readme.txt", b"x", false), ("pak05_dir.vpk", b"vpk", true)])).unwrap();
        std::fs::write(&without, zip::tests::make_zip(&[("a.wad.client", b"x", false)])).unwrap();
        assert_eq!(Deadlock.claim(&with), Claim::Yes);
        assert_eq!(Deadlock.claim(&without), Claim::No);
        assert_eq!(Deadlock.claim(Path::new("x/pak01_dir.VPK")), Claim::Yes);
        std::fs::remove_dir_all(&dir).ok();
    }
}
