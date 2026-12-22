//! Settings -> light and picture values (cine.js `apply`), kept as plain numbers so they can be
//! checked against 1.2.7 without a GPU.

use glam::Vec3;
use huss_core::settings::{Settings, hex_display, hex_linear};
use std::f32::consts::PI;

const DEG: f32 = PI / 180.0;

pub const TONES: [(&str, u32); 5] = [
    ("neutral", 0),
    ("aces", 1),
    ("agx", 2),
    ("none", 3),
    ("deadlock", 4),
];
pub const BACKDROPS: [(&str, &str); 5] = [
    ("dark", "#0c0c10"),
    ("grey", "#3b3b42"),
    ("light", "#e8e8ee"),
    ("checker", "#000000"),
    ("gradient", "#5a5a63"),
];

/// The character's size, from the pose (app.js updateSubject -> cine.setSubject).
#[derive(Debug, Clone, Copy)]
pub struct Subject {
    pub center: Vec3,
    pub anchor: Vec3,
    pub radius: f32,
    pub height: f32,
    pub ground_y: f32,
}

impl Default for Subject {
    fn default() -> Self {
        Self {
            center: Vec3::new(0.0, 1.0, 0.0),
            anchor: Vec3::ZERO,
            radius: 2.0,
            height: 2.0,
            ground_y: 0.0,
        }
    }
}

/// Whole-frame finishes (only drawn with a scene background).
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameFx {
    pub halation: f32,
    pub streak: f32,
    pub leak: f32,
    pub bars: f32,
    pub scan: f32,
}

/// Everything `apply(settings)` sets, in 1.2.7's units.
#[derive(Debug, Clone)]
pub struct Look {
    // camera / lens
    pub fov_deg: f32,
    pub roll: f32,
    pub lens_radius: f32,
    // character (lookUniforms)
    pub relight: f32,
    pub tex_gain: f32,
    pub rim_a: (Vec3, Vec3, f32), // colour, view-space direction, power
    pub rim_b: (Vec3, Vec3, f32),
    pub roughness: f32,
    pub game_shine: f32,
    pub game_edge: f32,
    /// ZZZ parts shaded as skowt.cc does (else the game's own port); HUSS_ZZZ_SHADING=game turns it off.
    pub game_skowt: bool,
    // lights (three.js physical units: intensity PI lights a white surface to 1.0)
    pub key_color: Vec3,
    pub key_intensity: f32,
    pub key_shadow: bool,
    pub fill_color: Vec3,
    pub fill_intensity: f32,
    pub ambient_color: Vec3,
    pub ambient_intensity: f32,
    pub sky_color: Vec3,
    pub sky_amount: f32,
    pub sky_visible: bool,
    pub key_az: f32,
    pub key_el: f32,
    pub follow: bool,
    pub shadow_soft: f32,
    pub ground_on: bool,
    pub ground_opacity: f32,
    pub ground_shadows: bool,
    // final pass
    pub exposure: f32,
    pub tone: u32,
    pub contrast: f32,
    pub saturation: f32,
    pub wb: Vec3,
    pub shadow_tint: Vec3,
    pub highlight_tint: Vec3,
    pub bloom: f32,
    pub bloom_threshold: f32,
    pub sharpen: f32,
    pub clarity: f32,
    pub grain: f32,
    pub ca: f32,
    pub fade: f32,
    pub bleach: f32,
    pub frame_fx: FrameFx,
    pub mist: f32,
    pub outline: f32,
    pub outline_color: Vec3,
    pub glow: f32,
    pub glow_color: Vec3,
    pub glow_gamma: f32,
    pub soft: bool,
    pub backdrop: Vec3,
    pub checker: f32,
    pub target_samples: u32,
    // dof focus rule (app.js onPrepare)
    pub focus_mode: FocusMode,
    pub focus_distance_m: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusMode {
    /// The head joint (or the target without one).
    Face,
    /// `dof.distance` metres from the camera.
    Point,
    /// The orbit target.
    Target,
}

impl Default for Look {
    fn default() -> Self {
        Look::from_settings(&Settings::default(), &Subject::default(), 0.0, true)
    }
}

fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::from(a)
}

impl Look {
    /// cine.js `apply(s)`. `auto_ev` is app.js's per-skin exposure correction, `float_ok` whether
    /// 32-bit float accumulation is available (it caps the samples at 4096, else 256).
    pub fn from_settings(s: &Settings, sub: &Subject, auto_ev: f32, float_ok: bool) -> Look {
        let (l, h, g, x) = (&s.light, &s.highlights, &s.grade, &s.fx);
        let fov_deg = 2.0 * (12.0 / s.camera.focal).atan() / DEG;
        let fstop = 8.0 * (0.3f32 / 8.0).powf(s.dof.blur);
        let lens_radius = if s.dof.enabled && s.dof.blur > 0.001 {
            (s.camera.focal / fstop / 2.0 / 1000.0) * (sub.height / 1.7)
        } else {
            0.0
        };
        let rim = |color: &str, amount: f32, angle: f32| {
            let c = v3(hex_linear(color)) * (amount * h.amount);
            let d = Vec3::new((angle * DEG).cos(), (angle * DEG).sin(), -0.45).normalize();
            (c, d, 6.0 - 4.8 * h.width)
        };
        let soft = if l.shadows { l.soft } else { 0.0 };
        let sky_amount = l.ambient * soft;
        let chroma = |hex: &str, amount: f32| {
            let c = v3(hex_display(hex));
            let lum = 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z;
            (c - lum) * (amount * 0.35)
        };
        let tone = TONES.iter().find(|t| t.0 == g.tone).map_or(0, |t| t.1);
        let backdrop = BACKDROPS
            .iter()
            .find(|b| b.0 == s.view.backdrop)
            .map_or("#0c0c10", |b| b.1);
        Look {
            fov_deg,
            roll: s.camera.roll * DEG,
            lens_radius,
            relight: l.relight,
            tex_gain: 1.0,
            rim_a: rim(&h.color_a, h.strength_a, h.angle_a),
            rim_b: rim(&h.color_b, h.strength_b, h.angle_b),
            roughness: 1.0 - 0.65 * h.shine,
            game_shine: h.game_shine,
            game_edge: h.game_edge,
            game_skowt: h.game_skowt > 0.5 && std::env::var("HUSS_ZZZ_SHADING").map_or(true, |v| v != "game"),
            key_color: v3(hex_linear(&l.key_color)),
            key_intensity: l.key * PI,
            key_shadow: l.shadows,
            fill_color: v3(hex_linear(&l.fill_color)),
            fill_intensity: l.fill * PI,
            ambient_color: v3(hex_linear(&l.ambient_color)),
            ambient_intensity: l.ambient * (1.0 - soft) * PI,
            sky_color: v3(hex_linear(&l.ambient_color)),
            sky_amount,
            sky_visible: sky_amount > 0.001,
            key_az: l.key_az * DEG,
            key_el: l.key_el * DEG,
            follow: l.follow,
            shadow_soft: if l.shadows { l.shadow_soft } else { 0.0 },
            ground_on: l.shadows && l.ground > 0.001,
            ground_opacity: l.ground,
            ground_shadows: l.shadows,
            exposure: 2f32.powf(g.exposure + auto_ev),
            tone,
            contrast: g.contrast,
            saturation: g.saturation,
            wb: Vec3::new(
                1.0 + 0.22 * g.temperature - 0.08 * g.tint,
                1.0 + 0.12 * g.tint,
                1.0 - 0.22 * g.temperature - 0.08 * g.tint,
            ),
            shadow_tint: chroma(&g.shadow_tint, g.split),
            highlight_tint: chroma(&g.highlight_tint, g.split),
            bloom: x.bloom,
            bloom_threshold: x.bloom_threshold,
            sharpen: x.detail * 0.9,
            clarity: x.detail * 0.3,
            grain: x.grain * 0.16,
            ca: x.fringe * 0.03,
            fade: x.fade,
            bleach: g.bleach,
            frame_fx: FrameFx {
                halation: x.halation,
                streak: x.streak,
                leak: x.leak,
                bars: x.bars,
                scan: x.scan,
            },
            mist: x.mist * 0.55,
            outline: x.outline,
            outline_color: v3(hex_display(&x.outline_color)),
            glow: x.glow,
            glow_color: v3(hex_display(&x.glow_color)),
            glow_gamma: 2.4 - 2.0 * x.glow_size,
            soft: x.glow > 0.001 || x.detail > 0.001,
            backdrop: v3(hex_display(backdrop)),
            checker: match s.view.backdrop.as_str() {
                "checker" => 1.0,
                "gradient" => 2.0,
                _ => 0.0,
            },
            target_samples: (if float_ok { 4096 } else { 256 })
                .min((s.quality.samples as i64).max(1) as u32),
            focus_mode: match s.dof.focus.as_str() {
                "face" => FocusMode::Face,
                "point" => FocusMode::Point,
                _ => FocusMode::Target,
            },
            focus_distance_m: s.dof.distance,
        }
    }
}

/// Radical inverse in base `b` (cine.js `halton`).
pub fn halton(mut i: u32, b: u32) -> f32 {
    let (mut f, mut r) = (1.0f64, 0.0f64);
    while i > 0 {
        f /= b as f64;
        r += f * (i % b) as f64;
        i /= b;
    }
    r as f32
}

pub const R2A: f64 = 0.7548776662466927;
pub const R2B: f64 = 0.5698402909980532;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_127() {
        let sub = Subject {
            height: 170.0,
            ..Default::default()
        };
        let l = Look::from_settings(&Settings::default(), &sub, 0.0, true);
        // fov = 2 atan(12/70)
        assert!((l.fov_deg - 19.4560).abs() < 1e-3, "{}", l.fov_deg);
        // fstop = 8 * (0.3/8)^0.45 = 1.82562; radius = 70/fstop/2/1000 * 100
        assert!((l.lens_radius - 1.91718).abs() < 1e-3, "{}", l.lens_radius);
        assert!((l.key_intensity - PI).abs() < 1e-6);
        assert!((l.ambient_intensity - 0.6 * 0.1 * PI).abs() < 1e-5);
        assert!((l.sky_amount - 0.54).abs() < 1e-6);
        assert!((l.roughness - (1.0 - 0.65 * 0.25)).abs() < 1e-6);
        assert!((l.rim_a.2 - 3.6).abs() < 1e-6);
        assert_eq!(l.target_samples, 192);
        assert!((l.sharpen - 0.315).abs() < 1e-6 && (l.clarity - 0.105).abs() < 1e-6);
        // 2.0 defaults have no glow/mist (1.2.7: mist 0.18 -> 0.099)
        assert!(l.mist.abs() < 1e-6);
        assert!((l.grain - 0.056).abs() < 1e-6);
        assert!(l.soft);
        assert_eq!(l.backdrop, Vec3::new(12.0, 12.0, 16.0) / 255.0);
    }

    #[test]
    fn halton_values() {
        assert_eq!(halton(1, 2), 0.5);
        assert_eq!(halton(3, 2), 0.75);
        assert!((halton(1, 3) - 1.0 / 3.0).abs() < 1e-7);
        assert!((halton(5, 3) - 7.0 / 9.0).abs() < 1e-7);
    }
}
