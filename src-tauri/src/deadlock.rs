//! Deadlock commands: skins (prepare + hero models + clips), the decoder download, maps and their cached files.
//! The work lives in huss-deadlock; this file only holds the open skin and talks to the page.
//!
//! Events: `deadlock://step` (string: what is being decoded now, while opening a skin or preparing a map),
//! `huss://warn` (string: notes while converting a hero, same as League's).

use huss_deadlock::{hero, maps, s2v, skin};
use serde::Serialize;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Emitter, Manager};

#[derive(Default)]
pub struct DeadlockState {
    /// The open skin, as prepared.
    skin: Mutex<Option<skin::Prepared>>,
    /// The last converted hero (model id and result): load_model and load_animations both need it.
    hero: Mutex<Option<(usize, hero::Hero)>>,
    /// Whether the open skin is a Deadlock one (load_model routes by it).
    active: AtomicBool,
}

/// True while the open skin is a Deadlock skin.
pub fn active(app: &tauri::AppHandle) -> bool {
    app.state::<DeadlockState>().active.load(Ordering::SeqCst)
}

/// Called when another game's skin opens.
pub fn set_inactive(app: &tauri::AppHandle) {
    let st = app.state::<DeadlockState>();
    st.active.store(false, Ordering::SeqCst);
    *st.hero.lock().unwrap() = None;
}

/// Prepares a Deadlock skin (decoding it on first open) and makes it the open skin.
/// Returns (root, name, model labels) for open_skin.
/// The skin's root, name and its models as (label, hero code).
pub async fn open(app: &tauri::AppHandle, path: String) -> Result<(String, String, Vec<(String, String)>), String> {
    let app2 = app.clone();
    let prep = tauri::async_runtime::spawn_blocking(move || {
        skin::prepare(std::path::Path::new(&path), &|s| {
            let _ = app2.emit("deadlock://step", s.to_string());
        })
    })
    .await
    .map_err(|e| e.to_string())??;
    let out = (prep.root.clone(), prep.name.clone(), prep.models.iter().map(|m| (m.label.clone(), m.hero.clone())).collect());
    // a skin with several heroes: the others are converted in the background, so switching to one is quick
    if prep.models.len() > 1 {
        let p = prep.clone();
        std::thread::spawn(move || {
            for (i, m) in p.models.iter().enumerate().skip(1) {
                if let Some(glb) = p.glb_path(i) {
                    hero::ensure_cached(&glb, &m.hero, &m.label, m.mesh_visible.as_deref(), m.constraints.as_deref());
                }
            }
        });
    }
    let st = app.state::<DeadlockState>();
    *st.skin.lock().unwrap() = Some(prep);
    *st.hero.lock().unwrap() = None;
    st.active.store(true, Ordering::SeqCst);
    Ok(out)
}

/// Converts hero `id` of the open skin unless it is the one already held, then runs `f` on it.
fn with_hero<T>(app: &tauri::AppHandle, id: usize, f: impl FnOnce(&hero::Hero) -> T) -> Result<T, String> {
    let st = app.state::<DeadlockState>();
    let mut held = st.hero.lock().unwrap();
    if held.as_ref().map(|h| h.0) != Some(id) {
        *held = None;
        let guard = st.skin.lock().unwrap();
        let prep = guard.as_ref().ok_or("No Deadlock skin is open.")?;
        let m = prep.models.get(id).ok_or("That model is not in the skin.")?;
        let glb = prep.glb_path(id).unwrap();
        let h = hero::load(&glb, &m.hero, &m.label, m.mesh_visible.as_deref(), m.constraints.as_deref())?;
        for w in &h.warnings {
            let _ = app.emit("huss://warn", w.clone());
        }
        *held = Some((id, h));
    }
    Ok(f(&held.as_ref().unwrap().1))
}

/// The packed model (huss_core::pack) of hero `id`.
pub async fn load_model_bytes(app: &tauri::AppHandle, id: usize) -> Result<Vec<u8>, String> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || with_hero(&app2, id, |h| huss_core::pack::pack(&h.model))).await.map_err(|e| e.to_string())?
}

/// Hero `id` split for sending (huss_core::wire).
pub async fn load_model_wire(app: &tauri::AppHandle, id: usize) -> Result<huss_core::wire::Wire, String> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || with_hero(&app2, id, |h| huss_core::wire::Wire::from_model(h.model.clone()))).await.map_err(|e| e.to_string())?
}

/// Hero `id` of the open Deadlock skin as a packed model (huss_core::pack::pack).
#[tauri::command]
pub async fn deadlock_load_model(id: usize, app: tauri::AppHandle) -> Result<tauri::ipc::Response, String> {
    Ok(tauri::ipc::Response::new(load_model_bytes(&app, id).await?))
}

/// Hero `id`'s animation clips, packed (huss_core::pack::pack_clips), sorted by name like 1.2.7's list; through
/// shared memory when `shared` (bigreply.rs).
#[tauri::command]
pub async fn deadlock_load_animations(id: usize, shared: Option<bool>, app: tauri::AppHandle, window: tauri::WebviewWindow) -> Result<tauri::ipc::Response, String> {
    let app2 = app.clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || with_hero(&app2, id, |h| huss_core::pack::pack_clips(&h.clips))).await.map_err(|e| e.to_string())??;
    Ok(crate::bigreply::reply(&window, bytes, shared.unwrap_or(false)).await)
}

/// The open Deadlock skin as prepared (`{root, cache, game, name, models:[{hero, label, glb, meshVisible, constraints}]}`), or null.
#[tauri::command]
pub fn deadlock_skin(app: tauri::AppHandle) -> Option<skin::Prepared> {
    app.state::<DeadlockState>().skin.lock().unwrap().clone()
}

/// The Source 2 Viewer download: `{state: "idle"|"downloading"|"installing"|"error", percent?, message?}`.
/// Poll it (1.2.7: every 500 ms) while a Deadlock skin opens.
#[tauri::command]
pub fn deadlock_decoder_status() -> s2v::Status {
    s2v::status()
}

#[derive(Serialize)]
pub struct MapList {
    /// Whether the game is installed.
    found: bool,
    maps: Vec<MapEntry>,
}

#[derive(Serialize)]
pub struct MapEntry {
    id: &'static str,
    label: &'static str,
}

/// The Deadlock maps that work as backgrounds.
#[tauri::command]
pub fn deadlock_maps() -> MapList {
    MapList { found: huss_deadlock::game::find_game().is_some(), maps: maps::list().into_iter().map(|m| MapEntry { id: m.name, label: m.label }).collect() }
}

/// Prepares a map (decoded once, then cached): its files, relative to the Deadlock cache (read with deadlock_map_file).
#[tauri::command]
pub async fn deadlock_prepare_map(name: String, app: tauri::AppHandle) -> Result<maps::PreparedMap, String> {
    tauri::async_runtime::spawn_blocking(move || {
        maps::prepare_map(&name, &|s| {
            let _ = app.emit("deadlock://step", s.to_string());
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A cached Deadlock file (map .glb, lightmaps, probes, cubemaps, effects JSON, textures) by its path relative to
/// the cache, as raw bytes. Only glb/png/jpg/exr/bin/json inside the cache.
#[tauri::command]
pub async fn deadlock_map_file(rel: String) -> Result<tauri::ipc::Response, String> {
    let bytes = tauri::async_runtime::spawn_blocking(move || maps::file(&rel)).await.map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

/// A hero's small portrait from the installed game (`hero` = its code, "inferno" or "hero_inferno"): u32 width,
/// u32 height, RGBA, like League's champion_icon.
#[tauri::command]
pub async fn deadlock_hero_icon(hero: String) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let game = huss_deadlock::game::find_game().ok_or("Deadlock was not found on this PC.")?;
        let code = hero.to_lowercase();
        let code = code.strip_prefix("hero_").unwrap_or(&code).to_string();
        let packages = huss_deadlock::vpkfs::Game::get(game)?;
        let bytes = ["sm", "mm", "card"]
            .iter()
            .find_map(|k| packages.read(&format!("panorama/images/heroes/{code}_{k}_psd.vtex_c")))
            .ok_or("not found")?;
        let img = huss_deadlock::vtexf::Tex::open(bytes)?.image()?;
        let mut out = Vec::with_capacity(8 + img.px.len() * 4);
        out.extend_from_slice(&(img.width as u32).to_le_bytes());
        out.extend_from_slice(&(img.height as u32).to_le_bytes());
        for p in &img.px {
            out.extend_from_slice(p);
        }
        Ok::<_, String>(tauri::ipc::Response::new(out))
    })
    .await
    .map_err(|e| e.to_string())?
}
