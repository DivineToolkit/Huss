//! The JavaScript face of the rig (pose module): clips, playback time, crossfade, the pose sliders, joint
//! tweaks (picking + drag-rotate), cloth sway, smooth bends, best frame, pose ranking / groups, forms
//! (animationsShowing), landmarks and focus picking, and the small renders that need a posed character
//! (pose tiles, preset tiles, filmstrip).
//!
//! Design: the `Rig` lives inside the `Engine` (`Engine::pose`). Every call that changes the pose ends in
//! `PoseState::push`, which uploads the skin matrices, runs "Smooth bends" (delta mush → setDeformed) when
//! settings.model.smooth > 0, and hands the renderer the subject (pose bounds), the head joint as the
//! "face" focus point and the body landmarks for the framings. So the page never copies matrices: it only
//! says which clip and time (`setClip`, `setTime`, `poseBlend`) and the renderer always draws the rig.
//!
//! The pose sliders take degrees exactly like 1.2.7's `state.adjust` (headUp is "up", the rig's nod is -headUp).

use crate::cine::{Cine, Landmarks as CineLandmarks, ThumbView, unpad};
use crate::look::Subject;
use crate::pose::{self, Adjust, Blend, Rig};
use crate::readback::read_buffer;
use crate::web::Engine;
use glam::{DQuat, DVec3, Mat4, Vec3, Vec4};
use huss_core::anim::Clip;
use huss_core::model::Model;
use huss_core::settings::{self, Settings};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;
use wasm_bindgen::prelude::*;

const DEG: f64 = std::f64::consts::PI / 180.0;

/// The rig and its clips (part of `Engine`).
#[derive(Default)]
pub struct PoseState {
    pub rig: Option<Rig>,
    pub clips: Vec<Arc<Clip>>,
    /// Measured best frame (time, strain) per clip, from the pose tiles or bestTime.
    pub best: Vec<Option<(f32, f64)>>,
    pub clip_index: Option<usize>,
    /// Whether the renderer is drawing the smoothed (delta mush) mesh.
    deformed: bool,
}

fn set(o: &js_sys::Object, k: &str, v: JsValue) {
    let _ = js_sys::Reflect::set(o, &k.into(), &v);
}

fn picture(px: Vec<u8>, w: u32, h: u32) -> js_sys::Object {
    let o = js_sys::Object::new();
    set(&o, "width", w.into());
    set(&o, "height", h.into());
    set(&o, "pixels", js_sys::Uint8Array::from(&px[..]).into());
    o
}

fn num(o: &JsValue, k: &str) -> f64 {
    js_sys::Reflect::get(o, &k.into()).ok().and_then(|v| v.as_f64()).unwrap_or(0.0)
}

/// Called by Engine::setModel: a new rig for the new model, posed at rest.
pub fn model_loaded(e: &mut Engine, m: &Model) {
    e.pose = PoseState { rig: Some(Rig::new(m)), ..Default::default() };
    if let Some(r) = e.pose.rig.as_mut() {
        r.clip = None;
        r.time = 0.0;
        r.apply_pose();
    }
    push(e);
}

/// settings.model.smooth from the engine's settings.
fn smooth(e: &Engine) -> f64 {
    e.settings.get("model").and_then(|m| m.get("smooth")).and_then(|v| v.as_f64()).unwrap_or(1.0)
}

/// After the rig's pose changed: skin matrices, smooth bends, subject, focus point and landmarks to the renderer.
pub fn push(e: &mut Engine) {
    let strength = smooth(e);
    let Some(rig) = e.pose.rig.as_mut() else { return };
    let mut c = e.cine.borrow_mut();
    c.set_skin_matrices(rig.skin_matrices());
    c.set_morphed(rig.morphed());
    if rig.refine(strength) {
        c.set_deformed(rig.refined_mesh());
        e.pose.deformed = true;
    } else if e.pose.deformed {
        c.set_deformed(None);
        e.pose.deformed = false;
    }
    let (lo, hi) = rig.pose_bounds();
    let subject = Subject {
        center: ((lo + hi) * 0.5).as_vec3(),
        anchor: Vec3::ZERO,
        radius: rig.radius as f32,
        height: rig.height as f32,
        ground_y: 0.0,
    };
    c.set_subject(subject);
    c.focus_point = rig.head_bone.map(|h| rig.world_position(h).as_vec3());
    if !rig.bones.is_empty() {
        let l = rig.landmarks();
        c.set_landmarks(Some(CineLandmarks::from(l)));
    }
    c.invalidate();
}

/// Settings for the pose tiles: a plain, bright setup so every tile reads clearly whatever look is active
/// (app.js THUMB_LOOK), with the user's camera.
fn tile_settings(current: &Value) -> Settings {
    let mut v = settings::defaults();
    settings::merge(
        &mut v,
        &json!({
            "dof": { "enabled": false },
            "highlights": { "amount": 0.6, "colorA": "#ffffff", "colorB": "#ffffff" },
            "light": { "relight": 0.35, "ambient": 0.6 },
            "fx": { "bloom": 0, "detail": 0.3, "mist": 0, "grain": 0, "fade": 0, "fringe": 0 },
            "quality": { "samples": 8 }
        }),
    );
    if let Some(cam) = current.get("camera") {
        v["camera"] = cam.clone();
    }
    Settings::from_value(&v)
}

/// Renders a thumbnail with other settings and returns the read-back buffer; the renderer's settings come back.
fn thumb_with(c: &mut Cine, s: Option<Settings>, w: u32, h: u32, samples: u32, view: Option<ThumbView>) -> Option<(wgpu::Buffer, u32, u32)> {
    let saved = s.map(|s| std::mem::replace(&mut c.settings, s));
    if saved.is_some() {
        c.apply_settings();
    }
    let out = c.thumb(w, h, samples, view);
    if let Some(s) = saved {
        c.settings = s;
        c.apply_settings();
    }
    out
}

async fn read(cine: &RefCell<Cine>, step: Option<(wgpu::Buffer, u32, u32)>) -> JsValue {
    let Some((buf, w, h)) = step else { return JsValue::NULL };
    let device = cine.borrow().device.clone();
    match read_buffer(&device, &buf).await {
        Ok(d) => picture(unpad(&d, w, h), w, h).into(),
        Err(_) => JsValue::NULL,
    }
}

fn group_name(g: pose::PoseGroup) -> &'static str {
    use pose::PoseGroup::*;
    match g {
        Move => "move",
        Idle => "idle",
        Emote => "emote",
        Attack => "attack",
        Spell => "spell",
        Other => "other",
    }
}

impl Engine {
    fn rig(&mut self) -> Result<&mut Rig, JsError> {
        self.pose.rig.as_mut().ok_or_else(|| JsError::new("No model is loaded."))
    }

    fn clip(&self, i: i32) -> Option<Arc<Clip>> {
        (i >= 0).then(|| self.pose.clips.get(i as usize).cloned()).flatten()
    }

    /// The camera's right, up and forward (world).
    fn camera_axes(&self) -> (DVec3, DVec3, DVec3) {
        let (view, _) = self.cine.borrow_mut().view_proj();
        let inv = view.inverse();
        let r = inv.x_axis.truncate().normalize().as_dvec3();
        let u = inv.y_axis.truncate().normalize().as_dvec3();
        let f = (-inv.z_axis.truncate()).normalize().as_dvec3();
        (r, u, f)
    }

    /// World point → canvas pixels (x, y) and NDC depth; None behind the camera.
    fn projector(&self, width: f32, height: f32) -> impl Fn(DVec3) -> Option<(f32, f32, f32)> + use<> {
        let (view, proj) = self.cine.borrow_mut().view_proj();
        let vp = proj * view;
        move |p: DVec3| {
            let c = vp * Vec4::new(p.x as f32, p.y as f32, p.z as f32, 1.0);
            if c.w <= 1e-6 {
                return None;
            }
            let (x, y, z) = (c.x / c.w, c.y / c.w, c.z / c.w);
            Some(((x * 0.5 + 0.5) * width, (1.0 - (y * 0.5 + 0.5)) * height, z))
        }
    }
}

#[wasm_bindgen]
impl Engine {
    // ------------------------------------------------------------ clips and time

    /// Takes the backend's packed clips (`load_animations` / `deadlock_load_animations`, huss_core::pack_clips).
    /// Returns `[{ name, path, duration, fps, group }]` in the same order; the pose goes back to rest.
    #[wasm_bindgen(js_name = setClips)]
    pub fn set_clips(&mut self, data: &[u8], picked: Option<bool>) -> Result<JsValue, JsError> {
        let mut clips = huss_core::pack::unpack_clips(data).map_err(|e| JsError::new(&e))?;
        // Huss 2.0 works with idle animations only; a skin without any idle keeps everything so it still poses, and
        // so does a list the backend already `picked` (a ZZZ agent's idles, story and agent-screen poses)
        if !picked.unwrap_or(false) && clips.iter().any(|c| pose::pose_group(&c.name) == pose::PoseGroup::Idle) {
            clips.retain(|c| pose::pose_group(&c.name) == pose::PoseGroup::Idle);
        }
        let out = js_sys::Array::new();
        for c in &clips {
            let o = js_sys::Object::new();
            set(&o, "name", c.name.clone().into());
            set(&o, "path", c.path.clone().into());
            set(&o, "duration", c.duration.into());
            set(&o, "fps", c.fps.into());
            set(&o, "group", group_name(pose::pose_group(&c.name)).into());
            out.push(&o);
        }
        self.pose.best = vec![None; clips.len()];
        self.pose.clips = clips.into_iter().map(Arc::new).collect();
        self.pose.clip_index = None;
        if let Some(r) = self.pose.rig.as_mut() {
            r.clip = None;
            r.time = 0.0;
            r.apply_pose();
        }
        push(self);
        Ok(out.into())
    }

    /// Clip `index` (-1: rest pose) at `time` seconds (clamped).
    #[wasm_bindgen(js_name = setClip)]
    pub fn set_clip(&mut self, index: i32, time: f32) -> Result<(), JsError> {
        let clip = self.clip(index);
        self.pose.clip_index = clip.as_ref().map(|_| index as usize);
        let r = self.rig()?;
        r.time = clip.as_ref().map_or(0.0, |c| time.clamp(0.0, c.duration));
        r.clip = clip;
        r.apply_pose();
        push(self);
        Ok(())
    }

    /// Moves the current clip to `time` seconds (clamped) and re-poses.
    #[wasm_bindgen(js_name = setTime)]
    pub fn set_time(&mut self, time: f32) -> Result<(), JsError> {
        let r = self.rig()?;
        let d = r.clip.as_ref().map_or(0.0, |c| c.duration);
        r.time = time.clamp(0.0, d);
        r.apply_pose();
        push(self);
        Ok(())
    }

    /// The current clip's time.
    #[wasm_bindgen(js_name = poseTime)]
    pub fn pose_time(&self) -> f32 {
        self.pose.rig.as_ref().map_or(0.0, |r| r.time)
    }

    /// The current clip (-1 = rest pose).
    #[wasm_bindgen(js_name = clipIndex)]
    pub fn clip_index(&self) -> i32 {
        self.pose.clip_index.map_or(-1, |i| i as i32)
    }

    /// Crossfade: clip `a` at `ta`, part-way (`weight` 0..1) into clip `b` at `tb` (-1 = none). Adjustments and
    /// tweaks stay on top. The rig's own clip / time are not changed (video.js animAt).
    #[wasm_bindgen(js_name = poseBlend)]
    pub fn pose_blend(&mut self, a: i32, ta: f32, b: i32, tb: f32, weight: f32) -> Result<(), JsError> {
        let (ca, cb) = (self.clip(a), self.clip(b));
        let r = self.rig()?;
        let next = cb.as_deref().map(|c| Blend { clip: c, time: tb, weight });
        r.pose_from(ca.as_deref(), ta, next);
        push(self);
        Ok(())
    }

    /// Names of the model's blend shapes (ZZZ: the `Fac_*` face shapes). Empty when the model has none.
    #[wasm_bindgen(js_name = morphNames)]
    pub fn morph_names(&self) -> Vec<String> {
        self.pose.rig.as_ref().map_or_else(Vec::new, |r| r.morph_names().into_iter().map(String::from).collect())
    }

    /// Sets the expression: `{ name: weight }` replaces what the clip drives on those shapes (the clip keeps driving
    /// the rest). ZZZ weights are clamped to 0 and up. An empty object clears it. Re-poses.
    #[wasm_bindgen(js_name = setMorphs)]
    pub fn set_morphs(&mut self, json: &str) -> Result<(), JsError> {
        let v: Value = serde_json::from_str(json).map_err(|e| JsError::new(&e.to_string()))?;
        let over: Vec<(String, f32)> =
            v.as_object().map(|o| o.iter().filter_map(|(k, x)| x.as_f64().map(|w| (k.clone(), w as f32))).collect()).unwrap_or_default();
        let r = self.rig()?;
        r.set_morph_overrides(&over);
        r.apply_pose();
        push(self);
        Ok(())
    }

    /// The expression overrides now in force, as `{ name: weight }`.
    #[wasm_bindgen(js_name = morphs)]
    pub fn morphs(&self) -> String {
        let Some(r) = self.pose.rig.as_ref() else { return "{}".into() };
        let m: serde_json::Map<String, Value> = r.morph_overrides().into_iter().map(|(n, w)| (n.to_string(), json!(w))).collect();
        Value::Object(m).to_string()
    }

    /// Takes the expression overrides off and re-poses.
    #[wasm_bindgen(js_name = clearMorphs)]
    pub fn clear_morphs(&mut self) -> Result<(), JsError> {
        let r = self.rig()?;
        r.set_morph_overrides(&[]);
        r.apply_pose();
        push(self);
        Ok(())
    }

    /// The weights on the model right now (clip + overrides), `{ name: weight }`, for the shapes that are not 0.
    #[wasm_bindgen(js_name = morphWeights)]
    pub fn morph_weights(&self) -> String {
        let Some(r) = self.pose.rig.as_ref() else { return "{}".into() };
        let m: serde_json::Map<String, Value> = r.morph_weights().filter(|(_, w)| w.abs() > 1e-4).map(|(n, w)| (n.to_string(), json!(w))).collect();
        Value::Object(m).to_string()
    }

    /// Re-poses with the current clip, time, sliders and tweaks (e.g. after settings.model.smooth changed).
    #[wasm_bindgen(js_name = repose)]
    pub fn repose(&mut self) -> Result<(), JsError> {
        self.rig()?.apply_pose();
        push(self);
        Ok(())
    }

    // ------------------------------------------------------------ sliders, face camera, sway

    /// The pose sliders in degrees, as 1.2.7's state.adjust: `{ headTurn, headUp, headTilt, bodyTwist, bodyLean,
    /// bodySide, lArmRaise, lArmFwd, lElbow, rArmRaise, rArmFwd, rElbow }` (missing keys are 0).
    #[wasm_bindgen(js_name = setAdjust)]
    pub fn set_adjust(&mut self, a: JsValue) -> Result<(), JsError> {
        let d = |k: &str| num(&a, k) * DEG;
        let adj = Adjust {
            head_turn: d("headTurn"),
            head_nod: -d("headUp"),
            head_tilt: d("headTilt"),
            body_twist: d("bodyTwist"),
            body_lean: d("bodyLean"),
            body_side: d("bodySide"),
            l_arm_raise: d("lArmRaise"),
            l_arm_fwd: d("lArmFwd"),
            l_elbow: d("lElbow"),
            r_arm_raise: d("rArmRaise"),
            r_arm_fwd: d("rArmFwd"),
            r_elbow: d("rElbow"),
        };
        let r = self.rig()?;
        r.adjust = adj;
        r.apply_pose();
        push(self);
        Ok(())
    }

    /// "Face camera": `{ headTurn, headUp }` in whole degrees that turn the head toward the camera, or null without a head joint.
    #[wasm_bindgen(js_name = faceCamera)]
    pub fn face_camera(&mut self) -> JsValue {
        let eye = self.cine.borrow().orbit.eye().as_dvec3();
        let Some(r) = self.pose.rig.as_mut() else { return JsValue::NULL };
        let Some((turn, nod)) = r.aim_head_at(eye) else { return JsValue::NULL };
        let o = js_sys::Object::new();
        set(&o, "headTurn", (turn / DEG).round().into());
        set(&o, "headUp", (-nod / DEG).round().into());
        o.into()
    }

    /// Whether the arm sliders can work (both arms found).
    #[wasm_bindgen(js_name = hasArms)]
    pub fn has_arms(&self) -> bool {
        self.pose.rig.as_ref().is_some_and(|r| r.has_arms())
    }

    #[wasm_bindgen(js_name = hasHead)]
    pub fn has_head(&self) -> bool {
        self.pose.rig.as_ref().is_some_and(|r| r.head_bone.is_some())
    }

    /// Cloth sway (Deadlock heroes; on by default for them). It moves only while a sway time is set.
    #[wasm_bindgen(js_name = setClothSway)]
    pub fn set_cloth_sway(&mut self, on: bool) -> Result<(), JsError> {
        let r = self.rig()?;
        r.cloth_sway = on;
        r.apply_pose();
        push(self);
        Ok(())
    }

    #[wasm_bindgen(js_name = clothSway)]
    pub fn cloth_sway(&self) -> bool {
        self.pose.rig.as_ref().is_some_and(|r| r.cloth_sway)
    }

    /// The sway clock in seconds (video mode), or undefined to hold the pose exactly as animated.
    #[wasm_bindgen(js_name = setSwayTime)]
    pub fn set_sway_time(&mut self, t: Option<f64>) -> Result<(), JsError> {
        let r = self.rig()?;
        r.sway_time = t;
        r.apply_pose();
        push(self);
        Ok(())
    }

    // ------------------------------------------------------------ joints (tweak gizmo)

    #[wasm_bindgen(js_name = boneName)]
    pub fn bone_name(&self, i: usize) -> String {
        self.pose.rig.as_ref().and_then(|r| r.bones.get(i)).map(|b| b.name.clone()).unwrap_or_default()
    }

    /// Every joint: `[{ n: name, p: parent index or -1, pos: [x,y,z], q: [x,y,z,w] }]` with the world position and
    /// world rotation as posed now (hand presets use it to find the fingers and their bend axes).
    #[wasm_bindgen(js_name = boneList)]
    pub fn bone_list(&self) -> String {
        let Some(r) = self.pose.rig.as_ref() else { return "[]".into() };
        let v: Vec<Value> = (0..r.bone_count())
            .map(|i| {
                let p = r.world_position(i);
                let q = pose::math::world_quat(&r.world(i));
                json!({ "n": r.bones[i].name, "p": r.bones[i].parent.map_or(-1, |x| x as i64), "pos": [p.x, p.y, p.z], "q": [q.x, q.y, q.z, q.w] })
            })
            .collect();
        Value::Array(v).to_string()
    }

    /// The joints that move visible parts, on the canvas: 6 floats each `[bone, x, y, depth, parent (-1), tweaked 0/1]`,
    /// x/y in pixels of a `width` x `height` overlay, depth in NDC (smaller is nearer). Off-screen joints are left out.
    #[wasm_bindgen(js_name = bonesOnScreen)]
    pub fn bones_on_screen(&self, width: f32, height: f32) -> Vec<f32> {
        let project = self.projector(width, height);
        let Some(r) = self.pose.rig.as_ref() else { return Vec::new() };
        let active = r.active_bones();
        let mut out = Vec::new();
        for &i in &active {
            let Some((x, y, z)) = project(r.world_position(i)) else { continue };
            if !(-1.0..=1.0).contains(&z) {
                continue;
            }
            // the nearest shown ancestor, so the lines skip helper joints
            let mut p = r.bones[i].parent;
            while let Some(q) = p {
                if active.contains(&q) {
                    break;
                }
                p = r.bones[q].parent;
            }
            let tweaked = r.tweaks().get(&i).is_some_and(|q| q.w.abs() < 0.99999);
            out.extend_from_slice(&[i as f32, x, y, z, p.map_or(-1.0, |p| p as f32), tweaked as u8 as f32]);
        }
        out
    }

    /// A joint is about to be turned (selectBone).
    #[wasm_bindgen(js_name = beginTweak)]
    pub fn begin_tweak(&mut self, bone: usize) -> Result<(), JsError> {
        self.rig()?.begin_tweak(bone);
        Ok(())
    }

    /// Turns joint `bone` on top of the animation, about the camera's axes (radians): `yaw` about the view's up
    /// (drag sideways), `pitch` about its right (drag up / down), `roll` about the view direction (shift-drag).
    #[wasm_bindgen(js_name = rotateTweak)]
    pub fn rotate_tweak(&mut self, bone: usize, yaw: f64, pitch: f64, roll: f64) -> Result<(), JsError> {
        let (right, up, fwd) = self.camera_axes();
        let r = self.rig()?;
        if bone >= r.bone_count() {
            return Ok(());
        }
        r.begin_tweak(bone);
        let q_world = DQuat::from_axis_angle(up, yaw) * DQuat::from_axis_angle(right, pitch) * DQuat::from_axis_angle(fwd, roll);
        let wq = pose::math::world_quat(&r.world(bone));
        let local = r.local[bone].r * (wq.inverse() * q_world * wq);
        r.commit_tweak(bone, local.normalize());
        // driven joints and children follow on a full re-pose
        r.apply_pose();
        push(self);
        Ok(())
    }

    /// Forgets the turns of one joint (or all with -1) and re-poses.
    #[wasm_bindgen(js_name = clearTweak)]
    pub fn clear_tweak(&mut self, bone: i32) -> Result<(), JsError> {
        let r = self.rig()?;
        r.clear_tweak((bone >= 0).then_some(bone as usize));
        push(self);
        Ok(())
    }

    /// The joint turns as `{ bone: [x, y, z, w] }` (for undo or saving).
    pub fn tweaks(&self) -> String {
        let Some(r) = self.pose.rig.as_ref() else { return "{}".into() };
        let m: serde_json::Map<String, Value> = r.tweaks().iter().map(|(k, q)| (k.to_string(), json!([q.x, q.y, q.z, q.w]))).collect();
        Value::Object(m).to_string()
    }

    #[wasm_bindgen(js_name = setTweaks)]
    pub fn set_tweaks(&mut self, json: &str) -> Result<(), JsError> {
        let v: Value = serde_json::from_str(json).map_err(|e| JsError::new(&e.to_string()))?;
        let mut m = BTreeMap::new();
        if let Some(o) = v.as_object() {
            for (k, q) in o {
                let (Ok(i), Some(a)) = (k.parse::<usize>(), q.as_array()) else { continue };
                let f = |j: usize| a.get(j).and_then(|x| x.as_f64()).unwrap_or(0.0);
                m.insert(i, DQuat::from_xyzw(f(0), f(1), f(2), f(3)));
            }
        }
        let r = self.rig()?;
        r.set_tweaks(m);
        r.apply_pose();
        push(self);
        Ok(())
    }

    // ------------------------------------------------------------ focus picking

    /// "Pick the sharp point": the character's surface under canvas pixel (x, y) of a `width` x `height` view.
    /// Returns the focus distance in metres (1.7 = the character's height) or null when the click missed.
    #[wasm_bindgen(js_name = pickFocus)]
    pub fn pick_focus(&mut self, x: f32, y: f32, width: f32, height: f32) -> JsValue {
        let project = self.projector(width, height);
        let (view, _) = self.cine.borrow_mut().view_proj();
        let Some(r) = self.pose.rig.as_mut() else { return JsValue::NULL };
        let sample = r.body_sample(20000).to_vec();
        let reach = (width.max(height) * 0.012).max(6.0);
        let mut best: Option<(f32, f32)> = None; // (ndc depth, view depth)
        for v in sample {
            let p = r.skinned_position(v as usize);
            let Some((px, py, z)) = project(p) else { continue };
            if (px - x).hypot(py - y) > reach {
                continue;
            }
            let depth = -view.transform_point3(p.as_vec3()).z;
            if best.is_none_or(|b| z < b.0) {
                best = Some((z, depth));
            }
        }
        let Some((_, depth)) = best else { return JsValue::NULL };
        let units = (r.height as f32 / 1.7).max(1e-6);
        (((depth / units) * 1000.0).round() / 1000.0).into()
    }

    // ------------------------------------------------------------ measuring poses

    /// The best frame of clip `index` (app.js bestTime): `{ time, strain }`. With calmOnly the least strained one.
    /// The pose on screen is kept.
    #[wasm_bindgen(js_name = bestTime)]
    pub fn best_time(&mut self, index: usize, calm_only: bool) -> Result<JsValue, JsError> {
        let clip = self.pose.clips.get(index).cloned().ok_or_else(|| JsError::new("No such animation."))?;
        let r = self.rig()?;
        let keep = (r.clip.clone(), r.time);
        let b = pose::best_time(r, &clip, calm_only);
        (r.clip, r.time) = keep;
        r.apply_pose();
        if !calm_only {
            self.pose.best[index] = Some((b.time, b.strain));
        }
        let o = js_sys::Object::new();
        set(&o, "time", b.time.into());
        set(&o, "strain", b.strain.into());
        Ok(o.into())
    }

    /// The clip the model opens on (app.js loadModel): the calmest frame among its idles (a Deadlock hero's
    /// own standing idle). `{ index, time }` or null without clips. The pose on screen is kept.
    #[wasm_bindgen(js_name = openingPose)]
    pub fn opening_pose(&mut self, deadlock: bool) -> JsValue {
        let names: Vec<String> = self.pose.clips.iter().map(|c| c.name.clone()).collect();
        let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let list = pose::analysis::opening_idles(&refs, deadlock);
        let clips = self.pose.clips.clone();
        let Some(r) = self.pose.rig.as_mut() else { return JsValue::NULL };
        let keep = (r.clip.clone(), r.time);
        let mut best: Option<(usize, pose::BestFrame)> = None;
        for i in list {
            let b = pose::best_time(r, &clips[i], true);
            if best.is_none_or(|(_, f)| b.strain < f.strain) {
                best = Some((i, b));
            }
        }
        (r.clip, r.time) = keep;
        r.apply_pose();
        let Some((i, b)) = best else { return JsValue::NULL };
        let o = js_sys::Object::new();
        set(&o, "index", (i as u32).into());
        set(&o, "time", b.time.into());
        o.into()
    }

    /// Ranks the measured poses (bestTime / pose tiles): `[{ rank, top }]` per clip (null = not measured yet).
    /// The "Best" set is the cleanest 30%, at least 9.
    #[wasm_bindgen(js_name = rankPoses)]
    pub fn rank_poses(&self) -> JsValue {
        let strains: Vec<Option<f64>> = self.pose.best.iter().map(|b| b.map(|b| b.1)).collect();
        let out = js_sys::Array::new();
        for r in pose::rank_poses(&strains) {
            out.push(&match r {
                Some((rank, top)) => {
                    let o = js_sys::Object::new();
                    set(&o, "rank", (rank as u32).into());
                    set(&o, "top", top.into());
                    o.into()
                }
                None => JsValue::NULL,
            });
        }
        out.into()
    }

    /// app.js poseGroup: "move", "idle", "emote", "attack", "spell" or "other".
    #[wasm_bindgen(js_name = poseGroup)]
    pub fn pose_group(name: &str) -> String {
        group_name(pose::pose_group(name)).into()
    }

    /// The animations in which part `part` shows (forms: "skin + X"): `[{ index, size, duration, handover }]`,
    /// the form's own loop first. The pose on screen is kept.
    #[wasm_bindgen(js_name = animationsShowing)]
    pub fn animations_showing(&mut self, part: usize) -> Result<JsValue, JsError> {
        let clips = self.pose.clips.clone();
        let list: Vec<(&str, &Clip)> = clips.iter().map(|c| (c.name.as_str(), &**c)).collect();
        let r = self.rig()?;
        let found = pose::animations_showing(r, part, &list);
        let out = js_sys::Array::new();
        for s in found {
            let o = js_sys::Object::new();
            set(&o, "index", (s.index as u32).into());
            set(&o, "size", s.size.into());
            set(&o, "duration", s.duration.into());
            set(&o, "handover", s.handover.into());
            out.push(&o);
        }
        push(self);
        Ok(out.into())
    }

    /// Shows or hides a part for the rig too (smooth bends, landmarks, bounds); the renderer is told as well.
    #[wasm_bindgen(js_name = setPartShown)]
    pub fn set_part_shown(&mut self, part: usize, visible: bool) {
        self.cine.borrow_mut().set_part_visible(part, visible);
        if let Some(r) = self.pose.rig.as_mut() {
            r.set_part_visible(part, visible);
            r.apply_pose();
        }
        push(self);
    }

    /// The body landmarks of the current pose (world units), e.g. `{ feet, knee, pelvis, chest, chin, eyes, headTop,
    /// top, height, center: [x, z], head: [x, y, z] }`; null without joints.
    pub fn landmarks(&mut self) -> JsValue {
        let Some(r) = self.pose.rig.as_mut() else { return JsValue::NULL };
        if r.bones.is_empty() {
            return JsValue::NULL;
        }
        let l = r.landmarks();
        let o = js_sys::Object::new();
        for (k, v) in [("feet", l.feet), ("knee", l.knee), ("pelvis", l.pelvis), ("chest", l.chest), ("chin", l.chin), ("eyes", l.eyes), ("headTop", l.head_top), ("top", l.top), ("height", l.height)] {
            set(&o, k, v.into());
        }
        set(&o, "center", js_sys::Array::of2(&l.center.0.into(), &l.center.1.into()).into());
        set(&o, "head", js_sys::Array::of3(&l.head.x.into(), &l.head.y.into(), &l.head.z.into()).into());
        o.into()
    }

    /// The character's height in world units (1.7 m in the panel's distances).
    #[wasm_bindgen(js_name = characterHeight)]
    pub fn character_height(&self) -> f64 {
        self.pose.rig.as_ref().map_or(1.0, |r| r.height)
    }

    // ------------------------------------------------------------ small renders with the rig

    /// A pose tile (app.js generatePoseThumbs): clip `index` at its best frame without the user's sliders and
    /// joint turns, framed on the pose, in a plain bright look. Resolves with `{ width, height, pixels, time,
    /// strain }` or null while a still renders. The pose on screen is put straight back.
    #[wasm_bindgen(js_name = renderPoseThumb)]
    pub fn render_pose_thumb(&mut self, index: usize, width: u32, height: u32, samples: u32) -> Result<js_sys::Promise, JsError> {
        let clip = self.pose.clips.get(index).cloned().ok_or_else(|| JsError::new("No such animation."))?;
        let tile = tile_settings(&self.settings);
        let cached = self.pose.best.get(index).copied().flatten();
        let deformed = self.pose.deformed;
        let rig = self.pose.rig.as_mut().ok_or_else(|| JsError::new("No model is loaded."))?;
        let keep = (rig.clip.clone(), rig.time, rig.adjust, rig.tweaks().clone());
        rig.adjust = Adjust::default();
        rig.set_tweaks(BTreeMap::new());
        let (time, strain) = cached.unwrap_or_else(|| {
            let b = pose::best_time(rig, &clip, false);
            (b.time, b.strain)
        });
        rig.clip = Some(clip);
        rig.time = time;
        rig.apply_pose();
        let (pos, target, fov) = pose::framing::pose_tile_view(rig.pose_bounds());
        let step = {
            let mut c = self.cine.borrow_mut();
            c.set_skin_matrices(rig.skin_matrices());
            c.set_morphed(rig.morphed());
            if deformed {
                c.set_deformed(None);
            }
            let view = ThumbView { position: pos.as_vec3(), target: target.as_vec3(), fov_deg: fov as f32, center: Some(target.as_vec3()) };
            let step = thumb_with(&mut c, Some(tile), width, height, samples, Some(view));
            // the user's pose goes straight back (the smoothed mesh in the rig is still theirs)
            (rig.clip, rig.time, rig.adjust) = (keep.0, keep.1, keep.2);
            rig.set_tweaks(keep.3);
            rig.apply_pose();
            c.set_skin_matrices(rig.skin_matrices());
            c.set_morphed(rig.morphed());
            if deformed {
                c.set_deformed(rig.refined_mesh());
            }
            c.invalidate();
            step
        };
        if let Some(b) = self.pose.best.get_mut(index) {
            *b = Some((time, strain));
        }
        let cine = self.cine.clone();
        Ok(wasm_bindgen_futures::future_to_promise(async move {
            let v = read(&cine, step).await;
            if !v.is_null() {
                set(v.unchecked_ref(), "time", time.into());
                set(v.unchecked_ref(), "strain", strain.into());
            }
            Ok(v)
        }))
    }

    /// A preset tile (looks, lighting, effects, camera angles; app.js previewView + renderThumb): the character as
    /// posed, waist up, with `settings` (a whole settings JSON) from the current camera direction or from
    /// ANGLES[`angle`]. `span` < 0.6 frames head and shoulders. Resolves with `{ width, height, pixels }` or null.
    #[wasm_bindgen(js_name = renderPreview)]
    pub fn render_preview(&mut self, settings_json: &str, width: u32, height: u32, samples: u32, angle: Option<String>, span: Option<f64>) -> Result<js_sys::Promise, JsError> {
        let v: Value = serde_json::from_str(settings_json).map_err(|e| JsError::new(&format!("settings JSON: {e}")))?;
        let mut s = Settings::from_value(&v);
        s.camera = self.cine.borrow().settings.camera.clone();
        let dir = angle.and_then(|a| pose::framing::angle(&a));
        let fov = self.cine.borrow().orbit.fov_y() as f64 / DEG;
        let (eye, target) = {
            let c = self.cine.borrow();
            (c.orbit.eye().as_dvec3(), c.orbit.target.as_dvec3())
        };
        let dir = dir.unwrap_or_else(|| (eye - target).normalize_or(DVec3::Z));
        let view = match self.pose.rig.as_mut().filter(|r| !r.bones.is_empty()) {
            Some(r) => {
                let l = r.landmarks();
                let (p, t) = pose::framing::preview_view(&l, dir, fov, span.unwrap_or(0.72));
                Some(ThumbView { position: p.as_vec3(), target: t.as_vec3(), fov_deg: fov as f32, center: None })
            }
            None => None,
        };
        let step = thumb_with(&mut self.cine.borrow_mut(), Some(s), width, height, samples, view);
        let cine = self.cine.clone();
        Ok(wasm_bindgen_futures::future_to_promise(async move { Ok(read(&cine, step).await) }))
    }

    /// A filmstrip frame (app.js generateStrip): the current clip at `time`, in one wide view 2.8 body heights tall
    /// from the current camera angle, without smoothing. Resolves with `{ width, height, pixels }` or null.
    #[wasm_bindgen(js_name = renderStripFrame)]
    pub fn render_strip_frame(&mut self, time: f32, width: u32, height: u32, samples: u32) -> Result<js_sys::Promise, JsError> {
        let deformed = self.pose.deformed;
        let (eye, target, fov, center) = {
            let c = self.cine.borrow();
            (c.orbit.eye(), c.orbit.target, c.orbit.fov_y(), c.subject.center)
        };
        let rig = self.pose.rig.as_mut().ok_or_else(|| JsError::new("No model is loaded."))?;
        let h = rig.height as f32;
        let wide_target = center + Vec3::Y * (h * 0.3);
        let to_cam = (eye - target).normalize_or(Vec3::Z);
        let pos = wide_target + to_cam * ((h * 2.8) / 2.0 / (fov / 2.0).tan());
        let keep = rig.time;
        rig.time = time;
        rig.apply_pose();
        let step = {
            let mut c = self.cine.borrow_mut();
            c.set_skin_matrices(rig.skin_matrices());
            c.set_morphed(rig.morphed());
            if deformed {
                c.set_deformed(None);
            }
            let view = ThumbView { position: pos, target: wide_target, fov_deg: fov / DEG as f32, center: Some(wide_target) };
            let step = thumb_with(&mut c, None, width, height, samples, Some(view));
            rig.time = keep;
            rig.apply_pose();
            c.set_skin_matrices(rig.skin_matrices());
            c.set_morphed(rig.morphed());
            if deformed {
                c.set_deformed(rig.refined_mesh());
            }
            c.invalidate();
            step
        };
        let cine = self.cine.clone();
        Ok(wasm_bindgen_futures::future_to_promise(async move { Ok(read(&cine, step).await) }))
    }

    /// frameShot after measuring the current pose (the landmarks are always fresh after a pose change).
    #[wasm_bindgen(js_name = frameOnPose)]
    pub fn frame_on_pose(&mut self, kind: &str, reset_angle: bool) {
        push(self);
        if let Some(rig) = self.pose.rig.as_mut().filter(|r| !r.bones.is_empty()) {
            // the body over the whole clip, so the shot holds it while it plays
            let l = rig.framing_landmarks();
            self.cine.borrow_mut().set_landmarks(Some(CineLandmarks::from(l)));
        }
        self.cine.borrow_mut().frame_shot(kind, reset_angle);
    }

    /// The renderer's view x projection (column-major 16 floats), for overlays drawn over the canvas.
    #[wasm_bindgen(js_name = viewProjection)]
    pub fn view_projection(&self) -> Vec<f32> {
        let (v, p) = self.cine.borrow_mut().view_proj();
        let m: Mat4 = p * v;
        m.to_cols_array().to_vec()
    }
}
