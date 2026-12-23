//! Zenless Zone Zero: the open ZZMI mod (or character dump) and its models. The work lives in huss-zzz.
//! A mod carries no skeleton: with the agent's game rig extracted, huss-zzz puts it on the game's own skeleton
//! (with the face and the game's animations); else it fits one (autorig) with a few standing loops (clips).

use huss_zzz::Prepared;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Emitter, Manager};

#[derive(Default)]
pub struct ZzzState {
    skin: Mutex<Option<Prepared>>,
    /// The animations of the model last loaded.
    clips: Mutex<Vec<huss_core::anim::Clip>>,
    /// The agent of the model last loaded, when Huss knows it.
    agent: Mutex<Option<String>>,
    /// Whether the open skin is a ZZZ one (load_model routes by it).
    active: AtomicBool,
    /// The toggles switched for the next load (the look picked; empty: as the mod starts).
    look: Mutex<std::collections::HashMap<String, f64>>,
}

/// huss-zzz's lines from outside a load (unpacking a dropped .rar or .7z) go to the page as `zzz://unpack`.
pub fn init(app: &tauri::AppHandle) {
    let app = app.clone();
    huss_zzz::set_progress(move |s| {
        let _ = app.emit("zzz://unpack", s.to_string());
    });
}

/// True while the open skin is a ZZZ mod.
pub fn active(app: &tauri::AppHandle) -> bool {
    app.state::<ZzzState>().active.load(Ordering::SeqCst)
}

/// Called when another game's skin opens.
pub fn set_inactive(app: &tauri::AppHandle) {
    let st = app.state::<ZzzState>();
    st.active.store(false, Ordering::SeqCst);
    *st.skin.lock().unwrap() = None;
}

/// Opens a mod folder, zip or ini (or a dump folder): (root, name, model labels).
pub async fn open(app: &tauri::AppHandle, path: String) -> Result<(String, String, Vec<String>), String> {
    let prep = tauri::async_runtime::spawn_blocking(move || huss_zzz::prepare(std::path::Path::new(&path))).await.map_err(|e| e.to_string())??;
    // the ZZZ replay helper (XXMI in a hidden process) starts while the page shows the mod's name
    huss_zzz::replay::warm();
    let out = (prep.root.clone(), prep.name.clone(), prep.models.iter().map(|m| m.label.clone()).collect());
    let st = app.state::<ZzzState>();
    *st.skin.lock().unwrap() = Some(prep);
    st.look.lock().unwrap().clear();
    st.active.store(true, Ordering::SeqCst);
    Ok(out)
}

/// Model `id` of the open mod, packed (huss_core::pack). Notes go out as `huss://warn`, like League's.
pub async fn load_model_bytes(app: &tauri::AppHandle, id: usize) -> Result<Vec<u8>, String> {
    let app2 = app.clone();
    let (bytes, warnings) = tauri::async_runtime::spawn_blocking(move || {
        let st = app2.state::<ZzzState>();
        let guard = st.skin.lock().unwrap();
        let prep = guard.as_ref().ok_or("No ZZZ mod is open.")?;
        // getting the original character can take a while the first time: say how far along it is
        let app3 = app2.clone();
        let step: Box<dyn Fn(&str) + Send> = Box::new(move |s: &str| {
            let _ = app3.emit("zzz://step", s.to_string());
        });
        // the game's own animations when the agent's rig was extracted, else Huss's standing loops
        let look = st.look.lock().unwrap().clone();
        let l = prep.load_look(id, Some(step), &look)?;
        *st.clips.lock().unwrap() = l.clips;
        *st.agent.lock().unwrap() = l.agent;
        Ok::<_, String>((huss_core::pack::pack(&l.model), l.warnings))
    })
    .await
    .map_err(|e| e.to_string())??;
    for w in warnings {
        let _ = app.emit("huss://warn", w);
    }
    Ok(bytes)
}

/// The looks model `id` of the open mod can switch between (its toggles), as JSON.
#[tauri::command]
pub fn zzz_looks(id: usize, app: tauri::AppHandle) -> Vec<huss_zzz::ini::Toggle> {
    let st = app.state::<ZzzState>();
    st.skin.lock().unwrap().as_ref().map(|p| p.looks(id)).unwrap_or_default()
}

/// Sets the toggles the next model load uses (`var` -> value; empty: as the mod starts).
#[tauri::command]
pub fn zzz_set_look(look: std::collections::HashMap<String, f64>, app: tauri::AppHandle) {
    *app.state::<ZzzState>().look.lock().unwrap() = look;
}

/// The animations of the ZZZ model last loaded, packed (huss_core::pack::pack_clips).
#[tauri::command]
pub fn zzz_load_animations(app: tauri::AppHandle) -> Result<tauri::ipc::Response, String> {
    let st = app.state::<ZzzState>();
    let clips = st.clips.lock().unwrap();
    Ok(tauri::ipc::Response::new(huss_core::pack::pack_clips(&clips)))
}

/// The in-game round icon of the agent last loaded (from the player's own game files, read once): u32 width,
/// u32 height, RGBA. An error when Huss does not know the agent or the game is not installed.
#[tauri::command]
pub async fn zzz_agent_icon(app: tauri::AppHandle) -> Result<tauri::ipc::Response, String> {
    let agent = app.state::<ZzzState>().agent.lock().unwrap().clone().ok_or("Huss does not know this character.")?;
    let img = tauri::async_runtime::spawn_blocking(move || huss_zzz::extract::agent_icon(&agent)).await.map_err(|e| e.to_string())??;
    let mut out = Vec::with_capacity(8 + img.rgba.len());
    out.extend_from_slice(&img.width.to_le_bytes());
    out.extend_from_slice(&img.height.to_le_bytes());
    out.extend_from_slice(&img.rgba);
    Ok(tauri::ipc::Response::new(out))
}
