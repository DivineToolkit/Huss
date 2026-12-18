//! The installed game, the cache folder and hero names.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// `%LOCALAPPDATA%\SkinShot Studio\deadlock`: the same folder 1.2.7 used, so its decoded skins and maps carry over.
pub fn cache_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("SkinShot Studio").join("deadlock")
}

/// Steam library folders to look in, in 1.2.7's order.
fn libraries() -> Vec<PathBuf> {
    let mut libs = Vec::new();
    let pf86 = std::env::var_os("ProgramFiles(x86)").map(|p| PathBuf::from(p).join("Steam"));
    let re = regex::Regex::new(r#""path"\s+"([^"]+)""#).unwrap();
    for steam in [pf86, Some(PathBuf::from(r"C:\Program Files (x86)\Steam")), Some(PathBuf::from(r"C:\Program Files\Steam"))].into_iter().flatten() {
        libs.push(steam.clone());
        if let Ok(vdf) = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")) {
            for m in re.captures_iter(&vdf) {
                libs.push(PathBuf::from(m[1].replace("\\\\", "\\")));
            }
        }
    }
    for d in "CDEFGH".chars() {
        libs.push(PathBuf::from(format!(r"{d}:\SteamLibrary")));
        libs.push(PathBuf::from(format!(r"{d}:\Steam")));
        libs.push(PathBuf::from(format!(r"{d}:\Games\Steam")));
    }
    libs
}

/// The installed game's `game\citadel` folder (found once), or None. `HUSS_DEADLOCK_DIR` points at it directly.
pub fn find_game() -> Option<&'static Path> {
    static GAME: OnceLock<Option<PathBuf>> = OnceLock::new();
    GAME.get_or_init(|| {
        if let Some(d) = std::env::var_os("HUSS_DEADLOCK_DIR").map(PathBuf::from) {
            if d.join("gameinfo.gi").exists() {
                return Some(d);
            }
        }
        libraries()
            .into_iter()
            .map(|lib| lib.join("steamapps").join("common").join("Deadlock").join("game").join("citadel"))
            .find(|dir| dir.join("gameinfo.gi").exists())
    })
    .as_deref()
}

fn hero_names() -> &'static HashMap<String, String> {
    static NAMES: OnceLock<HashMap<String, String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names = HashMap::new();
        let Some(dir) = find_game() else { return names };
        let file = dir.join("resource").join("localization").join("citadel_gc_hero_names").join("citadel_gc_hero_names_english.txt");
        let Ok(bytes) = std::fs::read(&file) else { return names };
        let txt = decode_text(&bytes);
        parse_hero_names(&txt, &mut names);
        names
    })
}

/// Valve's localisation files can be UTF-16 or UTF-8 (with a BOM).
fn decode_text(b: &[u8]) -> String {
    if b.len() >= 2 && b[0] == 0xff && b[1] == 0xfe {
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u);
    }
    let b = b.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(b);
    String::from_utf8_lossy(b).into_owned()
}

pub(crate) fn parse_hero_names(txt: &str, names: &mut HashMap<String, String>) {
    let re = regex::Regex::new(r#"(?i)"hero_([a-z0-9_]+):n"\s+"([^"]+)""#).unwrap();
    let skip = regex::Regex::new(r"(?i)_(search|sort)$").unwrap();
    for m in re.captures_iter(txt) {
        if !skip.is_match(&m[1]) {
            // a later line overwrites an earlier one, as Map.set did
            names.insert(m[1].to_lowercase(), m[2].to_string());
        }
    }
}

/// "priest" -> "Venator", from the game's own hero name list; else the code with a capital first letter.
pub fn hero_name(code: &str) -> String {
    if let Some(n) = hero_names().get(&code.to_lowercase()) {
        return n.clone();
    }
    let mut c = code.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let mut m = HashMap::new();
        parse_hero_names("\"hero_priest:n\"   \"Venator\"\n\"hero_priest_search:n\" \"x\"\n\"Hero_Nurse:n\"\t\"Paige\"", &mut m);
        assert_eq!(m.get("priest").map(String::as_str), Some("Venator"));
        assert_eq!(m.get("nurse").map(String::as_str), Some("Paige"));
        assert!(!m.contains_key("priest_search"));
    }
}
