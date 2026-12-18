//! Waiting on the GPU without blocking the page: buffer read-back and "work done" as futures.
//! On WebGPU the callbacks come from the browser's event loop; natively the device is polled.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

type Slot<T> = Arc<Mutex<(Option<T>, Option<Waker>)>>;

struct Wait<T>(Slot<T>);

impl<T> Future for Wait<T> {
    type Output = T;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        let mut s = self.0.lock().unwrap();
        match s.0.take() {
            Some(v) => Poll::Ready(v),
            None => {
                s.1 = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

fn slot<T>() -> (Slot<T>, impl Fn(T) + Send + Sync + 'static)
where
    T: Send + 'static,
{
    let s: Slot<T> = Arc::new(Mutex::new((None, None)));
    let s2 = s.clone();
    (s, move |v: T| {
        let mut g = s2.lock().unwrap();
        g.0 = Some(v);
        if let Some(w) = g.1.take() {
            w.wake();
        }
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn pump(device: &wgpu::Device) {
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });
}
#[cfg(target_arch = "wasm32")]
fn pump(_: &wgpu::Device) {}

/// The bytes of a MAP_READ buffer once the GPU has written it.
pub async fn read_buffer(device: &wgpu::Device, buf: &wgpu::Buffer) -> Result<Vec<u8>, String> {
    let (s, done) = slot::<Result<(), String>>();
    buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        done(r.map_err(|e| e.to_string()))
    });
    pump(device);
    Wait(s).await?;
    let data = buf
        .slice(..)
        .get_mapped_range()
        .map_err(|e| format!("{e:?}"))?
        .to_vec();
    buf.unmap();
    Ok(data)
}

/// Like read_buffer, but hands the mapped bytes to `f` instead of copying them out first (one copy less for big
/// read-backs such as video frames).
pub async fn read_mapped<T>(device: &wgpu::Device, buf: &wgpu::Buffer, f: impl FnOnce(&[u8]) -> T) -> Result<T, String> {
    let (s, done) = slot::<Result<(), String>>();
    buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        done(r.map_err(|e| e.to_string()))
    });
    pump(device);
    Wait(s).await?;
    let out = {
        let view = buf.slice(..).get_mapped_range().map_err(|e| format!("{e:?}"))?;
        f(&view)
    };
    buf.unmap();
    Ok(out)
}

/// Resolves when everything submitted so far has run (lets the page breathe between batches).
pub async fn work_done(device: &wgpu::Device, queue: &wgpu::Queue) {
    let (s, done) = slot::<()>();
    queue.on_submitted_work_done(move || done(()));
    pump(device);
    Wait(s).await
}

/// Runs a future to completion on this thread (native tools and tests: the device is polled
/// inside the futures, so they finish without an event loop).
#[cfg(not(target_arch = "wasm32"))]
pub fn block_on<F: Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}
