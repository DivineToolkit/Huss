//! The video studio's JavaScript face (video.js), on the Engine itself: it poses the Engine's own rig
//! (web_pose.rs, so the pose sliders and joint tweaks stay on), looks through the shot camera and renders
//! export frames. ui/video.js drives it.
//!
//! ```js
//! engine.videoEnter(game === 'deadlock');  // the clip and time on the Poses timeline are the animation; finds the idle
//! engine.setSettings(json);                // settings.video / model.smooth are read from here
//! engine.videoUpdate();                    // after settings or the pose changed: measure again → info
//! engine.videoSetFrame(t);                 // preview at t seconds (pose + shot camera)
//! const n = engine.videoBegin();           // export: frame count
//! const rgba = await engine.videoRenderFrame(i);   // RGBA8, straight alpha, bottom row first
//! await engine.videoRenderFrameInto(i, sharedBytes); // the same, written into a given (shared) buffer
//! engine.videoEnd();
//! engine.videoLeave();                     // orbit camera and the Poses pose back
//! ```

use crate::pose::video::Which;
use crate::video_render::{self, VideoRender};
use crate::web::Engine;
use std::cell::RefCell;
use wasm_bindgen::prelude::*;

thread_local! {
    /// The studio of the (one) engine in the page; None outside Video mode.
    static STUDIO: RefCell<Option<Studio>> = const { RefCell::new(None) };
}

struct Studio {
    v: VideoRender,
    /// The Poses timeline's clip and time when the studio opened (put back on leave).
    clip: Option<usize>,
    pose_time: f32,
    idle: Option<usize>,
}

fn set(o: &js_sys::Object, k: &str, v: JsValue) {
    let _ = js_sys::Reflect::set(o, &k.into(), &v);
}

fn with<R>(f: impl FnOnce(&mut Studio) -> R) -> Result<R, JsError> {
    STUDIO.with(|s| s.borrow_mut().as_mut().map(f)).ok_or_else(|| JsError::new("The video studio is not open."))
}

fn info(st: &Studio) -> JsValue {
    let o = js_sys::Object::new();
    let p = &st.v.opts;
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
    set(&o, "idle", st.idle.map_or(-1, |i| i as i32).into());
    set(&o, "clip", st.clip.map_or(-1, |i| i as i32).into());
    if let Some(s) = &st.v.subject {
        set(&o, "subjectHeight", s.height.into());
    }
    o.into()
}

impl Engine {
    /// Hands the chosen clip and the idle to the studio and measures (video.js measure).
    fn video_measure(&mut self, st: &mut Studio) {
        let chosen = st.clip.and_then(|i| self.pose.clips.get(i).cloned());
        let idle = st.idle.and_then(|i| self.pose.clips.get(i).cloned());
        // the idle being the chosen clip itself matters to animAt: same Arc
        let idle = if st.idle.is_some() && st.idle == st.clip { chosen.clone() } else { idle };
        st.v.set_clips(chosen, idle, st.pose_time);
        st.v.read_settings(&self.cine.borrow());
        if let Some(rig) = self.pose.rig.as_mut() {
            st.v.measure(rig);
        }
    }

    fn video_pose(&mut self, st: &Studio, t: f64) {
        // the map's moving pieces keep time with the shot, in the preview and in the export (video.js poseAt)
        self.cine.borrow_mut().backdrop.set_time(t);
        if let Some(rig) = self.pose.rig.as_mut() {
            st.v.pose(rig, t);
        }
        crate::web_pose::push(self);
    }
}

#[wasm_bindgen]
impl Engine {
    /// The camera moves (shots.js SHOTS): `[{ name, hint, duration, fov, outro }]`.
    #[wasm_bindgen(js_name = videoShots)]
    pub fn video_shots() -> JsValue {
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

    /// Opens the studio (video.js enter): the Poses clip and time become the animation, the base idle is found
    /// among the clips (1.2.7's rules), the character is measured and the preview goes to 0 s. → info
    #[wasm_bindgen(js_name = videoEnter)]
    pub fn video_enter(&mut self, deadlock: bool) -> Result<JsValue, JsError> {
        if self.pose.rig.is_none() {
            return Err(JsError::new("No model is loaded."));
        }
        let mut st = Studio {
            v: VideoRender::new(deadlock),
            clip: self.pose.clip_index,
            pose_time: self.pose.rig.as_ref().map_or(0.0, |r| r.time),
            idle: video_render::auto_idle(&self.pose.clips, deadlock),
        };
        self.video_measure(&mut st);
        self.video_pose(&st, 0.0);
        st.v.apply_camera(&mut self.cine.borrow_mut(), 0.0);
        let out = info(&st);
        STUDIO.with(|s| *s.borrow_mut() = Some(st));
        Ok(out)
    }

    /// Whether the studio is open.
    #[wasm_bindgen(js_name = videoOn)]
    pub fn video_on(&self) -> bool {
        STUDIO.with(|s| s.borrow().is_some())
    }

    /// After settings.video or the pose changed (video.js changed / poseChanged): `clip` / `poseTime` are the
    /// Poses timeline's (omit to keep), then the character is measured again. → info
    #[wasm_bindgen(js_name = videoUpdate)]
    pub fn video_update(&mut self, clip: Option<i32>, pose_time: Option<f32>) -> Result<JsValue, JsError> {
        let mut st = STUDIO.with(|s| s.borrow_mut().take()).ok_or_else(|| JsError::new("The video studio is not open."))?;
        if let Some(c) = clip {
            st.clip = (c >= 0 && (c as usize) < self.pose.clips.len()).then_some(c as usize);
        }
        if let Some(t) = pose_time {
            st.pose_time = t;
        }
        self.video_measure(&mut st);
        let out = info(&st);
        STUDIO.with(|s| *s.borrow_mut() = Some(st));
        Ok(out)
    }

    /// The base idle by clip index (-1: none). → info
    #[wasm_bindgen(js_name = videoSetIdle)]
    pub fn video_set_idle(&mut self, index: i32) -> Result<JsValue, JsError> {
        with(|st| st.idle = (index >= 0).then_some(index as usize))?;
        self.video_update(None, None)
    }

    #[wasm_bindgen(js_name = videoInfo)]
    pub fn video_info(&self) -> Result<JsValue, JsError> {
        with(|st| info(st))
    }

    /// The preview at `t` seconds (video.js setFrame): pose and shot camera.
    #[wasm_bindgen(js_name = videoSetFrame)]
    pub fn video_set_frame(&mut self, t: f64) -> Result<(), JsError> {
        let st = STUDIO.with(|s| s.borrow_mut().take()).ok_or_else(|| JsError::new("The video studio is not open."))?;
        let t = t.clamp(0.0, st.v.opts.length);
        self.video_pose(&st, t);
        st.v.apply_camera(&mut self.cine.borrow_mut(), t);
        STUDIO.with(|s| *s.borrow_mut() = Some(st));
        Ok(())
    }

    /// What the character does at `t`: `{ a: 'chosen'|'idle', ta, b?, tb?, w? }` or null (video.js animAt).
    #[wasm_bindgen(js_name = videoAnimAt)]
    pub fn video_anim_at(&self, t: f64) -> Result<JsValue, JsError> {
        with(|st| {
            let Some(k) = st.v.anim.anim_at(t) else { return JsValue::NULL };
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
        })
    }

    /// Closes the studio (video.js leave): the orbit camera, and the Poses clip and time as they were.
    #[wasm_bindgen(js_name = videoLeave)]
    pub fn video_leave(&mut self) {
        let Some(mut st) = STUDIO.with(|s| s.borrow_mut().take()) else { return };
        st.v.end(&mut self.cine.borrow_mut());
        st.v.leave(&mut self.cine.borrow_mut());
        if let Some(r) = self.pose.rig.as_mut() {
            r.sway_time = None;
            r.time = st.pose_time;
            r.apply_pose();
        }
        crate::web_pose::push(self);
    }

    /// Starts an export at settings.video's size (a transparent MOV leaves the map out). → frame count
    #[wasm_bindgen(js_name = videoBegin)]
    pub fn video_begin(&mut self) -> Result<u32, JsError> {
        let mut st = STUDIO.with(|s| s.borrow_mut().take()).ok_or_else(|| JsError::new("The video studio is not open."))?;
        self.video_measure(&mut st);
        let r = match self.pose.rig.as_mut() {
            Some(rig) => st.v.begin(&mut self.cine.borrow_mut(), rig),
            None => Err("No model is loaded.".into()),
        };
        STUDIO.with(|s| *s.borrow_mut() = Some(st));
        r.map_err(|e| JsError::new(&e))
    }

    /// Renders frame `index` (pose, camera, samples over the shutter). Resolves with a Uint8Array: RGBA8,
    /// straight alpha, bottom row first, ready for `video_frame`.
    #[wasm_bindgen(js_name = videoRenderFrame)]
    pub fn video_render_frame(&mut self, index: u32) -> Result<js_sys::Promise, JsError> {
        let st = STUDIO.with(|s| s.borrow_mut().take()).ok_or_else(|| JsError::new("The video studio is not open."))?;
        self.video_pose(&st, st.v.frame_time(index));
        let (buf, w, h) = st.v.encode_frame(&mut self.cine.borrow_mut(), index);
        STUDIO.with(|s| *s.borrow_mut() = Some(st));
        let device = self.cine.borrow().device.clone();
        Ok(wasm_bindgen_futures::future_to_promise(async move {
            let px = video_render::read_frame(&device, &buf, w, h).await.map_err(|e| JsValue::from(JsError::new(&e)))?;
            Ok(js_sys::Uint8Array::from(&px[..]).into())
        }))
    }

    /// videoRenderFrame written into `target` (e.g. a shared frame buffer of at least width x height x 4 bytes)
    /// instead of a new array: resolves with the byte count once it is there.
    #[wasm_bindgen(js_name = videoRenderFrameInto)]
    pub fn video_render_frame_into(&mut self, index: u32, target: js_sys::Uint8Array) -> Result<js_sys::Promise, JsError> {
        let (ow, oh) = with(|st| (st.v.opts.width, st.v.opts.height))?;
        if target.length() < ow * oh * 4 {
            return Err(JsError::new("The frame buffer is too small."));
        }
        let st = STUDIO.with(|s| s.borrow_mut().take()).ok_or_else(|| JsError::new("The video studio is not open."))?;
        self.video_pose(&st, st.v.frame_time(index));
        let (buf, w, h) = st.v.encode_frame(&mut self.cine.borrow_mut(), index);
        STUDIO.with(|s| *s.borrow_mut() = Some(st));
        let device = self.cine.borrow().device.clone();
        Ok(wasm_bindgen_futures::future_to_promise(async move {
            let px = video_render::read_frame(&device, &buf, w, h).await.map_err(|e| JsValue::from(JsError::new(&e)))?;
            let n = px.len() as u32;
            if n > target.length() {
                return Err(JsError::new("The frame buffer is too small.").into());
            }
            target.subarray(0, n).copy_from(&px);
            Ok(n.into())
        }))
    }

    /// One frame of a camera move's tile (video.js renderMovePreviews): the character at `t` seconds of move `shot`
    /// (posed as the studio animates it, at most the studio's length), through that move's camera at
    /// `width` x `height`, without the map and sharp. The pose goes back to `back` seconds of the studio's own
    /// move. Resolves with `{ width, height, pixels }` (top row first), or null while an export runs.
    #[wasm_bindgen(js_name = videoRenderMove)]
    pub fn video_render_move(&mut self, shot: &str, t: f64, back: f64, width: u32, height: u32, samples: u32) -> Result<js_sys::Promise, JsError> {
        let shot = crate::pose::shots::shot(shot).ok_or_else(|| JsError::new(&format!("No camera move called {shot}.")))?;
        let st = STUDIO.with(|s| s.borrow_mut().take()).ok_or_else(|| JsError::new("The video studio is not open."))?;
        let step = (|| {
            let subject = st.v.subject.clone()?;
            let o = &st.v.opts;
            let opt = crate::pose::shots::ShotOptions { side: o.side, zoom: o.zoom, lift: o.lift, reveal: o.reveal, aspect: width as f64 / height.max(1) as f64, blur: o.blur };
            self.video_pose(&st, t.min(o.length));
            let cam = crate::pose::shots::camera_at(shot, t, shot.duration, &subject, &opt);
            let mut c = self.cine.borrow_mut();
            let center = c.subject.center;
            let view = crate::cine::ThumbView { position: cam.position.as_vec3(), target: cam.target.as_vec3(), fov_deg: cam.fov as f32, center: Some(center) };
            c.thumb(width, height, samples.max(1), Some(view))
        })();
        let back = back.clamp(0.0, st.v.opts.length);
        self.video_pose(&st, back);
        st.v.apply_camera(&mut self.cine.borrow_mut(), back);
        STUDIO.with(|s| *s.borrow_mut() = Some(st));
        let device = self.cine.borrow().device.clone();
        Ok(wasm_bindgen_futures::future_to_promise(async move {
            let Some((buf, w, h)) = step else { return Ok(JsValue::NULL) };
            let d = crate::readback::read_buffer(&device, &buf).await.map_err(|e| JsValue::from(JsError::new(&e)))?;
            let px = crate::cine::unpad(&d, w, h);
            let o = js_sys::Object::new();
            set(&o, "width", w.into());
            set(&o, "height", h.into());
            set(&o, "pixels", js_sys::Uint8Array::from(&px[..]).into());
            Ok(o.into())
        }))
    }

    /// Ends an export (the preview comes back). Safe to call twice.
    #[wasm_bindgen(js_name = videoEnd)]
    pub fn video_end(&mut self) {
        STUDIO.with(|s| {
            if let Some(st) = s.borrow_mut().as_mut() {
                st.v.end(&mut self.cine.borrow_mut());
            }
        });
    }
}
