//! Video frames from the page to the encoder through shared memory (WebView2 shared buffers) instead of the invoke
//! body. An 8 MB 1080p frame took about 97 ms through `video_frame` (the request body is read through WebView2's
//! custom-scheme stream); copied into a shared buffer and announced with a tiny `video_frame_slot` call it is a few
//! milliseconds.
//!
//! ```js
//! await invoke('video_shared', { id, bytes, slots: 2 });   // the buffers arrive as 'sharedbufferreceived' events
//! // chrome.webview: e.additionalData = { huss: 'frame', id, slot }, e.getBuffer() = an ArrayBuffer of `bytes`
//! slot.set(rgba); await invoke('video_frame_slot', { id, slot: 0 });
//! await invoke('video_shared_release');                    // when the export ends (also done by the next video_shared)
//! ```
//! Off Windows (or when WebView2 is too old) `video_shared` fails and the page sends frames with `video_frame`.

use crate::encoder::EncoderState;
use std::sync::{Arc, Mutex, RwLock};

/// The open buffers: the export they belong to and, per slot, the mapped memory.
#[derive(Default)]
pub struct Shared {
    inner: Mutex<Option<Open>>,
}

struct Open {
    id: String,
    /// Held (read) while the encoder copies out of a slot; closing waits for it (write).
    busy: Arc<RwLock<()>>,
    bufs: Vec<Buffer>,
}

/// Shared memory with the page: where it is mapped and its length. Goes away with `shut`.
pub struct Buffer {
    pub ptr: usize,
    pub len: usize,
    #[cfg(windows)]
    buf: SendBuf,
}

/// A WebView2 shared buffer handle kept alive (and closed) on the main thread only; held here so the memory stays
/// mapped while the encoder reads it.
#[cfg(windows)]
struct SendBuf(webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2SharedBuffer);
#[cfg(windows)]
unsafe impl Send for SendBuf {}

fn close<R: tauri::Runtime>(w: &tauri::WebviewWindow<R>, open: Open) {
    // no slot is read any more once this is held (the memory goes away with Close)
    let _quiet = open.busy.write().unwrap_or_else(|e| e.into_inner());
    shut(w, open.bufs);
}

/// Lets go of shared buffers: nothing may read or write them any more.
pub fn shut<R: tauri::Runtime>(w: &tauri::WebviewWindow<R>, bufs: Vec<Buffer>) {
    #[cfg(windows)]
    {
        let _ = w.with_webview(move |_| unsafe {
            for b in bufs {
                let _ = b.buf.0.Close();
            }
        });
    }
    #[cfg(not(windows))]
    let _ = (w, bufs);
}

/// Makes `slots` shared buffers of `bytes` each and posts them to the page ('sharedbufferreceived' events with
/// `{ huss: kind, id, slot }`).
pub async fn make(window: &tauri::WebviewWindow, kind: &'static str, id: &str, bytes: u64, slots: u32) -> Result<Vec<Buffer>, String> {
    #[cfg(windows)]
    {
        use webview2_com::Microsoft::Web::WebView2::Win32::*;
        use windows::core::{HSTRING, Interface, PCWSTR};
        let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<Buffer>, String>>();
        let id = id.to_string();
        window
            .with_webview(move |pv| {
                let made = (|| unsafe {
                    let core = pv.controller().CoreWebView2().map_err(|e| e.to_string())?;
                    let core17: ICoreWebView2_17 = core.cast().map_err(|_| "WebView2 is too old for shared buffers".to_string())?;
                    let env: ICoreWebView2Environment12 = pv.environment().cast().map_err(|_| "WebView2 is too old for shared buffers".to_string())?;
                    let mut out = Vec::new();
                    for slot in 0..slots {
                        let buf = env.CreateSharedBuffer(bytes).map_err(|e| e.to_string())?;
                        let mut ptr: *mut u8 = std::ptr::null_mut();
                        buf.Buffer(&mut ptr).map_err(|e| e.to_string())?;
                        let json = HSTRING::from(serde_json::json!({ "huss": kind, "id": id, "slot": slot }).to_string());
                        core17
                            .PostSharedBufferToScript(&buf, COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_WRITE, PCWSTR(json.as_ptr()))
                            .map_err(|e| e.to_string())?;
                        out.push(Buffer { ptr: ptr as usize, len: bytes as usize, buf: SendBuf(buf) });
                    }
                    Ok(out)
                })();
                let _ = tx.send(made);
            })
            .map_err(|e| e.to_string())?;
        tauri::async_runtime::spawn_blocking(move || rx.recv_timeout(std::time::Duration::from_secs(10)))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|_| "The window did not answer.".to_string())?
    }
    #[cfg(not(windows))]
    {
        let _ = (window, kind, id, bytes, slots);
        Err("Shared frame buffers need Windows.".into())
    }
}

/// Makes `slots` shared buffers of `bytes` each for export `id` and posts them to the page. Closes any earlier ones.
#[tauri::command]
pub async fn video_shared(id: String, bytes: u64, slots: u32, window: tauri::WebviewWindow, state: tauri::State<'_, Shared>) -> Result<(), String> {
    if bytes == 0 || bytes > 512 << 20 || !(1..=4).contains(&slots) {
        return Err("Bad frame buffer size.".into());
    }
    let old = state.inner.lock().unwrap().take();
    if let Some(old) = old {
        tokio::task::block_in_place(|| close(&window, old));
    }
    let bufs = make(&window, "frame", &id, bytes, slots).await?;
    *state.inner.lock().unwrap() = Some(Open { id, busy: Arc::new(RwLock::new(())), bufs });
    Ok(())
}

/// The page wrote a frame into `slot`: it goes to the encoder (returns once ffmpeg took it, like `video_frame`).
#[tauri::command]
pub async fn video_frame_slot(id: String, slot: usize, state: tauri::State<'_, Shared>, enc: tauri::State<'_, EncoderState>) -> Result<(), String> {
    let ((ptr, len), busy) = {
        let g = state.inner.lock().unwrap();
        let open = g.as_ref().filter(|o| o.id == id).ok_or("That video export is no longer running.")?;
        (open.bufs.get(slot).map(|b| (b.ptr, b.len)).ok_or("No such frame buffer.")?, open.busy.clone())
    };
    let enc = enc.inner().clone();
    tokio::task::block_in_place(|| {
        // the buffer stays mapped while this is held: closing it waits
        let _reading = busy.read().unwrap_or_else(|e| e.into_inner());
        if !state.inner.lock().unwrap().as_ref().is_some_and(|o| o.id == id) {
            return Err("That video export is no longer running.".to_string());
        }
        let data = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
        enc.add_frame(&id, data)
    })
}

/// Closes the shared buffers (the export ended).
#[tauri::command]
pub async fn video_shared_release(window: tauri::WebviewWindow, state: tauri::State<'_, Shared>) -> Result<(), String> {
    let old = state.inner.lock().unwrap().take();
    if let Some(old) = old {
        tokio::task::block_in_place(|| close(&window, old));
    }
    Ok(())
}
