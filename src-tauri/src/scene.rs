//! Backgrounds for the renderer (W1): Deadlock maps as `huss_core::scene` + `huss_core::baked` bytes, and the
//! `huss-scene://` URI scheme that serves big map payloads without going through invoke.
//!
//! - `deadlock_map_scene(name, near, compressed, detail)`: the map's scene bytes (setScene). The map's baked light
//!   is made at the same time and kept for `deadlock_map_light`.
//! - `deadlock_map_light(name, near, detail)`: the baked light bytes (setBakedLight), or an empty answer when the
//!   map has none (the Sandbox): the kept one when it matches, else made again (another spot).
//! - `huss-scene://localhost/league/<map id>?compressed=1` and
//!   `huss-scene://localhost/deadlock/<name>?part=scene|light&near=x,y&compressed=1&detail=balanced`: the same
//!   bytes by fetch() (see docs/env-api.md); progress arrives as `huss://map-progress` events either way.

use std::sync::Mutex;
use tauri::Emitter;

struct Kept {
    key: String,
    bytes: Vec<u8>,
}

static LIGHT: Mutex<Option<Kept>> = Mutex::new(None);

fn light_key(name: &str, near: Option<[f32; 2]>, detail: &str) -> String {
    format!("{name}|{near:?}|{detail}")
}

fn make_scene(name: &str, near: Option<[f32; 2]>, compressed: bool, detail: &str, app: &tauri::AppHandle) -> Result<Vec<u8>, String> {
    let progress = |m: &str| {
        let _ = app.emit("huss://map-progress", m.to_string());
    };
    let t = std::time::Instant::now();
    // the converted scene is kept in the map's cache folder: only the first load converts it
    let (bytes, baked) = huss_deadlock::map_scene::load_packed(name, near, compressed, detail, &progress).map_err(|e| format!("The map could not be loaded: {e}"))?;
    let light = baked.map(|b| huss_core::baked::pack_baked(&b)).unwrap_or_default();
    eprintln!("deadlock map {name}: scene {:.1} MB, light {:.1} MB in {:.1?}", bytes.len() as f64 / 1e6, light.len() as f64 / 1e6, t.elapsed());
    *LIGHT.lock().unwrap() = Some(Kept { key: light_key(name, near, detail), bytes: light });
    Ok(bytes)
}

fn make_light(name: &str, near: Option<[f32; 2]>, detail: &str, app: &tauri::AppHandle) -> Result<Vec<u8>, String> {
    let key = light_key(name, near, detail);
    if let Some(k) = LIGHT.lock().unwrap().take_if(|k| k.key == key) {
        return Ok(k.bytes);
    }
    let progress = |m: &str| {
        let _ = app.emit("huss://map-progress", m.to_string());
    };
    let baked = huss_deadlock::map_scene::load_baked(name, near, detail, &progress)?;
    Ok(baked.map(|b| huss_core::baked::pack_baked(&b)).unwrap_or_default())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

/// A Deadlock map as scene bytes for the renderer's setScene.
#[tauri::command]
pub async fn deadlock_map_scene(name: String, near: Option<[f32; 2]>, compressed: Option<bool>, detail: Option<String>, app: tauri::AppHandle) -> Result<tauri::ipc::Response, String> {
    let bytes = blocking(move || make_scene(&name, near, compressed.unwrap_or(true), detail.as_deref().unwrap_or("balanced"), &app)).await?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// The baked light of a Deadlock map around a spot (game units), for setBakedLight; empty when the map has none.
#[tauri::command]
pub async fn deadlock_map_light(name: String, near: Option<[f32; 2]>, detail: Option<String>, app: tauri::AppHandle) -> Result<tauri::ipc::Response, String> {
    let bytes = blocking(move || make_light(&name, near, detail.as_deref().unwrap_or("balanced"), &app)).await?;
    Ok(tauri::ipc::Response::new(bytes))
}

fn query<'a>(q: &'a str, k: &str) -> Option<&'a str> {
    q.split('&').find_map(|kv| kv.strip_prefix(k).and_then(|r| r.strip_prefix('=')))
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Answers `huss-scene://` requests (registered with `register_asynchronous_uri_scheme_protocol`).
pub fn protocol(app: &tauri::AppHandle, request: tauri::http::Request<Vec<u8>>, responder: tauri::UriSchemeResponder) {
    let app = app.clone();
    let uri = request.uri().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path = decode(uri.path().trim_start_matches('/'));
        let q = uri.query().unwrap_or("");
        let compressed = query(q, "compressed").is_none_or(|v| v != "0");
        let near = query(q, "near").and_then(|v| {
            let p: Vec<f32> = decode(v).split(',').filter_map(|x| x.trim().parse().ok()).collect();
            (p.len() == 2).then(|| [p[0], p[1]])
        });
        let detail = query(q, "detail").unwrap_or("balanced").to_string();
        let r: Result<Vec<u8>, String> = if let Some(id) = path.strip_prefix("league/") {
            crate::league::map_bytes(id, compressed, &app)
        } else if let Some(name) = path.strip_prefix("deadlock/") {
            match query(q, "part").unwrap_or("scene") {
                "light" => make_light(name, near, &detail, &app),
                _ => make_scene(name, near, compressed, &detail, &app),
            }
        } else {
            Err(format!("unknown background {path}"))
        };
        let resp = match r {
            Ok(bytes) => tauri::http::Response::builder()
                .status(200)
                .header("Content-Type", "application/octet-stream")
                .header("Access-Control-Allow-Origin", "*")
                .body(bytes),
            Err(e) => tauri::http::Response::builder()
                .status(500)
                .header("Content-Type", "text/plain")
                .header("Access-Control-Allow-Origin", "*")
                .body(e.into_bytes()),
        };
        responder.respond(resp.unwrap());
    });
}
