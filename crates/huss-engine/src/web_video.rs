//! The video studio for the page: `engine.videoStudio(deadlock)` gives a `VideoStudio` bound to the same
//! renderer, so its preview and its exports are the engine's pixels. ui/video.js drives the export.
//!
//! ```js
//! const studio = engine.videoStudio(false);       // its own rig of the loaded model
//! studio.setClips(new Uint8Array(await invoke('load_animations', { modelId })));
//! studio.autoIdle();                              // the base idle the animation flows into
//! studio.setChosen(index, poseTime);              // the animation picked in Poses (-1: none)
//! engine.setSettings(JSON.stringify(settings));   // settings.video / model.smooth are read from here
//! studio.update();                                // after settings, clips or the pose changed
//! studio.setFrame(t);                             // preview at t seconds (pose + shot camera)
//! const n = studio.begin();                       // export: frame count
//! const rgba = await studio.renderFrame(i);       // RGBA8, straight alpha, bottom row first
//! studio.end();
//! studio.leave();                                 // back to the orbit camera (re-apply the picture pose)
//! ```
//! While the studio is on, it owns the skin matrices: the page puts its own picture pose back after `leave`.

use crate::cine::Cine;
use crate::video_render::{self, VideoRender};
use huss_core::model::Model;
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct VideoStudio {
    cine: Rc<RefCell<Cine>>,
    v: Rc<RefCell<VideoRender>>,
}

fn set(o: &js_sys::Object, k: &str, v: JsValue) {
    let _ = js_sys::Reflect::set(o, &k.into(), &v);
}

impl VideoStudio {
    pub(crate) fn new(cine: Rc<RefCell<Cine>>, model: &Model, deadlock: bool) -> VideoStudio {
        let mut v = VideoRender::new(model, deadlock);
        v.read_settings(&cine.borrow());
        VideoStudio { cine, v: Rc::new(RefCell::new(v)) }
    }
}

#[wasm_bindgen]
impl VideoStudio {
    /// The camera moves (shots.js SHOTS): `[{ name, hint, duration, fov, outro }]`.
    pub fn shots() -> JsValue {
        let a = js_sys::Array::new();
        for s in crate::pose::shots::SHOTS {
            let o = js_sys::Object::new();
            set(&o, "name", s.name.into());
            set(&o, "hint", s.hint.into());
            set(&o, "duration", s.duration.into());
            set(&o, "fov", s.fov.into());
            set(&o, "outro", s.outro.into());
            a.push(&o);
        }
        a.into()
    }

    /// Every animation of the model as `pack_clips` bytes (league `load_animations`, `deadlock_load_animations`).
    /// Returns the clip names in order.
    #[wasm_bindgen(js_name = setClips)]
    pub fn set_clips(&mut self, data: &[u8]) -> Result<Vec<String>, JsError> {
        let clips = huss_core::pack::unpack_clips(data).map_err(|e| JsError::new(&e))?;
        let names = clips.iter().map(|c| c.name.clone()).collect();
        self.v.borrow_mut().set_clips(clips);
        Ok(names)
    }

    /// The animation picked in the Poses panel by index into setClips (-1: the bind pose) and the Poses
    /// timeline time (used when "Play the animation" is off).
    #[wasm_bindgen(js_name = setChosen)]
    pub fn set_chosen(&mut self, index: i32, pose_time: f32) {
        self.v.borrow_mut().set_chosen((index >= 0).then_some(index as usize), pose_time);
    }

    /// The base idle by index (-1: none).
    #[wasm_bindgen(js_name = setIdle)]
    pub fn set_idle(&mut self, index: i32) {
        self.v.borrow_mut().set_idle((index >= 0).then_some(index as usize));
    }

    /// Picks the model's base idle as 1.2.7 did; returns its index or -1.
    #[wasm_bindgen(js_name = autoIdle)]
    pub fn auto_idle(&mut self) -> i32 {
        self.v.borrow_mut().auto_idle().map_or(-1, |i| i as i32)
    }

    /// Hidden parts are left out of "Smooth bends" (mirror Engine.setPartVisible).
    #[wasm_bindgen(js_name = setPartVisible)]
    pub fn set_part_visible(&mut self, part: usize, visible: bool) {
        self.v.borrow_mut().rig.set_part_visible(part, visible);
    }

    /// Re-reads settings.video from the engine and measures the character again (video.js changed / poseChanged).
    /// Returns `{ frames, fps, width, height, length, samples, format, shot, outro, subject: { height, anchor } }`.
    pub fn update(&mut self) -> JsValue {
        {
            let mut v = self.v.borrow_mut();
            v.read_settings(&self.cine.borrow());
            v.measure();
        }
        self.info()
    }

    pub fn info(&self) -> JsValue {
        let v = self.v.borrow();
        let o = js_sys::Object::new();
        let p = &v.opts;
        set(&o, "frames", p.frames().into());
        set(&o, "fps", p.fps.into());
        set(&o, "width", p.width.into());
        set(&o, "height", p.height.into());
        set(&o, "length", p.length.into());
        set(&o, "samples", p.quality.into());
        set(&o, "format", p.format.clone().into());
        set(&o, "shot", p.shot.clone().into());
        set(&o, "outro", p.shot().outro.into());
        set(&o, "motionBlur", p.motion_blur.into());
        if let Some(s) = &v.subject {
            let so = js_sys::Object::new();
            set(&so, "height", s.height.into());
            set(&so, "anchor", js_sys::Array::of3(&s.anchor.x.into(), &s.anchor.y.into(), &s.anchor.z.into()).into());
            set(&o, "subject", so.into());
        }
        o.into()
    }

    /// The preview at `t` seconds: poses the character and looks through the shot camera.
    #[wasm_bindgen(js_name = setFrame)]
    pub fn set_frame(&mut self, t: f64) {
        let mut v = self.v.borrow_mut();
        if v.subject.is_none() {
            v.read_settings(&self.cine.borrow());
            v.measure();
        }
        v.set_frame(&mut self.cine.borrow_mut(), t);
    }

    /// What the character does at `t`: `{ a: 'chosen'|'idle', ta, b?, tb?, w? }` or null (video.js animAt).
    #[wasm_bindgen(js_name = animAt)]
    pub fn anim_at(&self, t: f64) -> JsValue {
        use crate::pose::video::Which;
        let v = self.v.borrow();
        let Some(k) = v.anim.anim_at(t) else { return JsValue::NULL };
        let name = |w: Which| if w == Which::Chosen { "chosen" } else { "idle" };
        let o = js_sys::Object::new();
        set(&o, "a", name(k.a).into());
        set(&o, "ta", k.ta.into());
        if let Some((w, tb, weight)) = k.b {
            set(&o, "b", name(w).into());
            set(&o, "tb", tb.into());
            set(&o, "w", weight.into());
        }
        o.into()
    }

    /// Back to the orbit camera and plain skinning; the page re-applies its picture pose.
    pub fn leave(&mut self) {
        self.v.borrow_mut().leave(&mut self.cine.borrow_mut());
    }

    /// Starts an export at settings.video's size; returns the frame count.
    pub fn begin(&mut self) -> Result<u32, JsError> {
        self.v.borrow_mut().begin(&mut self.cine.borrow_mut()).map_err(|e| JsError::new(&e))
    }

    /// Renders frame `index`. Resolves with a Uint8Array: RGBA8, straight alpha, bottom row first.
    #[wasm_bindgen(js_name = renderFrame)]
    pub fn render_frame(&self, index: u32) -> js_sys::Promise {
        let (cine, v) = (self.cine.clone(), self.v.clone());
        wasm_bindgen_futures::future_to_promise(async move {
            let px = video_render::render_frame(&cine, &v, index).await.map_err(|e| JsValue::from(JsError::new(&e)))?;
            Ok(js_sys::Uint8Array::from(&px[..]).into())
        })
    }

    /// Ends an export (the preview comes back). Safe to call twice.
    pub fn end(&mut self) {
        self.v.borrow_mut().end(&mut self.cine.borrow_mut());
    }
}
