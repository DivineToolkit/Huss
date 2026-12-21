//! Renders that wait on the GPU (stills, thumbnails, auto exposure), written once for the page
//! (WebGPU, awaited from JS) and for native tools (block_on). The renderer is only borrowed while
//! work is encoded, never across an await.

use crate::cine::{Cine, ThumbView, unpad};
use crate::readback::{read_buffer, work_done};
use std::cell::RefCell;

/// renderStill: RGBA8, straight alpha, top row first.
pub async fn render_still(
    c: &RefCell<Cine>,
    width: u32,
    height: u32,
    samples: u32,
    mut progress: impl FnMut(f32),
) -> Result<Vec<u8>, String> {
    c.borrow_mut().begin_still(width, height)?;
    let (device, queue) = {
        let b = c.borrow();
        (b.device.clone(), b.queue.clone())
    };
    let result = loop {
        let step = c.borrow_mut().still_batch(samples);
        match step {
            Some((buf, w, h)) => break read_buffer(&device, &buf).await.map(|d| unpad(&d, w, h)),
            None => {
                let (i, n) = {
                    let b = c.borrow();
                    (b.sample_index, b.still_cap(samples))
                };
                progress(i as f32 / n as f32);
                work_done(&device, &queue).await;
            }
        }
    };
    c.borrow_mut().end_still();
    result
}

/// renderThumb: a small transparent picture from the current (or another) camera.
pub async fn render_thumb(
    c: &RefCell<Cine>,
    width: u32,
    height: u32,
    samples: u32,
    view: Option<ThumbView>,
) -> Option<Vec<u8>> {
    let step = c.borrow_mut().thumb(width, height, samples, view);
    let (buf, w, h) = step?;
    let device = c.borrow().device.clone();
    read_buffer(&device, &buf)
        .await
        .ok()
        .map(|d| unpad(&d, w, h))
}

/// app.js autoExposure: while more than 2% of the character sits at full white in a quick
/// 128x160 render, the exposure comes down 0.25 EV (at most 1.5 EV). Returns the correction.
pub async fn auto_exposure(c: &RefCell<Cine>) -> f32 {
    {
        let mut b = c.borrow_mut();
        b.auto_ev = 0.0;
        b.apply_settings();
        // no tone curve (the "In game" look): the picture is the shaders' own, as the game shows it, and
        // the game keeps its whites white rather than darkening everything to save them
        if b.look.tone == 3 {
            b.invalidate();
            return 0.0;
        }
    }
    for _ in 0..6 {
        let Some(px) = render_thumb(c, 128, 160, 6, None).await else {
            break;
        };
        if Cine::clipped_share(&px) <= 0.02 {
            break;
        }
        let mut b = c.borrow_mut();
        b.auto_ev = (b.auto_ev - 0.25).max(-1.5);
        b.apply_settings();
    }
    let mut b = c.borrow_mut();
    b.apply_settings();
    b.invalidate();
    b.auto_ev
}
