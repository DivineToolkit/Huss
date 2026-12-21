//! The interface each supported game implements.
//!
//! League, Deadlock and Zenless Zone Zero (huss-zzz: ZZMI mods and frame dumps) are the adapters so far.
//! Genshin Impact, Honkai: Star Rail and Wuthering Waves are planned as later adapters (see
//! docs/port/PLAN.md); nothing outside an adapter crate may depend on a game's formats.

use std::path::Path;

/// What a game adapter says about a path it was offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    /// Not this game's file.
    No,
    /// Could be ours (extension matches) but the content still has to be read to be sure.
    Maybe,
    /// Definitely ours.
    Yes,
}

pub trait GameAdapter: Send + Sync {
    /// Stable id: "league", "deadlock", later "genshin", "starrail", "zzz", "wuwa".
    fn id(&self) -> &'static str;
    /// Name shown to people.
    fn name(&self) -> &'static str;
    /// Cheap check on a dropped or picked path (name, extension, first bytes).
    fn claim(&self, path: &Path) -> Claim;
}

/// Picks the adapter for a path: the first `Yes`, otherwise the first `Maybe`.
pub fn pick<'a>(adapters: &'a [Box<dyn GameAdapter>], path: &Path) -> Option<&'a dyn GameAdapter> {
    let mut maybe = None;
    for a in adapters {
        match a.claim(path) {
            Claim::Yes => return Some(a.as_ref()),
            Claim::Maybe if maybe.is_none() => maybe = Some(a.as_ref()),
            _ => {}
        }
    }
    maybe
}
