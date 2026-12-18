//! Moods (time of day and weather) and studio backdrops, verbatim from 1.2.7 env.js MOODS / STUDIOS.

use glam::Vec3;

#[derive(Debug, Clone, Copy)]
pub struct Sun {
    pub color: &'static str,
    pub power: f32,
    /// Degrees above the horizon.
    pub up: f32,
    pub glow: f32,
    pub disc: f32,
    pub haze: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Grade {
    pub contrast: f32,
    pub sat: f32,
    pub shadow: &'static str,
    pub high: &'static str,
    pub split: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Moon {
    pub color: &'static str,
    /// Radius in degrees.
    pub size: f32,
    pub up: f32,
    /// Degrees from straight behind the character.
    pub side: f32,
    pub glow: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Mood {
    pub name: &'static str,
    pub tint: &'static str,
    pub bright: f32,
    pub sat: f32,
    pub sky_top: &'static str,
    pub sky_low: &'static str,
    pub fog: f32,
    pub fog_color: &'static str,
    pub clouds: f32,
    pub cloud_color: &'static str,
    pub cloud_shade: f32,
    pub sun: Sun,
    pub ambient: f32,
    pub glow: f32,
    pub grade: Grade,
    pub moon: Option<Moon>,
}

const fn sun(color: &'static str, power: f32, up: f32, glow: f32, disc: f32, haze: f32) -> Sun {
    Sun { color, power, up, glow, disc, haze }
}
const fn grade(contrast: f32, sat: f32, shadow: &'static str, high: &'static str, split: f32) -> Grade {
    Grade { contrast, sat, shadow, high, split }
}

#[rustfmt::skip]
pub const MOODS: [Mood; 9] = [
    Mood { name: "Cinematic", tint: "#fff4e8", bright: 1.06, sat: 0.94, sky_top: "#27528f", sky_low: "#cddbe8", fog: 0.00006, fog_color: "#cdd8e2", clouds: 0.4, cloud_color: "#fffaf2", cloud_shade: 0.15,
        sun: sun("#ffe2c0", 1.3, 34.0, 0.6, 5.0, 0.5), ambient: 0.45, glow: 0.3, grade: grade(1.07, 0.97, "#1e6f8c", "#ffb878", 0.3), moon: None },
    Mood { name: "Golden hour", tint: "#ffcb98", bright: 0.9, sat: 0.98, sky_top: "#35589a", sky_low: "#ffb47a", fog: 0.00013, fog_color: "#f2a877", clouds: 0.45, cloud_color: "#ffc592", cloud_shade: 0.25,
        sun: sun("#ff9a50", 1.4, 9.0, 1.3, 7.0, 1.2), ambient: 0.38, glow: 0.7, grade: grade(1.09, 1.02, "#3a4fa0", "#ffa650", 0.38), moon: None },
    Mood { name: "Blue hour", tint: "#8c9fe0", bright: 0.6, sat: 0.82, sky_top: "#0a1a40", sky_low: "#c9708a", fog: 0.00011, fog_color: "#7a7aa6", clouds: 0.42, cloud_color: "#d08a9c", cloud_shade: 0.45,
        sun: sun("#ff9478", 0.6, 3.0, 1.0, 0.0, 0.8), ambient: 0.44, glow: 0.5, grade: grade(1.06, 0.95, "#1d3fa8", "#ff9aa6", 0.42), moon: None },
    Mood { name: "Misty dawn", tint: "#e9eff3", bright: 0.88, sat: 0.62, sky_top: "#8da2b8", sky_low: "#e0e7eb", fog: 0.0005, fog_color: "#d7dfe5", clouds: 0.8, cloud_color: "#e8ecef", cloud_shade: 0.1,
        sun: sun("#fff0d6", 0.75, 16.0, 1.0, 3.0, 1.4), ambient: 0.66, glow: 0.8, grade: grade(0.97, 0.86, "#4a6c7e", "#fff2d6", 0.25), moon: None },
    Mood { name: "Stormy", tint: "#b6c2d0", bright: 0.6, sat: 0.6, sky_top: "#161d27", sky_low: "#6d7884", fog: 0.00018, fog_color: "#5b6570", clouds: 1.0, cloud_color: "#8d96a1", cloud_shade: 0.95,
        sun: sun("#dfe8f5", 0.5, 48.0, 0.15, 0.0, 0.1), ambient: 0.56, glow: 0.2, grade: grade(1.15, 0.82, "#10334c", "#cfe0f0", 0.36), moon: None },
    Mood { name: "Moonlit", tint: "#8fa6dc", bright: 0.6, sat: 0.6, sky_top: "#05070f", sky_low: "#17233f", fog: 0.00008, fog_color: "#17233f", clouds: 0.3, cloud_color: "#26355a", cloud_shade: 0.3,
        sun: sun("#a9c3ff", 0.5, 42.0, 0.0, 0.0, 0.0), ambient: 0.26, glow: 0.5, grade: grade(1.1, 0.9, "#0a2a70", "#bcd0ff", 0.4),
        moon: Some(Moon { color: "#dfe8ff", size: 3.2, up: 16.0, side: -9.0, glow: 0.45 }) },
    Mood { name: "Overcast", tint: "#cdd6e0", bright: 0.74, sat: 0.7, sky_top: "#7f8996", sky_low: "#b9c0c8", fog: 0.00014, fog_color: "#b9c0c8", clouds: 1.0, cloud_color: "#c6ccd4", cloud_shade: 0.35,
        sun: sun("#e6ecf5", 0.3, 60.0, 0.0, 0.0, 0.0), ambient: 0.75, glow: 0.2, grade: grade(1.0, 0.9, "#3a4a5a", "#e8eef5", 0.15), moon: None },
    Mood { name: "Natural", tint: "#ffffff", bright: 1.0, sat: 1.0, sky_top: "#3f73b8", sky_low: "#c8d8ea", fog: 0.00004, fog_color: "#c8d8ea", clouds: 0.3, cloud_color: "#ffffff", cloud_shade: 0.1,
        sun: sun("#fff4e4", 1.15, 48.0, 0.3, 4.0, 0.2), ambient: 0.5, glow: 0.15, grade: grade(1.0, 1.0, "#000000", "#000000", 0.0), moon: None },
    // matched to the user's Deadlock openings (the tutorial map's Storage street)
    Mood { name: "Cool street", tint: "#e8eefc", bright: 1.3, sat: 1.0, sky_top: "#2c4f86", sky_low: "#9fb4d0", fog: 0.00004, fog_color: "#9fb4d0", clouds: 0.3, cloud_color: "#ffffff", cloud_shade: 0.1,
        sun: sun("#e6eeff", 1.0, 40.0, 0.3, 4.0, 0.2), ambient: 0.9, glow: 0.15, grade: grade(1.0, 1.0, "#000000", "#000000", 0.0), moon: None },
];

/// A mood by name; unknown names fall back to Cinematic (video.js: a mood saved by an older version).
pub fn mood(name: &str) -> &'static Mood {
    MOODS.iter().find(|m| m.name == name).unwrap_or(&MOODS[0])
}

#[derive(Debug, Clone, Copy)]
pub struct Studio {
    pub key: &'static str,
    pub label: &'static str,
    pub wall_top: &'static str,
    pub wall_low: &'static str,
    pub haze: &'static str,
    pub smoke: f32,
    pub floor: &'static str,
    pub pool: &'static str,
    pub pool_size: f32,
    pub pool_power: f32,
    pub ring: &'static str,
    pub ring_r: f32,
    pub ring_power: f32,
}

#[rustfmt::skip]
pub const STUDIOS: [Studio; 6] = [
    Studio { key: "amber", label: "Amber Hand", wall_top: "#07080a", wall_low: "#3a2312", haze: "#c56a26", smoke: 0.55, floor: "#2a2420", pool: "#ffb36b", pool_size: 260.0, pool_power: 0.55, ring: "#ffab4a", ring_r: 92.0, ring_power: 0.9 },
    Studio { key: "sapphire", label: "Sapphire Flame", wall_top: "#05070c", wall_low: "#10243e", haze: "#2f79c9", smoke: 0.55, floor: "#1c222b", pool: "#8fc2ff", pool_size: 260.0, pool_power: 0.5, ring: "#5fb0ff", ring_r: 92.0, ring_power: 0.9 },
    Studio { key: "select", label: "Hero select", wall_top: "#0a0d0c", wall_low: "#24302b", haze: "#7f9a86", smoke: 0.45, floor: "#24282a", pool: "#f2e6c8", pool_size: 300.0, pool_power: 0.45, ring: "#d9c7a0", ring_r: 92.0, ring_power: 0.55 },
    Studio { key: "occult", label: "Occult", wall_top: "#06050a", wall_low: "#24123a", haze: "#8a45d6", smoke: 0.65, floor: "#1e1a26", pool: "#d6b0ff", pool_size: 240.0, pool_power: 0.5, ring: "#b47bff", ring_r: 92.0, ring_power: 0.95 },
    Studio { key: "ember", label: "Ember", wall_top: "#080404", wall_low: "#3a0c08", haze: "#d6351c", smoke: 0.7, floor: "#241614", pool: "#ff7a4d", pool_size: 240.0, pool_power: 0.55, ring: "#ff5a2e", ring_r: 92.0, ring_power: 1.0 },
    Studio { key: "smoke", label: "Smoke", wall_top: "#0b0b0c", wall_low: "#2b2b2e", haze: "#8d8f96", smoke: 0.8, floor: "#262628", pool: "#ffffff", pool_size: 280.0, pool_power: 0.4, ring: "#e6e6e6", ring_r: 92.0, ring_power: 0.35 },
];

pub const STUDIO_RADIUS: f32 = 1500.0;
pub const STUDIO_HEIGHT: f32 = 2200.0;

/// A studio by key ("amber"); unknown keys give Hero select (env.js loadStudio).
pub fn studio(key: &str) -> &'static Studio {
    STUDIOS.iter().find(|s| s.key == key).unwrap_or(&STUDIOS[2])
}

/// "#rrggbb" as 0..1 display values.
pub fn hex(s: &str) -> Vec3 {
    let n = u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap_or(0);
    Vec3::new(((n >> 16) & 255) as f32 / 255.0, ((n >> 8) & 255) as f32 / 255.0, (n & 255) as f32 / 255.0)
}

pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// "#rrggbb" as linear RGB (three.js Color.set with colour management).
pub fn linear(s: &str) -> Vec3 {
    let c = hex(s);
    Vec3::new(srgb_to_linear(c.x), srgb_to_linear(c.y), srgb_to_linear(c.z))
}

/// video.js updateSceneLight `lean`: a grade colour's chroma, in display values.
pub fn lean(s: &str, amount: f32) -> Vec3 {
    let c = hex(s);
    let l = 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z;
    (c - Vec3::splat(l)) * (amount * 0.35)
}
