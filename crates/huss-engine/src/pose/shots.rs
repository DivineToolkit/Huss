//! Camera moves for the video studio (1.2.7 shots.js).
//!
//! A shot never stores camera positions. It stores what the picture should look like over time,
//! measured against the character (tracked height, where it sits in the frame, how much the frame
//! shows, tilt), and the camera is solved from that for whatever skin is loaded.

use std::sync::OnceLock;

use glam::{DQuat, DVec3};

use super::math::{axis_angle, look_at_quat, qmul};

const DEG: f64 = std::f64::consts::PI / 180.0;

/// Smooth curve through (time, value) keys that never overshoots them (monotone cubic).
#[derive(Debug, Clone)]
pub struct Curve {
    x: Vec<f64>,
    y: Vec<f64>,
    h: Vec<f64>,
    m: Vec<f64>,
}

impl Curve {
    pub fn new(keys: &[(f64, f64)]) -> Curve {
        let n = keys.len();
        let x: Vec<f64> = keys.iter().map(|k| k.0).collect();
        let y: Vec<f64> = keys.iter().map(|k| k.1).collect();
        let mut h = vec![0.0; n.saturating_sub(1)];
        let mut d = vec![0.0; n.saturating_sub(1)];
        let mut m = vec![0.0; n];
        for i in 0..n.saturating_sub(1) {
            h[i] = x[i + 1] - x[i];
            d[i] = (y[i + 1] - y[i]) / h[i];
        }
        if n >= 2 {
            m[0] = d[0];
            m[n - 1] = d[n - 2];
        }
        for i in 1..n.saturating_sub(1) {
            if d[i - 1] * d[i] <= 0.0 {
                m[i] = 0.0;
            } else {
                let w1 = 2.0 * h[i] + h[i - 1];
                let w2 = h[i] + 2.0 * h[i - 1];
                m[i] = (w1 + w2) / (w1 / d[i - 1] + w2 / d[i]);
            }
        }
        Curve { x, y, h, m }
    }

    pub fn at(&self, t: f64) -> f64 {
        let (x, y, h, m) = (&self.x, &self.y, &self.h, &self.m);
        let n = x.len();
        if t <= x[0] {
            return y[0];
        }
        if t >= x[n - 1] {
            return y[n - 1];
        }
        let mut i = 0;
        while t > x[i + 1] {
            i += 1;
        }
        let s = (t - x[i]) / h[i];
        let (s2, s3) = (s * s, s * s * s);
        (2.0 * s3 - 3.0 * s2 + 1.0) * y[i] + (s3 - 2.0 * s2 + s) * h[i] * m[i] + (-2.0 * s3 + 3.0 * s2) * y[i + 1] + (s3 - s2) * h[i] * m[i + 1]
    }
}

fn lerp(a: f64, b: f64, k: f64) -> f64 {
    a + (b - a) * k
}

fn in_out(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * x * (x * (6.0 * x - 15.0) + 10.0)
}

/// Quick start, long soft landing.
fn settle(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(3)
}

pub const HERO_LENGTH: f64 = 5.85;

/// "Hero rise", measured frame by frame from the reference clip (see shots.js).
pub struct Hero {
    /// Frame heights per second the character slides down through the picture.
    pub speed: Curve,
    /// Size of the character in the picture relative to the first frame.
    pub scale: Curve,
    /// Camera tilt in degrees.
    pub pitch: Curve,
    aim_table: Vec<f64>,
    /// Ground-to-top of the reference character, in heights of the first frame.
    pub frames_tall: f64,
}

const AIM_DT: f64 = 1.0 / 480.0;

impl Hero {
    /// The height on the character at the centre of the picture, in heights of the first frame.
    pub fn aim(&self, t: f64) -> f64 {
        let n = self.aim_table.len();
        let x = t.clamp(0.0, HERO_LENGTH) / AIM_DT;
        let i = ((n - 2) as f64).min(x.floor()) as usize;
        self.aim_table[i] + (self.aim_table[i + 1] - self.aim_table[i]) * (x - i as f64)
    }
}

fn hero_focal() -> f64 {
    0.5 / (30.0 * DEG / 2.0).tan()
}

pub fn hero() -> &'static Hero {
    static H: OnceLock<Hero> = OnceLock::new();
    H.get_or_init(|| {
        let speed = Curve::new(&[
            (0.0, 0.14), (0.1, 0.27), (0.2, 0.32), (0.3, 0.42), (0.4, 0.46), (0.5, 0.5), (0.6, 0.57), (0.7, 0.62), (0.8, 0.65), (0.9, 0.69), (1.0, 0.72), (1.1, 0.77),
            (1.15, 0.88), (1.2, 1.08), (1.25, 1.38), (1.3, 1.62), (1.35, 1.84), (1.4, 2.1), (1.43, 2.25), (1.47, 1.98), (1.5, 1.65), (1.53, 1.15), (1.57, 0.82), (1.6, 0.73), (1.65, 0.71), (1.7, 0.71),
            (1.8, 0.66), (1.9, 0.54), (2.0, 0.49), (2.1, 0.48), (2.2, 0.46), (2.3, 0.42), (2.4, 0.35), (2.5, 0.26), (2.6, 0.16), (2.7, 0.07), (2.8, 0.05), (2.9, 0.04), (3.0, 0.02),
            (3.2, -0.01), (3.5, -0.04), (3.8, -0.064), (4.0, -0.07), (4.5, -0.07), (4.8, -0.056), (5.0, -0.041), (5.2, -0.02), (5.4, -0.012), (5.85, -0.012),
        ]);
        let scale = Curve::new(&[
            (0.0, 1.0), (0.4, 1.006), (0.8, 0.998), (1.0, 0.988), (1.1, 0.983), (1.2, 0.972), (1.3, 0.952), (1.4, 0.925), (1.5, 0.9), (1.6, 0.882), (1.7, 0.865),
            (1.85, 0.853), (2.0, 0.842), (2.3, 0.814), (2.6, 0.79), (3.0, 0.765), (3.5, 0.733), (4.0, 0.704), (4.5, 0.676), (5.0, 0.65), (5.5, 0.633), (5.85, 0.624),
        ]);
        let pitch = Curve::new(&[
            (0.0, -3.93), (0.1, -3.85), (0.2, -3.75), (0.3, -3.61), (0.4, -3.37), (0.5, -3.01), (0.6, -2.58), (0.7, -2.09), (0.8, -1.53), (0.9, -0.92),
            (1.0, -0.23), (1.1, 0.46), (1.2, 1.18), (1.3, 1.92), (1.4, 2.68), (1.5, 3.36), (1.6, 4.11), (1.7, 4.84), (1.8, 5.52), (1.9, 6.15), (2.0, 6.77), (2.1, 7.4),
            (2.2, 7.91), (2.3, 8.31), (2.4, 8.62), (2.5, 8.85), (2.6, 8.96), (2.7, 9.0), (2.8, 8.98), (2.9, 8.92), (3.0, 8.86), (3.3, 8.74), (3.5, 8.6), (3.7, 8.47),
            (4.0, 8.25), (4.3, 8.01), (4.5, 7.9), (4.8, 7.77), (5.1, 7.6), (5.4, 7.51), (5.6, 7.4), (5.85, 7.3),
        ]);
        let f = hero_focal();
        // integrate the measured speed at 480 Hz: the aim climbs v times the height the frame shows there
        let n = (HERO_LENGTH / AIM_DT).ceil() as usize + 2;
        let mut table = vec![0.0; n];
        let th0 = pitch.at(0.0) * DEG;
        let g0 = 0.922 - 0.5;
        let l0 = f * th0.cos();
        let cam0 = l0 * (g0 * th0.cos() - f * th0.sin()) / (f * th0.cos() + g0 * th0.sin());
        let mut y = cam0 + l0 * th0.tan();
        table[0] = y;
        for (i, slot) in table.iter_mut().enumerate().skip(1) {
            let t = (i as f64 - 0.5) * AIM_DT;
            y += speed.at(t) / (scale.at(t) * (pitch.at(t) * DEG).cos()) * AIM_DT;
            *slot = y;
        }
        let mut h = Hero { speed, scale, pitch, aim_table: table, frames_tall: 0.0 };
        // at 5.5 s the top of the reference character sits 11.5% below the top edge
        let th = h.pitch.at(5.5) * DEG;
        let shown = 1.0 / h.scale.at(5.5);
        let above = 0.5 - 0.115;
        h.frames_tall = h.aim(5.5) + above * f * shown / (f * th.cos() - above * th.sin());
        h
    })
}

/// "Orbit": the side-to-side path of the user's Deadlock openings, metres and degrees.
pub mod orbit {
    pub const LENGTH: f64 = 2.5;
    pub const OUT: f64 = 150.0 * 0.0254;
    pub const UP: f64 = 50.0 * 0.0254;
    pub const PITCH: f64 = -1.90915;
    pub const FOV: f64 = 60.0;
    pub const FROM: f64 = -90.0;
    pub const TO: f64 = 90.0;
    pub const REF_HEIGHT: f64 = 2.0;
}

/// What a shot asks for at a moment.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShotFrame {
    /// Height of the tracked point on the character, 0 = ground, 1 = top.
    pub py: f64,
    /// Where that point sits in the picture, 0 = top edge, 1 = bottom edge.
    pub sy: f64,
    /// How much the frame shows at the character, in character heights.
    pub vh: f64,
    /// Camera tilt in degrees (up is positive).
    pub pitch: f64,
    /// Degrees walked around the character.
    pub yaw: f64,
    pub sx: Option<f64>,
    pub roll: Option<f64>,
    pub lens: Option<f64>,
}

/// Maps a height on the reference body (Briar) onto the same body part of this skin (video measure()).
#[derive(Debug, Clone, PartialEq)]
pub struct HeightMap {
    pub from: [f64; 7],
    pub to: [f64; 7],
}

impl HeightMap {
    pub fn map(&self, x: f64) -> f64 {
        let (from, to) = (&self.from, &self.to);
        let slope = (to[6] - to[0]) / (from[6] - from[0]);
        if x <= from[0] {
            return to[0] + (x - from[0]) * slope;
        }
        if x >= from[6] {
            return to[6] + (x - from[6]) * slope;
        }
        let mut i = 0;
        while x > from[i + 1] {
            i += 1;
        }
        to[i] + (to[i + 1] - to[i]) * ((x - from[i]) / (from[i + 1] - from[i]))
    }
}

/// The character as the video moves see it (video.js measure()).
#[derive(Debug, Clone, PartialEq)]
pub struct Subject {
    /// The ground point under the character.
    pub anchor: DVec3,
    /// Ground to top, sized like Briar from the head top.
    pub height: f64,
    pub body_bottom: f64,
    pub map: Option<HeightMap>,
    /// App units per metre (Deadlock heroes), None for League.
    pub metre: Option<f64>,
}

/// The user's trims (video settings).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotOptions {
    /// Degrees around the character, 0 = front.
    pub side: f64,
    /// 1 = as designed.
    pub zoom: f64,
    /// Character heights.
    pub lift: f64,
    /// 0..1, Hero rise's pull-back stretch.
    pub reveal: f64,
    pub aspect: f64,
    pub blur: f64,
}

impl Default for ShotOptions {
    fn default() -> Self {
        ShotOptions { side: 0.0, zoom: 1.0, lift: 0.0, reveal: 0.0, aspect: 16.0 / 9.0, blur: 1.0 }
    }
}

pub struct Shot {
    pub name: &'static str,
    pub hint: &'static str,
    pub duration: f64,
    /// Vertical field of view, degrees.
    pub fov: f64,
    /// Measured in metres, not character heights (no subject.map).
    pub world: bool,
    /// The outro (character standing in its idle).
    pub outro: bool,
    pub at: fn(f64, Option<&Subject>, &ShotOptions) -> ShotFrame,
}

fn frame(py: f64, sy: f64, vh: f64, pitch: f64, yaw: f64) -> ShotFrame {
    ShotFrame { py, sy, vh, pitch, yaw, ..Default::default() }
}

fn hero_rise(t: f64, subject: Option<&Subject>, opt: &ShotOptions) -> ShotFrame {
    let h = hero();
    let shown = 1.0 / (h.frames_tall * h.scale.at(t));
    let mut aim = h.aim(t) / h.frames_tall;
    let mut vh = shown;
    let reveal = opt.reveal.clamp(0.0, 1.0);
    if reveal > 0.0 {
        let first = 1.0 / h.frames_tall;
        let last = 1.0 / (h.frames_tall * h.scale.at(5.5));
        let body_bottom = subject.map(|s| s.body_bottom).unwrap_or(0.0).clamp(0.0, 0.6);
        let last_wanted = last.max(h.aim(5.5) / h.frames_tall + last / 2.0 - (body_bottom - 0.008));
        vh = first * (shown / first).powf(1.0 + reveal * ((last_wanted / first).ln() / (last / first).ln() - 1.0));
        aim -= (vh - shown) / 2.0;
    }
    ShotFrame { lens: Some(vh / shown), ..frame(aim, 0.5, vh, h.pitch.at(t), 0.0) }
}

fn orbit_at(t: f64, subject: Option<&Subject>, _: &ShotOptions) -> ShotFrame {
    let tt = subject.map(|s| s.height).filter(|&h| h != 0.0 && !h.is_nan()).unwrap_or(1.0);
    let metre = subject.and_then(|s| s.metre).filter(|&m| m != 0.0 && !m.is_nan()).unwrap_or(tt / orbit::REF_HEIGHT);
    let th = orbit::PITCH * DEG;
    let f = 0.5 / (orbit::FOV * DEG / 2.0).tan();
    let shown = orbit::OUT / th.cos() / f;
    frame(((orbit::UP + orbit::OUT * th.tan()) * metre) / tt, 0.5, (shown * metre) / tt, orbit::PITCH, lerp(orbit::FROM, orbit::TO, t / orbit::LENGTH))
}

/// Every move, in the order the studio lists them.
pub static SHOTS: &[Shot] = &[
    Shot {
        name: "Hero rise",
        hint: "A slow creep up from the ground, a fast whip up to the body, a soft landing on a low hero angle, then a slow drift out",
        duration: HERO_LENGTH,
        fov: 30.0,
        world: false,
        outro: false,
        at: hero_rise,
    },
    Shot {
        name: "Push in",
        hint: "A slow move from full body to a waist-up frame",
        duration: 5.0,
        fov: 30.0,
        world: false,
        outro: false,
        at: |t, _, _| {
            let k = in_out(t / 5.0);
            frame(lerp(0.5, 0.74, k), 0.5, lerp(1.25, 0.6, k), lerp(1.0, 4.0, k), lerp(-4.0, 4.0, k))
        },
    },
    Shot {
        name: "Pull back",
        hint: "Opens on the face and reveals the whole character",
        duration: 5.0,
        fov: 30.0,
        world: false,
        outro: false,
        at: |t, _, _| {
            let k = settle(t / 5.0);
            frame(lerp(0.9, 0.5, k), 0.5, lerp(0.3, 1.25, k), lerp(0.0, 3.0, k), lerp(8.0, 0.0, k))
        },
    },
    Shot {
        name: "Orbit",
        hint: "Half a circle around the front, from the right side to the left, at chest height",
        duration: orbit::LENGTH,
        fov: orbit::FOV,
        world: true,
        outro: false,
        at: orbit_at,
    },
    Shot {
        name: "Low sweep",
        hint: "A low, heroic arc that rises as it comes around to the front",
        duration: 5.5,
        fov: 30.0,
        world: false,
        outro: false,
        at: |t, _, _| {
            let k = settle(t / 5.5);
            frame(lerp(0.5, 0.62, k), 0.5, lerp(0.9, 1.05, k), lerp(16.0, 7.0, k), lerp(-42.0, 6.0, k))
        },
    },
    Shot {
        name: "Crane down",
        hint: "Comes down from above the head to eye level",
        duration: 5.0,
        fov: 30.0,
        world: false,
        outro: false,
        at: |t, _, _| {
            let k = settle(t / 5.0);
            frame(lerp(0.92, 0.62, k), 0.5, lerp(0.5, 1.0, k), lerp(-28.0, 1.0, k), lerp(-10.0, 0.0, k))
        },
    },
    Shot {
        name: "Outro",
        hint: "A still, full-body frame with the character standing in idle in the right third",
        duration: 5.0,
        fov: 50.0,
        world: false,
        outro: true,
        at: |_, _, _| ShotFrame { sx: Some(0.705), lens: Some(1.0), ..frame(0.0, 0.82, 1.5, -3.0, 0.0) },
    },
];

pub fn shot(name: &str) -> Option<&'static Shot> {
    SHOTS.iter().find(|s| s.name == name)
}

/// The camera for one moment of a shot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotCamera {
    pub position: DVec3,
    /// Camera orientation (looks down its own -Z, +Y up), roll included.
    pub quaternion: DQuat,
    pub target: DVec3,
    /// Vertical field of view, degrees.
    pub fov: f64,
    /// Focus distance.
    pub focus: f64,
    /// Lens radius, scene units.
    pub lens: f64,
    /// Degrees around the character.
    pub yaw: f64,
}

/// Solves the camera for a shot at `time` (shots.js shotCamera).
pub fn shot_camera(shot: &Shot, time: f64, subject: &Subject, opt: &ShotOptions) -> ShotCamera {
    let mut k = (shot.at)(time.clamp(0.0, shot.duration), Some(subject), opt);
    // moves are written on the reference body: map moves the frame's edges onto the same body parts
    if let (Some(map), false) = (&subject.map, shot.world) {
        let top = map.map(k.py + k.sy * k.vh);
        let bottom = map.map(k.py - (1.0 - k.sy) * k.vh);
        let vh = (top - bottom).max(1e-3);
        k.vh = vh;
        k.py = bottom + (1.0 - k.sy) * vh;
    }
    let tt = subject.height;
    let f = 0.5 / (shot.fov * DEG / 2.0).tan();
    let th = k.pitch * DEG;
    let (cos, sin) = (th.cos(), th.sin());
    let shown = k.vh * tt;
    let dist = f * shown;
    let l = dist * cos;
    let g = k.sy - 0.5;
    let py = k.py * tt;
    let cam_y = py + l * (g * cos - f * sin) / (f * cos + g * sin);

    let a = (opt.side + k.yaw) * DEG;
    let away = DVec3::new(a.sin(), 0.0, a.cos());
    let right = DVec3::new(a.cos(), 0.0, -a.sin());
    let forward = DVec3::new(-away.x * cos, sin, -away.z * cos);
    let mut position = subject.anchor + away * l;
    position.y = subject.anchor.y + cam_y;
    position += right * (-((k.sx.unwrap_or(0.5)) - 0.5) * opt.aspect * shown);
    let mut target = position + forward * dist;
    position = (position - target) * opt.zoom + target;
    let lift = opt.lift * tt;
    position.y += lift;
    target.y += lift;

    let mut quaternion = look_at_quat(position, target, DVec3::Y);
    if let Some(roll) = k.roll.filter(|&r| r != 0.0 && !r.is_nan()) {
        quaternion = qmul(quaternion, axis_angle(DVec3::Z, roll * DEG));
    }
    ShotCamera {
        position,
        quaternion,
        target,
        fov: shot.fov,
        focus: dist * opt.zoom,
        lens: 0.0092 * tt * k.lens.unwrap_or(1.0) * opt.zoom * opt.blur,
        yaw: opt.side + k.yaw,
    }
}

/// video.js cameraAt: the studio's length is stretched onto the shot's own duration.
pub fn camera_at(shot: &Shot, t: f64, length: f64, subject: &Subject, opt: &ShotOptions) -> ShotCamera {
    let length = length.max(0.5);
    shot_camera(shot, t.clamp(0.0, length) * shot.duration / length, subject, opt)
}
