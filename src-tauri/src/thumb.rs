//! Thumbnail commands (1.2.7 /api/thumb/* + the editor's drawing, now in Rust: huss-thumb).
//!
//! One editor session per game is kept here (the template, its pictures as canvases, each layer's kept picture,
//! the character and background put in), so a change redraws only what it touches.
//!
//! The editor's picture goes to the page through shared memory (as the video frames do, framebuf.rs), and only the
//! part that changed: an 8 MB picture in a response took about 50 ms.
//!
//! Pictures go in as raw RGBA bodies (`invoke(cmd, bytes, { headers })`); see each command. Saving into Footages
//! is the After Effects module's thumbnail-save command: these only return PNG bytes.

use crate::framebuf::{self, Buffer};
use huss_thumb::editor::{skin_colours, Session};
use huss_thumb::edits::Edits;
use huss_thumb::fonts::FontBook;
use huss_thumb::template::{self, Paths};
use huss_thumb::Rgba;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::Manager;

#[derive(Default)]
pub struct ThumbState {
    sessions: Mutex<HashMap<String, Session>>,
    fonts: Mutex<Option<FontBook>>,
    /// The memory the page shows the picture from (held while it is written: closing it waits).
    shared: Mutex<Option<Buffer>>,
}

/// The app's `templates` folder: HUSS_APP_TEMPLATES, the bundled resources, beside the exe (or a parent), or the
/// repo's (dev builds).
fn app_templates(app: &tauri::AppHandle) -> PathBuf {
    let ok = |p: &PathBuf| p.join("thumbnail").join("model.json").exists();
    if let Ok(p) = std::env::var("HUSS_APP_TEMPLATES") {
        return PathBuf::from(p);
    }
    if let Ok(r) = app.path().resource_dir() {
        let p = r.join("templates");
        if ok(&p) {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for d in exe.ancestors().skip(1).take(5) {
            let p = d.join("templates");
            if ok(&p) {
                return p;
            }
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("templates")
}

/// The fonts there are (their names kept on disk between runs).
fn fonts(app: &tauri::AppHandle) -> FontBook {
    let st = app.state::<ThumbState>();
    let mut f = st.fonts.lock().unwrap();
    f.get_or_insert_with(|| FontBook::new(app_templates(app).join("fonts")).kept_in(crate::paths::local().join("fonts.json"))).clone()
}

/// Runs `f` on the game's session, reading the template first when needed.
fn with_session<T>(app: &tauri::AppHandle, game: &str, f: impl FnOnce(&mut Session) -> Result<T, String>) -> Result<T, String> {
    let st = app.state::<ThumbState>();
    let game = Paths::game(game);
    let mut sessions = st.sessions.lock().unwrap_or_else(|e| e.into_inner());
    if !sessions.contains_key(game) {
        let t = template::load(game, &Paths::from_env(app_templates(app)))?;
        sessions.insert(game.to_string(), Session::new(t, fonts(app)));
    }
    f(sessions.get_mut(game).unwrap())
}

/// Forgets the game's session when its PSD changed since (the cache key says). Only looked at when the editor opens:
/// the pictures put into the session go with it.
fn drop_stale(app: &tauri::AppHandle, game: &str) {
    let st = app.state::<ThumbState>();
    let psd = Paths::from_env(app_templates(app)).psd(game);
    let now = if psd.exists() { template::cache_key(&psd).unwrap_or_default() } else { "bundled".into() };
    let mut sessions = st.sessions.lock().unwrap_or_else(|e| e.into_inner());
    if sessions.get(Paths::game(game)).is_some_and(|s| s.key != now) {
        sessions.remove(Paths::game(game));
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateInfo {
    game: String,
    /// The PSD cache key, or "bundled".
    key: String,
    /// model.json as 1.2.7 has it.
    model: Value,
    /// The PSD fonts not installed (drawn in Georgia).
    missing_fonts: Vec<String>,
    /// The session has a character render in it.
    character: bool,
    render_layer: Option<String>,
    bg_layer: Option<String>,
    /// The champion title's and the skin name's layer ids.
    title: Option<String>,
    sub: Option<String>,
    /// Title styles, fonts for added text, ADDS, FINISHES, SAFE, DESIGN.
    catalog: Value,
}

/// Every installed font by its full name, for the editor's font list (read once, then kept).
#[tauri::command]
pub async fn thumb_fonts(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || fonts(&app).installed()).await.map_err(|e| e.to_string())
}

/// The game's template (league | deadlock): its model and what the editor needs to know about it.
#[tauri::command]
pub async fn thumb_template(game: String, app: tauri::AppHandle) -> Result<TemplateInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        drop_stale(&app, &game);
        with_session(&app, &game, |s| {
            let (t, sub) = s.titles();
            Ok(TemplateInfo {
                game: s.game.clone(),
                key: s.key.clone(),
                model: serde_json::to_value(s.model()).map_err(|e| e.to_string())?,
                missing_fonts: s.missing_fonts(),
                character: s.has_character(),
                render_layer: s.render_layer().map(|l| l.id),
                bg_layer: s.bg_layer().map(|l| l.id),
                title: t.map(|l| l.id),
                sub: sub.map(|l| l.id),
                catalog: huss_thumb::extras::catalog(),
            })
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Forget the kept sessions (the next call reads the templates again).
#[tauri::command]
pub fn thumb_reset(app: tauri::AppHandle) {
    app.state::<ThumbState>().sessions.lock().unwrap().clear();
}

fn header<'a>(req: &'a Request<'_>, k: &str) -> Option<&'a str> {
    req.headers().get(k).and_then(|v| v.to_str().ok())
}

/// A raw RGBA body with `x-width`, `x-height` (and `x-bottom-up: 1` for a GPU read-back). None when empty.
fn rgba_of(req: &Request<'_>) -> Result<Option<Rgba>, String> {
    let InvokeBody::Raw(bytes) = req.body() else { return Ok(None) };
    if bytes.is_empty() {
        return Ok(None);
    }
    let w: u32 = header(req, "x-width").and_then(|v| v.parse().ok()).ok_or("x-width header missing")?;
    let h: u32 = header(req, "x-height").and_then(|v| v.parse().ok()).ok_or("x-height header missing")?;
    let mut img = Rgba::from_raw(w, h, bytes.clone())?;
    if header(req, "x-bottom-up") == Some("1") {
        img.flip_rows();
    }
    Ok(Some(img))
}

/// Puts a picture into the game's session. Body: raw straight-alpha RGBA (empty = take it out). Headers:
/// `x-game`, `x-kind` (`character`: the render, frame-sized 1920x1080 as renderStill gives it; `background`: any
/// size, fills the frame; `icon`: the champion icon), `x-width`, `x-height`, optional `x-bottom-up: 1`.
#[tauri::command]
pub async fn thumb_set_image(request: Request<'_>, app: tauri::AppHandle) -> Result<(), String> {
    let game = header(&request, "x-game").unwrap_or("league").to_string();
    let kind = header(&request, "x-kind").unwrap_or("character").to_string();
    let img = rgba_of(&request)?;
    tauri::async_runtime::spawn_blocking(move || {
        with_session(&app, &game, |s| {
            match kind.as_str() {
                "background" => s.set_background(img.as_ref()),
                "icon" => s.set_icon(img.as_ref()),
                _ => s.set_character(img.as_ref()),
            }
            Ok(())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Draws the finished thumbnail. JSON args `{ game, edits, accent }` (edits: the saved 1.2.7 `edits` object; accent
/// "#rrggbb" or null). Or a raw body: the character RGBA (as thumb_set_image) with headers `x-width`, `x-height`,
/// `x-args` (those JSON args). Returns PNG bytes.
#[tauri::command]
pub async fn thumb_render(request: Request<'_>, app: tauri::AppHandle) -> Result<Response, String> {
    let (args, character) = match request.body() {
        InvokeBody::Json(v) => (v.clone(), None),
        InvokeBody::Raw(_) => {
            let a = header(&request, "x-args").map(|s| serde_json::from_str::<Value>(s).map_err(|e| e.to_string())).transpose()?.unwrap_or(Value::Null);
            (a, rgba_of(&request)?)
        }
    };
    let game = args.get("game").and_then(|v| v.as_str()).or(header(&request, "x-game")).unwrap_or("league").to_string();
    let edits = Edits::from_json(args.get("edits").unwrap_or(&Value::Null));
    let accent = args.get("accent").and_then(|v| v.as_str()).map(String::from);
    tauri::async_runtime::spawn_blocking(move || {
        let img = with_session(&app, &game, |s| {
            if let Some(c) = &character {
                s.set_character(Some(c));
            }
            Ok(s.render(&edits, accent.as_deref()))
        })?;
        Ok(Response::new(img.to_png()))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Shared memory for the editor's picture (1920x1080 RGBA), posted to the page as a 'sharedbufferreceived' event with
/// `{ huss: 'thumb', id }`. Fails off Windows and on an old WebView2: `thumb_view` then answers with the pixels.
#[tauri::command]
pub async fn thumb_shared(id: String, window: tauri::WebviewWindow, app: tauri::AppHandle) -> Result<(), String> {
    thumb_shared_release(window.clone(), app.clone()).await;
    let made = framebuf::make(&window, "thumb", &id, 1920 * 1080 * 4, 1).await?.pop();
    let old = std::mem::replace(&mut *app.state::<ThumbState>().shared.lock().unwrap(), made);
    framebuf::shut(&window, old.into_iter().collect());
    Ok(())
}

/// Lets go of that memory (the editor closed).
#[tauri::command]
pub async fn thumb_shared_release(window: tauri::WebviewWindow, app: tauri::AppHandle) {
    let old = app.state::<ThumbState>().shared.lock().unwrap().take();
    framebuf::shut(&window, old.into_iter().collect());
}

/// The picture for the editor. Args `{ game, edits, accent, all, shared }`: only what changed since the last call is
/// drawn and given (everything with `all`). Returns a JSON head (its length first, 4 bytes little-endian)
/// `{ area: [x, y, w, h], layers }` (layers: every layer the editor shows, with its box on the picture and its list
/// section and label); the area's pixels (RGBA) are in the shared memory, at their place on the picture, or without
/// `shared` behind the head.
#[tauri::command]
pub async fn thumb_view(game: String, edits: Value, accent: Option<String>, all: bool, shared: bool, app: tauri::AppHandle) -> Result<Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_session(&app, &game, |s| {
            let edits = Edits::from_json(&edits);
            s.draw(&edits, accent.as_deref());
            let layers = s.layer_info(&edits);
            let (area, px) = s.view(all);
            let head = serde_json::to_vec(&serde_json::json!({ "area": [area.x0, area.y0, area.x1 - area.x0, area.y1 - area.y0], "layers": layers })).map_err(|e| e.to_string())?;
            let mut out = (head.len() as u32).to_le_bytes().to_vec();
            out.extend(head);
            let row = px.len() / 1080;
            let cols = area.x0 as usize * 4..area.x1 as usize * 4;
            let lines = px.chunks_exact(row).enumerate().skip(area.y0 as usize).take((area.y1 - area.y0) as usize);
            if shared {
                let st = app.state::<ThumbState>();
                let mem = st.shared.lock().unwrap();
                let mem = mem.as_ref().filter(|m| m.len >= px.len()).ok_or("The picture's memory is gone.")?;
                for (y, line) in lines {
                    // mapped until `shared` is let go of, and the page only reads it once this has answered
                    unsafe { std::ptr::copy_nonoverlapping(line[cols.clone()].as_ptr(), (mem.ptr as *mut u8).add(y * row + cols.start), cols.len()) };
                }
            } else {
                for (_, line) in lines {
                    out.extend_from_slice(&line[cols.clone()]);
                }
            }
            Ok(Response::new(out))
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The layer under a picture point (1920x1080 px) that moves on the picture: added things, titles, character.
#[tauri::command]
pub async fn thumb_pick(game: String, edits: Value, x: f64, y: f64, app: tauri::AppHandle) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || with_session(&app, &game, |s| Ok(s.pick(&Edits::from_json(&edits), x, y))))
        .await
        .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
pub struct Preview {
    id: String,
    /// "data:image/png;base64,..."
    png: String,
}

/// The layer list's small previews: each listed layer as drawn, trimmed and fitted into w x h (default 80x48,
/// the JS's 40x24 rows at 2x). Brings the picture up to `edits`/`accent` first so they are current.
#[tauri::command]
pub async fn thumb_previews(game: String, edits: Value, accent: Option<String>, w: Option<u32>, h: Option<u32>, app: tauri::AppHandle) -> Result<Vec<Preview>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_session(&app, &game, |s| {
            let e = Edits::from_json(&edits);
            s.draw(&e, accent.as_deref());
            Ok(s.previews(&e, w.unwrap_or(80), h.unwrap_or(48)).into_iter().map(|(id, img)| Preview { id, png: format!("data:image/png;base64,{}", base64(&img.to_png())) }).collect())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Accent suggestions from a render of the skin (raw RGBA body, `x-width`/`x-height`; 1.2.7 used a 160x200
/// render): up to five "#rrggbb".
#[tauri::command]
pub fn thumb_accent_swatches(request: Request<'_>) -> Result<Vec<String>, String> {
    Ok(rgba_of(&request)?.map(|i| skin_colours(&i)).unwrap_or_default())
}

/// The name the thumbnail is saved under ("Pool Party Briar") and the edits for a skin seen the first time
/// (its titles say the champion or hero and the skin).
#[tauri::command]
pub async fn thumb_names(game: String, edits: Value, champion: Option<String>, skin: Option<String>, app: tauri::AppHandle) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_session(&app, &game, |s| {
            Ok(serde_json::json!({
                "exportName": s.export_name(&Edits::from_json(&edits)),
                "firstEdits": s.first_edits(champion.as_deref().unwrap_or(""), skin.as_deref().unwrap_or("")),
            }))
        })
    })
    .await
    .map_err(|e| e.to_string())?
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
