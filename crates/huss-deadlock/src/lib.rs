//! Deadlock adapter.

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
        } else {
            // Zips holding a .vpk are recognised once the zip reader lands (M4).
            Claim::No
        }
    }
}
