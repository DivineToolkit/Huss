//! One-time import of 1.2.7's settings.
//!
//! 1.2.7 kept the page's settings in Electron's localStorage: Chromium's leveldb in
//! %APPDATA%\SkinShot Studio\Local Storage\leveldb, under the page's origin http://127.0.0.1:47815 (main.js HOME_PORT;
//! a run that could not get that port used a random one). On the first start of 2.x that folder is copied to a temp
//! folder (the live one is never opened, 1.2.7 may still be running), read, and every `skinshot.*` key 2.x does not
//! have yet is written to the settings store. The key `migrated127` records that it ran; a copy or read that fails
//! is tried again on the next start.
//!
//! Chromium's encoding (components/services/storage/dom_storage/local_storage_impl.cc):
//!   key   "_" + origin + "\x00" + string     data;  "VERSION", "META:<origin>", "METAACCESS:<origin>" are bookkeeping
//!   string = one format byte + bytes: 0x00 UTF-16LE, 0x01 Latin-1 (keys and values alike)
//!
//! SKINSHOT_MIGRATE_FROM names another leveldb folder (tests). In test mode (SKINSHOT_TEST=1) nothing is imported
//! unless it is set.

use crate::settings_store::Store;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MARKER: &str = "migrated127";
/// 1.2.7's page origin (main.js HOME_PORT).
pub const HOME_ORIGIN: &str = "http://127.0.0.1:47815";
const PREFIX: &str = "skinshot.";

/// 1.2.7's leveldb folder, or None when there is nothing to look at.
pub fn source_dir() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("SKINSHOT_MIGRATE_FROM").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    if crate::paths::test_mode() {
        return None;
    }
    let appdata = std::env::var_os("APPDATA").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(appdata).join(crate::paths::HOME_NAME).join("Local Storage").join("leveldb"))
}

/// A Chromium localStorage string: format byte, then UTF-16LE (0) or Latin-1 (1).
pub fn decode_string(b: &[u8]) -> Option<String> {
    let (&fmt, rest) = b.split_first()?;
    match fmt {
        0 => {
            if rest.len() % 2 != 0 {
                return None;
            }
            let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
            String::from_utf16(&units).ok()
        }
        1 => Some(rest.iter().map(|&c| c as char).collect()),
        _ => None,
    }
}

/// A data key's origin and localStorage key; None for bookkeeping rows.
pub fn split_key(k: &[u8]) -> Option<(String, String)> {
    let rest = k.strip_prefix(b"_")?;
    let nul = rest.iter().position(|&c| c == 0)?;
    let origin = std::str::from_utf8(&rest[..nul]).ok()?.to_string();
    let key = decode_string(&rest[nul + 1..])?;
    Some((origin, key))
}

/// Every (origin, key, value) row of a leveldb folder. Opens the folder read-write (leveldb replays its log), so only
/// ever call it on a copy.
fn read_rows(db_dir: &Path) -> Result<Vec<(String, String, String)>, String> {
    let opt = rusty_leveldb::Options { create_if_missing: false, ..Default::default() };
    let mut db = rusty_leveldb::DB::open(db_dir, opt).map_err(|e| format!("open: {e}"))?;
    let mut it = db.new_iter().map_err(|e| format!("iterate: {e}"))?;
    let mut rows = Vec::new();
    use rusty_leveldb::LdbIterator;
    while let Some((k, v)) = it.next() {
        if let (Some((origin, key)), Some(value)) = (split_key(&k), decode_string(&v)) {
            rows.push((origin, key, value));
        }
    }
    drop(it);
    let _ = db.close();
    Ok(rows)
}

/// Copies the leveldb files (not LOCK) to `to`.
fn copy_db(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for e in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?.flatten() {
        let name = e.file_name();
        if name == "LOCK" || !e.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        std::fs::copy(e.path(), to.join(&name)).map_err(|err| format!("{}: {err}", e.path().display()))?;
    }
    Ok(())
}

/// What 1.2.7 saved, as 2.x keys and values. `skipped` lists keys that were left out and why.
#[derive(Default, Debug)]
pub struct Found {
    pub values: BTreeMap<String, Value>,
    pub skipped: Vec<String>,
    pub origins: Vec<String>,
}

/// 1.2.7 saved these as plain strings; the rest are JSON text.
fn is_plain(key: &str) -> bool {
    matches!(key, "theme" | "lastFolder" | "lastSeenVersion" | "ae.credit")
}

fn is_json(key: &str) -> bool {
    key == "settings.v3" || key.starts_with("skin.") || key.starts_with("thumb.") || key.starts_with("ae.")
}

/// Turns the rows into 2.x keys. The home origin wins; rows from other 127.0.0.1 origins (runs on a random port)
/// only fill keys it does not have.
pub fn map_rows(rows: Vec<(String, String, String)>) -> Found {
    let mut f = Found::default();
    let mut rows: Vec<_> = rows.into_iter().filter(|(o, k, _)| k.starts_with(PREFIX) && (o.starts_with("http://127.0.0.1:") || o.starts_with("http://localhost:"))).collect();
    // stable: home origin first, the rest in their stored order
    rows.sort_by_key(|(o, _, _)| o != HOME_ORIGIN);
    for (origin, key, value) in rows {
        if !f.origins.contains(&origin) {
            f.origins.push(origin.clone());
        }
        let key = key[PREFIX.len()..].to_string();
        if f.values.contains_key(&key) {
            continue;
        }
        let v = if is_plain(&key) {
            if value.is_empty() {
                continue;
            }
            Value::String(value)
        } else if is_json(&key) {
            match serde_json::from_str::<Value>(&value) {
                Ok(Value::Null) => continue,
                Ok(v) => v,
                Err(_) => {
                    f.skipped.push(format!("{key} (not JSON)"));
                    continue;
                }
            }
        } else {
            f.skipped.push(format!("{key} (not used by 2.x)"));
            continue;
        };
        f.values.insert(key, v);
    }
    f
}

/// Copies `src` to a scratch folder, reads it and removes the copy.
pub fn read_folder(src: &Path) -> Result<Found, String> {
    let scratch = std::env::temp_dir().join(crate::paths::HOME_NAME).join(format!("import127-{}-{}", std::process::id(), now_ms()));
    let r = copy_db(src, &scratch).and_then(|()| read_rows(&scratch));
    let _ = std::fs::remove_dir_all(&scratch);
    Ok(map_rows(r?))
}

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// Writes the found keys 2.x does not have yet; returns how many were written.
pub fn apply(store: &Store, found: &Found) -> usize {
    let mut n = 0;
    for (k, v) in &found.values {
        if store.get(k).is_null() {
            store.set(k, v.clone());
            n += 1;
        }
    }
    // 2.x keeps a recent list next to lastFolder; start it with 1.2.7's last skin
    if store.get("recent").is_null()
        && let Some(Value::String(last)) = found.values.get("lastFolder")
    {
        store.set("recent", json!([last]));
    }
    n
}

/// The one-time import; does nothing once the marker is saved.
pub fn run_once(store: &Store) {
    if !store.get(MARKER).is_null() {
        return;
    }
    let Some(src) = source_dir() else { return };
    let mark = |imported: usize, note: &str| {
        store.set(MARKER, json!({ "at": now_ms() as u64, "from": src.to_string_lossy(), "imported": imported, "note": note }));
        store.flush();
    };
    if !src.join("CURRENT").exists() {
        mark(0, "no 1.2.7 settings on this PC");
        return;
    }
    match read_folder(&src) {
        Ok(found) => {
            let n = apply(store, &found);
            crate::shell::log_crash(&format!("settings: imported {n} of {} keys from 1.2.7", found.values.len()));
            mark(n, "");
        }
        // tried again on the next start
        Err(e) => crate::shell::log_crash(&format!("settings: 1.2.7 import failed: {e}")),
    }
}

/// 1.x's updater kept the downloaded installer in %LOCALAPPDATA%\huss-updater (app-update.yml updaterCacheDirName).
/// Removed a minute after start, by when the installer that may have started this copy has exited; tried on every
/// start until it is gone.
pub fn remove_old_updater_cache() {
    if crate::paths::test_mode() {
        return;
    }
    let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) else { return };
    let dir = PathBuf::from(local).join("huss-updater");
    if !dir.exists() {
        return;
    }
    let _ = std::thread::Builder::new().name("old-updater-cache".into()).spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(60));
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn latin1(s: &str) -> Vec<u8> {
        let mut v = vec![1u8];
        v.extend(s.chars().map(|c| c as u8));
        v
    }
    fn utf16(s: &str) -> Vec<u8> {
        let mut v = vec![0u8];
        for u in s.encode_utf16() {
            v.extend(u.to_le_bytes());
        }
        v
    }
    fn data_key(origin: &str, key: &[u8]) -> Vec<u8> {
        let mut k = format!("_{origin}").into_bytes();
        k.push(0);
        k.extend(key);
        k
    }

    #[test]
    fn decodes_strings() {
        assert_eq!(decode_string(&latin1("dark")).as_deref(), Some("dark"));
        assert_eq!(decode_string(&utf16("Ахри 🦊")).as_deref(), Some("Ахри 🦊"));
        assert_eq!(decode_string(&[1, 0xe9]).as_deref(), Some("é"));
        assert_eq!(decode_string(&[0, 1]), None); // odd UTF-16
        assert_eq!(decode_string(&[2, 0x41]), None);
        assert_eq!(decode_string(&[]), None);
        assert_eq!(split_key(&data_key(HOME_ORIGIN, &latin1("skinshot.theme"))), Some((HOME_ORIGIN.into(), "skinshot.theme".into())));
        assert_eq!(split_key(b"VERSION"), None);
        assert_eq!(split_key(format!("META:{HOME_ORIGIN}").as_bytes()), None);
    }

    /// A leveldb laid out like Chromium's, read through a copy and imported into a store that already has a key.
    #[test]
    fn imports_synthetic_leveldb() {
        let tmp = tempfile::tempdir().unwrap();
        let db_dir = tmp.path().join("leveldb");
        let other = "http://127.0.0.1:50123";
        {
            let mut db = rusty_leveldb::DB::open(&db_dir, rusty_leveldb::Options::default()).unwrap();
            db.put(b"VERSION", b"1").unwrap();
            db.put(format!("META:{HOME_ORIGIN}").as_bytes(), b"\x08\x01").unwrap();
            let put = |db: &mut rusty_leveldb::DB, o: &str, k: &str, v: Vec<u8>| db.put(&data_key(o, &latin1(k)), &v).unwrap();
            put(&mut db, HOME_ORIGIN, "skinshot.settings.v3", latin1(r#"{"exposure":1.5,"tone":"agx"}"#));
            put(&mut db, HOME_ORIGIN, "skinshot.theme", latin1("light"));
            put(&mut db, HOME_ORIGIN, "skinshot.lastFolder", utf16(r"D:\Mods\Ахри 🦊.zip"));
            put(&mut db, HOME_ORIGIN, "skinshot.ae.credit", latin1("by me"));
            put(&mut db, HOME_ORIGIN, r"skinshot.ae.C:\s\jinx.fantome", latin1(r#"{"credit":"x","name":"Jinx"}"#));
            put(&mut db, HOME_ORIGIN, "skinshot.skin.abc123", latin1(r#"{"pose":2}"#));
            put(&mut db, HOME_ORIGIN, r"skinshot.thumb.c:\s\jinx.fantome", latin1(r##"{"edits":{},"accent":"#ff0000"}"##));
            put(&mut db, HOME_ORIGIN, "skinshot.panels", latin1("[1,2]"));
            put(&mut db, HOME_ORIGIN, "skinshot.skin.broken", latin1("{nope"));
            put(&mut db, HOME_ORIGIN, "other.app", latin1("x"));
            put(&mut db, other, "skinshot.theme", latin1("dark")); // the home origin wins
            put(&mut db, other, "skinshot.lastSeenVersion", latin1("1.2.7")); // fills a gap
            db.put(&data_key("https://example.com", &latin1("skinshot.theme")), &latin1("x")).unwrap();
            db.flush().unwrap();
            db.close().unwrap();
        }
        let before: Vec<_> = std::fs::read_dir(&db_dir).unwrap().flatten().map(|e| (e.file_name(), e.metadata().unwrap().len())).collect();

        let found = read_folder(&db_dir).unwrap();
        // the source folder is untouched
        let after: Vec<_> = std::fs::read_dir(&db_dir).unwrap().flatten().map(|e| (e.file_name(), e.metadata().unwrap().len())).collect();
        assert_eq!(before, after);

        assert_eq!(found.values["settings.v3"], json!({"exposure": 1.5, "tone": "agx"}));
        assert_eq!(found.values["theme"], json!("light"));
        assert_eq!(found.values["lastFolder"], json!(r"D:\Mods\Ахри 🦊.zip"));
        assert_eq!(found.values["ae.credit"], json!("by me"));
        assert_eq!(found.values[r"ae.C:\s\jinx.fantome"], json!({"credit": "x", "name": "Jinx"}));
        assert_eq!(found.values["skin.abc123"], json!({"pose": 2}));
        assert_eq!(found.values[r"thumb.c:\s\jinx.fantome"], json!({"edits": {}, "accent": "#ff0000"}));
        assert_eq!(found.values["lastSeenVersion"], json!("1.2.7"));
        assert!(!found.values.contains_key("panels") && !found.values.contains_key("skin.broken"));
        assert_eq!(found.values.len(), 8);
        assert_eq!(found.origins, vec![HOME_ORIGIN.to_string(), other.to_string()]);

        // 2.x already has a theme: it is kept
        let sdir = tmp.path().join("settings");
        let store = Store::open(sdir.clone());
        store.set("theme", json!("dark"));
        let n = apply(&store, &found);
        assert_eq!(n, 7);
        assert_eq!(store.get("theme"), json!("dark"));
        assert_eq!(store.get("recent"), json!([r"D:\Mods\Ахри 🦊.zip"]));
        assert_eq!(store.get("skin.abc123"), json!({"pose": 2}));
    }

    #[test]
    fn marker_stops_a_second_run() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("settings"));
        store.set(MARKER, json!({"imported": 0}));
        run_once(&store); // returns at once, whatever source_dir() is
        assert_eq!(store.get(MARKER), json!({"imported": 0}));
    }

    /// What would be imported from this PC's real 1.2.7 data (read through a copy; nothing is written).
    ///   cargo test -p huss migrate::tests::this_pc -- --ignored --nocapture
    #[test]
    #[ignore]
    fn this_pc() {
        let src = source_dir().expect("no APPDATA");
        if !src.join("CURRENT").exists() {
            println!("no 1.2.7 settings at {}", src.display());
            return;
        }
        let f = read_folder(&src).unwrap();
        println!("origins: {:?}", f.origins);
        let mut groups: BTreeMap<&str, usize> = BTreeMap::new();
        for k in f.values.keys() {
            let g = if is_plain(k) || k == "settings.v3" { k.as_str() } else { k.split('.').next().unwrap() };
            *groups.entry(g).or_default() += 1;
        }
        println!("{} keys would be imported: {groups:?}", f.values.len());
        for (k, v) in &f.values {
            let s = v.to_string();
            println!("  {k} = {}", if s.len() > 120 { format!("{}… ({} bytes)", &s[..s.char_indices().nth(120).map(|x| x.0).unwrap_or(s.len())], s.len()) } else { s });
        }
        println!("skipped: {:?}", f.skipped);
    }
}
