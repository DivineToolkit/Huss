//! The JavaScript face of the engine, used by the page.
//!
//! The picture renderer (`Cine`) is shared with the promises that render stills, so it lives in an
//! `Rc<RefCell<..>>` and is only borrowed while work is encoded.

use crate::cine::{Cine, Landmarks, encode_png, trim};
use crate::gpu::Gpu;
use crate::scene::AlphaMode;
use glam::{Mat4, Vec3};
use huss_core::model::Model;
use huss_core::settings::{self, Settings};
use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
}

/// The room reflections lit models use, as `Engine.setEnvData` takes them. Pure CPU work (about a second), so a
/// Web Worker can make it while the page stays responsive.
#[wasm_bindgen(js_name = envData)]
pub fn env_data() -> Vec<u8> {
    crate::scene::env_data(&crate::envmap::build())
}

#[wasm_bindgen]
pub struct Engine {
    pub(crate) gpu: Gpu,
    pub(crate) cine: Rc<RefCell<Cine>>,
    pub(crate) model: Option<Model>,
    /// The full settings object (1.2.7 shape), as last given to setSettings.
    pub(crate) settings: Value,
    /// The rig and its clips (web_pose.rs: the pose API lives in its own impl block there).
    pub(crate) pose: crate::web_pose::PoseState,
}

fn set(o: &js_sys::Object, k: &str, v: JsValue) {
    let _ = js_sys::Reflect::set(o, &k.into(), &v);
}

fn parse(json: &str) -> Result<Value, JsError> {
    serde_json::from_str(json).map_err(|e| JsError::new(&format!("settings JSON: {e}")))
}

fn picture(px: Vec<u8>, w: u32, h: u32) -> JsValue {
    let o = js_sys::Object::new();
    set(&o, "width", w.into());
    set(&o, "height", h.into());
    set(&o, "pixels", js_sys::Uint8Array::from(&px[..]).into());
    o.into()
}

#[wasm_bindgen]
impl Engine {
    /// Starts WebGPU on `canvas`. Rejects with a readable message if WebGPU is missing.
    pub async fn create(canvas: HtmlCanvasElement) -> Result<Engine, JsError> {
        let (w, h) = (canvas.width(), canvas.height());
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::BROWSER_WEBGPU,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas))
            .map_err(|e| JsError::new(&format!("WebGPU surface: {e}")))?;
        let gpu = Gpu::new(instance, surface, w, h)
            .await
            .map_err(|e| JsError::new(&e))?;
        let mut cine = Cine::new(gpu.device.clone(), gpu.queue.clone(), gpu.caps);
        cine.set_size(w, h);
        let settings = settings::defaults();
        cine.set_settings(Settings::from_value(&settings));
        Ok(Engine {
            gpu,
            cine: Rc::new(RefCell::new(cine)),
            model: None,
            settings,
            pose: Default::default(),
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.gpu.resize(width, height);
        self.cine.borrow_mut().set_size(width, height);
    }

    /// Call every animation frame. Draws a few more samples while the picture converges and
    /// returns true when it drew. `interacting`: the pointer is down; `moving`: the camera is
    /// still gliding (cine.js frame).
    pub fn render(&mut self, interacting: bool, moving: bool) -> Result<bool, JsError> {
        if !self.cine.borrow().wants_frame(moving) {
            return Ok(false);
        }
        let Some(frame) = self.gpu.frame().map_err(|e| JsError::new(&e))? else {
            return Ok(false);
        };
        let view = frame.texture.create_view(&Default::default());
        let drew = self
            .cine
            .borrow_mut()
            .frame(&view, self.gpu.config.format, interacting, moving);
        self.gpu.queue.present(frame);
        Ok(drew)
    }

    /// Repaints the finished picture without new samples (after the canvas was cleared).
    pub fn redisplay(&mut self) -> Result<(), JsError> {
        if !self.cine.borrow().has_picture() {
            return Ok(());
        }
        let Some(frame) = self.gpu.frame().map_err(|e| JsError::new(&e))? else {
            return Ok(());
        };
        let view = frame.texture.create_view(&Default::default());
        self.cine
            .borrow_mut()
            .redisplay(&view, self.gpu.config.format);
        self.gpu.queue.present(frame);
        Ok(())
    }

    /// Restart the preview's sampling (anything changed that the engine can't see).
    pub fn invalidate(&mut self) {
        self.cine.borrow_mut().invalidate();
    }

    /// Feed the last frame's time (ms) so the preview takes more samples per frame when it can.
    #[wasm_bindgen(js_name = tuneBatch)]
    pub fn tune_batch(&mut self, frame_ms: f32) {
        self.cine.borrow_mut().tune_batch(frame_ms);
    }

    /// 0..1 of the preview's target sample count.
    pub fn progress(&self) -> f32 {
        self.cine.borrow().progress()
    }

    /// `{ samples, target }`
    pub fn samples(&self) -> JsValue {
        let c = self.cine.borrow();
        let o = js_sys::Object::new();
        set(&o, "samples", c.sample_index.into());
        set(&o, "target", c.target_samples.into());
        o.into()
    }

    // ------------------------------------------------------------ model and pose

    /// Takes a packed model from the backend's `load_model`. Returns `{ name, vertices, triangles, bones, parts: [{ name, visible, effect }] }`.
    /// Room reflections from `envData()` (made in a worker, or kept from an earlier run). False when they were
    /// already built or the bytes are not the right size.
    #[wasm_bindgen(js_name = setEnvData)]
    pub fn set_env_data(&mut self, data: &[u8]) -> bool {
        self.cine.borrow_mut().set_env_data(data)
    }

    /// Builds the `step`th usual pipeline ahead of time (call with 0, 1, 2... while idle, until it returns false).
    pub fn prewarm(&mut self, step: usize) -> bool {
        self.cine.borrow_mut().prewarm(step)
    }

    #[wasm_bindgen(js_name = setModel)]
    pub fn set_model(&mut self, data: &[u8]) -> Result<JsValue, JsError> {
        let m = huss_core::pack::unpack(data).map_err(|e| JsError::new(&e))?;
        self.cine.borrow_mut().set_model(&m);
        let o = js_sys::Object::new();
        set(&o, "name", m.name.clone().into());
        set(&o, "vertices", (m.positions.len() as u32).into());
        set(&o, "triangles", ((m.indices.len() / 3) as u32).into());
        set(&o, "bones", (m.bones.len() as u32).into());
        let parts = js_sys::Array::new();
        for p in &m.parts {
            let po = js_sys::Object::new();
            set(&po, "name", p.name.clone().into());
            set(&po, "visible", p.visible.into());
            set(&po, "effect", p.is_effect.into());
            parts.push(&po);
        }
        set(&o, "parts", parts.into());
        crate::web_pose::model_loaded(self, &m);
        self.model = Some(m);
        Ok(o.into())
    }

    /// The pose: one column-major 4x4 per bone (boneWorld * inverseBind), 16 floats each.
    #[wasm_bindgen(js_name = setSkinMatrices)]
    pub fn set_skin_matrices(&mut self, mats: &[f32]) {
        let m: Vec<Mat4> = mats.chunks_exact(16).map(Mat4::from_cols_slice).collect();
        self.cine.borrow_mut().set_skin_matrices(&m);
    }

    /// Already-skinned positions and normals (xyz per vertex), e.g. the delta-mush smoothed mesh.
    /// Drawn instead of GPU skinning until clearDeformed.
    #[wasm_bindgen(js_name = setDeformed)]
    pub fn set_deformed(&mut self, positions: &[f32], normals: &[f32]) {
        let p: &[[f32; 3]] = bytemuck::cast_slice(&positions[..positions.len() / 3 * 3]);
        let n: &[[f32; 3]] = bytemuck::cast_slice(&normals[..normals.len() / 3 * 3]);
        self.cine.borrow_mut().set_deformed(Some((p, n)));
    }

    #[wasm_bindgen(js_name = clearDeformed)]
    pub fn clear_deformed(&mut self) {
        self.cine.borrow_mut().set_deformed(None);
    }

    /// The point the "face" focus keeps sharp (the head joint), world space.
    #[wasm_bindgen(js_name = setFocusPoint)]
    pub fn set_focus_point(&mut self, x: f32, y: f32, z: f32) {
        let mut c = self.cine.borrow_mut();
        c.focus_point = Some(Vec3::new(x, y, z));
        c.invalidate();
    }

    #[wasm_bindgen(js_name = clearFocusPoint)]
    pub fn clear_focus_point(&mut self) {
        let mut c = self.cine.borrow_mut();
        c.focus_point = None;
        c.invalidate();
    }

    /// Body landmarks for the framings: `{ top, headTop, chin, chest, pelvis, knee, feet, height,
    /// center: [x,y,z], head: [x,y,z] }`, or null to guess them from the model's box.
    #[wasm_bindgen(js_name = setLandmarks)]
    pub fn set_landmarks(&mut self, l: JsValue) {
        let get = |k: &str| {
            js_sys::Reflect::get(&l, &k.into())
                .ok()
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as f32
        };
        let vec = |k: &str| {
            let a = js_sys::Reflect::get(&l, &k.into())
                .ok()
                .map(|v| js_sys::Array::from(&v))
                .unwrap_or_default();
            Vec3::new(
                a.get(0).as_f64().unwrap_or(0.0) as f32,
                a.get(1).as_f64().unwrap_or(0.0) as f32,
                a.get(2).as_f64().unwrap_or(0.0) as f32,
            )
        };
        let lm = (!l.is_null() && !l.is_undefined()).then(|| Landmarks {
            top: get("top"),
            head_top: get("headTop"),
            chin: get("chin"),
            chest: get("chest"),
            pelvis: get("pelvis"),
            knee: get("knee"),
            feet: get("feet"),
            height: get("height"),
            center: vec("center"),
            head: vec("head"),
        });
        self.cine.borrow_mut().set_landmarks(lm);
    }

    #[wasm_bindgen(js_name = setPartVisible)]
    pub fn set_part_visible(&mut self, part: usize, visible: bool) {
        self.set_part_shown(part, visible);
    }

    /// `mode`: "opaque", "blend" or "cutout" (with `cutoff`, default 0.3).
    #[wasm_bindgen(js_name = setPartAlpha)]
    pub fn set_part_alpha(&mut self, part: usize, mode: &str, cutoff: Option<f32>) {
        let m = match mode {
            "blend" => AlphaMode::Blend,
            "cutout" => AlphaMode::Cutout(cutoff.unwrap_or(0.3)),
            _ => AlphaMode::Opaque,
        };
        self.cine.borrow_mut().set_part_alpha(part, m);
    }

    /// How part `part` draws its alpha now: `{ mode: "opaque" | "cutout" | "blend", cutoff }` (cutoff only for
    /// cutout), or null when there is no such part.
    #[wasm_bindgen(js_name = partAlpha)]
    pub fn part_alpha(&self, part: usize) -> JsValue {
        let Some(m) = self.cine.borrow().part_alpha(part) else { return JsValue::NULL };
        let o = js_sys::Object::new();
        let (mode, cutoff) = match m {
            AlphaMode::Opaque => ("opaque", None),
            AlphaMode::Cutout(c) => ("cutout", Some(c)),
            AlphaMode::Blend => ("blend", None),
        };
        set(&o, "mode", mode.into());
        if let Some(c) = cutoff {
            set(&o, "cutoff", c.into());
        }
        o.into()
    }

    /// Shorthand for settings.model.doubleSided.
    #[wasm_bindgen(js_name = setDoubleSided)]
    pub fn set_double_sided(&mut self, on: bool) {
        settings::merge(
            &mut self.settings,
            &serde_json::json!({ "model": { "doubleSided": on } }),
        );
        self.cine
            .borrow_mut()
            .set_settings(Settings::from_value(&self.settings));
    }

    // ------------------------------------------------------------ settings

    /// The whole settings object as JSON (1.2.7's shape). Missing keys keep their defaults,
    /// unknown ones are dropped, mistyped ones are ignored (settings.js load).
    #[wasm_bindgen(js_name = setSettings)]
    pub fn set_settings(&mut self, json: &str) -> Result<(), JsError> {
        let v = parse(json)?;
        self.settings = settings::load(Some(&v));
        self.cine
            .borrow_mut()
            .set_settings(Settings::from_value(&self.settings));
        Ok(())
    }

    /// The current settings as JSON.
    #[wasm_bindgen(js_name = getSettings)]
    pub fn get_settings(&self) -> String {
        self.settings.to_string()
    }

    /// Applies one of LOOKS by name to the current settings and returns the new settings JSON.
    #[wasm_bindgen(js_name = applyLook)]
    pub fn apply_look(&mut self, name: &str) -> String {
        settings::apply_look(&mut self.settings, name);
        self.cine
            .borrow_mut()
            .set_settings(Settings::from_value(&self.settings));
        self.settings.to_string()
    }

    /// The look whose values the current settings carry, if any.
    #[wasm_bindgen(js_name = currentLook)]
    pub fn current_look(&self) -> Option<String> {
        settings::looks()
            .keys()
            .find(|k| settings::is_look(&self.settings, k))
            .cloned()
    }

    /// The per-skin exposure correction in EV (auto exposure), added to the grade's exposure.
    #[wasm_bindgen(js_name = setAutoExposure)]
    pub fn set_auto_exposure(&mut self, ev: f32) {
        let mut c = self.cine.borrow_mut();
        c.auto_ev = ev;
        c.apply_settings();
        c.invalidate();
    }

    /// app.js autoExposure: brings exposure down until the character stops clipping. Resolves with the EV.
    #[wasm_bindgen(js_name = autoExposure)]
    pub fn auto_exposure(&self) -> js_sys::Promise {
        let cine = self.cine.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            Ok(crate::jobs::auto_exposure(&cine).await.into())
        })
    }

    /// `{ defaults, looks, lighting, highlights, effects, angles }` from 1.2.7's settings.js.
    #[wasm_bindgen(js_name = settingsTables)]
    pub fn settings_tables() -> String {
        settings::all_tables().to_string()
    }

    #[wasm_bindgen(js_name = settingsDefaults)]
    pub fn settings_defaults() -> String {
        settings::defaults().to_string()
    }

    // ------------------------------------------------------------ camera

    /// Drag on the view: dx, dy in fractions of the view height.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        let mut c = self.cine.borrow_mut();
        c.orbit
            .rotate(dx * std::f32::consts::PI, dy * std::f32::consts::PI);
        c.invalidate();
    }

    pub fn pan(&mut self, dx: f32, dy: f32) {
        let mut c = self.cine.borrow_mut();
        c.orbit.pan(dx, dy);
        c.invalidate();
    }

    pub fn zoom(&mut self, factor: f32) {
        let mut c = self.cine.borrow_mut();
        c.orbit.zoom(factor);
        c.invalidate();
    }

    #[wasm_bindgen(js_name = resetCamera)]
    pub fn reset_camera(&mut self) {
        self.cine.borrow_mut().frame_default();
    }

    /// "Full body", "Thumbnail", "Waist up", "Bust" or "Close-up" (app.js frameShot).
    #[wasm_bindgen(js_name = frameShot)]
    pub fn frame_shot(&mut self, kind: &str, reset_angle: bool) {
        self.cine.borrow_mut().frame_shot(kind, reset_angle);
    }

    /// One of settings ANGLES by name ("Front", "3/4 left", ...), at the same distance.
    #[wasm_bindgen(js_name = setAngle)]
    pub fn set_angle(&mut self, name: &str) -> bool {
        let Some(a) = settings::angles().get(name).and_then(|v| v.as_array()) else {
            return false;
        };
        let f = |i: usize| a.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        self.cine.borrow_mut().set_angle(f(0), f(1));
        true
    }

    /// Puts the camera at `eye` looking at `target`.
    #[wasm_bindgen(js_name = setCamera)]
    pub fn set_camera(&mut self, ex: f32, ey: f32, ez: f32, tx: f32, ty: f32, tz: f32) {
        self.cine
            .borrow_mut()
            .set_camera(Vec3::new(ex, ey, ez), Vec3::new(tx, ty, tz));
    }

    /// `{ eye: [x,y,z], target: [x,y,z], fov }`
    pub fn camera(&self) -> JsValue {
        let c = self.cine.borrow();
        let o = js_sys::Object::new();
        let arr = |v: Vec3| js_sys::Array::of3(&v.x.into(), &v.y.into(), &v.z.into());
        set(&o, "eye", arr(c.orbit.eye()).into());
        set(&o, "target", arr(c.orbit.target).into());
        set(&o, "fov", c.orbit.fov_y().to_degrees().into());
        o.into()
    }

    // ------------------------------------------------------------ pictures

    /// Renders the finished picture at any size. Resolves with `{ width, height, pixels }`
    /// (RGBA8, straight alpha, top row first). `onProgress(0..1)` is called between batches;
    /// `trim` crops to the visible pixels.
    #[wasm_bindgen(js_name = renderStill)]
    pub fn render_still(
        &self,
        width: u32,
        height: u32,
        samples: u32,
        on_progress: Option<js_sys::Function>,
        trim_edges: bool,
    ) -> js_sys::Promise {
        let cine = self.cine.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let progress = |p: f32| {
                if let Some(f) = &on_progress {
                    let _ = f.call1(&JsValue::NULL, &p.into());
                }
            };
            let px = crate::jobs::render_still(&cine, width, height, samples, progress)
                .await
                .map_err(|e| JsValue::from(JsError::new(&e)))?;
            Ok(if trim_edges {
                let (t, w, h) = trim(&px, width, height);
                picture(t, w, h)
            } else {
                picture(px, width, height)
            })
        })
    }

    /// A small transparent picture from the current camera (preset tiles). Resolves with
    /// `{ width, height, pixels }`, or null while a still is rendering.
    #[wasm_bindgen(js_name = renderThumb)]
    pub fn render_thumb(&self, width: u32, height: u32, samples: u32) -> js_sys::Promise {
        let cine = self.cine.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            Ok(
                match crate::jobs::render_thumb(&cine, width, height, samples, None).await {
                    Some(px) => picture(px, width, height),
                    None => JsValue::NULL,
                },
            )
        })
    }

    /// PNG bytes for RGBA8 pixels.
    #[wasm_bindgen(js_name = encodePng)]
    pub fn encode_png(
        pixels: &[u8],
        width: u32,
        height: u32,
    ) -> Result<js_sys::Uint8Array, JsError> {
        let png = encode_png(pixels, width, height).map_err(|e| JsError::new(&e))?;
        Ok(js_sys::Uint8Array::from(&png[..]))
    }

    /// `{ adapter, float32Blendable, float32Filterable, bc, maxSize }`
    pub fn info(&self) -> JsValue {
        let o = js_sys::Object::new();
        set(&o, "adapter", self.gpu.adapter_name.clone().into());
        set(
            &o,
            "float32Blendable",
            self.gpu.caps.float32_blendable.into(),
        );
        set(
            &o,
            "float32Filterable",
            self.gpu.caps.float32_filterable.into(),
        );
        set(&o, "bc", self.gpu.caps.bc.into());
        set(&o, "maxSize", self.cine.borrow().max_size.into());
        o.into()
    }
}
