// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod aftereffects;
mod bigreply;
mod encoder;
mod framebuf;
mod export;
mod migrate;
mod paths;
mod procs;
mod settings_store;
mod shell;
mod updater;
mod winproc;
mod league;
mod thumb;
mod deadlock;
mod live;
mod scene;
mod zzz;

use huss_core::adapter::{self, GameAdapter};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager, WindowEvent};

struct App {
    adapters: Vec<Box<dyn GameAdapter>>,
    /// The open League skin (shared, so a model and its clips can be read at the same time).
    league: Mutex<Option<Arc<huss_league::skin::Library>>>,
}

impl App {
    /// The open League skin.
    fn league_lib(&self) -> Result<Arc<huss_league::skin::Library>, String> {
        self.league.lock().unwrap().clone().ok_or_else(|| "No skin is open.".to_string())
    }
}

#[derive(Serialize, Clone)]
struct Identified {
    path: String,
    game: Option<&'static str>,
    game_name: Option<&'static str>,
}

fn identify_path(app: &App, path: PathBuf) -> Identified {
    let found = adapter::pick(&app.adapters, &path);
    // a ZZZ mod about to open: the replay helper starts meanwhile
    if found.is_some_and(|a| a.id() == "zzz") {
        huss_zzz::replay::warm();
    }
    Identified {
        path: path.to_string_lossy().into_owned(),
        game: found.map(|a| a.id()),
        game_name: found.map(|a| a.name()),
    }
}

/// Which game a path belongs to.
#[tauri::command]
async fn identify(path: String, app: tauri::AppHandle) -> Result<Identified, String> {
    // off the window's thread: a .rar or .7z is unpacked to look inside
    tauri::async_runtime::spawn_blocking(move || identify_path(&app.state::<App>(), PathBuf::from(path))).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn version(app: tauri::AppHandle) -> String {
    app.package_info().version.to_string()
}

#[derive(Serialize)]
struct ModelInfo {
    id: usize,
    label: String,
    duplicates: u32,
    /// League: the champion's internal name ("ezreal"), for its icon beside the skin name.
    #[serde(skip_serializing_if = "Option::is_none")]
    champion: Option<String>,
}

#[derive(Serialize)]
struct Opened {
    game: &'static str,
    root: String,
    name: String,
    models: Vec<ModelInfo>,
}

/// Opens a skin package and lists the models in it.
#[tauri::command]
async fn open_skin(path: String, app: tauri::AppHandle) -> Result<Opened, String> {
    let p = PathBuf::from(&path);
    let game = {
        let st = app.state::<App>();
        adapter::pick(&st.adapters, &p).map(|a| a.id())
    };
    match game {
        Some("league") => {
            deadlock::set_inactive(&app);
            zzz::set_inactive(&app);
        }
        Some("zzz") => {
            let (root, name, labels) = zzz::open(&app, path).await?;
            deadlock::set_inactive(&app);
            let models = labels.into_iter().enumerate().map(|(id, label)| ModelInfo { id, label, duplicates: 0, champion: None }).collect();
            return Ok(Opened { game: "zzz", root, name, models });
        }
        Some("deadlock") => {
            let (root, name, labels) = deadlock::open(&app, path).await?;
            zzz::set_inactive(&app);
            let models = labels.into_iter().enumerate().map(|(id, (label, hero))| ModelInfo { id, label, duplicates: 0, champion: (!hero.is_empty()).then_some(hero) }).collect();
            return Ok(Opened { game: "deadlock", root, name, models });
        }
        _ => return Err("Huss can't open this kind of file.".into()),
    }
    let lib = tauri::async_runtime::spawn_blocking(move || huss_league::skin::Library::open(&p))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let opened = Opened {
        game: "league",
        root: path.clone(),
        name: PathBuf::from(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        models: lib.models.iter().map(|m| ModelInfo { id: m.id, label: m.label.clone(), duplicates: m.duplicates, champion: (!m.champion.is_empty()).then(|| m.champion.clone()) }).collect(),
    };
    *app.state::<App>().league.lock().unwrap() = Some(Arc::new(lib));
    Ok(opened)
}

/// Reads one model of the open skin; the reply is the packed model (huss_core::pack), through shared memory when
/// `shared` (bigreply.rs). With `have` (the content keys of the pictures the page holds) it is a wire model
/// (huss_core::wire) without those pictures. Warnings (missing textures, repaired normals) arrive as `huss://warn`
/// events.
#[tauri::command]
async fn load_model(id: usize, shared: Option<bool>, have: Option<Vec<String>>, app: tauri::AppHandle, window: tauri::WebviewWindow) -> Result<tauri::ipc::Response, String> {
    let shared = shared.unwrap_or(false);
    let Some(have) = have else {
        if deadlock::active(&app) {
            return Ok(bigreply::reply(&window, deadlock::load_model_bytes(&app, id).await?, shared).await);
        }
        if zzz::active(&app) {
            let wire = zzz::load_model_wire(&app, id).await?;
            let bytes = tauri::async_runtime::spawn_blocking(move || wire.to_model().map(|m| huss_core::pack::pack(&m))).await.map_err(|e| e.to_string())??;
            return Ok(bigreply::reply(&window, bytes, shared).await);
        }
        let (model, warnings) = league_model(&app, id).await?;
        for w in warnings {
            let _ = app.emit("huss://warn", w);
        }
        let bytes = tauri::async_runtime::spawn_blocking(move || huss_core::pack::pack(&model)).await.map_err(|e| e.to_string())?;
        return Ok(bigreply::reply(&window, bytes, shared).await);
    };
    let t = std::time::Instant::now();
    let wire = if deadlock::active(&app) {
        Arc::new(deadlock::load_model_wire(&app, id).await?)
    } else if zzz::active(&app) {
        zzz::load_model_wire(&app, id).await?
    } else {
        let (model, warnings) = league_model(&app, id).await?;
        for w in warnings {
            let _ = app.emit("huss://warn", w);
        }
        Arc::new(tauri::async_runtime::spawn_blocking(move || huss_core::wire::Wire::from_model(model)).await.map_err(|e| e.to_string())?)
    };
    let have: std::collections::HashSet<huss_core::wire::Key> = have.iter().filter_map(|k| huss_core::wire::key_from_hex(k)).collect();
    let len = wire.len(&|k| have.contains(k));
    let t_model = t.elapsed().as_millis();
    let sent = wire.big.iter().filter(|b| !have.contains(&b.key)).count();
    let reply = bigreply::reply_fill(&window, len, shared, Arc::new(move |dst: &mut [u8]| wire.write(&|k| have.contains(k), dst))).await;
    zzz::prof(&format!("load_model {id}: model {t_model} ms, reply {} ms ({} MB, {sent} pictures)", t.elapsed().as_millis() - t_model, len >> 20));
    Ok(reply)
}

/// Model `id` of the open League skin, with its notes.
async fn league_model(app: &tauri::AppHandle, id: usize) -> Result<(huss_core::model::Model, Vec<String>), String> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let st = app2.state::<App>();
        let lib = st.league_lib()?;
        lib.load(id).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A skin to open at startup: the first command-line argument, or HUSS_OPEN (for tests).
#[tauri::command]
fn startup_open() -> Option<String> {
    std::env::args().nth(1).filter(|a| !a.starts_with('-')).or_else(|| std::env::var("HUSS_OPEN").ok()).filter(|p| !p.is_empty())
}

/// Open dialog for a skin file, or a folder when `folder` is true. None when cancelled.
#[tauri::command]
async fn pick_skin(folder: bool, app: tauri::AppHandle) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    let d = app.dialog().file().set_title(if folder { "Open unpacked skin folder" } else { "Open a skin" });
    let picked = tauri::async_runtime::spawn_blocking(move || {
        if folder {
            d.blocking_pick_folder()
        } else {
            d.add_filter("Skins", &["fantome", "modpkg", "zip", "rar", "7z", "client", "wad", "vpk", "ini"]).blocking_pick_file()
        }
    })
    .await
    .ok()
    .flatten()?;
    picked.into_path().ok().map(|p| p.to_string_lossy().into_owned())
}

fn main() {
    let mut context = tauri::generate_context!();
    updater::allow_local_feed(context.config_mut());
    let mut builder = tauri::Builder::default();
    // one Huss at a time; automated checks (SKINSHOT_TEST=1) may run several side by side
    if !paths::test_mode() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }));
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(settings_store::Store::open(paths::settings_dir()))
        .manage::<encoder::EncoderState>(encoder::Encoder::new(paths::resume_root()))
        .manage(framebuf::Shared::default())
        .manage(export::Session::default())
        .manage(aftereffects::AeSession::default())
        .manage(updater::Updates::default())
        .setup(|app| {
            // 1.2.7's settings, once, before the page reads any
            migrate::run_once(&app.state::<settings_store::Store>());
            migrate::remove_old_updater_cache();
            // ae\Deadlock Loader.jsx ships as a resource next to the exe
            if let Ok(p) = app.path().resolve("ae/Deadlock Loader.jsx", tauri::path::BaseDirectory::Resource) {
                paths::set_deadlock_loader(p);
            }
            // the main window is made here (not from the config) so it gets the navigation guard and crash watch
            shell::create_main(app.handle())?;
            updater::setup(app.handle());
            live::init(app.handle());
            zzz::init(app.handle());
            Ok(())
        })
        .manage(thumb::ThumbState::default())
        .manage(App {
            adapters: vec![Box::new(huss_league::League), Box::new(huss_deadlock::Deadlock), Box::new(huss_zzz::Zzz)],
            league: Mutex::new(None),
        })
        .manage(deadlock::DeadlockState::default())
        .manage(zzz::ZzzState::default())
        .on_window_event(|window, event| {
            // Dropped files arrive here with real paths; tell the page which game each is.
            // Off the window's thread: a dropped .rar or .7z is unpacked to look inside, which can take a while.
            if let WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
                let (paths, window) = (paths.clone(), window.clone());
                std::thread::spawn(move || {
                    let app = window.state::<App>();
                    let found: Vec<Identified> = paths.into_iter().map(|p| identify_path(&app, p)).collect();
                    let _ = window.emit("huss://dropped", found);
                });
            }
        })
        .register_asynchronous_uri_scheme_protocol("huss-scene", |ctx, request, responder| scene::protocol(ctx.app_handle(), request, responder))
        .invoke_handler(tauri::generate_handler![
            identify,
            version,
            open_skin,
            load_model,
            pick_skin,
            startup_open,
            settings_store::settings_get,
            settings_store::settings_set,
            settings_store::settings_keys,
            settings_store::settings_skin_key,
            settings_store::settings_flush,
            encoder::video_check,
            encoder::video_start,
            encoder::video_frame,
            encoder::video_end,
            framebuf::video_shared,
            framebuf::video_frame_slot,
            framebuf::video_shared_release,
            export::save_png,
            export::pick_export_folder,
            export::write_png,
            export::pick_save,
            export::show_file,
            export::pick_clip,
            aftereffects::status,
            aftereffects::ae_info,
            aftereffects::ae_check,
            aftereffects::ae_prepare,
            aftereffects::ae_write,
            aftereffects::ae_send,
            aftereffects::ae_result,
            aftereffects::ae_open,
            aftereffects::ae_show,
            aftereffects::ae_save_thumbnail,
            aftereffects::templates_pick,
            updater::update_get,
            updater::update_install,
            league::list_animations,
            league::load_animations,
            league::load_animation,
            league::league_warm,
            league::league_game,
            league::load_map,
            league::champions,
            league::champion_icon,
            league::champion_icons,
            deadlock::deadlock_hero_icon,
            league::ability_icons,
            thumb::thumb_template,
            thumb::thumb_reset,
            thumb::thumb_set_image,
            thumb::thumb_render,
            thumb::thumb_shared,
            thumb::thumb_shared_release,
            thumb::thumb_view,
            thumb::thumb_fonts,
            thumb::thumb_pick,
            thumb::thumb_previews,
            thumb::thumb_accent_swatches,
            thumb::thumb_names,
            deadlock::deadlock_load_model,
            deadlock::deadlock_load_animations,
            zzz::zzz_load_animations,
            zzz::zzz_agent_icon,
            zzz::zzz_looks,
            zzz::zzz_set_look,
            zzz::zzz_warm,
            deadlock::deadlock_skin,
            deadlock::deadlock_decoder_status,
            deadlock::deadlock_maps,
            deadlock::deadlock_prepare_map,
            deadlock::deadlock_map_file,
            scene::deadlock_map_scene,
            scene::deadlock_map_light,
            live::live_open,
            live::live_call,
            live::live_copy_launch,
            live::live_on_top,
            live::live_fit,
        ])
        .build(context)
        .expect("Huss failed to start")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                // no ffmpeg left running, nothing unsaved, and a downloaded update goes in now
                app.state::<encoder::EncoderState>().stop_all();
                live::shutdown(app);
                huss_zzz::replay::helper::stop();
                app.state::<settings_store::Store>().flush();
                updater::install_on_quit(app);
            }
        });
}
