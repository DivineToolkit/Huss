//! Colour helpers (thumbcomp.js): HSL both ways, hex, the accent shift.

use crate::model::Rgb;

/// The template's design pink: what the accent colour replaces (thumbextras.js DESIGN).
pub const DESIGN: Rgb = [239.0, 131.0, 156.0];

/// [h 0..360, s 0..1, l 0..1] (thumbcomp.js rgbToHsl).
pub fn rgb_to_hsl(c: [f64; 3]) -> [f64; 3] {
    let (r, g, b) = (c[0] / 255.0, c[1] / 255.0, c[2] / 255.0);
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let l = (mx + mn) / 2.0;
    let d = mx - mn;
    if d == 0.0 {
        return [0.0, 0.0, l];
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    // JS % keeps the sign of the dividend, as Rust's % does
    let h = if mx == r {
        ((g - b) / d) % 6.0
    } else if mx == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [(h * 60.0 + 360.0) % 360.0, s, l]
}

/// Back to 0..255 (rounded, clamped) (thumbcomp.js hslToRgb).
pub fn hsl_to_rgb(hsl: [f64; 3]) -> [f64; 3] {
    let [h, s, l] = hsl;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [js_round(((r + m) * 255.0).clamp(0.0, 255.0)), js_round(((g + m) * 255.0).clamp(0.0, 255.0)), js_round(((b + m) * 255.0).clamp(0.0, 255.0))]
}

/// JavaScript's Math.round (halves go up, also for negatives).
pub fn js_round(v: f64) -> f64 {
    (v + 0.5).floor()
}

/// A Uint8ClampedArray store: clamped, rounded half to even, NaN is 0.
pub fn clamp_u8(v: f64) -> u8 {
    if v.is_nan() || v <= 0.0 {
        return 0;
    }
    if v >= 255.0 {
        return 255;
    }
    let f = v.floor();
    let d = v - f;
    let r = if d > 0.5 {
        f + 1.0
    } else if d < 0.5 {
        f
    } else if f % 2.0 == 0.0 {
        f
    } else {
        f + 1.0
    };
    r as u8
}

/// "#rrggbb" (or "#rgb"-less: like the JS, only six digits are read) to [r, g, b].
pub fn hex_to_rgb(hex: &str) -> Rgb {
    let s = hex.trim().trim_start_matches('#');
    // parseInt reads the leading hex digits and stops at the first other character
    let digits: String = s.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    let n = u64::from_str_radix(&digits, 16).unwrap_or(0) as u32;
    [((n >> 16) & 255) as f64, ((n >> 8) & 255) as f64, (n & 255) as f64]
}

pub fn rgb_to_hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", js_round(c[0]) as i64, js_round(c[1]) as i64, js_round(c[2]) as i64)
}

/// The colour change that turns the design colour into the accent: hue turned by the difference, saturation moved by
/// it, lightness kept; greys (s < .05) stay (thumbcomp.js accentShift). None accent = no change.
#[derive(Debug, Clone, Copy)]
pub struct Shift {
    delta: Option<(f64, f64)>,
}

impl Shift {
    pub fn none() -> Self {
        Shift { delta: None }
    }
    pub fn new(design: Rgb, accent: Option<Rgb>) -> Self {
        match accent {
            None => Shift::none(),
            Some(a) => {
                let d = rgb_to_hsl(design);
                let a = rgb_to_hsl(a);
                Shift { delta: Some((a[0] - d[0], a[1] - d[1])) }
            }
        }
    }
    pub fn apply(&self, c: Rgb) -> Rgb {
        let Some((dh, ds)) = self.delta else { return c };
        let h = rgb_to_hsl(c);
        if h[1] < 0.05 {
            return c;
        }
        hsl_to_rgb([(h[0] + dh + 360.0) % 360.0, (h[1] + ds).clamp(0.0, 1.0), h[2]])
    }
}

/// JS Number to string for the few places a number becomes part of a key (shortest round trip, like JS).
pub fn js_num(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e21 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}
