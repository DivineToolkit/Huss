//! Updates from GitHub Releases (DivineToolkit/Huss, signed latest.json).
//!
//! The installed app looks for a newer release 5 s after it starts and every 4 hours, and downloads it quietly. The
//! page shows "Restart to update" (update_install); if it is never clicked, the update is put in when the app
//! closes. SKINSHOT_UPDATE_URL points it at another latest.json (for testing, also in debug builds; plain http is
//! accepted from this PC only). The signature is always checked.
//! State event `huss://update`: { state: "idle" | "downloading" | "ready", version?, percent? }.

use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_updater::{Update, UpdaterExt};

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct UpdateState {
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u32>,
}

pub struct Updates {
    state: Mutex<UpdateState>,
    ready: Mutex<Option<(Update, Vec<u8>)>>,
}

impl Default for Updates {
    fn default() -> Self {
        Updates { state: Mutex::new(UpdateState { state: "idle", ..Default::default() }), ready: Mutex::new(None) }
    }
}

fn send<R: Runtime>(app: &AppHandle<R>, s: UpdateState) {
    *app.state::<Updates>().state.lock().unwrap() = s.clone();
    let _ = app.emit("huss://update", s);
}

/// The public key from tauri.conf.json (plugins.updater.pubkey); empty until a signing key is made.
fn pubkey<R: Runtime>(app: &AppHandle<R>) -> String {
    app.config().plugins.0.get("updater").and_then(|u| u.get("pubkey")).and_then(|k| k.as_str()).unwrap_or("").trim().to_string()
}

/// http://127.0.0.1 or http://localhost: a release folder served on this PC.
fn is_local_http(url: &str) -> bool {
    url.parse::<tauri::Url>().is_ok_and(|u| u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1" | "localhost")))
}

/// Release builds of the updater plugin refuse anything but https, so trying an update from this PC before it is
/// published (docs/port/RELEASING.md) needs the switch. Called before the app is built.
pub fn allow_local_feed(config: &mut tauri::Config) {
    if std::env::var("SKINSHOT_UPDATE_URL").is_ok_and(|u| is_local_http(&u))
        && let Some(serde_json::Value::Object(o)) = config.plugins.0.get_mut("updater")
    {
        o.insert("dangerousInsecureTransportProtocol".into(), true.into());
    }
}

async fn check<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    if app.state::<Updates>().state.lock().unwrap().state != "idle" {
        return Ok(()); // already downloading or ready
    }
    let mut b = app.updater_builder();
    if let Ok(url) = std::env::var("SKINSHOT_UPDATE_URL") {
        b = b.endpoints(vec![url.parse().map_err(|e| format!("{e}"))?]).map_err(|e| e.to_string())?;
    }
    let Some(update) = b.build().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let version = update.version.clone();
    send(app, UpdateState { state: "downloading", version: Some(version.clone()), percent: Some(0) });
    let (mut got, mut last) = (0u64, 0u32);
    let a2 = app.clone();
    let v2 = version.clone();
    let bytes = update
        .download(
            move |chunk, total| {
                got += chunk as u64;
                if let Some(t) = total.filter(|t| *t > 0) {
                    let p = ((got as f64 / t as f64) * 100.0).round() as u32;
                    if p != last {
                        last = p;
                        send(&a2, UpdateState { state: "downloading", version: Some(v2.clone()), percent: Some(p) });
                    }
                }
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;
    *app.state::<Updates>().ready.lock().unwrap() = Some((update, bytes));
    send(app, UpdateState { state: "ready", version: Some(version), percent: None });
    Ok(())
}

/// Starts the checks (installed release builds only, or with SKINSHOT_UPDATE_URL).
pub fn setup<R: Runtime>(app: &AppHandle<R>) {
    let custom = std::env::var("SKINSHOT_UPDATE_URL").is_ok();
    if !custom && (crate::paths::test_mode() || cfg!(debug_assertions)) {
        return;
    }
    if pubkey(app).is_empty() {
        crate::shell::log_crash("update: no updater public key in tauri.conf.json; updates are off");
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        loop {
            if let Err(e) = check(&app).await {
                // offline and the like: tried again later
                let line: String = e.lines().next().unwrap_or("").chars().take(300).collect();
                crate::shell::log_crash(&format!("update: {line}"));
                let st = app.state::<Updates>().state.lock().unwrap().state;
                if st != "ready" {
                    send(&app, UpdateState { state: "idle", ..Default::default() });
                }
            }
            tokio::time::sleep(Duration::from_secs(4 * 3600)).await;
        }
    });
}

/// Runs the downloaded installer: now with a restart (Restart to update), or when the app closes without one.
fn install(updates: &Updates, restart: bool) -> bool {
    let Some((update, bytes)) = updates.ready.lock().unwrap().take() else { return false };
    // the installer replaces the running copy where it is installed; on Windows this exits the app
    update.restart_after_install(restart).install(bytes).is_ok()
}

/// Called when the app is about to exit.
pub fn install_on_quit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(u) = app.try_state::<Updates>() {
        install(&u, false);
    }
}

/// { state: "idle" | "downloading" | "ready", version?, percent? }
#[tauri::command]
pub fn update_get(updates: tauri::State<'_, Updates>) -> UpdateState {
    updates.state.lock().unwrap().clone()
}

/// Restart to update (only when one is ready). The app closes and the installer starts it again.
#[tauri::command]
pub fn update_install(app: AppHandle, updates: tauri::State<'_, Updates>) -> bool {
    if updates.state.lock().unwrap().state != "ready" {
        return false;
    }
    if let Some(enc) = app.try_state::<crate::encoder::EncoderState>() {
        enc.stop_all();
    }
    if let Some(s) = app.try_state::<crate::settings_store::Store>() {
        s.flush();
    }
    install(&updates, true)
}

#[cfg(test)]
mod tests {
    #[test]
    fn local_feeds_only() {
        assert!(super::is_local_http("http://127.0.0.1:8765/latest.json"));
        assert!(super::is_local_http("http://localhost:8765/latest.json"));
        assert!(!super::is_local_http("http://127.0.0.1.example.com/latest.json"));
        assert!(!super::is_local_http("http://example.com/latest.json"));
        assert!(!super::is_local_http("https://127.0.0.1/latest.json")); // allowed anyway
        assert!(!super::is_local_http("127.0.0.1"));
    }
}
