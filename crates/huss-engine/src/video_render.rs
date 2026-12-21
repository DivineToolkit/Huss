//! The video studio's renderer (1.2.7 video.js: poseAt, measure, cameraAt, applyCamera, exportVideo's
//! frame loop). Platform free: the page drives it through `web_video` (wasm), native tools call it
//! directly (examples/video.rs).
//!
//! One frame:
//! 1. the rig is posed for the frame's time (`pose::VideoAnim`: wait, crossfade, idle/hold/loop, outro),
//!    "Smooth bends" applied, and the subject (centre, radius) handed to the renderer (app.js updateSubject);
//! 2. the shot camera for that time (`pose::shots::camera_at`, subject measured once over the whole shot)
//!    becomes the renderer's camera, with its lens and focus distance (the focus pull);
//! 3. `Cine::sequence_frame` takes `video.quality` samples; with motion blur on, every sample moves the
//!    camera to its own moment inside a 180 degree shutter (half a frame), as 1.2.7 did;
//! 4. the frame is read back as RGBA8, straight alpha, and flipped to bottom row first for the encoder.
//!
//! Settings come from the renderer's own settings (`cine.settings.video`, `model.smooth`), so the page
//! sets them once with `Engine.setSettings`.

use crate::cine::{CameraOverride, Cine};
use crate::look::Subject as CineSubject;
use crate::pose::shots::{self, ShotCamera, ShotOptions, Subject};
use crate::pose::video::{AnimEnd, VideoAnim, VideoTiming, measure};
use crate::pose::{find_idle, Rig};
use glam::{Quat, Vec3};
use huss_core::anim::Clip;
use serde_json::Value;
use std::cell::RefCell;
use std::sync::Arc;

/// Deadlock heroes are at a fixed scale: units per metre (huss_deadlock::hero::DEADLOCK_SCALE).
pub const DEADLOCK_METRE: f64 = 75.0;

/// settings.video, read the way video.js reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoOpts {
    pub shot: String,
    /// Seconds (at least 0.5).
    pub length: f64,
    pub side: f64,
    pub zoom: f64,
    pub lift: f64,
    pub reveal: f64,
    /// Lens blur of the move (0 = no lens).
    pub blur: f64,
    /// Background blur (x5 = the environment layer's blur).
    pub bg_blur: f64,
    pub vignette: f64,
    pub motion_blur: bool,
    pub fps: f64,
    pub width: u32,
    pub height: u32,
    /// Samples per frame (Draft 8, High 24, Best 64).
    pub quality: u32,
    /// "mp4", "mov" (transparent) or "edit" (ProRes 422 for After Effects).
    pub format: String,
    pub timing: VideoTiming,
    /// settings.model.smooth ("Smooth bends").
    pub smooth: f64,
}

impl Default for VideoOpts {
    fn default() -> Self {
        Self::from_settings(&Value::Null, 1.0)
    }
}

/// "1920x1080" as numbers, 1920x1080 when unreadable (video.js size()).
pub fn parse_size(s: &str) -> (u32, u32) {
    let mut it = s.split('x').map(|n| n.trim().parse::<u32>().ok());
    match (it.next().flatten(), it.next().flatten(), it.next()) {
        (Some(w), Some(h), None) if w > 0 && h > 0 => (w, h),
        _ => (1920, 1080),
    }
}

impl VideoOpts {
    /// From a settings.video object (missing keys take 1.2.7's defaults) and model.smooth.
    pub fn from_settings(v: &Value, smooth: f64) -> Self {
        let f = |k: &str, d: f64| v.get(k).and_then(Value::as_f64).unwrap_or(d);
        let b = |k: &str, d: bool| v.get(k).and_then(Value::as_bool).unwrap_or(d);
        let s = |k: &str, d: &str| v.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
        let shot = s("shot", "Hero rise");
        let shot = if shots::shot(&shot).is_some() { shot } else { "Hero rise".into() };
        let (width, height) = parse_size(&s("size", "1920x1080"));
        VideoOpts {
            shot,
            length: f("length", 5.85).max(0.5),
            side: f("side", 0.0),
            zoom: f("zoom", 1.0),
            lift: f("lift", 0.0),
            reveal: f("reveal", 0.0),
            blur: f("blur", 1.0),
            bg_blur: f("bgBlur", 1.0),
            vignette: f("vignette", 0.3),
            motion_blur: b("motionBlur", true),
            fps: f("fps", 60.0).max(1.0),
            width,
            height,
            quality: f("quality", 24.0).max(1.0) as u32,
            format: s("format", "mp4"),
            timing: VideoTiming {
                anim_delay: f("animDelay", 0.0),
                speed: f("speed", 1.0),
                anim_start: f("animStart", 0.0),
                anim_end: AnimEnd::parse(&s("animEnd", "idle")),
                animate: b("animate", true),
            },
            smooth,
        }
    }

    /// round(length * fps), at least 1 (exportVideo).
    pub fn frames(&self) -> u32 {
        ((self.length * self.fps).round() as u32).max(1)
    }

    /// The transparent MOV renders the character alone (no map behind it).
    pub fn transparent(&self) -> bool {
        self.format == "mov"
    }

    pub fn shot(&self) -> &'static shots::Shot {
        shots::shot(&self.shot).unwrap_or(&shots::SHOTS[0])
    }

    fn shot_options(&self, aspect: f64) -> ShotOptions {
        ShotOptions { side: self.side, zoom: self.zoom, lift: self.lift, reveal: self.reveal, aspect, blur: self.blur }
    }
}

/// The frame number's seed for the film grain (exportVideo: 1 + (f % 613) * 0.731).
pub fn frame_seed(f: u32) -> f32 {
    1.0 + (f % 613) as f32 * 0.731
}

/// The moment sample `i` of `count` looks at, inside a shutter of `shutter` seconds centred on `t`.
pub fn sample_time(t: f64, i: u32, count: u32, shutter: f64) -> f64 {
    t + ((i as f64 + 0.5) / count.max(1) as f64 - 0.5) * shutter
}

/// RGBA rows top first -> bottom first (what the encoder and 1.2.7's readRenderTargetPixels give).
pub fn flip_rows(rgba: &mut [u8], w: u32, h: u32) {
    let row = w as usize * 4;
    let h = h as usize;
    for y in 0..h / 2 {
        let (a, b) = rgba.split_at_mut((h - 1 - y) * row);
        a[y * row..y * row + row].swap_with_slice(&mut b[..row]);
    }
}

/// A shot camera as the renderer's camera (video.js applyCamera): the lens is a fifth of the move's
/// lens and only there while the move has any blur.
pub fn camera_override(cam: &ShotCamera, blur: f64) -> CameraOverride {
    CameraOverride {
        position: cam.position.as_vec3(),
        rotation: Quat::from_xyzw(cam.quaternion.x as f32, cam.quaternion.y as f32, cam.quaternion.z as f32, cam.quaternion.w as f32),
        target: cam.target.as_vec3(),
        fov_deg: cam.fov as f32,
        lens_radius: if blur > 0.001 { (cam.lens * 0.2) as f32 } else { 0.0 },
        focus: (cam.focus as f32).max(0.01),
    }
}

/// The video studio's state: the animations, the timing and the subject measured once. The rig is the page's
/// own (web_pose.rs), passed in: the user's pose sliders and joint tweaks stay on top of the animation.
#[derive(Default)]
pub struct VideoRender {
    pub anim: VideoAnim,
    pub opts: VideoOpts,
    pub subject: Option<Subject>,
    /// Deadlock heroes: moves measured in metres use the game's scale.
    pub deadlock: bool,
    /// What the environment layer was before a transparent export turned it off.
    env_was: Option<bool>,
}

/// The model's base idle among `clips` (app.js idleClips + video.js findIdle): a Deadlock hero takes the first
/// of the game's standing idles it has; else every idle (not frenzy, exits, transitions or variants) whose end
/// meets its start, best named first.
pub fn auto_idle(clips: &[Arc<Clip>], deadlock: bool) -> Option<usize> {
    let names: Vec<&str> = clips.iter().map(|c| c.name.as_str()).collect();
    if deadlock {
        let found = crate::pose::analysis::DEADLOCK_IDLES.iter().find_map(|p| {
            let r = regex_lite::Regex::new(&format!("(?i){p}")).ok()?;
            names.iter().position(|n| r.is_match(n))
        });
        if found.is_some() {
            return found;
        }
    }
    let idle = regex_lite::Regex::new("(?i)idle").unwrap();
    let skip = regex_lite::Regex::new(r"(?i)frenzy|exit|to_?idle|_in\d*$|_var\d*$").unwrap();
    let list: Vec<usize> = (0..names.len()).filter(|&i| idle.is_match(names[i]) && !skip.is_match(names[i])).collect();
    let named: Vec<(&str, &Clip)> = list.iter().map(|&i| (names[i], &*clips[i])).collect();
    find_idle(&named).map(|k| list[k])
}

/// After the rig was posed: skin matrices, smooth bends and the subject to the renderer (app.js updateSubject).
/// The page does this with web_pose::push; native tools with this.
pub fn push_pose(cine: &mut Cine, rig: &mut Rig, smooth: f64) {
    cine.set_skin_matrices(rig.skin_matrices());
    cine.set_morphed(rig.morphed());
    if rig.refine(smooth) {
        cine.set_deformed(rig.refined_mesh());
    } else {
        cine.set_deformed(None);
    }
    let (lo, hi) = rig.pose_bounds();
    cine.set_subject(CineSubject {
        center: ((lo + hi) * 0.5).as_vec3(),
        anchor: Vec3::ZERO,
        radius: rig.radius as f32,
        height: rig.height as f32,
        ground_y: 0.0,
    });
}

impl VideoRender {
    pub fn new(deadlock: bool) -> Self {
        VideoRender { deadlock, ..Default::default() }
    }

    /// The opts from the renderer's settings (call when the settings changed).
    pub fn read_settings(&mut self, cine: &Cine) {
        self.opts = VideoOpts::from_settings(&cine.settings.video, cine.settings.model.smooth as f64);
        self.anim.timing = self.opts.timing;
        self.anim.outro = self.opts.shot().outro;
    }

    /// The animation picked in Poses (None: the bind pose), the base idle, and the Poses timeline time used
    /// when "Play the animation" is off. Pass the same Arc for both when the idle is the chosen clip.
    pub fn set_clips(&mut self, chosen: Option<Arc<Clip>>, idle: Option<Arc<Clip>>, pose_time: f32) {
        self.anim.chosen = chosen;
        self.anim.idle = idle;
        self.anim.pose_time = pose_time;
    }

    /// video.js measure(): sizes the character up over the whole shot, then poses it at 0.
    pub fn measure(&mut self, rig: &mut Rig) -> &Subject {
        let metre = self.deadlock.then_some(DEADLOCK_METRE);
        let s = measure(rig, &self.anim, self.opts.length, 0.0, metre);
        self.subject = Some(s);
        self.subject.as_ref().unwrap()
    }

    /// The shot camera at `t` seconds of the studio's length (video.js cameraAt).
    pub fn camera_at(&self, t: f64) -> Option<ShotCamera> {
        let s = self.subject.as_ref()?;
        let o = &self.opts;
        Some(shots::camera_at(o.shot(), t, o.length, s, &o.shot_options(o.width as f64 / o.height as f64)))
    }

    /// Poses the rig for `t` (video.js poseOnly); push it to the renderer afterwards.
    pub fn pose(&self, rig: &mut Rig, t: f64) {
        self.anim.pose(rig, t.clamp(0.0, self.opts.length));
    }

    /// video.js applyCamera: the shot camera, the background's blur and the corner darkening.
    pub fn apply_camera(&self, cine: &mut Cine, t: f64) {
        let Some(cam) = self.camera_at(t) else { return };
        cine.set_camera_override(Some(camera_override(&cam, self.opts.blur)));
        cine.env.blur = (self.opts.bg_blur * 5.0) as f32;
        cine.env.vignette = self.opts.vignette as f32;
        cine.invalidate();
    }

    /// Back to the orbit camera (video.js leave). The page re-poses its picture afterwards.
    pub fn leave(&mut self, cine: &mut Cine) {
        cine.set_camera_override(None);
    }

    /// Starts an export (cine.beginSequence + measure). A transparent MOV turns the map off.
    pub fn begin(&mut self, cine: &mut Cine, rig: &mut Rig) -> Result<u32, String> {
        self.read_settings(cine);
        cine.begin_sequence(self.opts.width, self.opts.height)?;
        if self.opts.transparent() {
            self.env_was = Some(cine.env.on);
            cine.env.on = false;
        }
        self.measure(rig);
        Ok(self.opts.frames())
    }

    /// The time of frame `f`.
    pub fn frame_time(&self, f: u32) -> f64 {
        f as f64 / self.opts.fps
    }

    /// Renders frame `f` after the rig was posed (`pose(rig, frame_time(f))` + push): the shot camera, the
    /// samples (each at its own moment of the shutter when motion blur is on), the post chain and the copy for
    /// read-back (rows padded, top first).
    pub fn encode_frame(&self, cine: &mut Cine, f: u32) -> (wgpu::Buffer, u32, u32) {
        let dt = 1.0 / self.opts.fps;
        let t = f as f64 * dt;
        self.apply_camera(cine, t);
        // a 180 degree shutter, as film cameras use
        let shutter = if self.opts.motion_blur { 0.5 * dt } else { 0.0 };
        let (samples, seed) = (self.opts.quality, frame_seed(f));
        if shutter > 0.0 {
            let mut per = |c: &mut Cine, i: u32, n: u32| {
                if let Some(cam) = self.camera_at(sample_time(t, i, n, shutter)) {
                    c.set_camera_override(Some(camera_override(&cam, self.opts.blur)));
                }
            };
            cine.sequence_frame(samples, seed, Some(&mut per))
        } else {
            cine.sequence_frame(samples, seed, None)
        }
    }

    /// Ends an export: the preview targets come back, and the map if a MOV had turned it off.
    pub fn end(&mut self, cine: &mut Cine) {
        if cine.is_exporting() {
            cine.end_sequence();
        }
        if let Some(on) = self.env_was.take() {
            cine.env.on = on;
        }
    }
}

/// Reads an encoded frame back: RGBA8 straight alpha, bottom row first (what `video_frame` takes).
pub async fn read_frame(device: &wgpu::Device, buf: &wgpu::Buffer, w: u32, h: u32) -> Result<Vec<u8>, String> {
    // straight from the mapped rows, bottom row first, in one copy (unpad + flip_rows)
    crate::readback::read_mapped(device, buf, |data| unpad_flipped(data, w, h)).await
}

/// unpad, with the rows put bottom first.
pub fn unpad_flipped(data: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (row, padded) = (w as usize * 4, ((w * 4).div_ceil(256) * 256) as usize);
    let mut out = Vec::with_capacity(row * h as usize);
    for y in (0..h as usize).rev() {
        out.extend_from_slice(&data[y * padded..y * padded + row]);
    }
    out
}

/// Native tools: poses, pushes and renders frame `f` and reads it back.
pub async fn render_frame(c: &RefCell<Cine>, rig: &mut Rig, v: &VideoRender, f: u32) -> Result<Vec<u8>, String> {
    v.pose(rig, v.frame_time(f));
    let (buf, w, h) = {
        let mut cine = c.borrow_mut();
        cine.backdrop.set_time(v.frame_time(f));
        push_pose(&mut cine, rig, v.opts.smooth);
        v.encode_frame(&mut cine, f)
    };
    let device = c.borrow().device.clone();
    read_frame(&device, &buf, w, h).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opts_defaults_and_frames() {
        let o = VideoOpts::default();
        assert_eq!(o.shot, "Hero rise");
        assert_eq!((o.width, o.height), (1920, 1080));
        assert_eq!(o.fps, 60.0);
        assert_eq!(o.quality, 24);
        assert!(o.motion_blur);
        // 5.85 s at 60 fps
        assert_eq!(o.frames(), 351);
        let o = VideoOpts::from_settings(&serde_json::json!({ "length": 0.1, "fps": 24, "size": "1080x1920", "shot": "Nope", "format": "mov" }), 0.0);
        assert_eq!(o.frames(), 12); // length is at least 0.5 s
        assert_eq!((o.width, o.height), (1080, 1920));
        assert_eq!(o.shot, "Hero rise");
        assert!(o.transparent());
    }

    #[test]
    fn shutter_and_seed() {
        // 4 samples over a half-frame shutter at 60 fps sit at -3/8 .. +3/8 of the shutter around t
        let s = 0.5 / 60.0;
        let ts: Vec<f64> = (0..4).map(|i| sample_time(1.0, i, 4, s)).collect();
        assert!((ts[0] - (1.0 - 0.375 * s)).abs() < 1e-12);
        assert!((ts[3] - (1.0 + 0.375 * s)).abs() < 1e-12);
        assert!((frame_seed(0) - 1.0).abs() < 1e-6);
        assert!((frame_seed(614) - (1.0 + 0.731)).abs() < 1e-5);
    }

    #[test]
    fn flips_rows() {
        let mut px: Vec<u8> = (0..3 * 2 * 4).map(|i| i as u8).collect();
        flip_rows(&mut px, 2, 3);
        assert_eq!(&px[0..8], &[16, 17, 18, 19, 20, 21, 22, 23]);
        assert_eq!(&px[8..16], &[8, 9, 10, 11, 12, 13, 14, 15]);
        assert_eq!(&px[16..24], &[0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn unpads_bottom_first() {
        // 2x3, rows padded to 256 bytes
        let mut data = vec![0u8; 256 * 3];
        for y in 0..3 {
            for i in 0..8 {
                data[y * 256 + i] = (y * 8 + i) as u8;
            }
        }
        let px = unpad_flipped(&data, 2, 3);
        assert_eq!(px.len(), 24);
        assert_eq!(&px[0..8], &[16, 17, 18, 19, 20, 21, 22, 23]);
        assert_eq!(&px[16..24], &[0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("1280x720"), (1280, 720));
        assert_eq!(parse_size("bad"), (1920, 1080));
        assert_eq!(parse_size("0x5"), (1920, 1080));
    }
}
