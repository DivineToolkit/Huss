//! League commands: animations of the open skin, and the installed game (maps, champions, icons).
//! Ports server.js /api/game*, /api/champions, /api/champion-icons, /api/ability-icons and the
//! animation half of library.js / app.js.
//!
//! Binary replies (tauri::ipc::Response, an ArrayBuffer in the page):
//! - clips: huss_core::pack::pack_clips
//! - scene: huss_core::scene::pack_scene
//! - icon:  u32 width, u32 height, width*height*4 RGBA bytes (little-endian)
//! - icons: u32 count, then per icon: u32 id length, id bytes (UTF-8), u32 width, u32 height, RGBA bytes

use crate::App;
use huss_league::game::Game;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager};

/// The League install in use (found once, or pointed at by the user).
static GAME: Mutex<Option<Arc<Game>>> = Mutex::new(None);
/// Every champion's square icon, packed (built once).
static CHAMPION_ICONS: Mutex<Option<Arc<Vec<u8>>>> = Mutex::new(None);

fn game() -> Option<Arc<Game>> {
    let mut g = GAME.lock().unwrap();
    if g.is_none() {
        *g = Game::find(None).map(Arc::new);
    }
    g.clone()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

/* ---------------- animations of the open skin ---------------- */

#[derive(Serialize)]
pub struct AnimEntry {
    /// Index in this list: pass it to `load_animation`.
    index: usize,
    name: String,
    /// The .anm's path in the package (stable id).
    path: String,
}

/// The animations a model of the open skin has, sorted by name (library.js animationsFor).
#[tauri::command]
pub async fn list_animations(model_id: usize, app: tauri::AppHandle) -> Result<Vec<AnimEntry>, String> {
    blocking(move || {
        let st = app.state::<App>();
        let lib = st.league_lib()?;
        let list = lib.animations(model_id).map_err(|e| e.to_string())?;
        Ok(list.into_iter().enumerate().map(|(index, a)| AnimEntry { index, name: a.name, path: a.path }).collect())
    })
    .await
}

/// Every animation of a model as packed clips (pack_clips, in `list_animations` order minus clips that
/// could not be read; each of those sends a `huss://warn`), through shared memory when `shared` (bigreply.rs).
#[tauri::command]
pub async fn load_animations(model_id: usize, shared: Option<bool>, app: tauri::AppHandle, window: tauri::WebviewWindow) -> Result<tauri::ipc::Response, String> {
    let app2 = app.clone();
    let (bytes, warnings) = blocking(move || {
        let st = app2.state::<App>();
        let lib = st.league_lib()?;
        let (clips, warnings) = lib.load_clips(model_id).map_err(|e| e.to_string())?;
        Ok((huss_core::pack::pack_clips(&clips), warnings))
    })
    .await?;
    for w in warnings {
        let _ = app.emit("huss://warn", w);
    }
    Ok(crate::bigreply::reply(&window, bytes, shared.unwrap_or(false)).await)
}

/// One animation (`index` from `list_animations`) as pack_clips bytes holding one clip.
#[tauri::command]
pub async fn load_animation(model_id: usize, index: usize, app: tauri::AppHandle) -> Result<tauri::ipc::Response, String> {
    blocking(move || {
        let st = app.state::<App>();
        let lib = st.league_lib()?;
        let list = lib.animations(model_id).map_err(|e| e.to_string())?;
        let a = list.get(index).ok_or("No such animation.")?;
        let clip = lib.load_clip(a).map_err(|e| format!("The pose \"{}\" could not be read ({e}).", a.name))?;
        Ok(tauri::ipc::Response::new(huss_core::pack::pack_clips(&[clip])))
    })
    .await
}

/// Once a model is on screen: reads the open skin's other models ahead in the background (chromas, other skin
/// slots), so switching to one does not wait for the disk.
#[tauri::command]
pub async fn league_warm(model_id: usize, app: tauri::AppHandle) -> Result<(), String> {
    let lib = app.state::<App>().league_lib()?;
    std::thread::spawn(move || lib.warm_others(model_id, 128 << 20));
    Ok(())
}

/* ---------------- the installed game ---------------- */

#[derive(Serialize)]
pub struct MapEntry {
    id: String,
    map: String,
    name: String,
    label: String,
    size: u64,
}

#[derive(Serialize)]
pub struct GameInfo {
    found: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    root: Option<String>,
    maps: Vec<MapEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// Finds League (in `hint`, a folder the user pointed at, else the known places) and lists its map variants,
/// favourites first (/api/game).
#[tauri::command]
pub async fn league_game(hint: Option<String>) -> Result<GameInfo, String> {
    blocking(move || {
        let hint = hint.map(|h| h.trim().trim_matches('"').to_string()).filter(|h| !h.is_empty());
        let current = GAME.lock().unwrap().clone();
        let game = match (&hint, current) {
            (None, Some(g)) => Some(g),
            (h, cur) => match huss_league::game::find_game(h.as_deref().or(cur.as_ref().and_then(|c| c.root.to_str()))) {
                Some(root) if cur.as_ref().is_some_and(|c| c.root == root) => cur,
                Some(root) => Some(Arc::new(Game::open(root))),
                None => None,
            },
        };
        let Some(game) = game else { return Ok(GameInfo { found: false, root: None, maps: Vec::new(), error: None }) };
        *GAME.lock().unwrap() = Some(game.clone());
        let root = Some(game.root.to_string_lossy().into_owned());
        match game.maps() {
            Ok(maps) => Ok(GameInfo {
                found: true,
                root,
                maps: maps.iter().map(|m| MapEntry { id: m.id.clone(), map: m.map.clone(), name: m.name.clone(), label: m.label.clone(), size: m.size }).collect(),
                error: None,
            }),
            Err(e) => Ok(GameInfo { found: true, root, maps: Vec::new(), error: Some(e.to_string()) }),
        }
    })
    .await
}

/// Loads a map variant ("map11/base_srx") as a packed scene (huss_core::scene::pack_scene).
/// `compressed` (default true): BC textures stay as blocks with their mips, largest level at most 1024 px;
/// false decodes them to RGBA8 at most 512 px. `extras` (default false): also send vertex normals and
/// colours (1.2.7 draws maps from positions and uvs only). Progress arrives as `huss://map-progress`
/// events (a message string); warnings as `huss://warn`.
#[tauri::command]
pub async fn load_map(id: String, compressed: Option<bool>, extras: Option<bool>, app: tauri::AppHandle) -> Result<tauri::ipc::Response, String> {
    let game = game().ok_or("League of Legends was not found on this PC.")?;
    let app2 = app.clone();
    let (bytes, warnings) = blocking(move || {
        let progress = |m: String| {
            let _ = app2.emit("huss://map-progress", m);
        };
        let (mut scene, warnings) = game.load_map(&id, compressed.unwrap_or(true), &progress).map_err(|e| format!("The map could not be loaded: {e}"))?;
        if !extras.unwrap_or(false) {
            for m in &mut scene.meshes {
                m.normals = Vec::new();
                m.colors = Vec::new();
            }
        }
        Ok((huss_core::scene::pack_scene(&scene), warnings))
    })
    .await?;
    for w in warnings {
        let _ = app.emit("huss://warn", w);
    }
    Ok(tauri::ipc::Response::new(bytes))
}

/// A map's scene bytes as `load_map` gives them (no normals or colours), for the `huss-scene://` scheme (scene.rs).
pub fn map_bytes(id: &str, compressed: bool, app: &tauri::AppHandle) -> Result<Vec<u8>, String> {
    let game = game().ok_or("League of Legends was not found on this PC.")?;
    let progress = |m: String| {
        let _ = app.emit("huss://map-progress", m);
    };
    let (mut scene, warnings) = game.load_map(id, compressed, &progress).map_err(|e| format!("The map could not be loaded: {e}"))?;
    for m in &mut scene.meshes {
        m.normals = Vec::new();
        m.colors = Vec::new();
    }
    for w in warnings {
        let _ = app.emit("huss://warn", w);
    }
    Ok(huss_core::scene::pack_scene(&scene))
}

#[derive(Serialize)]
pub struct ChampionEntry {
    id: String,
    name: String,
}

#[derive(Serialize)]
pub struct Champions {
    champions: Vec<ChampionEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// %APPDATA%\SkinShot Studio\paths.json "templates" (localpaths.js TEMPLATES).
fn templates_dir() -> PathBuf {
    if let Ok(t) = std::env::var("SKINSHOT_TEMPLATES") {
        return PathBuf::from(t);
    }
    let home = std::env::var("APPDATA").map(PathBuf::from).unwrap_or_default().join("SkinShot Studio");
    let saved = std::fs::read_to_string(home.join("paths.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    match saved.as_ref().and_then(|v| v.get("templates")).and_then(|v| v.as_str()) {
        Some(t) => PathBuf::from(t),
        None => home.join("Templates"),
    }
}

/// The Ability Bar's wiki data (ChampionData.lua): next to the app's folder, or in the templates' Tools.
fn wiki_lua() -> Option<PathBuf> {
    let rel = ["Ability Bar", "Icons", "_wiki", "ChampionData.lua"];
    let near_app = std::env::current_exe().ok().and_then(|e| e.parent().and_then(|d| d.parent()).map(|d| d.to_path_buf()));
    let mut tries = Vec::new();
    if let Some(d) = near_app {
        tries.push(rel.iter().fold(d, |p, s| p.join(s)));
    }
    tries.push(rel.iter().fold(templates_dir().join("Tools"), |p, s| p.join(s)));
    tries.into_iter().find(|p| p.is_file())
}

/// Every champion in the install, sorted by display name (/api/champions).
#[tauri::command]
pub async fn champions() -> Result<Champions, String> {
    blocking(|| {
        let Some(game) = game() else { return Ok(Champions { champions: Vec::new(), error: None }) };
        match game.champions(wiki_lua().as_deref()) {
            Ok(list) => Ok(Champions { champions: list.into_iter().map(|c| ChampionEntry { id: c.id, name: c.name }).collect(), error: None }),
            Err(e) => Ok(Champions { champions: Vec::new(), error: Some(e.to_string()) }),
        }
    })
    .await
}

fn put_icon(out: &mut Vec<u8>, img: &huss_core::model::Image) {
    out.extend_from_slice(&img.width.to_le_bytes());
    out.extend_from_slice(&img.height.to_le_bytes());
    out.extend_from_slice(&img.rgba);
}

/// One champion's square portrait (`c` = internal name, "briar"): u32 width, u32 height, RGBA.
#[tauri::command]
pub async fn champion_icon(c: String) -> Result<tauri::ipc::Response, String> {
    blocking(move || {
        let game = game().ok_or("League of Legends was not found on this PC.")?;
        let data = game.champion_icon(&c).map_err(|e| format!("Could not read from the game files: {e}"))?.ok_or("not found")?;
        let img = huss_league::tex::decode(&data).map_err(|e| e.to_string())?;
        let mut out = Vec::with_capacity(8 + img.rgba.len());
        put_icon(&mut out, &img);
        Ok(tauri::ipc::Response::new(out))
    })
    .await
}

/// Every champion's square icon in one reply, so a picker can show them all at once (/api/champion-icons).
/// u32 count, then per icon: u32 id length, id, u32 width, u32 height, RGBA. Built once, then cached.
#[tauri::command]
pub async fn champion_icons() -> Result<tauri::ipc::Response, String> {
    blocking(|| {
        if let Some(c) = CHAMPION_ICONS.lock().unwrap().clone() {
            return Ok(tauri::ipc::Response::new(c.to_vec()));
        }
        let Some(game) = game() else { return Ok(tauri::ipc::Response::new(0u32.to_le_bytes().to_vec())) };
        let list = game.champions(None).map_err(|e| e.to_string())?;
        let mut body = Vec::new();
        let mut count = 0u32;
        for c in list {
            let Ok(Some(data)) = game.champion_icon(&c.id) else { continue };
            let Ok(img) = huss_league::tex::decode(&data) else { continue };
            body.extend_from_slice(&(c.id.len() as u32).to_le_bytes());
            body.extend_from_slice(c.id.as_bytes());
            put_icon(&mut body, &img);
            count += 1;
        }
        let mut out = count.to_le_bytes().to_vec();
        out.extend_from_slice(&body);
        *CHAMPION_ICONS.lock().unwrap() = Some(Arc::new(out.clone()));
        Ok(tauri::ipc::Response::new(out))
    })
    .await
}

#[derive(Serialize)]
pub struct AbilityIcon {
    /// File name ("ezreal_q.dds").
    name: String,
    width: u32,
    height: u32,
    /// RGBA8 pixels, base64.
    rgba: String,
}

#[derive(Serialize)]
pub struct AbilityIcons {
    /// From the installed game, for champion `c`: slot ("Q", "W", "E", "R", "P") -> icon.
    league: BTreeMap<String, AbilityIcon>,
    /// The open skin's own icons for its champion `sc`.
    skin: BTreeMap<String, AbilityIcon>,
}

fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

fn icon_of(name: String, data: &[u8]) -> Option<AbilityIcon> {
    let img = huss_league::tex::decode(data).ok()?;
    Some(AbilityIcon { name, width: img.width, height: img.height, rgba: base64(&img.rgba) })
}

/// Q, W, E, R (and passive) icons: League's own for champion `c`, and the open skin's custom ones for its
/// champion `sc` (defaults to `c`) if it has any (/api/ability-icons).
#[tauri::command]
pub async fn ability_icons(c: String, sc: Option<String>, app: tauri::AppHandle) -> Result<AbilityIcons, String> {
    blocking(move || {
        let champ = c.to_lowercase();
        let skin_champ = sc.unwrap_or_else(|| champ.clone()).to_lowercase();
        let ok = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        if !ok(&champ) || !ok(&skin_champ) {
            return Err("bad champion".into());
        }
        // the skin's own icons
        let mut skin: BTreeMap<String, AbilityIcon> = BTreeMap::new();
        {
            let st = app.state::<App>();
            if let Ok(lib) = st.league_lib() {
                let mut best: Vec<(String, f64, usize)> = Vec::new();
                let needle = format!("/characters/{skin_champ}/");
                for (i, f) in lib.pkg.files.iter().enumerate() {
                    let p = f.path.replace('\\', "/").to_lowercase();
                    let Some((dir, file)) = p.rsplit_once('/') else { continue };
                    if !(dir.ends_with("/hud/icons2d") && (file.ends_with(".dds") || file.ends_with(".tex")) && p.contains(&needle)) {
                        continue;
                    }
                    let Some((slot, rank)) = huss_league::game::ability_slot(&f.path, &skin_champ) else { continue };
                    match best.iter_mut().find(|b| b.0 == slot) {
                        Some(b) if rank < b.1 => *b = (slot, rank, i),
                        Some(_) => {}
                        None => best.push((slot, rank, i)),
                    }
                }
                for (slot, _, i) in best {
                    let name = lib.pkg.files[i].path.replace('\\', "/").rsplit('/').next().unwrap_or("").to_string();
                    if let Some(icon) = lib.read(i).ok().and_then(|d| icon_of(name, &d)) {
                        skin.insert(slot, icon);
                    }
                }
            }
        }
        let mut league = BTreeMap::new();
        if let Some(game) = game() {
            for (slot, i) in game.ability_icons(&champ).unwrap_or_default() {
                if let Some(icon) = icon_of(i.name, &i.data) {
                    league.insert(slot, icon);
                }
            }
        }
        Ok(AbilityIcons { league, skin })
    })
    .await
}
