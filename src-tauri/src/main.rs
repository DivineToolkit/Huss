// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use huss_core::adapter::{self, GameAdapter};
use serde::Serialize;
use std::path::PathBuf;
use tauri::{Emitter, Manager, WindowEvent};

struct App {
    adapters: Vec<Box<dyn GameAdapter>>,
}

#[derive(Serialize, Clone)]
struct Identified {
    path: String,
    game: Option<&'static str>,
    game_name: Option<&'static str>,
}

fn identify_path(app: &App, path: PathBuf) -> Identified {
    let found = adapter::pick(&app.adapters, &path);
    Identified {
        path: path.to_string_lossy().into_owned(),
        game: found.map(|a| a.id()),
        game_name: found.map(|a| a.name()),
    }
}

/// Which game a path belongs to (the start of opening a skin).
#[tauri::command]
fn identify(path: String, app: tauri::State<'_, App>) -> Identified {
    identify_path(&app, PathBuf::from(path))
}

#[tauri::command]
fn version(app: tauri::AppHandle) -> String {
    app.package_info().version.to_string()
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(App {
            adapters: vec![Box::new(huss_league::League), Box::new(huss_deadlock::Deadlock)],
        })
        .on_window_event(|window, event| {
            // Dropped files arrive here with real paths; tell the page which game each is.
            if let WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
                let app = window.state::<App>();
                let found: Vec<Identified> = paths.iter().cloned().map(|p| identify_path(&app, p)).collect();
                let _ = window.emit("huss://dropped", found);
            }
        })
        .invoke_handler(tauri::generate_handler![identify, version])
        .run(tauri::generate_context!())
        .expect("Huss failed to start");
}
