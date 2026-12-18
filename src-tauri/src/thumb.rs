//! Thumbnail commands (1.2.7 /api/thumb/* + the editor's drawing, now in Rust: huss-thumb).
//!
//! One editor session per game is kept here (the template, its pictures as canvases, each layer's kept picture,
//! the character and background put in), so a change redraws only what it touches.
//!
//! Pictures go in as raw RGBA bodies (`invoke(cmd, bytes, { headers })`); see each command. Saving into Footages
//! is the After Effects module's thumbnail-save command: these only return PNG bytes.

use huss_thumb::editor::{skin_colours, LayerInfo, Session};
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

fn game_of(g: &str) -> String {
    Paths::game(g).to_string()
}

/// Runs `f` on the game's session, reading the template first when needed.
fn with_session<T>(app: &tauri::AppHandle, game: &str, f: impl FnOnce(&mut Session) -> Result<T, String>) -> Result<T, String> {
    let st = app.state::<ThumbState>();
    let game = game_of(game);
    let paths = Paths::from_env(app_templates(app));
    let fonts = st.fonts.lock().unwrap().get_or_insert_with(|| FontBook::new(paths.fonts())).clone();
    let mut sessions = st.sessions.lock().unwrap();
    // the PSD changed since: read it again (the cache key says)
    let stale = sessions.get(&game).is_some_and(|s| {
        let psd = paths.psd(&game);
        let now = if psd.exists() { template::cache_key(&psd).unwrap_or_default() } else { "bundled".into() };
        s.key != now
    });
    if stale {
        sessions.remove(&game);
    }
    if !sessions.contains_key(&game) {
        let t = template::load(&game, &paths)?;
        sessions.insert(game.clone(), Session::new(t, fonts));
    }
    f(sessions.get_mut(&game).unwrap())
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
    let st = app.state::<ThumbState>();
    let paths = Paths::from_env(app_templates(&app));
    let fonts = st.fonts.lock().unwrap().get_or_insert_with(|| FontBook::new(paths.fonts())).clone();
    tauri::async_runtime::spawn_blocking(move || fonts.installed()).await.map_err(|e| e.to_string())
}

/// The game's template (league | deadlock): its model and what the editor needs to know about it.
#[tauri::command]
pub async fn thumb_template(game: String, app: tauri::AppHandle) -> Result<TemplateInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_session(&app, &game, |s| {
            let (t, sub) = s.titles();
            Ok(TemplateInfo {
                game: s.game.clone(),
                key: s.key.clone(),
                model: serde_json::to_value(s.model()).map_err(|e| e.to_string())?,
                missing_fonts: s.missing_fonts(),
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

/// Draws the thumbnail. JSON args `{ game, edits, accent, encoding }` (edits: the saved 1.2.7 `edits` object;
/// accent "#rrggbb" or null; encoding "png" (default, the finished PNG) or "rgba" (raw 1920x1080 RGBA, quicker
/// for the editor's view)). Or a raw body: the character RGBA (as thumb_set_image) with headers `x-width`,
/// `x-height`, `x-args` (those JSON args). Returns the bytes.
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
    let raw = args.get("encoding").and_then(|v| v.as_str()) == Some("rgba");
    // "half": true with rgba: 960x540, for the editor's view while something is being dragged (a quarter of the
    // bytes to send; the full picture follows once it settles)
    let half = raw && args.get("half").and_then(|v| v.as_bool()) == Some(true);
    tauri::async_runtime::spawn_blocking(move || {
        with_session(&app, &game, |s| {
            if let Some(c) = &character {
                s.set_character(Some(c));
            }
            let img = s.render(&edits, accent.as_deref());
            Ok(Response::new(if half { half_size(&img) } else if raw { img.data } else { img.to_png() }))
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Half the width and height, each pixel the average of four (straight alpha: fine for a preview).
fn half_size(img: &Rgba) -> Vec<u8> {
    let (w, h) = (img.width as usize / 2, img.height as usize / 2);
    let (src, sw) = (&img.data, img.width as usize * 4);
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let (r0, r1) = (&src[2 * y * sw..], &src[(2 * y + 1) * sw..]);
        for x in 0..w {
            let i = x * 8;
            for c in 0..4 {
                let v = r0[i + c] as u32 + r0[i + 4 + c] as u32 + r1[i + c] as u32 + r1[i + 4 + c] as u32;
                out[(y * w + x) * 4 + c] = ((v + 2) / 4) as u8;
            }
        }
    }
    out
}

/// Every layer the editor shows, with its box on the picture (click-to-select, the outline of the picked one)
/// and its list section / label. Call after thumb_render with the same edits for the boxes as drawn.
#[tauri::command]
pub async fn thumb_layer_bounds(game: String, edits: Value, app: tauri::AppHandle) -> Result<Vec<LayerInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || with_session(&app, &game, |s| Ok(s.layer_info(&Edits::from_json(&edits)))))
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
/// the JS's 40x24 rows at 2x). Draws with `edits`/`accent` first so they are current.
#[tauri::command]
pub async fn thumb_previews(game: String, edits: Value, accent: Option<String>, w: Option<u32>, h: Option<u32>, app: tauri::AppHandle) -> Result<Vec<Preview>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_session(&app, &game, |s| {
            let e = Edits::from_json(&edits);
            s.render_work(&e, accent.as_deref());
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
