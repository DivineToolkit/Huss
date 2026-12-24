//! What the game itself draws for an agent, from its runtime prefab (`zzz_prefabs.json`, made by
//! scripts/zzz-prefab-index.py from the user's game files: names, block numbers and PathIDs only).
//!
//! - The renderers of the agent's battle prefab (`Avatar_<Sex>_Size<N>_<Tag>`, else `_Fighting` / `_MainCity`), each
//!   with the exact mesh copy and Blocks file the game binds (the LOD0 path its LOD controller names, resolved through
//!   the game's own bundle index) and its materials in submesh order. No vote over the many effect and UI copies of
//!   a renderer (an effect clone outvoted Severian's real materials).
//! - Whether each renderer is on in the prefab: an outfit's prefab holds only the outfit's renderers, and the parts
//!   the game keeps off (weapons out of combat) are drawn only when a mod draws them.
//! - Every texture the materials name, game-wide (a texture often sits in a Blocks file no other list names).
//! - Which Blocks files are the game's patches (`Persistent/Blocks`, loaded over the base): those are read there.

use serde::Deserialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

const PREFABS: &str = include_str!("../zzz_prefabs.json");

#[derive(Debug, Deserialize)]
pub struct Index {
    pub version: u32,
    /// The game's data revision the index was made from (`Persistent/res_revision`).
    pub revision: String,
    /// Blocks files read from `Persistent/Blocks` (a sub-path there when not at its top).
    pub persist: Vec<String>,
    pub agents: HashMap<String, Prefab>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Prefab {
    pub prefab: String,
    pub blk: String,
    #[serde(default)]
    pub variant: String,
    pub renderers: Vec<Renderer>,
    /// Texture PathID -> (name, Blocks file).
    pub textures: HashMap<String, (String, String)>,
    /// The renderers the agent-screen prefab (`<avatar>_UI`) has on: the agent as the game shows it out of combat,
    /// without battle-only parts (Remielle's cannons, Astra's weapon, effect meshes). None: no such prefab.
    #[serde(default)]
    pub show: Option<Vec<String>>,
    /// The pieces the agent screen brings out though its prefab keeps their renderer off (Norma's mech seat, which
    /// her screen clips put under her): staged by the screen's own clip (scripts/zzz-prefab-ui.py). Drawn, and shown
    /// in the poses whose clip brings them out (`gamerig::unstaged_out_of_sight`).
    #[serde(default)]
    pub stage: Vec<String>,
}

impl Prefab {
    /// Whether the game draws renderer `r` when it shows the agent: on in the agent-screen prefab when there is one
    /// (that prefab alone says what the screen shows: it turns on pieces the battle prefab keeps off, Rina's dolls,
    /// Lucy's and Vivian's screen weapons, and off battle-only ones), else on in the battle prefab.
    pub fn drawn(&self, r: &Renderer) -> bool {
        match &self.show {
            Some(s) => s.iter().chain(&self.stage).any(|g| g == &r.go),
            None => r.active,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Renderer {
    pub go: String,
    pub active: bool,
    pub mesh: String,
    pub mesh_blk: String,
    pub mesh_pid: String,
    pub materials: Vec<MatRef>,
    /// The far-LOD shadow proxy (MAT_CharacterProxyShadow): never drawn in a close view.
    #[serde(default)]
    pub lod: bool,
    #[serde(default, rename = "static")]
    pub is_static: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MatRef {
    pub name: String,
    pub blk: String,
    pub pid: String,
}

pub fn index() -> &'static Index {
    static I: std::sync::OnceLock<Index> = std::sync::OnceLock::new();
    I.get_or_init(|| serde_json::from_str(PREFABS).expect("zzz_prefabs.json"))
}

pub fn entry(agent: &str) -> Option<&'static Prefab> {
    index().agents.get(agent)
}

fn first_word(s: &str) -> &str {
    s.split('_').next().unwrap_or(s)
}

/// The prefab renderers that are the agent's own skinned parts: not LOD proxies or static meshes, and not another
/// agent's (a team prefab such as Sunbringer's also holds Lindverne's and CampusLead's renderers): a renderer the
/// agent's rig or mesh copies name, or one whose first name word is one of theirs (`Sigrid_Traversing_Weapon`).
pub fn own_renderers<'a>(p: &'a Prefab, known: &HashSet<String>) -> Vec<&'a Renderer> {
    let words: HashSet<&str> = known.iter().map(|k| first_word(k)).collect();
    p.renderers.iter().filter(|r| !r.lod && !r.is_static && (known.contains(&r.go) || words.contains(first_word(&r.go)))).collect()
}

/// The game's patch folder next to `blocks` (StreamingAssets/Blocks): `ZenlessZoneZero_Data/Persistent/Blocks`.
fn persist_dir(blocks: &Path) -> Option<PathBuf> {
    Some(blocks.parent()?.parent()?.join("Persistent").join("Blocks"))
}

/// Where Blocks file `n` is: the patch copy when the game has one (it loads those over the base), else the base.
pub fn block_path(blocks: &Path, n: &str) -> PathBuf {
    static PERSIST: std::sync::OnceLock<HashMap<String, String>> = std::sync::OnceLock::new();
    let rel = PERSIST.get_or_init(|| index().persist.iter().map(|p| (p.rsplit('/').next().unwrap_or(p).to_string(), p.clone())).collect());
    let base = blocks.join(format!("{n}.blk"));
    if let Some(pd) = persist_dir(blocks) {
        let listed = rel.get(n).map(|r| pd.join(format!("{r}.blk")));
        for p in listed.into_iter().chain([pd.join(format!("{n}.blk"))]) {
            if p.is_file() {
                return p;
            }
        }
    }
    base
}

/// Whether Blocks file `n` is one of the game's patches (Persistent): a mesh there replaces the base game's copy.
pub fn is_patch(n: &str) -> bool {
    index().persist.iter().any(|p| p.rsplit('/').next().unwrap_or(p) == n)
}

/// Whether the game has Blocks file `n` (in either folder).
pub fn has_block(blocks: &Path, n: &str) -> bool {
    block_path(blocks, n).is_file()
}

/// Copies Blocks files (by number, each from where the game reads it) into a fresh `dir`.
pub fn stage(blocks: &Path, numbers: &BTreeSet<&str>, dir: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for n in numbers {
        let from = block_path(blocks, n);
        std::fs::copy(&from, dir.join(format!("{n}.blk"))).map_err(|e| format!("The game file {} is missing ({e}). The game may have updated since this Huss was made.", from.display()))?;
    }
    Ok(())
}

/// The data revision of the user's game (`Persistent/res_revision`), when it can be read.
pub fn game_revision(blocks: &Path) -> Option<String> {
    let p = persist_dir(blocks)?.parent()?.join("res_revision");
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_reads_and_filters_team_prefabs() {
        let i = index();
        assert_eq!(i.version, 1);
        assert!(i.agents.len() >= 128);
        // Sunbringer's battle prefab also holds Lindverne's and CampusLead's renderers
        let p = entry("Sunbringer").unwrap();
        let known: HashSet<String> = ["Sunbringer_Body_1".to_string(), "Sunbringer_Face".to_string()].into();
        let own = own_renderers(p, &known);
        assert!(own.iter().all(|r| r.go.starts_with("Sunbringer_")));
        assert!(own.iter().any(|r| r.go == "Sunbringer_Hair"));
        assert!(p.renderers.iter().any(|r| r.go.starts_with("Lindverne_")));
        // Norma's body colour map sits in a Blocks file the rig lists do not name
        let n = entry("Norma").unwrap();
        assert!(n.textures.values().any(|(name, blk)| name == "Norma_Body_Map1_D" && blk == "3433372715"));
    }

    #[test]
    fn battle_only_parts_are_not_drawn_as_the_agent_screen_shows_her() {
        let p = entry("Remielle").unwrap();
        let r = |g: &str| p.renderers.iter().find(|r| r.go == g).unwrap();
        assert!(r("Remielle_Cannon_L_01").active && !p.drawn(r("Remielle_Cannon_L_01")));
        assert!(p.drawn(r("Remielle_Origin_Body_1")) && p.drawn(r("Remielle_Wings")) && p.drawn(r("Remielle_Hair")));
    }

    #[test]
    fn the_agent_screen_shows_what_its_own_prefab_turns_on() {
        // Rina's dolls are off in her battle prefab (the fight brings them in) and on in her agent-screen prefab
        let p = entry("Rina").unwrap();
        let r = |g: &str| p.renderers.iter().find(|r| r.go == g).unwrap();
        assert!(!r("Rina_Anastacia_High").active && p.drawn(r("Rina_Anastacia_High")));
        assert!(!p.drawn(r("Rina_Anastacia_Low")));
        // Vivian's screen weapon replaces her battle one
        let v = entry("Vivian").unwrap();
        let w = |g: &str| v.renderers.iter().find(|r| r.go == g).unwrap();
        assert!(v.drawn(w("Vivian_Weapon_01")) && !v.drawn(w("Vivian_Weapon_03")));
        // Norma's mech seat: off in both prefabs, brought under her by her agent-screen clip
        let n = entry("Norma").unwrap();
        let x = |g: &str| n.renderers.iter().find(|r| r.go == g).unwrap();
        assert!(n.drawn(x("Norma_Weapon01")) && n.drawn(x("Norma_Weapon03_1")) && !n.drawn(x("Norma_Weapon07")));
        // Astra's staff: held back in her agent-screen prefab, in her hand in its clip (as mod previews taken on that
        // screen show), with the CD her battle prefab draws on it and not the one it keeps off
        let a = entry("Astra").unwrap();
        let y = |g: &str| a.renderers.iter().find(|r| r.go == g).unwrap();
        assert!(a.drawn(y("Astra_Weapon")) && a.drawn(y("Astra_WeaponCD_1")) && !a.drawn(y("Astra_WeaponCD_2")));
        assert!(!a.drawn(y("Astra_Sunglasses")) && !a.drawn(y("Astra_Compact")));
    }
}
