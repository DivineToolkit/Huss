//! The page's saved settings (what 1.2.7 kept in localStorage under `skinshot.*`), as JSON files in
//! %APPDATA%\SkinShot Studio\settings\.
//!
//! Keys are the old localStorage keys without the `skinshot.` prefix:
//!   settings.v3            the global settings
//!   skin.<fnv1a36>         one skin's own settings (settings_skin_key(root) makes the key, as settings.js keyOf)
//!   thumb.<root lowercase> thumbnail edits + accent
//!   ae.<root>              the Send to After Effects form;  ae.credit  the last credit line
//!   lastFolder, theme, lastSeenVersion
//! Writes are debounced (400 ms, like settings.js) and atomic (temp file + rename); everything pending is written
//! when the app quits. 1.2.7's localStorage (Electron's leveldb) is imported once on the first start (migrate.rs).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_millis(400);

/// settings.js keyOf without the prefix: FNV-1a over the lowercased root's characters (first UTF-16 unit of each
/// code point, as `for (const c of s) c.charCodeAt(0)`), in base 36.
pub fn fnv1a36(root: &str) -> String {
    let mut h: u32 = 2166136261;
    for c in root.to_lowercase().chars() {
        let mut buf = [0u16; 2];
        let unit = c.encode_utf16(&mut buf)[0];
        h = (h ^ unit as u32).wrapping_mul(16777619);
    }
    to_base36(h)
}

fn to_base36(mut n: u32) -> String {
    if n == 0 {
        return "0".into();
    }
    let mut d = Vec::new();
    while n > 0 {
        d.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize]);
        n /= 36;
    }
    d.reverse();
    String::from_utf8(d).unwrap()
}

#[derive(Serialize, Deserialize)]
struct Entry {
    key: String,
    value: Value,
}

struct Inner {
    dir: PathBuf,
    map: Mutex<BTreeMap<String, Value>>,
    dirty: Mutex<BTreeSet<String>>,
    /// Serialises flushes (the debounce thread and an explicit flush).
    writing: Mutex<()>,
}

pub struct Store {
    inner: Arc<Inner>,
    tx: Mutex<Option<Sender<()>>>,
}

/// The file a key is kept in: the key itself when it is a plain name, else its first part and a hash.
fn file_name(key: &str) -> String {
    let plain = !key.is_empty() && key.len() <= 100 && key.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    if plain {
        return format!("{key}.json");
    }
    let prefix: String = key.split('.').next().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric()).take(20).collect();
    let hash = Sha1::digest(key.as_bytes());
    let hex: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{prefix}~{hex}.json")
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path) // replaces the old file (MoveFileEx with REPLACE_EXISTING on Windows)
}

impl Inner {
    fn flush(&self) {
        let _w = self.writing.lock().unwrap();
        let keys: Vec<String> = std::mem::take(&mut *self.dirty.lock().unwrap()).into_iter().collect();
        if keys.is_empty() {
            return;
        }
        let _ = std::fs::create_dir_all(&self.dir);
        for key in keys {
            let value = self.map.lock().unwrap().get(&key).cloned();
            let path = self.dir.join(file_name(&key));
            let ok = match value {
                Some(value) => serde_json::to_vec(&Entry { key: key.clone(), value }).map_err(std::io::Error::other).and_then(|b| write_atomic(&path, &b)).is_ok(),
                None => std::fs::remove_file(&path).is_ok() || !path.exists(),
            };
            if !ok {
                // tried again with the next change
                self.dirty.lock().unwrap().insert(key);
            }
        }
    }
}

fn debounce_loop(inner: Arc<Inner>, rx: Receiver<()>) {
    while rx.recv().is_ok() {
        loop {
            match rx.recv_timeout(DEBOUNCE) {
                Ok(()) => continue,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    inner.flush();
                    return;
                }
            }
        }
        inner.flush();
    }
}

impl Store {
    /// Loads every saved key from `dir` (created on the first write).
    pub fn open(dir: PathBuf) -> Store {
        let mut map = BTreeMap::new();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) != Some("json") {
                    continue;
                }
                if let Some(entry) = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Entry>(&b).ok()) {
                    // a file whose name does not belong to its key (a hash collision, a hand-made copy) is ignored
                    if file_name(&entry.key) == p.file_name().unwrap().to_string_lossy() {
                        map.insert(entry.key, entry.value);
                    }
                }
            }
        }
        let inner = Arc::new(Inner { dir, map: Mutex::new(map), dirty: Mutex::new(BTreeSet::new()), writing: Mutex::new(()) });
        let (tx, rx) = channel();
        let i2 = inner.clone();
        std::thread::Builder::new().name("settings-store".into()).spawn(move || debounce_loop(i2, rx)).expect("settings thread");
        Store { inner, tx: Mutex::new(Some(tx)) }
    }

    pub fn get(&self, key: &str) -> Value {
        self.inner.map.lock().unwrap().get(key).cloned().unwrap_or(Value::Null)
    }

    /// Null removes the key.
    pub fn set(&self, key: &str, value: Value) {
        {
            let mut m = self.inner.map.lock().unwrap();
            if value.is_null() {
                m.remove(key);
            } else {
                m.insert(key.to_string(), value);
            }
        }
        self.inner.dirty.lock().unwrap().insert(key.to_string());
        if let Some(tx) = self.tx.lock().unwrap().as_ref() {
            let _ = tx.send(());
        }
    }

    pub fn keys(&self, prefix: &str) -> Vec<String> {
        self.inner.map.lock().unwrap().keys().filter(|k| k.starts_with(prefix)).cloned().collect()
    }

    /// Writes everything still pending now.
    pub fn flush(&self) {
        self.inner.flush();
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.tx.lock().unwrap().take();
        self.inner.flush();
    }
}

// ---- commands ----

/// The saved value of a key, or null.
#[tauri::command]
pub fn settings_get(key: String, store: tauri::State<'_, Store>) -> Value {
    store.get(&key)
}

/// Saves a key (written to disk 400 ms after the last change); null removes it.
#[tauri::command]
pub fn settings_set(key: String, value: Value, store: tauri::State<'_, Store>) -> Result<(), String> {
    if key.is_empty() || key.len() > 4096 {
        return Err("Bad settings key.".into());
    }
    store.set(&key, value);
    Ok(())
}

/// Every saved key starting with `prefix` (all keys when it is missing).
#[tauri::command]
pub fn settings_keys(prefix: Option<String>, store: tauri::State<'_, Store>) -> Vec<String> {
    store.keys(prefix.as_deref().unwrap_or(""))
}

/// The key a skin's own settings are kept under: "skin.<fnv1a36(lowercase root)>".
#[tauri::command]
pub fn settings_skin_key(root: String) -> String {
    format!("skin.{}", fnv1a36(&root))
}

/// Writes everything pending now (the page calls it on pagehide; quitting does it too).
#[tauri::command]
pub fn settings_flush(store: tauri::State<'_, Store>) {
    store.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fnv_matches_settings_js() {
        // values from settings.js keyOf (node, see the test notes in the report)
        assert_eq!(fnv1a36(""), "ztntfp");
        assert_eq!(fnv1a36(r"C:\Skins\Jinx.fantome"), fnv1a36(r"c:\skins\jinx.FANTOME"));
        assert_eq!(fnv1a36(r"C:\Skins\Jinx.fantome"), include_str!("../tests/fixtures/fnv_jinx.txt").trim());
        assert_eq!(fnv1a36("D:\\Mods\\Ахри 🦊.zip"), include_str!("../tests/fixtures/fnv_unicode.txt").trim());
    }

    #[test]
    fn file_names() {
        assert_eq!(file_name("settings.v3"), "settings.v3.json");
        assert_eq!(file_name("theme"), "theme.json");
        let f = file_name(r"thumb.c:\skins\jinx.fantome");
        assert!(f.starts_with("thumb~") && f.ends_with(".json"), "{f}");
    }

    #[test]
    fn debounced_atomic_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("settings");
        {
            let s = Store::open(d.clone());
            s.set("settings.v3", json!({"a": 1}));
            s.set(r"ae.C:\x\y.zip", json!({"credit": "me"}));
            s.set("theme", json!("light"));
            // not written yet (debounced)
            assert!(!d.join("theme.json").exists());
            std::thread::sleep(Duration::from_millis(900));
            assert!(d.join("theme.json").exists());
            s.set("theme", Value::Null);
            s.set("lastFolder", json!("C:\\a"));
        } // drop flushes
        let s = Store::open(d.clone());
        assert_eq!(s.get("settings.v3"), json!({"a": 1}));
        assert_eq!(s.get(r"ae.C:\x\y.zip"), json!({"credit": "me"}));
        assert_eq!(s.get("theme"), Value::Null);
        assert_eq!(s.get("lastFolder"), json!("C:\\a"));
        assert_eq!(s.keys("ae."), vec![r"ae.C:\x\y.zip".to_string()]);
        assert!(std::fs::read_dir(&d).unwrap().flatten().all(|e| !e.path().to_string_lossy().ends_with(".tmp")));
    }
}
