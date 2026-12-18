//! Video studio timing and measuring (video.js animAt, poseOnly, measure, bodyCenter).

use std::sync::Arc;

use glam::DVec3;
use huss_core::anim::Clip;

use super::rig::{Blend, Rig};
use super::shots::{HeightMap, Subject};

/// What happens after the chosen animation ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnimEnd {
    /// Carry on in the base idle (1.2.7 default).
    #[default]
    Idle,
    Hold,
    Loop,
}

impl AnimEnd {
    pub fn parse(s: &str) -> AnimEnd {
        match s {
            "hold" => AnimEnd::Hold,
            "loop" => AnimEnd::Loop,
            _ => AnimEnd::Idle,
        }
    }
}

/// The video settings that time the animation (settings.video).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoTiming {
    /// "Starts after", seconds.
    pub anim_delay: f64,
    pub speed: f64,
    /// Where in the animation it starts, 0..1.
    pub anim_start: f64,
    pub anim_end: AnimEnd,
    pub animate: bool,
}

impl Default for VideoTiming {
    fn default() -> Self {
        VideoTiming { anim_delay: 0.0, speed: 1.0, anim_start: 0.0, anim_end: AnimEnd::Idle, animate: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Chosen,
    Idle,
}

/// What the character is doing at a moment: clip `a` at `ta`, or handing over to `b` at `tb` by weight `w`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimAt {
    pub a: Which,
    pub ta: f64,
    pub b: Option<(Which, f64, f64)>,
}

fn ease(x: f64) -> f64 {
    x * x * (3.0 - 2.0 * x)
}

fn wrap(x: f64, len: f64) -> f64 {
    ((x % len) + len) % len
}

/// The chosen animation plays once, then the character carries on in its idle (video.js animAt).
/// `idle`: the base idle's duration and whether it is the chosen clip itself.
pub fn anim_at(t: f64, v: &VideoTiming, chosen_duration: f64, idle: Option<(f64, bool)>) -> AnimAt {
    let d = chosen_duration;
    let idle_d = idle.filter(|i| !i.1).map(|i| i.0);
    let idle_is_chosen = idle.is_some_and(|i| i.1);
    let first = v.anim_start * d;
    let local = (t.max(0.0) - v.anim_delay) * v.speed;
    if local < 0.0 {
        return match idle_d {
            Some(id) => AnimAt { a: Which::Idle, ta: wrap(t.max(0.0) * v.speed, id), b: None },
            None => AnimAt { a: Which::Chosen, ta: first, b: None },
        };
    }
    let tau = first + local;
    let lead = if idle_d.is_some() && v.anim_delay > 0.0 { 0.3f64.min(d * 0.2) } else { 0.0 };
    if local < lead {
        let id = idle_d.unwrap();
        return AnimAt { a: Which::Idle, ta: wrap(t.max(0.0) * v.speed, id), b: Some((Which::Chosen, tau.min(d), ease(local / lead))) };
    }
    if v.anim_end == AnimEnd::Loop || (v.anim_end == AnimEnd::Idle && idle_is_chosen) {
        return AnimAt { a: Which::Chosen, ta: wrap(tau, d), b: None };
    }
    let Some(id) = idle_d.filter(|_| v.anim_end != AnimEnd::Hold) else {
        return AnimAt { a: Which::Chosen, ta: tau.min(d), b: None };
    };
    let fade = 0.4f64.min(d * 0.3);
    let start = d - fade;
    if tau <= start {
        return AnimAt { a: Which::Chosen, ta: tau, b: None };
    }
    let ti = wrap(tau - start, id);
    let w = ease(((tau - start) / fade).min(1.0));
    if w >= 1.0 {
        AnimAt { a: Which::Idle, ta: ti, b: None }
    } else {
        AnimAt { a: Which::Chosen, ta: tau.min(d), b: Some((Which::Idle, ti, w)) }
    }
}

/// The animation side of the video studio: the chosen clip, the base idle it flows into, timing.
#[derive(Clone, Default)]
pub struct VideoAnim {
    pub chosen: Option<Arc<Clip>>,
    /// From analysis::find_idle.
    pub idle: Option<Arc<Clip>>,
    pub timing: VideoTiming,
    /// The Outro move: the character stands in its idle.
    pub outro: bool,
    /// The Poses timeline time, used when animate is off.
    pub pose_time: f32,
}

impl VideoAnim {
    fn clip(&self, w: Which) -> Option<&Arc<Clip>> {
        match w {
            Which::Chosen => self.chosen.as_ref(),
            Which::Idle => self.idle.as_ref(),
        }
    }

    pub fn anim_at(&self, t: f64) -> Option<AnimAt> {
        let c = self.chosen.as_ref()?;
        let idle = self.idle.as_ref().map(|i| (i.duration as f64, Arc::ptr_eq(i, c)));
        Some(anim_at(t, &self.timing, c.duration as f64, idle))
    }

    /// Poses the rig for a moment of the shot (video.js poseOnly; no skin smoothing).
    pub fn pose(&self, rig: &mut Rig, t: f64) {
        rig.sway_time = Some(t.max(0.0));
        if self.outro {
            if let Some(i) = &self.idle {
                let d = i.duration as f64;
                rig.pose_from(Some(i), wrap(t.max(0.0) * self.timing.speed, d) as f32, None);
                return;
            }
        }
        let Some(c) = self.chosen.clone() else {
            rig.pose_from(None, 0.0, None);
            return;
        };
        if !(self.timing.animate && c.duration > 0.0) {
            rig.pose_from(Some(&c), self.pose_time.min(c.duration), None);
            return;
        }
        let k = self.anim_at(t).unwrap();
        let a = self.clip(k.a).cloned();
        let next = k.b.and_then(|(w, tb, weight)| self.clip(w).map(|clip| (clip.clone(), tb, weight)));
        rig.pose_from(a.as_deref(), k.ta as f32, next.as_ref().map(|(clip, tb, weight)| Blend { clip, time: *tb as f32, weight: *weight as f32 }));
        if k.a == Which::Chosen {
            rig.time = k.ta as f32; // keeps the Poses timeline in step
        }
    }
}

/// The middle of the body: the hips, else the chest, else the middle of the pose.
pub fn body_center(rig: &Rig) -> DVec3 {
    match rig.pelvis_bone.or(rig.chest_bone) {
        Some(b) => rig.world_position(b),
        None => {
            let (lo, hi) = rig.pose_bounds();
            (lo + hi) / 2.0
        }
    }
}

/// Sizes up the character over the whole shot so the framing does not wobble (video.js measure()).
/// `length`: the shot length in seconds; `ground`: the character root's y (0); `metre`: units per
/// metre for Deadlock heroes. The rig is left posed at t = 0.
pub fn measure(rig: &mut Rig, anim: &VideoAnim, length: f64, ground: f64, metre: Option<f64>) -> Subject {
    let length = length.max(0.5);
    let mut samples = Vec::with_capacity(13);
    for i in 0..=12 {
        anim.pose(rig, (length * i as f64) / 12.0);
        samples.push(rig.landmarks());
    }
    let mid = |f: &dyn Fn(&super::rig::Landmarks) -> f64| {
        let mut a: Vec<f64> = samples.iter().map(f).collect();
        a.sort_by(|p, q| p.partial_cmp(q).unwrap_or(std::cmp::Ordering::Equal));
        a[a.len() >> 1]
    };
    let (feet, knee, pelvis, chest, chin, eyes, head_top) =
        (mid(&|l| l.feet), mid(&|l| l.knee), mid(&|l| l.pelvis), mid(&|l| l.chest), mid(&|l| l.chin), mid(&|l| l.eyes), mid(&|l| l.head_top));
    let height = ((head_top - ground) / Rig::REF_HEADTOP).max(1.0);
    let body_bottom = ((feet - ground) / height - 0.02).max(0.0);
    let k = Rig::REF_HEADTOP;
    let from = [0.0, Rig::REF_KNEE * k, Rig::REF_PELVIS * k, Rig::REF_CHEST * k, Rig::REF_CHIN * k, Rig::REF_EYES * k, k];
    let to = [feet, knee, pelvis, chest, chin, eyes, head_top].map(|y| (y - ground) / height);
    // the camera is centred on where the body is on average over the shot
    let (mut x, mut z, mut count) = (0.0, 0.0, 0usize);
    let mut t = 0.0;
    while t <= length + 1e-6 {
        anim.pose(rig, t);
        let p = body_center(rig);
        x += p.x;
        z += p.z;
        count += 1;
        t += 1.0 / 15.0;
    }
    anim.pose(rig, 0.0);
    Subject {
        anchor: DVec3::new(x / count as f64, ground, z / count as f64),
        height,
        body_bottom,
        map: Some(HeightMap { from, to }),
        metre,
    }
}
