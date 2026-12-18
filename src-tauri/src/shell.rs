//! The main window's guard rails (main.js createWindow): the window only ever shows the app, links open in the
//! browser, a crashed page is logged and brought back with ?recovered=<reason>, and running encodes stop with it.

use std::io::Write;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::webview::{NewWindowResponse, WebviewWindowBuilder};
use tauri::{AppHandle, Manager, Runtime, Url};

/// Crashes are kept on this PC only: one line each in %APPDATA%\SkinShot Studio\crash.log.
pub fn log_crash(what: &str) {
    let p = crate::paths::crash_log();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{}  {what}", iso_now());
    }
}

fn iso_now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let (ms, s) = ((secs % 1000) as u32, (secs / 1000) as i64);
    let (days, rem) = (s.div_euclid(86400), s.rem_euclid(86400));
    // civil from days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{ms:03}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Pages of the app itself: tauri://localhost, http(s)://tauri.localhost, and about:blank.
pub fn is_app_url(url: &Url) -> bool {
    match url.scheme() {
        "tauri" | "asset" => true,
        "http" | "https" => url.host_str() == Some("tauri.localhost") || url.host_str().is_some_and(|h| h.ends_with(".tauri.localhost")),
        "about" => url.path() == "blank",
        _ => false,
    }
}

fn open_outside(url: &Url) {
    if matches!(url.scheme(), "http" | "https" | "mailto") {
        let _ = tauri_plugin_opener::open_url(url.as_str(), None::<&str>);
    }
}

/// Builds the main window from tauri.conf.json (it has "create": false) with the navigation guard.
pub fn create_main<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<tauri::WebviewWindow<R>> {
    let cfg = app.config().app.windows.iter().find(|w| w.label == "main").cloned().expect("main window in tauri.conf.json");
    let w = WebviewWindowBuilder::from_config(app, &cfg)?
        // the window only ever shows the app; anything else opens in the normal browser
        .on_navigation(|url| {
            if is_app_url(url) {
                return true;
            }
            open_outside(url);
            false
        })
        .on_new_window(|url, _features| {
            open_outside(&url);
            NewWindowResponse::Deny
        })
        // automated checks only (SKINSHOT_TEST=1): SKINSHOT_EVAL (code, or a .js file) runs once the page is loaded
        .on_page_load(|w, p| {
            if p.event() == tauri::webview::PageLoadEvent::Finished && crate::paths::test_mode() {
                if let Ok(code) = std::env::var("SKINSHOT_EVAL") {
                    let code = if code.ends_with(".js") { std::fs::read_to_string(&code).unwrap_or_default() } else { code };
                    let _ = w.eval(code);
                }
            }
        })
        .build()?;
    watch_crashes(&w);
    Ok(w)
}

static LAST_GONE: Mutex<Option<Instant>> = Mutex::new(None);

/// The page died: write down why, stop the half-made video and bring the studio back (not twice within 30 s:
/// then it is left for F5).
fn page_gone<R: Runtime>(w: &tauri::WebviewWindow<R>, reason: &str, exit: i32) {
    log_crash(&format!("page gone: {reason} (exit {exit})"));
    if let Some(enc) = w.app_handle().try_state::<crate::encoder::EncoderState>() {
        enc.stop_all();
    }
    let again = {
        let mut last = LAST_GONE.lock().unwrap();
        let again = last.is_some_and(|t| t.elapsed() < Duration::from_secs(30));
        *last = Some(Instant::now());
        again
    };
    if again {
        return;
    }
    let w = w.clone();
    let reason = reason.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(800));
        if let Ok(mut url) = w.url() {
            url.set_fragment(None);
            url.query_pairs_mut().clear().append_pair("recovered", &reason);
            let _ = w.navigate(url);
        }
    });
}

#[cfg(windows)]
fn watch_crashes<R: Runtime>(w: &tauri::WebviewWindow<R>) {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::ProcessFailedEventHandler;
    use windows::core::Interface;
    let win = w.clone();
    let _ = w.with_webview(move |pv| unsafe {
        let Ok(core) = pv.controller().CoreWebView2() else { return };
        let handler = ProcessFailedEventHandler::create(Box::new(move |_sender, args: Option<ICoreWebView2ProcessFailedEventArgs>| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            let _ = args.ProcessFailedKind(&mut kind);
            let (mut reason, mut exit) = (COREWEBVIEW2_PROCESS_FAILED_REASON::default(), 0i32);
            if let Ok(a2) = args.cast::<ICoreWebView2ProcessFailedEventArgs2>() {
                let _ = a2.Reason(&mut reason);
                let _ = a2.ExitCode(&mut exit);
            }
            let why = match reason {
                COREWEBVIEW2_PROCESS_FAILED_REASON_UNRESPONSIVE => "unresponsive",
                COREWEBVIEW2_PROCESS_FAILED_REASON_TERMINATED => "killed",
                COREWEBVIEW2_PROCESS_FAILED_REASON_CRASHED => "crashed",
                COREWEBVIEW2_PROCESS_FAILED_REASON_LAUNCH_FAILED => "launch-failed",
                COREWEBVIEW2_PROCESS_FAILED_REASON_OUT_OF_MEMORY => "oom",
                _ => "abnormal-exit",
            };
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE {
                log_crash("page not responding");
            } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED {
                page_gone(&win, why, exit);
            } else {
                // the browser or GPU process: logged; the window cannot be brought back from here
                log_crash(&format!("webview process gone: kind {} {why} (exit {exit})", kind.0));
                if let Some(enc) = win.app_handle().try_state::<crate::encoder::EncoderState>() {
                    enc.stop_all();
                }
            }
            Ok(())
        }));
        let mut token = 0i64;
        let _ = core.add_ProcessFailed(&handler, &mut token);
    });
}

#[cfg(not(windows))]
fn watch_crashes<R: Runtime>(_w: &tauri::WebviewWindow<R>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_urls() {
        for u in ["http://tauri.localhost/", "http://tauri.localhost/index.html?recovered=crashed", "tauri://localhost/", "about:blank"] {
            assert!(is_app_url(&u.parse().unwrap()), "{u}");
        }
        for u in ["https://github.com/oldeeey/Huss", "http://127.0.0.1:47815/", "file:///C:/x.html", "http://tauri.localhost.evil.com/"] {
            assert!(!is_app_url(&u.parse().unwrap()), "{u}");
        }
    }

    #[test]
    fn time_format() {
        let t = iso_now();
        assert_eq!(t.len(), 24, "{t}");
        assert!(t.starts_with("20") && t.ends_with('Z'));
    }
}
