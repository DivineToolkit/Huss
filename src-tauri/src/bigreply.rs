//! Large replies (a packed model with its textures, a skin's clips) through a WebView2 shared buffer instead of the
//! invoke response. The response body crosses into the page at roughly 150 MB/s: a Deadlock hero with 2048 px
//! textures (50-150 MB) spent most of its open there. Written into shared memory, it is in the page at once.
//!
//! The reply is then 24 bytes, `HUSSHARE`, a u64 token and the u64 length; the bytes themselves arrive as a
//! 'sharedbufferreceived' event with `{ huss: 'reply', id: token }` (core.js `invokeBig` puts the two together).
//! Small replies, other systems and an old WebView2 get the ordinary response.

use std::sync::atomic::{AtomicU64, Ordering};

/// Below this the ordinary response is about as quick.
const MIN: usize = 4 << 20;

static NEXT: AtomicU64 = AtomicU64::new(1);

/// `bytes` for the page: in a shared buffer when the page asked for it (`shared`) and it is large, else as is.
pub async fn reply(window: &tauri::WebviewWindow, bytes: Vec<u8>, shared: bool) -> tauri::ipc::Response {
    if !shared || bytes.len() < MIN {
        return tauri::ipc::Response::new(bytes);
    }
    match post(window, &bytes).await {
        Ok(token) => {
            let mut m = b"HUSSHARE".to_vec();
            m.extend_from_slice(&token.to_le_bytes());
            m.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
            tauri::ipc::Response::new(m)
        }
        Err(_) => tauri::ipc::Response::new(bytes),
    }
}

/// A reply of `len` bytes that `fill` writes: straight into the shared buffer when the page asked for one (no copy
/// of the reply in between), else into an ordinary response. `fill` gets exactly `len` bytes; it may be called
/// twice (when posting the shared buffer fails it fills an ordinary response instead).
pub async fn reply_fill(window: &tauri::WebviewWindow, len: usize, shared: bool, fill: std::sync::Arc<dyn Fn(&mut [u8]) + Send + Sync>) -> tauri::ipc::Response {
    if shared && len >= MIN {
        if let Ok(token) = post_fill(window, len, fill.clone()).await {
            let mut m = b"HUSSHARE".to_vec();
            m.extend_from_slice(&token.to_le_bytes());
            m.extend_from_slice(&(len as u64).to_le_bytes());
            return tauri::ipc::Response::new(m);
        }
    }
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let mut v = vec![0u8; len];
        fill(&mut v);
        v
    })
    .await
    .unwrap_or_default();
    tauri::ipc::Response::new(bytes)
}

#[cfg(windows)]
async fn post_fill(window: &tauri::WebviewWindow, len: usize, fill: std::sync::Arc<dyn Fn(&mut [u8]) + Send + Sync>) -> Result<u64, String> {
    let (buf, ptr) = create(window, len).await?;
    // filled here, off the window's thread
    tauri::async_runtime::spawn_blocking(move || {
        let dst = unsafe { std::slice::from_raw_parts_mut(ptr as *mut u8, len) };
        fill(dst);
    })
    .await
    .map_err(|e| e.to_string())?;
    hand_over(window, buf).await
}

#[cfg(not(windows))]
async fn post_fill(_window: &tauri::WebviewWindow, _len: usize, _fill: std::sync::Arc<dyn Fn(&mut [u8]) + Send + Sync>) -> Result<u64, String> {
    Err("Shared buffers need Windows.".into())
}

#[cfg(windows)]
struct SendBuf(webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2SharedBuffer);
// the buffer is only touched on the window's thread (created and posted there); other threads only copy into its memory
#[cfg(windows)]
unsafe impl Send for SendBuf {}

#[cfg(windows)]
async fn post(window: &tauri::WebviewWindow, bytes: &[u8]) -> Result<u64, String> {
    let len = bytes.len();
    let (buf, ptr) = create(window, len).await?;
    // the bytes, copied here (off the window's thread)
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, len) };
    hand_over(window, buf).await
}

/// A shared buffer of `len` bytes, made on the window's thread, and where its memory is.
#[cfg(windows)]
async fn create(window: &tauri::WebviewWindow, len: usize) -> Result<(SendBuf, usize), String> {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use windows::core::Interface;
    let (tx, rx) = std::sync::mpsc::channel();
    window
        .with_webview(move |pv| {
            let made = (|| unsafe {
                let env: ICoreWebView2Environment12 = pv.environment().cast().map_err(|_| "WebView2 is too old for shared buffers".to_string())?;
                let buf = env.CreateSharedBuffer(len as u64).map_err(|e| e.to_string())?;
                let mut ptr: *mut u8 = std::ptr::null_mut();
                buf.Buffer(&mut ptr).map_err(|e| e.to_string())?;
                Ok((SendBuf(buf), ptr as usize))
            })();
            let _ = tx.send(made);
        })
        .map_err(|e| e.to_string())?;
    wait(rx).await
}

/// Hands the filled buffer to the page; its token.
#[cfg(windows)]
async fn hand_over(window: &tauri::WebviewWindow, buf: SendBuf) -> Result<u64, String> {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use windows::core::{HSTRING, Interface, PCWSTR};
    // handed to the page; the page's ArrayBuffer keeps the memory until it is released or collected
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    window
        .with_webview(move |pv| {
            let posted = (|| unsafe {
                let core = pv.controller().CoreWebView2().map_err(|e| e.to_string())?;
                let core17: ICoreWebView2_17 = core.cast().map_err(|_| "WebView2 is too old for shared buffers".to_string())?;
                let json = HSTRING::from(serde_json::json!({ "huss": "reply", "id": token }).to_string());
                core17.PostSharedBufferToScript(&buf.0, COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY, PCWSTR(json.as_ptr())).map_err(|e| e.to_string())?;
                // only this side's handle goes: the page's stays valid
                drop(buf);
                Ok(())
            })();
            let _ = tx.send(posted);
        })
        .map_err(|e| e.to_string())?;
    wait(rx).await?;
    Ok(token)
}

/// The window thread's answer (it runs the closure given to with_webview).
#[cfg(windows)]
async fn wait<T: Send + 'static>(rx: std::sync::mpsc::Receiver<Result<T, String>>) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || rx.recv_timeout(std::time::Duration::from_secs(10)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|_| "The window did not answer.".to_string())?
}

#[cfg(not(windows))]
async fn post(_window: &tauri::WebviewWindow, _bytes: &[u8]) -> Result<u64, String> {
    Err("Shared buffers need Windows.".into())
}
