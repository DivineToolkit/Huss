//! Picture-mode camera framing (app.js frameShot, setAngle, onFocalChange; settings.js ANGLES).

use glam::DVec3;

use super::rig::Landmarks;

const DEG: f64 = std::f64::consts::PI / 180.0;

/// The framing presets, in the order the panel shows them: (name, short label).
pub const FRAMINGS: &[(&str, &str)] = &[("Full body", "Full"), ("Thumbnail", "Thumbnail"), ("Waist up", "Waist"), ("Bust", "Bust"), ("Close-up", "Face")];

/// Camera angle presets: (name, turn degrees, height degrees, description).
pub const ANGLES: &[(&str, f64, f64, &str)] = &[
    ("Front", 0.0, 3.0, "Straight on"),
    ("Left 3/4", -32.0, 6.0, "Turned to the left"),
    ("Right 3/4", 32.0, 6.0, "Turned to the right"),
    ("Hero (low)", 20.0, -16.0, "Low, looking up"),
    ("From above", -20.0, 26.0, "High, looking down"),
    ("Side", 85.0, 4.0, "Profile"),
    ("Back 3/4", 150.0, 8.0, "Over the shoulder"),
];

/// Direction from the target toward the camera for a turn / height in degrees (app.js angleDir).
/// Same convention as camera::Orbit (yaw = turn, pitch = height).
pub fn angle_dir(turn: f64, height: f64) -> DVec3 {
    let (t, h) = (turn * DEG, height * DEG);
    DVec3::new(t.sin() * h.cos(), h.sin(), t.cos() * h.cos())
}

pub fn angle(name: &str) -> Option<DVec3> {
    ANGLES.iter().find(|a| a.0 == name).map(|a| angle_dir(a.1, a.2))
}

/// Vertical field of view (degrees) of a focal length (35 mm full frame, 24 mm tall).
pub fn fov_of_focal(focal: f64) -> f64 {
    2.0 * (12.0 / focal).atan() / DEG
}

/// Changing focal length keeps the subject the same size: the camera steps back by new / old.
pub fn focal_change_distance(distance: f64, old_focal: f64, new_focal: f64) -> f64 {
    distance * (new_focal / old_focal)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Framing {
    pub target: DVec3,
    pub position: DVec3,
    pub distance: f64,
    /// Orbit limits (H * 0.05 .. H * 60).
    pub min_distance: f64,
    pub max_distance: f64,
}

/// Frames the body for a preset, on the body's own landmarks (app.js frameShot).
/// `bounds`: Rig::pose_bounds. `fov`: vertical, degrees. `aspect`: the export's width / height.
/// `dir`: from the target toward the camera; None resets to the default angle (18, 4).
pub fn frame_shot(kind: &str, l: &Landmarks, bounds: (DVec3, DVec3), fov: f64, aspect: f64, dir: Option<DVec3>) -> Framing {
    let h = l.height;
    let head_h = (l.head_top - l.chin).max(1e-3);
    let size = bounds.1 - bounds.0;
    // (top, bottom, toHead, wide)
    let (top, bottom, to_head, wide) = match kind {
        "Full body" => (l.top + 0.05 * h, l.feet - 0.05 * h, 0.0, true),
        "Thumbnail" => (l.head_top + 0.06 * h, l.feet + 0.5 * (l.knee - l.feet), 0.5, false),
        "Waist up" => (l.head_top + 0.06 * h, l.knee + 0.4 * (l.pelvis - l.knee), 0.5, false),
        "Bust" => (l.head_top + 0.35 * head_h, l.chest - 0.35 * (l.chest - l.pelvis), 0.75, false),
        "Close-up" => (l.head_top + 0.25 * head_h, l.chin - 0.65 * head_h, 1.0, false),
        _ => (l.head_top + 0.06 * h, l.knee, 0.5, false),
    };
    let lerp = |a: f64, b: f64, k: f64| a + (b - a) * k;
    let target = DVec3::new(lerp(l.center.0, l.head.x, to_head), (top + bottom) / 2.0, lerp(l.center.1, l.head.z, to_head));
    let fit_h = top - bottom;
    let fit_w = if wide { size.x.max(size.z) * 1.1 } else { 0.0 };
    let tan = (fov * DEG / 2.0).tan();
    let mut dist = (fit_h / 2.0 / tan).max(fit_w / 2.0 / (tan * aspect));
    if !dist.is_finite() || dist <= 0.0 {
        dist = h * 4.0;
    }
    let dir = dir.unwrap_or_else(|| angle_dir(18.0, 4.0));
    Framing { target, position: target + dir * dist, distance: dist, min_distance: h * 0.05, max_distance: h * 60.0 }
}

/// Pose tile camera (app.js generatePoseThumbs): position, target for a 16 degree lens on a 176x208 card.
pub fn pose_tile_view(bounds: (DVec3, DVec3)) -> (DVec3, DVec3, f64) {
    let dir = DVec3::new((18.0 * DEG).sin() * (5.0 * DEG).cos(), (5.0 * DEG).sin(), (18.0 * DEG).cos() * (5.0 * DEG).cos());
    let fov = 16.0;
    let tan = (fov * DEG / 2.0).tan();
    let aspect = 176.0 / 208.0;
    let size = bounds.1 - bounds.0;
    let center = (bounds.0 + bounds.1) / 2.0;
    let dist = ((size.y * 1.3) / 2.0 / tan).max((size.x.max(size.z) * 1.3) / 2.0 / (tan * aspect));
    (center + dir * dist, center, fov)
}

/// A waist-up (span >= 0.6) or head-and-shoulders view from `dir` (target toward camera), for the
/// look and preset tiles (app.js previewView). Returns (position, target).
pub fn preview_view(l: &Landmarks, dir: DVec3, fov: f64, span: f64) -> (DVec3, DVec3) {
    let head_h = (l.head_top - l.chin).max(1e-3);
    let close = span < 0.6;
    let top = l.head_top + if close { 0.3 * head_h } else { 0.06 * l.height };
    let bottom = if close { l.chest - 0.35 * (l.chest - l.pelvis) } else { l.knee + 0.4 * (l.pelvis - l.knee) };
    let k = if close { 0.8 } else { 0.5 };
    let lerp = |a: f64, b: f64, k: f64| a + (b - a) * k;
    let target = DVec3::new(lerp(l.center.0, l.head.x, k), (top + bottom) / 2.0, lerp(l.center.1, l.head.z, k));
    (target + dir * ((top - bottom) / 2.0 / (fov * DEG / 2.0).tan()), target)
}
