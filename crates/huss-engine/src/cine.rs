//! The cinematic renderer (1.2.7 cine.js CineRenderer).
//!
//! Every picture is the average of many renders. Each one looks through a different point of a
//! virtual lens (depth of field, R2 sequence), with a sub-pixel jitter (Halton 2,3), the key light
//! at a different spot of a disc (soft shadows, Halton 5,7) and the sky light from a different
//! direction of a dome (ambient occlusion, Halton 11,13). The samples add up in a float target,
//! then the post chain grades the average. The preview and the exports run the same code.

use crate::camera::{Orbit, look_at, orthographic, perspective};
use crate::look::{FocusMode, Look, R2A, R2B, Subject, halton};
use crate::post::{Blend, HALF, Post, Targets};
use crate::scene::{
    AlphaMode, FRAME_SLOTS, FRAME_STRIDE, FrameUniform, KEY_SHADOW_SIZE, SKY_SHADOW_SIZE, Scene,
};
use glam::{Mat4, Quat, Vec3};
use huss_core::model::Model;
use huss_core::settings::Settings;
use std::f32::consts::PI;

const DEG: f32 = PI / 180.0;

/// The video studio's camera (video.js applyCamera): a shot camera with its own orientation (roll
/// included), field of view, lens and focus distance, used instead of the orbit camera while set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraOverride {
    pub position: Vec3,
    pub rotation: Quat,
    pub target: Vec3,
    pub fov_deg: f32,
    /// Lens radius in scene units (0: everything sharp).
    pub lens_radius: f32,
    /// Focus distance along the view axis.
    pub focus: f32,
}

/// Another camera for a preview tile (renderThumb's `view`).
#[derive(Debug, Clone, Copy)]
pub struct ThumbView {
    pub position: Vec3,
    pub target: Vec3,
    pub fov_deg: f32,
    pub center: Option<Vec3>,
}

/// The scene's grade over character and background alike (a mood's film grade, wave 2).
#[derive(Debug, Clone, Copy)]
pub struct SceneGrade {
    pub contrast: f32,
    pub sat: f32,
    pub shadow: Vec3,
    pub high: Vec3,
}

/// Settings of the background layer (wave 2 fills these; with `on` false nothing changes).
#[derive(Debug, Clone, Copy, Default)]
pub struct EnvLayer {
    /// A background was drawn into the env targets for this view (`Cine::env_targets`).
    pub on: bool,
    /// 1 = as blurred as the lens makes it.
    pub blur: f32,
    pub vignette: f32,
    pub light_wrap: f32,
    pub glow: f32,
    pub game_bloom_strength: f32,
    pub grade: Option<SceneGrade>,
    pub near: f32,
    pub far: f32,
}

/// Camera as the renderer uses it this frame (viewCam: orbit + roll).
#[derive(Debug, Clone, Copy, Default)]
struct ViewCam {
    pos: Vec3,
    rot: Quat,
    proj: Mat4,
    near: f32,
    right: Vec3,
    up: Vec3,
    back: Vec3,
}

impl ViewCam {
    fn view(&self) -> Mat4 {
        Mat4::from_rotation_translation(self.rot, self.pos).inverse()
    }
}

pub struct Cine {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// 32-bit float accumulation (else half floats, capped at 256 samples).
    pub float_ok: bool,
    pub max_size: u32,
    scene: Scene,
    post: Post,
    targets: Option<Targets>,
    canvas: (u32, u32),
    thumb_targets: Vec<Targets>,
    pub orbit: Orbit,
    pub settings: Settings,
    pub look: Look,
    pub subject: Subject,
    /// app.js autoExposure's per-skin correction (EV), added to the grade's exposure.
    pub auto_ev: f32,
    /// World point the "face" focus keeps sharp (the head joint), from the pose.
    pub focus_point: Option<Vec3>,
    pub env: EnvLayer,
    pub seed: f32,
    pub sample_index: u32,
    pub target_samples: u32,
    dirty: bool,
    pub batch: u32,
    exporting: bool,
    lens_radius: f32,
    lens_focus: f32,
    view: ViewCam,
    key_dir: Vec3,
    fill_dir: Vec3,
    sky_amount: f32,
    sky_visible: bool,
    ambient_intensity: f32,
    ground_visible: bool,
    ground_opacity: f32,
    model_bounds: Option<(Vec3, Vec3)>,
    landmarks: Option<Landmarks>,
    /// The background scene (wave 2, env/): drawn into the env targets when `env.on`.
    pub backdrop: crate::env::Env,
    /// Light from the scene instead of the Light tab's lights (cine.js envLight / lightFromScene).
    pub env_light: Option<crate::env::light::EnvLight>,
    /// The lights were last taken from the scene (cine.js _sceneLit).
    scene_lit: bool,
    camera_override: Option<CameraOverride>,
}

/// Heights (world y) and points of the body that the framings are built on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landmarks {
    pub top: f32,
    pub head_top: f32,
    pub chin: f32,
    pub chest: f32,
    pub pelvis: f32,
    pub knee: f32,
    pub feet: f32,
    pub height: f32,
    pub center: Vec3,
    pub head: Vec3,
    /// How far the body reaches from `center` along the ground-plane directions of pose::Landmarks::spread (zero:
    /// not measured).
    pub spread: [f32; crate::pose::SPREAD_DIRS],
    /// Lowest and highest point of the whole model over the clip (`feet`, `top` when not measured).
    pub reach: (f32, f32),
    /// The yaw the hips face (0: the front at bind), when measured.
    pub front: Option<f32>,
}

impl From<crate::pose::Landmarks> for Landmarks {
    /// The rig's landmarks (pose::Rig::landmarks), for frame_shot.
    fn from(l: crate::pose::Landmarks) -> Self {
        let center = Vec3::new(l.center.0 as f32, ((l.feet + l.top) * 0.5) as f32, l.center.1 as f32);
        Self {
            top: l.top as f32,
            head_top: l.head_top as f32,
            chin: l.chin as f32,
            chest: l.chest as f32,
            pelvis: l.pelvis as f32,
            knee: l.knee as f32,
            feet: l.feet as f32,
            height: l.height as f32,
            center,
            head: l.head.as_vec3(),
            spread: l.spread.map(|v| v as f32),
            reach: (l.reach.0 as f32, l.reach.1 as f32),
            front: l.front.map(|v| v as f32),
        }
    }
}

impl Landmarks {
    /// A guess from a standing body's box, on usual proportions (no joints known).
    pub fn from_box(lo: Vec3, hi: Vec3) -> Self {
        let h = (hi.y - lo.y).max(1e-3);
        let c = (lo + hi) * 0.5;
        let at = |f: f32| lo.y + f * h;
        Self {
            top: hi.y,
            head_top: hi.y,
            chin: at(0.87),
            chest: at(0.72),
            pelvis: at(0.53),
            knee: at(0.332),
            feet: lo.y,
            height: h,
            center: c,
            head: Vec3::new(c.x, at(0.93), c.z),
            spread: [0.0; crate::pose::SPREAD_DIRS],
            reach: (lo.y, hi.y),
            front: None,
        }
    }
}

/// How far the camera follows the body from one pose's landmarks to the next: by the body's move when it went
/// more than half its height (out of a framed view), else not at all (framing safety net).
pub fn follow_shift(old: &Landmarks, new: &Landmarks) -> Option<Vec3> {
    let d = new.center - old.center;
    (d.is_finite() && d.length() > 0.5 * old.height.max(new.height)).then_some(d)
}

/// Twice the farthest the body reaches to either side of the screen for a camera at `yaw` (0 when not measured):
/// the camera's right is the ground direction yaw + 90°, its left yaw - 90°; the two measured directions around
/// each are taken, so it never comes out short.
fn posed_width(spread: &[f32; crate::pose::SPREAD_DIRS], yaw: f32) -> f32 {
    let n = spread.len() as f32;
    let side = |a: f32| {
        let k = (a / std::f32::consts::TAU * n).rem_euclid(n);
        let (lo, hi) = (k.floor() as usize % spread.len(), k.ceil() as usize % spread.len());
        spread[lo].max(spread[hi])
    };
    2.0 * side(yaw + std::f32::consts::FRAC_PI_2).max(side(yaw - std::f32::consts::FRAC_PI_2))
}

fn v4(v: Vec3, w: f32) -> [f32; 4] {
    [v.x, v.y, v.z, w]
}

impl Cine {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, caps: crate::Caps) -> Cine {
        let float_ok = caps.float32_blendable && caps.float32_filterable;
        let scene = Scene::new(&device, &queue);
        let post = Post::new(&device, &queue);
        let max_size = device.limits().max_texture_dimension_2d;
        let settings = Settings::default();
        let subject = Subject::default();
        let look = Look::from_settings(&settings, &subject, 0.0, float_ok);
        let backdrop = crate::env::Env::new(device.clone(), queue.clone(), caps.bc);
        Cine {
            device,
            queue,
            float_ok,
            max_size,
            scene,
            post,
            targets: None,
            canvas: (0, 0),
            thumb_targets: Vec::new(),
            orbit: Orbit::default(),
            target_samples: look.target_samples,
            settings,
            look,
            subject,
            auto_ev: 0.0,
            focus_point: None,
            env: EnvLayer::default(),
            seed: 1.0,
            sample_index: 0,
            dirty: true,
            batch: 4,
            exporting: false,
            lens_radius: 0.0,
            lens_focus: 100.0,
            view: ViewCam::default(),
            key_dir: Vec3::Z,
            fill_dir: Vec3::Z,
            sky_amount: 0.0,
            sky_visible: false,
            ambient_intensity: 0.0,
            ground_visible: false,
            ground_opacity: 0.0,
            model_bounds: None,
            landmarks: None,
            backdrop,
            env_light: None,
            scene_lit: false,
            camera_override: None,
        }
    }

    /// Looks through a shot camera instead of the orbit camera (None goes back to the orbit camera).
    pub fn set_camera_override(&mut self, cam: Option<CameraOverride>) {
        self.camera_override = cam;
        if cam.is_none() {
            self.lens_radius = self.look.lens_radius;
        }
        self.dirty = true;
    }

    pub fn camera_override(&self) -> Option<CameraOverride> {
        self.camera_override
    }

    fn accum_format(&self) -> wgpu::TextureFormat {
        if self.float_ok {
            wgpu::TextureFormat::Rgba32Float
        } else {
            HALF
        }
    }

    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    pub fn progress(&self) -> f32 {
        (self.sample_index as f32 / self.target_samples.max(1) as f32).min(1.0)
    }

    pub fn is_exporting(&self) -> bool {
        self.exporting
    }

    /// Size of the on-screen preview (MSAA 4 targets).
    pub fn set_size(&mut self, width: u32, height: u32) {
        let (w, h) = (width.max(8), height.max(8));
        self.canvas = (w, h);
        self.alloc_targets(w, h, 4);
    }

    fn alloc_targets(&mut self, w: u32, h: u32, msaa: u32) {
        if self
            .targets
            .as_ref()
            .is_some_and(|t| t.width == w && t.height == h && t.msaa == msaa)
        {
            return;
        }
        self.targets = Some(Targets::new(&self.device, w, h, msaa, self.accum_format()));
        self.dirty = true;
    }

    fn size(&self) -> (u32, u32) {
        self.targets
            .as_ref()
            .map_or((16, 9), |t| (t.width, t.height))
    }

    // ------------------------------------------------------------ model

    /// One more of the usual pipelines built ahead of time (scene.rs `prewarm`); false when all are.
    pub fn prewarm(&mut self, step: usize) -> bool {
        self.scene.prewarm(&self.device, step)
    }

    /// The room reflections built ahead of time (scene.rs `set_env_data`).
    pub fn set_env_data(&mut self, data: &[u8]) -> bool {
        self.scene.set_env_data(&self.device, &self.queue, data)
    }

    /// Uploads a model. Its bind-pose bounds become the subject until the pose sets one.
    pub fn set_model(&mut self, m: &Model) {
        self.scene.set_model(&self.device, &self.queue, m);
        self.model_set(m);
    }

    /// `set_model` with the model's pictures already on the GPU (see `Scene::set_model_views`).
    pub fn set_model_views(&mut self, m: &Model, views: std::collections::HashMap<(u32, bool), wgpu::TextureView>) {
        self.scene.set_model_views(&self.device, &self.queue, m, views);
        self.model_set(m);
    }

    /// A picture for the model, its mips made on the GPU: `write` fills level 0 (see `scene::upload_rgba`).
    pub fn upload_rgba(&self, w: u32, h: u32, srgb: bool, write: impl FnOnce(&wgpu::Texture)) -> wgpu::TextureView {
        crate::scene::upload_rgba(&self.device, &self.queue, self.scene.mipper(), w, h, srgb, write)
    }

    fn model_set(&mut self, m: &Model) {
        let (lo, hi) = m.body_bounds();
        let (lo, hi) = (Vec3::from(lo), Vec3::from(hi));
        self.model_bounds = Some((lo, hi));
        self.landmarks = None;
        let size = hi - lo;
        self.subject = Subject {
            center: (lo + hi) * 0.5,
            anchor: Vec3::ZERO,
            radius: (size.length() / 2.0).max(1e-3),
            height: (hi.y - lo.y.min(0.0)).max(1e-3),
            ground_y: 0.0,
        };
        self.focus_point = None;
        self.frame_default();
        self.apply_settings();
    }

    pub fn parts(&self) -> impl Iterator<Item = &crate::scene::GpuPart> {
        self.scene.model.iter().flat_map(|m| m.parts.iter())
    }

    pub fn set_skin_matrices(&mut self, mats: &[Mat4]) {
        self.scene.set_skin_matrices(&self.queue, mats);
        self.dirty = true;
    }

    /// The rig's morphed vertex span (face expressions), if it has one.
    pub fn set_morphed(&mut self, data: Option<(usize, &[[f32; 3]])>) {
        if let Some((first, p)) = data {
            self.scene.set_morphed(&self.queue, first, p);
            self.dirty = true;
        }
    }

    pub fn set_deformed(&mut self, data: Option<(&[[f32; 3]], &[[f32; 3]])>) {
        self.scene.set_deformed(&self.device, &self.queue, data);
        self.dirty = true;
    }

    /// Every part's visibility (to hide the character for a background-only picture and put it back).
    pub fn parts_visible(&self) -> Vec<bool> {
        self.scene.parts_visible()
    }

    pub fn set_parts_visible(&mut self, v: &[bool]) {
        for (i, &on) in v.iter().enumerate() {
            self.scene.set_part_visible(i, on);
        }
    }

    pub fn set_part_visible(&mut self, part: usize, visible: bool) {
        self.scene.set_part_visible(part, visible);
        self.dirty = true;
    }

    pub fn part_alpha(&self, part: usize) -> Option<AlphaMode> {
        self.scene.part_alpha(part)
    }

    pub fn set_part_alpha(&mut self, part: usize, mode: AlphaMode) {
        self.scene.set_part_alpha(&self.queue, part, mode);
        self.dirty = true;
    }

    pub fn set_subject(&mut self, s: Subject) {
        // (framing safety net) a pose with a non-finite point would make the lights and the depth range NaN: the
        // whole view blank. The last good subject stays.
        if !(s.center.is_finite() && s.radius.is_finite() && s.height.is_finite()) {
            return;
        }
        self.subject = s;
        self.apply_settings();
    }

    // ------------------------------------------------------------ camera

    /// Body landmarks for framing (character.js landmarks()). Set by the rig once it can find the
    /// joints; until then they are guessed from the bind-pose box.
    pub fn set_landmarks(&mut self, l: Option<Landmarks>) {
        // (framing safety net, the one place for it) non-finite landmarks are not taken: framing on them leaves
        // nothing in view. A new pose that puts the body out of the view the camera had (a clip that carries the
        // character away) moves the camera along with it, so the view never goes blank; small moves keep it.
        let Some(new) = l else {
            self.landmarks = None;
            return;
        };
        let finite = [new.top, new.head_top, new.chin, new.chest, new.pelvis, new.knee, new.feet, new.height].iter().all(|v| v.is_finite()) && new.center.is_finite() && new.head.is_finite() && new.reach.0.is_finite() && new.reach.1.is_finite() && new.spread.iter().all(|v| v.is_finite()) && new.front.is_none_or(f32::is_finite);
        if !finite {
            return;
        }
        if let Some(d) = self.landmarks.and_then(|old| follow_shift(&old, &new))
            && self.camera_override.is_none()
        {
            self.orbit.target += d;
            self.dirty = true;
        }
        self.landmarks = Some(new);
    }

    pub fn landmarks(&self) -> Option<Landmarks> {
        if self.landmarks.is_some() {
            return self.landmarks;
        }
        let (lo, hi) = self.model_bounds?;
        Some(Landmarks::from_box(lo, hi))
    }

    /// First framing after a load: Thumbnail from 18° right, 4° up.
    pub fn frame_default(&mut self) {
        self.frame_shot("Thumbnail", true);
    }

    /// app.js frameShot: Full body / Thumbnail / Waist up / Bust / Close-up, sized for the export shape.
    pub fn frame_shot(&mut self, kind: &str, reset_angle: bool) {
        let Some(l) = self.landmarks() else { return };
        let (lo, hi) = self.model_bounds.unwrap_or((l.center, l.center));
        let size = hi - lo;
        let h = l.height;
        let head_h = (l.head_top - l.chin).max(1e-3);
        // (top, bottom, toHead, wide)
        let (top, bottom, to_head, wide) = match kind {
            // the whole model over the clip: what reaches past the body's margin while it plays (a raised weapon,
            // a floating mech) is taken in, with a small margin of its own
            "Full body" => {
                let (top, bottom) = (l.top + 0.05 * h, l.feet - 0.05 * h);
                let top = if l.reach.1 > top { l.reach.1 + 0.02 * h } else { top };
                let bottom = if l.reach.0 < bottom { l.reach.0 - 0.02 * h } else { bottom };
                (top, bottom, 0.0, true)
            }
            "Thumbnail" => (
                l.head_top + 0.06 * h,
                l.feet + 0.5 * (l.knee - l.feet),
                0.5,
                false,
            ),
            "Waist up" => (
                l.head_top + 0.06 * h,
                l.knee + 0.4 * (l.pelvis - l.knee),
                0.5,
                false,
            ),
            "Bust" => (
                l.head_top + 0.35 * head_h,
                l.chest - 0.35 * (l.chest - l.pelvis),
                0.75,
                false,
            ),
            "Close-up" => (
                l.head_top + 0.25 * head_h,
                l.chin - 0.65 * head_h,
                1.0,
                false,
            ),
            _ => (l.head_top + 0.06 * h, l.knee, 0.5, false),
        };
        let target = Vec3::new(
            l.center.x + (l.head.x - l.center.x) * to_head,
            (top + bottom) / 2.0,
            l.center.z + (l.head.z - l.center.z) * to_head,
        );
        // The default view is 18° right of the front; a pose that turns the hips away from it (a Main menu
        // seated sideways or with the back to the scene) is seen from 18° right of where the hips face instead.
        let view = 18.0 * DEG;
        let behind = |f: f32| (view - f + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        let yaw = match l.front {
            _ if !reset_angle => self.orbit.yaw,
            Some(f) if behind(f).abs() > 90.0 * DEG => f + view,
            _ => view,
        };
        let fit_h = top - bottom;
        // as wide as the model at bind, or as the posed model across the screen when it spreads wider
        let fit_w = if wide { size.x.max(size.z).max(posed_width(&l.spread, yaw)) * 1.1 } else { 0.0 };
        self.orbit.focal = self.settings.camera.focal;
        let tan = (self.orbit.fov_y() / 2.0).tan();
        let (ew, eh) = self.settings.export_size();
        let aspect = ew as f32 / eh.max(1) as f32;
        let mut dist = (fit_h / 2.0 / tan).max(fit_w / 2.0 / (tan * aspect));
        if !dist.is_finite() || dist <= 0.0 {
            dist = h * 4.0;
        }
        if reset_angle {
            self.orbit.yaw = yaw;
            self.orbit.pitch = 4.0 * DEG;
        }
        self.orbit.target = target;
        self.orbit.distance = dist;
        self.orbit.radius = self.subject.radius;
        self.dirty = true;
    }

    /// Puts the camera at `eye` looking at `target`.
    pub fn set_camera(&mut self, eye: Vec3, target: Vec3) {
        let d = eye - target;
        let dist = d.length().max(1e-4);
        self.orbit.target = target;
        self.orbit.distance = dist;
        self.orbit.pitch = (d.y / dist).clamp(-1.0, 1.0).asin();
        self.orbit.yaw = d.x.atan2(d.z);
        self.dirty = true;
    }

    /// One of settings ANGLES ([turn, height] degrees), at the same distance (app.js setAngle).
    pub fn set_angle(&mut self, turn: f32, height: f32) {
        self.orbit.yaw = turn * DEG;
        self.orbit.pitch = height * DEG;
        self.dirty = true;
    }

    // ------------------------------------------------------------ settings

    pub fn set_settings(&mut self, s: Settings) {
        // Changing focal length keeps the subject the same size (app.js onFocalChange)
        let k = s.camera.focal / self.settings.camera.focal;
        if k.is_finite() && k > 0.0 && (k - 1.0).abs() > 1e-6 {
            self.orbit.distance *= k;
        }
        if s.model.double_sided != self.settings.model.double_sided {
            self.scene
                .set_double_sided(&self.queue, s.model.double_sided);
        }
        self.settings = s;
        self.apply_settings();
    }

    /// cine.js apply(settings).
    pub fn apply_settings(&mut self) {
        self.look = Look::from_settings(&self.settings, &self.subject, self.auto_ev, self.float_ok);
        self.orbit.focal = self.settings.camera.focal;
        self.lens_radius = self.look.lens_radius;
        self.sky_amount = self.look.sky_amount;
        self.sky_visible = self.look.sky_visible;
        self.ambient_intensity = self.look.ambient_intensity;
        self.target_samples = self.look.target_samples;
        self.dirty = true;
    }

    // ------------------------------------------------------------ per-frame setup

    fn update_view_camera(&mut self) {
        let (w, h) = self.size();
        let aspect = w as f32 / h as f32;
        let o = &self.orbit;
        let (eye, target, mut rot, fov) = match self.camera_override {
            // the shot camera: its own orientation (roll included) and lens, per sample (motion blur)
            Some(c) => {
                self.lens_radius = c.lens_radius;
                (c.position, c.target, c.rotation, c.fov_deg * DEG)
            }
            None => {
                let eye = o.eye();
                let world = look_at(eye, o.target, Vec3::Y).inverse();
                let (_, rot, _) = world.to_scale_rotation_translation();
                (eye, o.target, rot, self.look.fov_deg * DEG)
            }
        };
        let dist = eye.distance(target);
        let near = (dist * 0.05).min(self.subject.radius * 0.05).max(0.05);
        let far = (dist + self.subject.radius * 12.0) * 4.0;
        if self.look.roll != 0.0 && self.camera_override.is_none() {
            rot *= Quat::from_rotation_z(self.look.roll);
        }
        self.view = ViewCam {
            pos: eye,
            rot,
            proj: perspective(fov, aspect, near, far),
            near,
            right: rot * Vec3::X,
            up: rot * Vec3::Y,
            back: rot * Vec3::Z,
        };
    }

    fn depth_of(&self, p: Vec3) -> f32 {
        -(self.view.view().transform_point3(p)).z
    }

    fn prepare(&mut self) {
        self.update_view_camera();
        // app.js onPrepare: the focus distance
        let depth = match (self.camera_override, self.look.focus_mode) {
            // shots keep the character in focus (app.js onPrepare with the video studio on)
            (Some(c), _) => c.focus,
            (None, FocusMode::Point) => self.look.focus_distance_m * (self.subject.height / 1.7),
            (None, FocusMode::Face) => self.depth_of(self.focus_point.unwrap_or(self.orbit.target)),
            (None, FocusMode::Target) => self.depth_of(self.orbit.target),
        };
        self.lens_focus = depth.max(0.01);

        // key / fill direction, glued to the camera or fixed in the world
        let (az, el) = (self.look.key_az, self.look.key_el);
        let (r, u, b) = if self.look.follow {
            (self.view.right, self.view.up, self.view.back)
        } else {
            (Vec3::X, Vec3::Y, Vec3::Z)
        };
        let dir = |az: f32, el: f32| {
            (b * (el.cos() * az.cos()) + r * (el.cos() * az.sin()) + u * el.sin()).normalize()
        };
        self.key_dir = dir(az, el);
        self.fill_dir = dir(-az * 0.8 + if az >= 0.0 { -0.5 } else { 0.5 }, 0.15);

        self.ground_visible = self.look.ground_on;
        self.ground_opacity = self.look.ground_opacity;
        self.apply_env_light();
        self.render_env();
    }

    /// cine.js lightFromScene / useStudioLights: with light from the scene the key light becomes its sun and the
    /// soft light comes from the surroundings, one direction per sample.
    fn apply_env_light(&mut self) {
        let studio = Look::from_settings(&self.settings, &self.subject, self.auto_ev, self.float_ok);
        let Some(e) = self.env_light.clone() else {
            if !self.scene_lit {
                self.on_map_ground();
                return;
            }
            self.scene_lit = false;
            // back to the lights chosen in the Light tab (they were replaced last time)
            self.look.key_color = studio.key_color;
            self.look.key_intensity = studio.key_intensity;
            self.look.key_shadow = studio.key_shadow;
            self.look.fill_color = studio.fill_color;
            self.look.fill_intensity = studio.fill_intensity;
            self.look.shadow_soft = studio.shadow_soft;
            self.look.relight = studio.relight;
            self.look.rim_a = studio.rim_a;
            self.look.rim_b = studio.rim_b;
            self.ambient_intensity = studio.ambient_intensity;
            self.sky_amount = studio.sky_amount;
            self.sky_visible = studio.sky_visible;
            self.on_map_ground();
            return;
        };
        self.scene_lit = true;
        let l = &mut self.look;
        l.key_color = e.sun_color;
        l.key_intensity = e.sun * PI;
        l.key_shadow = true;
        match e.fill {
            Some(f) => {
                l.fill_color = f.color;
                l.fill_intensity = f.power * PI;
                self.fill_dir = f.dir.normalize();
            }
            None => l.fill_intensity = 0.0,
        }
        self.ambient_intensity = 0.0;
        self.sky_amount = e.ambient;
        self.sky_visible = true;
        l.shadow_soft = 0.5;
        l.relight = studio.relight.max(e.relight);
        // No studio edge lights on a map: the game has none, and a bright rim around the outline is what makes the
        // character look pasted on. The light of the surroundings reaches the edges through the probe and
        // Edge blending instead.
        l.rim_a.0 = Vec3::ZERO;
        l.rim_b.0 = Vec3::ZERO;
        // The game's sun stands high, so a character's shadow stays short and close to the feet. A low mood
        // sun (golden hour is 9 degrees up) would throw it many times the character's height across the
        // map; the sky keeps its sun where it is, but the light on the character comes from at least 55 up.
        let s = e.sun_dir.normalize();
        let min_up = 55f32.to_radians();
        self.key_dir = if s.y.asin() < min_up {
            let flat = Vec3::new(s.x, 0.0, s.z).normalize_or(Vec3::Z);
            (flat * min_up.cos() + Vec3::Y * min_up.sin()).normalize()
        } else {
            s
        };
        self.on_map_ground();
    }

    /// On a map the ground catches the character's shadow whenever shadows are on (at least 55% dark).
    fn on_map_ground(&mut self) {
        if self.env.on && self.backdrop.loaded() {
            self.ground_visible = self.look.ground_on || self.look.ground_shadows;
            self.ground_opacity = self.look.ground_opacity.max(0.55);
        }
    }

    /// cine.js renderEnv: draws the background for the current camera into the env targets and blurs it.
    fn render_env(&mut self) {
        let active = self.env.on && self.backdrop.loaded() && self.targets.is_some();
        if !active {
            if let Some(e) = self.targets.as_mut().and_then(|t| t.env.as_mut()) {
                e.out_is_b = None;
            }
            return;
        }
        let (w, h) = self.size();
        let near = (self.subject.radius * 0.02).max(1.0);
        let far = 120000.0;
        self.env.near = near;
        self.env.far = far;
        // the video studio's shot camera has its own lens
        let fov = self.camera_override.map_or(self.look.fov_deg, |c| c.fov_deg);
        let proj = perspective(fov * DEG, w as f32 / h as f32, near, far);
        let view = self.view.view();
        let device = self.device.clone();
        let (color, depth) = {
            let e = self.targets.as_mut().unwrap().ensure_env(&device);
            (e.color.view.clone(), e.depth_view.clone())
        };
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.backdrop.draw(&mut enc, &color, HALF, &depth, view, proj, 0, false, true, 1.0);
        self.post.begin();
        self.blur_env(&mut enc);
        self.queue.submit([enc.finish()]);
    }

    /// Light-space matrix of a shadow camera at `center + d * 4r` looking at the centre.
    fn shadow_matrix(&self, d: Vec3) -> Mat4 {
        let sub = &self.subject;
        let rr = sub.radius * 1.5;
        let pos = sub.center + d * sub.radius * 4.0;
        // three.js lookAt nudges a forward that runs along `up`
        let mut up = Vec3::Y;
        if (sub.center - pos).normalize().cross(up).length_squared() < 1e-10 {
            up = Vec3::new(0.0, 0.0, 1.0);
        }
        orthographic(-rr, rr, -rr, rr, sub.radius * 0.5, sub.radius * 9.0)
            * look_at(pos, sub.center, up)
    }

    /// cine.js setupSample(i): this sample's camera and light positions, as uniforms.
    fn sample_uniform(&self, i: u32) -> FrameUniform {
        let (w, h) = self.size();
        let v = &self.view;
        let (mut lx, mut ly, mut jx, mut jy) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        if i > 0 {
            jx = (halton(i, 2) - 0.5) * 2.0 / w as f32;
            jy = (halton(i, 3) - 0.5) * 2.0 / h as f32;
            if self.lens_radius > 0.0 {
                let rr = ((0.5 + R2A * i as f64) % 1.0).sqrt() as f32;
                let th = 2.0 * PI * ((0.5 + R2B * i as f64) % 1.0) as f32;
                lx = rr * th.cos() * self.lens_radius;
                ly = rr * th.sin() * self.lens_radius;
            }
        }
        let pos = v.pos + v.right * lx + v.up * ly;
        let view = Mat4::from_rotation_translation(v.rot, pos).inverse();
        let mut proj = v.proj;
        let f = (v.near * 1.5).max(self.lens_focus);
        // shear the frustum so the focal plane stays put while the lens point moves
        proj.z_axis.x += -proj.x_axis.x * lx / f + jx;
        proj.z_axis.y += -proj.y_axis.y * ly / f + jy;

        // area light: the key light wobbles inside a disc
        let sub = &self.subject;
        let d = self.key_dir;
        let (mut ox, mut oy) = (0.0, 0.0);
        let soft = self.look.shadow_soft;
        if i > 0 && soft > 0.0 {
            let rr = halton(i, 5).sqrt();
            let th = 2.0 * PI * halton(i, 7);
            ox = rr * th.cos() * soft * 0.12;
            oy = rr * th.sin() * soft * 0.12;
        }
        let t1 = d
            .cross(if d.y.abs() > 0.95 { Vec3::X } else { Vec3::Y })
            .normalize();
        let t2 = d.cross(t1);
        let dd = (d + t1 * ox + t2 * oy).normalize();

        // sky: this sample's light comes from one point of a dome around the character
        let mut sky_dir = Vec3::Y;
        let mut sky_intensity = 0.0;
        let mut sky_probe: Option<Vec3> = None;
        if self.sky_amount > 0.001 {
            let y = 1.0 - 2.0 * halton(i + 1, 11);
            let phi = 2.0 * PI * halton(i + 1, 13);
            let hh = (1.0 - y * y).max(0.0).sqrt();
            sky_dir = Vec3::new(hh * phi.cos(), y, hh * phi.sin());
            // an even dome needs 4x the brightness per direction; more comes from above than below
            sky_intensity = 4.0 * PI * self.sky_amount * (0.6 + 0.4 * y) / 0.6;
            if let Some(e) = &self.env_light {
                // this direction's light has the colour and brightness the scene has there
                sky_probe = Some(e.probe.sample(sky_dir));
                sky_intensity = 4.0 * PI * self.sky_amount;
            }
        }
        let sky_on = self.sky_visible && self.sky_amount > 0.001;

        let to_view = |d: Vec3| view.transform_vector3(d).normalize();
        let rr = sub.radius * 1.5;
        let key_bias = (2.0 * rr / KEY_SHADOW_SIZE as f32) * 2.5;
        let sky_bias = (2.0 * rr / SKY_SHADOW_SIZE as f32) * 2.5;
        let l = &self.look;
        FrameUniform {
            view: view.to_cols_array_2d(),
            proj: proj.to_cols_array_2d(),
            key_shadow: self.shadow_matrix(dd).to_cols_array_2d(),
            sky_shadow: self.shadow_matrix(sky_dir).to_cols_array_2d(),
            key_dir: v4(to_view(dd), l.key_shadow as u32 as f32),
            key_color: v4(l.key_color * l.key_intensity, key_bias),
            fill_dir: v4(to_view(self.fill_dir), 0.0),
            fill_color: v4(l.fill_color * l.fill_intensity, 0.0),
            sky_dir: v4(to_view(sky_dir), sky_on as u32 as f32),
            sky_color: v4(sky_probe.unwrap_or(l.sky_color) * sky_intensity, sky_bias),
            ambient: v4(l.ambient_color * self.ambient_intensity, 0.0),
            shadow: [
                -0.0004,
                -0.0006,
                KEY_SHADOW_SIZE as f32,
                SKY_SHADOW_SIZE as f32,
            ],
            rim_a_color: v4(l.rim_a.0, l.rim_a.2),
            rim_a_dir: v4(l.rim_a.1, 0.0),
            rim_b_color: v4(l.rim_b.0, l.rim_b.2),
            rim_b_dir: v4(l.rim_b.1, 0.0),
            look: [l.relight, l.tex_gain, l.roughness, self.scene.env_max_lod()],
            ground: [
                self.ground_opacity,
                sub.ground_y,
                sub.anchor.x,
                sub.anchor.z,
            ],
            ground2: [sub.radius * 30.0, 1.0, self.scene_lit as u32 as f32, 0.0],
            game: [l.game_shine, l.game_edge, l.game_skowt as u32 as f32, 0.0],
        }
    }

    // ------------------------------------------------------------ rendering

    /// Renders `count` more samples into the accumulation (cine.js renderSamples).
    /// `per_sample(i)` may move the camera before each one (motion blur).
    fn render_samples(&mut self, enc: &mut wgpu::CommandEncoder, count: u32) {
        let msaa = self.targets.as_ref().unwrap().msaa;
        self.scene.prepare_pipelines(&self.device, msaa);
        for k in 0..count {
            let slot = (k as u64) % FRAME_SLOTS;
            let u = self.sample_uniform(self.sample_index);
            self.queue.write_buffer(
                &self.scene.frame_buf,
                slot * FRAME_STRIDE,
                bytemuck::bytes_of(&u),
            );
            self.encode_sample(enc, slot, &u);
        }
    }

    fn encode_sample(&mut self, enc: &mut wgpu::CommandEncoder, slot: u64, u: &FrameUniform) {
        let (tw, th) = self.targets.as_ref().map_or((1, 1), |t| (t.width, t.height));
        self.scene.ensure_rim(&self.device, tw, th);
        let t = self.targets.as_ref().unwrap();
        if u.key_dir[3] > 0.5 {
            self.scene.draw_shadow(enc, 1, slot);
        }
        if u.sky_dir[3] > 0.5 {
            self.scene.draw_shadow(enc, 2, slot);
        }
        match &t.scene_msaa {
            Some(ms) => self.scene.draw_scene(
                enc,
                &ms.view,
                Some(&t.scene.view),
                &t.depth,
                t.msaa,
                slot,
                self.ground_visible,
            ),
            None => self.scene.draw_scene(
                enc,
                &t.scene.view,
                None,
                &t.depth,
                1,
                slot,
                self.ground_visible,
            ),
        }
        let max_v = if self.float_ok { 4000.0 } else { 48.0 };
        let first = self.sample_index == 0;
        let (accum_view, accum_format, scene_view) =
            (t.accum.view.clone(), t.accum.format, t.scene.view.clone());
        self.post.run(
            &self.device,
            &self.queue,
            enc,
            "accum",
            &accum_view,
            accum_format,
            Blend::Additive,
            first,
            &[&scene_view],
            &[[max_v, 0.0, 0.0, 0.0]],
        );
        self.sample_index += 1;
    }

    /// Effects + grade into `target` (cine.js post). output: 1 preview over the backdrop, 2 straight alpha.
    fn post_into(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        output: u32,
    ) {
        let (device, queue) = (self.device.clone(), self.queue.clone());
        let l = self.look.clone();
        let t = self.targets.as_mut().unwrap();
        let post = &mut self.post;
        let inv = 1.0 / self.sample_index.max(1) as f32;
        post.run(
            &device,
            &queue,
            enc,
            "resolve",
            &t.comp.view,
            t.comp.format,
            Blend::None,
            true,
            &[&t.accum.view],
            &[[inv, 0.0, 0.0, 0.0]],
        );

        let bloom_on = l.bloom > 0.001 && t.bloom.len() > 1;
        if bloom_on {
            post.run(
                &device,
                &queue,
                enc,
                "bloom_pre",
                &t.bloom[0].view,
                HALF,
                Blend::None,
                true,
                &[&t.comp.view],
                &[[l.bloom_threshold, 0.0, 0.0, 0.0]],
            );
            post.blur_chain(&device, &queue, enc, &t.bloom);
        }
        let soft_on = l.soft && t.soft.len() > 1;
        if soft_on {
            post.down(&device, &queue, enc, &t.comp, &t.soft[0]);
            post.blur_chain(&device, &queue, enc, &t.soft);
        }
        let env = self.env;
        let env_on = env.on && t.env.as_ref().is_some_and(|e| e.out_is_b.is_some());
        let wrap_on = env_on && env.light_wrap > 0.001;
        let soft_on_env = env_on && (wrap_on || env.glow > 0.001);
        let grade = if env_on { env.grade } else { None };
        // the game's bloom on the background when the picture uses Deadlock's tone curve
        let game_bloom = env_on && l.tone == 4;
        if let Some(e) = t.env.as_ref().filter(|_| env_on) {
            let src = if e.out_is_b == Some(true) {
                &e.b
            } else {
                &e.color
            };
            if soft_on_env {
                post.down(&device, &queue, enc, src, &e.soft[0]);
                post.down(&device, &queue, enc, &e.soft[0], &e.soft[1]);
                post.down(&device, &queue, enc, &e.soft[1], &e.soft[2]);
            }
            if game_bloom {
                post.run(
                    &device,
                    &queue,
                    enc,
                    "game_bloom_pre",
                    &e.bloom[0].view,
                    HALF,
                    Blend::None,
                    true,
                    &[&src.view],
                    &[[l.exposure * 1.8650, 1.0, 0.999, 0.0]],
                );
                for i in 1..e.bloom.len() {
                    post.down(&device, &queue, enc, &e.bloom[i - 1], &e.bloom[i]);
                }
            }
        }
        let mist_on = l.mist > 0.001 || wrap_on;
        if mist_on {
            post.down(&device, &queue, enc, &t.comp, &t.mist[0]);
            post.down(&device, &queue, enc, &t.mist[0], &t.mist[1]);
            post.down(&device, &queue, enc, &t.mist[1], &t.mist[2]);
        }
        let (w, h) = (t.width as f32, t.height as f32);
        let g = grade.unwrap_or(SceneGrade {
            contrast: 1.0,
            sat: 1.0,
            shadow: Vec3::ZERO,
            high: Vec3::ZERO,
        });
        let uniform: [[f32; 4]; 17] = [
            [w, h, output as f32, self.seed],
            [
                if bloom_on {
                    l.bloom / t.bloom.len() as f32 * 2.2
                } else {
                    0.0
                },
                if soft_on {
                    1.0 / t.soft.len() as f32
                } else {
                    0.0
                },
                l.exposure,
                l.tone as f32,
            ],
            [l.contrast, l.saturation, l.grain, (h / 800.0).max(1.0)],
            v4(l.wb, l.ca),
            [
                l.sharpen,
                l.clarity,
                if l.mist > 0.001 { l.mist } else { 0.0 },
                l.fade,
            ],
            [l.bleach, l.outline * 0.012 * h, l.glow, l.glow_gamma],
            v4(l.shadow_tint, 0.0),
            v4(l.highlight_tint, 0.0),
            v4(l.outline_color, 0.0),
            v4(l.glow_color, 0.0),
            v4(l.backdrop, l.checker),
            [
                env_on as u32 as f32,
                env.vignette,
                if wrap_on { env.light_wrap } else { 0.0 },
                if env_on { env.glow } else { 0.0 },
            ],
            [
                if game_bloom {
                    env.game_bloom_strength
                } else {
                    0.0
                },
                0.0,
                0.0,
                0.0,
            ],
            if game_bloom {
                [0.070259, 0.181076, 0.300013, 0.448652]
            } else {
                [0.0; 4]
            },
            [g.contrast, g.sat, 0.0, 0.0],
            v4(g.shadow, 0.0),
            v4(g.high, 0.0),
        ];
        let black = post.black.clone();
        let e = t.env.as_ref().filter(|_| env_on);
        let env_out = e
            .map(|e| {
                if e.out_is_b == Some(true) {
                    e.b.view.clone()
                } else {
                    e.color.view.clone()
                }
            })
            .unwrap_or_else(|| black.clone());
        let env_soft = e
            .filter(|_| soft_on_env)
            .map_or_else(|| black.clone(), |e| e.soft[2].view.clone());
        let eb = |i: usize| {
            e.filter(|_| game_bloom)
                .map_or_else(|| black.clone(), |e| e.bloom[i].view.clone())
        };
        let (eb1, eb2, eb3, eb4) = (eb(1), eb(2), eb(3), eb(4));
        let bloom_v = if bloom_on {
            t.bloom[0].view.clone()
        } else {
            black.clone()
        };
        let soft_v = if soft_on {
            t.soft[0].view.clone()
        } else {
            black.clone()
        };
        let mist_v = if mist_on {
            t.mist[2].view.clone()
        } else {
            black.clone()
        };
        let comp = t.comp.view.clone();
        let textures = [
            &comp, &bloom_v, &soft_v, &mist_v, &env_out, &env_soft, &eb1, &eb2, &eb3, &eb4,
        ];

        let fx = l.frame_fx;
        let frame_on = env_on
            && (fx.halation > 0.001
                || fx.streak > 0.001
                || fx.leak > 0.001
                || fx.bars > 0.001
                || fx.scan > 0.001);
        if !frame_on {
            post.run(
                &device,
                &queue,
                enc,
                "final",
                target,
                format,
                Blend::None,
                true,
                &textures,
                &uniform,
            );
            return;
        }
        // the finished frame first, then the whole-frame finishes over it
        t.ensure_frame(&device);
        let (frame, hal, streak) = t.frame.as_ref().unwrap();
        post.run(
            &device,
            &queue,
            enc,
            "final",
            &frame.view,
            frame.format,
            Blend::None,
            true,
            &textures,
            &uniform,
        );
        if fx.halation > 0.001 {
            post.run(
                &device,
                &queue,
                enc,
                "frame_bright",
                &hal[0].view,
                HALF,
                Blend::None,
                true,
                &[&frame.view],
                &[[0.45, 0.0, 0.0, 0.0]],
            );
            post.blur_chain(&device, &queue, enc, hal);
        }
        let mut streak_v = black.clone();
        if fx.streak > 0.001 {
            let (a, b) = (&streak[0], &streak[1]);
            post.run(
                &device,
                &queue,
                enc,
                "frame_bright",
                &a.view,
                HALF,
                Blend::None,
                true,
                &[&frame.view],
                &[[0.6, 0.0, 0.0, 0.0]],
            );
            let (mut src, mut dst) = (a, b);
            for step in [1.0, 5.0, 25.0] {
                post.run(
                    &device,
                    &queue,
                    enc,
                    "streak",
                    &dst.view,
                    HALF,
                    Blend::None,
                    true,
                    &[&src.view],
                    &[[1.0 / a.w as f32, 1.0 / a.h as f32, step, 0.0]],
                );
                std::mem::swap(&mut src, &mut dst);
            }
            streak_v = src.view.clone();
        }
        let hal_v = if fx.halation > 0.001 {
            hal[0].view.clone()
        } else {
            black.clone()
        };
        let u = [
            [w, h, self.seed, 0.0],
            [fx.halation, 1.0 / hal.len() as f32, fx.streak, fx.leak],
            [fx.bars, fx.scan, 0.0, 0.0],
        ];
        post.run(
            &device,
            &queue,
            enc,
            "frame",
            target,
            format,
            Blend::None,
            true,
            &[&frame.view, &hal_v, &streak_v],
            &u,
        );
    }

    /// The background layer's targets for this size (wave 2 draws the scene into `color` + `depth`,
    /// then calls [`Cine::blur_env`]).
    pub fn env_targets(&mut self) -> Option<&mut crate::post::EnvTargets> {
        let device = self.device.clone();
        self.targets.as_mut().map(|t| t.ensure_env(&device))
    }

    /// cine.js renderEnv after the draw: the lens blur of the background from its depth.
    pub fn blur_env(&mut self, enc: &mut wgpu::CommandEncoder) {
        let (device, queue) = (self.device.clone(), self.queue.clone());
        let (h, fov) = (self.size().1 as f32, self.look.fov_deg * DEG);
        let fpx = (h / 2.0) / (fov / 2.0).tan();
        let k = self.lens_radius * fpx * self.env.blur;
        let (near, far, focus) = (
            self.env.near,
            self.env.far,
            self.lens_focus.max(self.env.near),
        );
        let Some(t) = self.targets.as_mut() else {
            return;
        };
        let (w, hh) = (t.width as f32, t.height as f32);
        let Some(e) = t.env.as_mut() else { return };
        if k < 1e-3 {
            e.out_is_b = Some(false);
            return;
        }
        let u = [[1.0 / w, 1.0 / hh, near, far], [focus, k, hh * 0.075, 64.0]];
        self.post.run(
            &device,
            &queue,
            enc,
            "env_blur",
            &e.a.view,
            HALF,
            Blend::None,
            true,
            &[&e.color.view, &e.depth_view],
            &u,
        );
        self.post.run(
            &device,
            &queue,
            enc,
            "env_smooth",
            &e.b.view,
            HALF,
            Blend::None,
            true,
            &[&e.a.view, &e.depth_view],
            &u,
        );
        e.out_is_b = Some(true);
    }

    /// Whether [`Cine::frame`] would draw now (so the window image is only taken when needed).
    pub fn wants_frame(&self, moving: bool) -> bool {
        if self.exporting || self.targets.is_none() {
            return false;
        }
        if !self.dirty && self.sample_index >= self.target_samples {
            return false;
        }
        !(moving && !self.dirty)
    }

    /// Whether there is a finished picture to repaint.
    pub fn has_picture(&self) -> bool {
        !self.exporting && self.targets.is_some() && self.sample_index > 0
    }

    /// Call once per animation frame with the window's image. Renders a few more samples while
    /// the picture converges; returns true when it drew (cine.js frame).
    pub fn frame(
        &mut self,
        out: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        interacting: bool,
        moving: bool,
    ) -> bool {
        if self.exporting || self.targets.is_none() {
            return false;
        }
        if !self.dirty && self.sample_index >= self.target_samples {
            return false;
        }
        if moving && !self.dirty {
            return false;
        }
        if self.dirty {
            self.dirty = false;
            self.sample_index = 0;
            self.prepare();
        }
        let first = self.sample_index == 0;
        // the sky light needs several directions before it reads as soft light, even while dragging
        let quick = if self.sky_amount > 0.001 {
            8
        } else if self.lens_radius > 0.0 {
            6
        } else if interacting {
            1
        } else {
            2
        };
        let n = if first { quick } else { self.batch };
        let count = n
            .min(self.target_samples.saturating_sub(self.sample_index))
            .max(1);
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.post.begin();
        self.render_samples(&mut enc, count);
        self.post_into(&mut enc, out, format, 1);
        self.queue.submit([enc.finish()]);
        true
    }

    /// Repaints the finished picture without new samples (cine.js redisplay).
    pub fn redisplay(&mut self, out: &wgpu::TextureView, format: wgpu::TextureFormat) {
        if self.exporting || self.targets.is_none() || self.sample_index == 0 {
            return;
        }
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.post.begin();
        self.post_into(&mut enc, out, format, 1);
        self.queue.submit([enc.finish()]);
    }

    /// More samples per frame when the GPU keeps up (cine.js tuneBatch).
    pub fn tune_batch(&mut self, frame_ms: f32) {
        if frame_ms > 34.0 {
            self.batch = (self.batch.max(2)) - 1;
        } else if frame_ms < 20.0 {
            self.batch = (self.batch + 1).min(12);
        }
    }

    // ------------------------------------------------------------ stills, thumbnails, video frames

    /// Starts a finished still at any size (renderStill). Then call [`Cine::still_batch`] until it
    /// returns true and [`Cine::finish_readback`]; [`Cine::end_still`] puts the preview back.
    pub fn begin_still(&mut self, width: u32, height: u32) -> Result<(), String> {
        if width > self.max_size || height > self.max_size {
            return Err(format!(
                "This GPU cannot render larger than {}px.",
                self.max_size
            ));
        }
        self.exporting = true;
        self.alloc_targets(width.max(1), height.max(1), 1);
        self.targets.as_mut().unwrap().out = None;
        self.targets.as_mut().unwrap().ensure_out(&self.device);
        self.sample_index = 0;
        self.prepare();
        Ok(())
    }

    pub fn still_cap(&self, samples: u32) -> u32 {
        samples.min(if self.float_ok { 4096 } else { 256 }).max(1)
    }

    /// Renders up to 4 more samples; at the end also the post chain and the copy for read-back.
    /// Returns the read-back buffer once all samples are in.
    pub fn still_batch(&mut self, samples: u32) -> Option<(wgpu::Buffer, u32, u32)> {
        let samples = self.still_cap(samples);
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.post.begin();
        let n = 4.min(samples.saturating_sub(self.sample_index));
        self.render_samples(&mut enc, n);
        if self.sample_index < samples {
            self.queue.submit([enc.finish()]);
            return None;
        }
        let out = self.encode_out(&mut enc);
        self.queue.submit([enc.finish()]);
        Some(out)
    }

    /// Post chain into the RGBA8 target and its copy into a mappable buffer.
    fn encode_out(&mut self, enc: &mut wgpu::CommandEncoder) -> (wgpu::Buffer, u32, u32) {
        let t = self.targets.as_mut().unwrap();
        t.ensure_out(&self.device);
        let out_view = t.out.as_ref().unwrap().view.clone();
        self.post_into(enc, &out_view, wgpu::TextureFormat::Rgba8Unorm, 2);
        let t = self.targets.as_ref().unwrap();
        let out = t.out.as_ref().unwrap();
        let (w, h) = (out.w, out.h);
        let row = (w * 4).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("read back"),
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &out.tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        (buf, w, h)
    }

    /// Back to the preview after a still (renderStill's finally).
    pub fn end_still(&mut self) {
        self.exporting = false;
        let (w, h) = self.canvas;
        if w > 0 {
            self.alloc_targets(w, h, 4);
        } else {
            self.targets = None;
        }
        self.dirty = true;
    }

    /// renderThumb: a small transparent picture (preset tiles, auto exposure), rendered now and
    /// returned as a read-back buffer. The preview restarts afterwards.
    pub fn thumb(
        &mut self,
        width: u32,
        height: u32,
        samples: u32,
        view: Option<ThumbView>,
    ) -> Option<(wgpu::Buffer, u32, u32)> {
        if self.exporting {
            return None;
        }
        let idx = match self
            .thumb_targets
            .iter()
            .position(|t| t.width == width && t.height == height)
        {
            Some(i) => i,
            None => {
                let mut t = Targets::new(&self.device, width, height, 1, self.accum_format());
                t.ensure_out(&self.device);
                self.thumb_targets.push(t);
                self.thumb_targets.len() - 1
            }
        };
        let saved_targets = self.targets.take();
        self.targets = Some(self.thumb_targets.swap_remove(idx));
        let saved = (
            self.orbit,
            self.look.fov_deg,
            self.look.roll,
            self.lens_radius,
            self.subject.center,
            self.focus_point,
        );
        let saved_env = self.env.on;
        self.env.on = false;
        let saved_light = self.env_light.take();
        // a tile with its own camera looks through it, not through the video studio's shot camera
        // (from the shot camera itself, tiles are sharp too: no lens)
        let saved_override = self.camera_override.take();
        if view.is_none() {
            self.camera_override = saved_override.map(|c| CameraOverride { lens_radius: 0.0, ..c });
        }
        self.lens_radius = 0.0;
        // a handful of samples is too few for the sky light: tiles use plain even ambient light
        let sky = (self.sky_amount, self.sky_visible, self.ambient_intensity);
        self.ambient_intensity += self.sky_amount * PI;
        self.sky_amount = 0.0;
        self.sky_visible = false;
        if let Some(v) = view {
            self.set_camera(v.position, v.target);
            self.look.fov_deg = v.fov_deg;
            self.look.roll = 0.0;
            self.focus_point = None;
            if let Some(c) = v.center {
                self.subject.center = c;
            }
        }
        self.sample_index = 0;
        self.prepare();
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.post.begin();
        let mut left = samples.max(1);
        while left > 0 {
            let n = left.min(FRAME_SLOTS as u32);
            self.render_samples(&mut enc, n);
            left -= n;
            if left > 0 {
                self.queue.submit([std::mem::replace(
                    &mut enc,
                    self.device.create_command_encoder(&Default::default()),
                )
                .finish()]);
                self.post.begin();
            }
        }
        let out = self.encode_out(&mut enc);
        self.queue.submit([enc.finish()]);

        let t = self.targets.take().unwrap();
        self.thumb_targets.push(t);
        self.targets = saved_targets;
        (
            self.orbit,
            self.look.fov_deg,
            self.look.roll,
            self.lens_radius,
            self.subject.center,
            self.focus_point,
        ) = saved;
        (self.sky_amount, self.sky_visible, self.ambient_intensity) = sky;
        self.env.on = saved_env;
        self.env_light = saved_light;
        self.camera_override = saved_override;
        self.sample_index = 0;
        self.dirty = true;
        Some(out)
    }

    /// Video: switch to export targets of this size (beginSequence).
    pub fn begin_sequence(&mut self, width: u32, height: u32) -> Result<(), String> {
        if width > self.max_size || height > self.max_size {
            return Err(format!(
                "This GPU cannot render larger than {}px.",
                self.max_size
            ));
        }
        self.exporting = true;
        self.alloc_targets(width, height, 1);
        self.targets.as_mut().unwrap().ensure_out(&self.device);
        Ok(())
    }

    /// One finished frame (renderSequenceFrame). `per_sample(cine, i, count)` runs before every
    /// sample so the caller can move the camera within the shutter time (motion blur).
    pub fn sequence_frame(
        &mut self,
        samples: u32,
        seed: f32,
        mut per_sample: Option<&mut dyn FnMut(&mut Cine, u32, u32)>,
    ) -> (wgpu::Buffer, u32, u32) {
        let samples = self.still_cap(samples);
        self.sample_index = 0;
        self.prepare();
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.post.begin();
        let mut slot_used = 0u64;
        for i in 0..samples {
            if let Some(cb) = per_sample.as_mut() {
                cb(self, i, samples);
                self.update_view_camera();
            }
            if slot_used == FRAME_SLOTS {
                self.queue.submit([std::mem::replace(
                    &mut enc,
                    self.device.create_command_encoder(&Default::default()),
                )
                .finish()]);
                self.post.begin();
                slot_used = 0;
            }
            let u = self.sample_uniform(self.sample_index);
            self.queue.write_buffer(
                &self.scene.frame_buf,
                slot_used * FRAME_STRIDE,
                bytemuck::bytes_of(&u),
            );
            let msaa = self.targets.as_ref().unwrap().msaa;
            self.scene.prepare_pipelines(&self.device, msaa);
            self.encode_sample(&mut enc, slot_used, &u);
            slot_used += 1;
        }
        let old = self.seed;
        self.seed = seed;
        let out = self.encode_out(&mut enc);
        self.seed = old;
        self.queue.submit([enc.finish()]);
        out
    }

    pub fn end_sequence(&mut self) {
        self.seed = 1.0;
        self.end_still();
    }

    /// The view and projection of the current camera (for overlays drawn on top: joints, guides).
    pub fn view_proj(&mut self) -> (Mat4, Mat4) {
        self.update_view_camera();
        (self.view.view(), self.view.proj)
    }

    /// The share of the character that is clipped to white in a thumbnail (app.js autoExposure's
    /// measure): pixels with alpha >= 200 whose brightest channel is >= 250.
    pub fn clipped_share(rgba: &[u8]) -> f32 {
        let (mut on, mut hot) = (0u32, 0u32);
        for p in rgba.chunks_exact(4) {
            if p[3] < 200 {
                continue;
            }
            on += 1;
            if p[0].max(p[1]).max(p[2]) >= 250 {
                hot += 1;
            }
        }
        if on > 0 { hot as f32 / on as f32 } else { 0.0 }
    }
}

/// Removes the row padding of a read-back (rows are 256-byte aligned).
pub fn unpad(data: &[u8], w: u32, h: u32) -> Vec<u8> {
    let row = ((w * 4).div_ceil(256) * 256) as usize;
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h as usize {
        out.extend_from_slice(&data[y * row..y * row + w as usize * 4]);
    }
    out
}

/// Crops straight-alpha RGBA tightly around pixels with alpha > 2 (app.js export trim).
pub fn trim(rgba: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (w as i64, h as i64, -1i64, -1i64);
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            if rgba[((y * w as i64 + x) * 4 + 3) as usize] > 2 {
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
    }
    if x1 < x0 || y1 < y0 {
        return (rgba.to_vec(), w, h);
    }
    let (nw, nh) = ((x1 - x0 + 1) as u32, (y1 - y0 + 1) as u32);
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    for y in y0..=y1 {
        let s = ((y * w as i64 + x0) * 4) as usize;
        out.extend_from_slice(&rgba[s..s + nw as usize * 4]);
    }
    (out, nw, nh)
}

/// PNG bytes of straight-alpha RGBA, top row first.
pub fn encode_png(rgba: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut wr = e.write_header().map_err(|e| e.to_string())?;
        wr.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_follows_a_body_a_pose_carries_out_of_view_and_only_then() {
        let at = |x: f32, y: f32| Landmarks { center: Vec3::new(x, y, 0.0), ..Landmarks::from_box(Vec3::new(x - 20.0, y - 65.0, -10.0), Vec3::new(x + 20.0, y + 65.0, 10.0)) };
        // a step aside: the camera stays
        assert_eq!(follow_shift(&at(0.0, 65.0), &at(10.0, 65.0)), None);
        // carried metres away (a clip placing the agent in its scene): the camera moves with it
        assert_eq!(follow_shift(&at(0.0, 65.0), &at(1160.0, 65.0)), Some(Vec3::new(1160.0, 0.0, 0.0)));
        assert_eq!(follow_shift(&at(0.0, 65.0), &at(0.0, 3000.0)), Some(Vec3::new(0.0, 2935.0, 0.0)));
        // a non-finite pose: never followed
        assert_eq!(follow_shift(&at(0.0, 65.0), &at(f32::NAN, 65.0)), None);
    }
}

#[cfg(test)]
mod framing_tests {
    use super::posed_width;

    #[test]
    fn posed_width_takes_the_side_the_camera_sees() {
        // a pose reaching 3 to the +X side (direction 4 of 16, yaw 90°) and 1 elsewhere
        let mut s = [1.0f32; crate::pose::SPREAD_DIRS];
        s[4] = 3.0;
        // seen from the front (yaw 0) +X is across the screen: twice the far side
        assert!((posed_width(&s, 0.0) - 6.0).abs() < 1e-5);
        // seen from the side (yaw 90°) it points at the camera: only the 1s count
        assert!((posed_width(&s, std::f32::consts::FRAC_PI_2) - 2.0).abs() < 1e-5);
        // not measured: nothing
        assert_eq!(posed_width(&[0.0; crate::pose::SPREAD_DIRS], 0.3), 0.0);
    }
}
