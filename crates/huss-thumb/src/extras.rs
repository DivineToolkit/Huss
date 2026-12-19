//! What the editor adds to the template (thumbextras.js): title styles, extra lines of text, badges, the champion's
//! icon, an arrow and a circle, the finishing grade and where YouTube draws over a thumbnail. Colours given as
//! "accent" (the design pink) follow the accent colour like the champion title does.

use crate::color::{hex_to_rgb, Shift, DESIGN};
use crate::compositor::Resources;
use crate::edits::{ExtraDef, Finish, LayerEdit};
use crate::fonts::shape;
use crate::model::*;
use crate::raster::*;
use crate::text::{color, draw_text, fitted, Box2, Drawn, Mat};
use serde_json::json;
use std::f64::consts::PI;
use tiny_skia::{FillRule, LineCap, LineJoin, Mask, Paint, PathBuilder, Point, RadialGradient, Rect, SpreadMode, Stroke as Pen};

/* ---------- title styles ---------- */
fn shadow(opacity: f64, distance: f64, size: f64) -> Shadow {
    Shadow { color: Some([0.0; 3]), opacity: Some(opacity), blend: Some("normal".into()), angle: Some(90.0), distance, size, choke: 0.0 }
}
fn glow(c: Rgb, opacity: f64, size: f64) -> Glow {
    Glow { color: Some(c), opacity: Some(opacity), blend: Some("linear dodge".into()), size, choke: 0.0, source: None, range: Some(0.5) }
}
fn solid(c: Rgb) -> SolidFill {
    SolidFill { color: Some(c), opacity: Some(1.0), blend: Some("normal".into()) }
}

/// (name, label, description) of every title style (TITLE_STYLES).
pub const TITLE_STYLES: [(&str, &str, &str); 6] = [
    ("template", "Template", "As designed in the PSD"),
    ("outline", "Outline", "White edge around the letters"),
    ("neon", "Neon", "Bright core, wide glow"),
    ("bold", "Bold shadow", "Hard drop and a soft one"),
    ("clean", "Clean", "Flat colour, soft shadow"),
    ("white", "White", "White letters, accent glow"),
];

/// A title style's layer styles for a text layer (styleFx); None for "template" or an unknown name.
pub fn style_fx(effects: Option<&Effects>, name: &str) -> Option<Effects> {
    let mut fx = Effects::default();
    match name {
        "outline" => {
            fx = effects.cloned().unwrap_or_default();
            fx.stroke = Some(vec![crate::model::Stroke { color: Some([255.0; 3]), opacity: Some(1.0), size: 7.0, position: Some("outside".into()), blend: Some("normal".into()) }]);
        }
        "neon" => {
            fx.outer_glow = Some(vec![glow(DESIGN, 0.95, 90.0), glow(DESIGN, 0.7, 26.0)]);
            fx.solid_fill = Some(vec![solid([255.0, 236.0, 242.0])]);
            fx.inner_glow = Some(vec![Glow { color: Some(DESIGN), opacity: Some(0.85), blend: Some("normal".into()), size: 12.0, choke: 0.0, source: Some("edge".into()), range: Some(0.5) }]);
        }
        "bold" => {
            fx.drop_shadow = Some(vec![shadow(1.0, 12.0, 0.0), shadow(0.8, 18.0, 50.0)]);
            fx.gradient_overlay = Some(effects.and_then(|e| e.gradient_overlay.clone()).unwrap_or_else(|| {
                vec![GradientOverlay {
                    opacity: Some(1.0),
                    blend: Some("normal".into()),
                    angle: Some(90.0),
                    kind: Some("linear".into()),
                    reverse: Some(false),
                    scale: Some(1.0),
                    offset: Some(Offset { x: 0.0, y: 0.0 }),
                    stops: vec![ColorStop { at: 0.0, color: Some(DESIGN) }, ColorStop { at: 1.0, color: Some([154.0, 62.0, 84.0]) }],
                    alpha: vec![],
                }]
            }));
        }
        "clean" => {
            fx.drop_shadow = Some(vec![shadow(0.6, 6.0, 26.0)]);
            fx.solid_fill = Some(vec![solid(DESIGN)]);
        }
        "white" => {
            fx.drop_shadow = Some(vec![shadow(0.7, 6.0, 30.0)]);
            fx.outer_glow = Some(vec![glow(DESIGN, 0.55, 60.0)]);
            fx.solid_fill = Some(vec![solid([255.0; 3])]);
        }
        _ => return None,
    }
    Some(fx)
}

/// Fonts offered for added text: (PostScript name, label).
pub const FONTS: [(&str, &str); 6] = [
    ("Goldich-Black", "Goldich Black"),
    ("Goldich-Bold", "Goldich Bold"),
    ("Goldich-SemiBoldItalic", "Goldich Semibold Italic"),
    ("Goldich-BlackItalic", "Goldich Black Italic"),
    ("Impact", "Impact"),
    ("Segoe UI Black", "Segoe UI Black"),
];

/// The things that can be added: name -> (label, the new thing's settings without its id).
pub fn adds() -> serde_json::Value {
    json!({
        "line": { "label": "Line of text", "make": { "type": "text", "text": "SHOWCASE", "font": "Goldich-Black", "size": 84, "color": "#ffffff", "style": "white", "x": 140, "y": 560 } },
        "newSkin": { "label": "\"New skin\" badge", "make": { "type": "badge", "text": "NEW SKIN", "color": "accent", "textColor": "#ffffff", "x": 460, "y": 160, "rot": -4 } },
        "free": { "label": "\"Free\" badge", "make": { "type": "badge", "text": "FREE", "color": "#29c46a", "textColor": "#ffffff", "x": 400, "y": 160, "rot": -4 } },
        "custom": { "label": "\"Custom skin\" badge", "make": { "type": "badge", "text": "CUSTOM SKIN", "color": "accent", "textColor": "#ffffff", "x": 500, "y": 160, "rot": 0 } },
        "showcase": { "label": "\"Showcase\" badge", "make": { "type": "badge", "text": "SHOWCASE", "color": "#ffffff", "textColor": "#16141c", "x": 470, "y": 160, "rot": 0 } },
        "icon": { "label": "Champion icon", "make": { "type": "icon", "x": 150, "y": 160, "size": 190, "ring": "accent" } },
        "arrow": { "label": "Arrow", "make": { "type": "arrow", "x": 1120, "y": 380, "len": 300, "angle": -30, "color": "accent" } },
        "circle": { "label": "Circle", "make": { "type": "circle", "x": 1400, "y": 420, "w": 360, "h": 300, "color": "accent" } }
    })
}

/// FINISHES: name -> (label, values).
pub fn finishes() -> serde_json::Value {
    json!({
        "none": { "label": "None", "v": { "contrast": 1, "saturation": 1, "brightness": 1, "vignette": 0, "warmth": 0 } },
        "punchy": { "label": "Punchy", "v": { "contrast": 1.15, "saturation": 1.25, "brightness": 1.03, "vignette": 0.25, "warmth": 0 } },
        "warm": { "label": "Warm", "v": { "contrast": 1.08, "saturation": 1.1, "brightness": 1.02, "vignette": 0.2, "warmth": 0.35 } },
        "cool": { "label": "Cool", "v": { "contrast": 1.08, "saturation": 1.05, "brightness": 1, "vignette": 0.2, "warmth": -0.35 } },
        "moody": { "label": "Moody", "v": { "contrast": 1.2, "saturation": 0.9, "brightness": 0.92, "vignette": 0.5, "warmth": 0 } }
    })
}

/// Where YouTube draws over a 1920x1080 thumbnail (SAFE).
pub fn safe() -> serde_json::Value {
    json!([
        { "label": "Video length", "x": 1920 - 36 - 222, "y": 1080 - 36 - 80, "w": 222, "h": 80 },
        { "label": "Watch later", "x": 1920 - 30 - 96, "y": 30, "w": 96, "h": 96 },
        { "label": "Add to queue", "x": 1920 - 30 - 96, "y": 30 + 96 + 16, "w": 96, "h": 96 }
    ])
}

/// Everything above for the editor UI in one object.
pub fn catalog() -> serde_json::Value {
    json!({
        "design": DESIGN,
        "titleStyles": TITLE_STYLES.iter().map(|(k, l, d)| json!({ "id": k, "label": l, "desc": d })).collect::<Vec<_>>(),
        "fonts": FONTS.iter().map(|(k, l)| json!([k, l])).collect::<Vec<_>>(),
        "adds": adds(),
        "finishes": finishes(),
        "safe": safe(),
    })
}

/* ---------- added things ---------- */
/// Something added, ready to draw (makeLayer). Text is a text layer like the template's titles (caps, accent).
pub struct Extra {
    pub def: ExtraDef,
    pub text: Option<TextLayer>,
}

impl Extra {
    pub fn new(def: &ExtraDef) -> Extra {
        let text = (def.kind == "text").then(|| TextLayer {
            text: def.text.clone().unwrap_or_default(),
            transform: Some([1.0, 0.0, 0.0, 1.0, def.x.unwrap_or(0.0), def.y.unwrap_or(0.0)]),
            font: def.font.clone(),
            size: def.size.unwrap_or(84.0),
            caps: true,
            tracking: 0.0,
            color: hex_to_rgb(def.color.as_deref().unwrap_or("#ffffff")),
            justify: "left".into(),
            effects: None,
            reference: None,
        });
        Extra { def: def.clone(), text }
    }
    /// What the kept picture depends on besides the edit (keyOf): the settings, and the icon's version.
    pub fn key(&self, res: &Resources) -> String {
        let mut k = serde_json::to_string(&self.def).unwrap_or_default();
        if self.def.kind == "icon" {
            k += &format!("|{}", res.icon.as_ref().map(|i| i.1).unwrap_or(0));
        }
        k
    }
    pub fn draw(&self, e: &LayerEdit, shift: &Shift, res: &Resources) -> Drawn {
        if let Some(t) = &self.text {
            if let Some(f) = res.fonts.get_or_fallback(e.font.as_deref().or(t.font.as_deref())) {
                return draw_text(t, &fitted(t, e, &f), &f, shift);
            }
            return Drawn { canvas: canvas(1, 1), x: 0.0, y: 0.0, bounds: Box2::default() };
        }
        let s = e.scale.unwrap_or(1.0);
        match self.def.kind.as_str() {
            "badge" => self.badge(e, s, shift, res),
            "icon" => self.icon(s, shift, res),
            "arrow" => self.arrow(s, shift),
            _ => self.ring(s, shift),
        }
    }

    fn badge(&self, e: &LayerEdit, s: f64, shift: &Shift, res: &Resources) -> Drawn {
        let d = &self.def;
        let text = e.text.clone().or(d.text.clone()).unwrap_or_default().to_uppercase();
        let (fs, pad_x, pad_y) = (58.0 * s, 30.0 * s, 16.0 * s);
        let font = res.fonts.get_or_fallback(Some("Goldich-Black"));
        let shaped = font.as_ref().map(|f| shape(f, &text, fs, 0.0));
        let tw = shaped.as_ref().map(|x| x.width).unwrap_or(0.0);
        let th = fs * 0.78;
        let (w, h, pad, rot) = (tw + pad_x * 2.0, th + pad_y * 2.0, 40.0 * s, d.rot.unwrap_or(0.0).to_radians());
        let side = w.hypot(h) + pad * 2.0;
        let mut c = canvas(side.ceil() as u32, side.ceil() as u32);
        let m = Mat::ID.translate(side / 2.0, side / 2.0).mul(&rotate(rot));
        let rr = round_rect(-w / 2.0, -h / 2.0, w, h, h * 0.28);
        fill_with_shadow(&mut c, &rr, m, colour_of(d.color.as_deref(), shift), 1.0, (0.55, 24.0 * s, 0.0, 8.0 * s));
        if let (Some(f), Some(sh)) = (font, shaped) {
            if let Some(path) = sh.path(&f) {
                // centred, alphabetic baseline at th / 2
                let tm = m.translate(-tw / 2.0, th / 2.0);
                fill_path(&mut c, &path, tm, colour_of(d.text_color.as_deref(), shift), 1.0);
            }
        }
        let (x, y) = (d.x.unwrap_or(0.0), d.y.unwrap_or(0.0));
        Drawn { canvas: c, x: x - side / 2.0, y: y - side / 2.0, bounds: Box2 { x: x - w / 2.0, y: y - h / 2.0, w, h } }
    }

    fn icon(&self, s: f64, shift: &Shift, res: &Resources) -> Drawn {
        let d = &self.def;
        let (r, ring_w, pad) = (d.size.unwrap_or(190.0) / 2.0 * s, 9.0 * s, 30.0 * s);
        let side = (r + ring_w + pad) * 2.0;
        let mut c = canvas(side.ceil() as u32, side.ceil() as u32);
        let m = Mat::ID.translate(side / 2.0, side / 2.0);
        let disc = circle(r + ring_w);
        fill_with_shadow(&mut c, &disc, m, colour_of(d.ring.as_deref(), shift), 1.0, (0.6, 26.0 * s, 0.0, 8.0 * s));
        // inside the ring: the icon (cover, a little zoomed) or a dark disc
        let inner = circle(r);
        let mut clip = Mask::new(c.width(), c.height()).unwrap();
        clip.fill_path(&inner, FillRule::Winding, true, m.sk());
        let mut layer = canvas(c.width(), c.height());
        match &res.icon {
            Some((img, _)) => {
                let k = (r * 2.0) / (img.width().min(img.height()) as f64) * 1.12;
                let (iw, ih) = (img.width() as f64 * k, img.height() as f64 * k);
                draw_rect(&mut layer, img, m.sk(), -iw / 2.0, -ih / 2.0, iw, ih, BlendMode::SourceOver, 1.0, FilterQuality::Bilinear);
            }
            None => {
                let mut p = Paint::default();
                p.set_color_rgba8(0x22, 0x22, 0x22, 255);
                layer.fill_rect(Rect::from_xywh(-r as f32, -r as f32, (r * 2.0) as f32, (r * 2.0) as f32).unwrap(), &p, m.sk(), None);
            }
        }
        layer.apply_mask(&clip);
        draw(&mut c, &layer, 0, 0, BlendMode::SourceOver, 1.0);
        let (x, y) = (d.x.unwrap_or(0.0), d.y.unwrap_or(0.0));
        Drawn { canvas: c, x: x - side / 2.0, y: y - side / 2.0, bounds: Box2 { x: x - r - ring_w, y: y - r - ring_w, w: (r + ring_w) * 2.0, h: (r + ring_w) * 2.0 } }
    }

    fn arrow(&self, s: f64, shift: &Shift) -> Drawn {
        let d = &self.def;
        let (len, wd, head, pad) = (d.len.unwrap_or(300.0) * s, 30.0 * s, 80.0 * s, 40.0 * s);
        let side = len + head + pad * 2.0;
        let mut c = canvas(side.ceil() as u32, side.ceil() as u32);
        let m = Mat::ID.translate(side / 2.0, side / 2.0).mul(&rotate(d.angle.unwrap_or(0.0).to_radians()));
        let mut pb = PathBuilder::new();
        let pts = [
            (-len / 2.0, -wd / 2.0),
            (len / 2.0 - head * 0.6, -wd / 2.0),
            (len / 2.0 - head * 0.6, -head / 2.0),
            (len / 2.0 + head * 0.4, 0.0),
            (len / 2.0 - head * 0.6, head / 2.0),
            (len / 2.0 - head * 0.6, wd / 2.0),
            (-len / 2.0, wd / 2.0),
        ];
        pb.move_to(pts[0].0 as f32, pts[0].1 as f32);
        for p in &pts[1..] {
            pb.line_to(p.0 as f32, p.1 as f32);
        }
        pb.close();
        let path = pb.finish().unwrap();
        // the dark edge (with the shadow), then the fill
        let st = Pen { width: (10.0 * s) as f32, line_join: LineJoin::Round, ..Default::default() };
        let mut edge = canvas(c.width(), c.height());
        let mut p = Paint::default();
        p.set_color(color([10.0, 8.0, 14.0], 0.9));
        p.anti_alias = true;
        edge.stroke_path(&path, &p, &st, m.sk(), None);
        with_shadow(&mut c, &edge, (0.6, 20.0 * s, 0.0, 6.0 * s));
        fill_path(&mut c, &path, m, colour_of(d.color.as_deref(), shift), 1.0);
        let ext = (len + head) / 2.0;
        let (x, y) = (d.x.unwrap_or(0.0), d.y.unwrap_or(0.0));
        Drawn { canvas: c, x: x - side / 2.0, y: y - side / 2.0, bounds: Box2 { x: x - ext, y: y - ext, w: ext * 2.0, h: ext * 2.0 } }
    }

    fn ring(&self, s: f64, shift: &Shift) -> Drawn {
        let d = &self.def;
        let (w, h, lw, pad) = (d.w.unwrap_or(360.0) * s, d.h.unwrap_or(300.0) * s, 14.0 * s, 40.0 * s);
        let mut c = canvas((w + pad * 2.0).ceil() as u32, (h + pad * 2.0).ceil() as u32);
        let m = Mat::ID.translate(c.width() as f64 / 2.0, c.height() as f64 / 2.0);
        // ellipse(0, 0, w/2, h/2, -0.08, 0.15, 2π + 0.35): a sweep over 2π is the whole ellipse from 0.15
        let path = ellipse_arc(w / 2.0, h / 2.0, -0.08, 0.15, 0.15 + 2.0 * PI);
        let st = Pen { width: lw as f32, line_cap: LineCap::Round, ..Default::default() };
        let mut line = canvas(c.width(), c.height());
        let mut p = Paint::default();
        p.set_color(color(colour_of(d.color.as_deref(), shift), 1.0));
        p.anti_alias = true;
        line.stroke_path(&path, &p, &st, m.sk(), None);
        with_shadow(&mut c, &line, (0.55, 18.0 * s, 0.0, 0.0));
        let (x, y) = (d.x.unwrap_or(0.0), d.y.unwrap_or(0.0));
        Drawn { canvas: c.clone(), x: x - c.width() as f64 / 2.0, y: y - c.height() as f64 / 2.0, bounds: Box2 { x: x - w / 2.0, y: y - h / 2.0, w, h } }
    }
}

fn colour_of(c: Option<&str>, shift: &Shift) -> Rgb {
    match c {
        Some("accent") => shift.apply(DESIGN),
        Some(h) if !h.is_empty() => hex_to_rgb(h),
        _ => [255.0; 3],
    }
}
fn rotate(a: f64) -> Mat {
    Mat([a.cos(), a.sin(), -a.sin(), a.cos(), 0.0, 0.0])
}
fn fill_path(c: &mut Canvas, path: &tiny_skia::Path, m: Mat, col: Rgb, a: f64) {
    let mut p = Paint::default();
    p.set_color(color(col, a));
    p.anti_alias = true;
    c.fill_path(path, &p, FillRule::Winding, m.sk(), None);
}
/// A shape filled with a canvas shadow under it (shadow: alpha, blur, offset x, offset y).
fn fill_with_shadow(c: &mut Canvas, path: &tiny_skia::Path, m: Mat, col: Rgb, a: f64, sh: (f64, f64, f64, f64)) {
    let mut shape = canvas(c.width(), c.height());
    fill_path(&mut shape, path, m, col, a);
    with_shadow(c, &shape, sh);
}
/// Draws `shape` with a canvas shadow: its alpha in black at `alpha`, blurred (sigma = shadowBlur / 2), offset.
fn with_shadow(c: &mut Canvas, shape: &Canvas, (alpha, blur_px, ox, oy): (f64, f64, f64, f64)) {
    let s = soft(shape, blur_px / 2.0, (ox, oy), None, [0.0; 3], alpha);
    draw(c, &s, 0, 0, BlendMode::SourceOver, 1.0);
    draw(c, shape, 0, 0, BlendMode::SourceOver, 1.0);
}
fn circle(r: f64) -> tiny_skia::Path {
    PathBuilder::from_circle(0.0, 0.0, r.max(0.01) as f32).unwrap()
}
fn round_rect(x: f64, y: f64, w: f64, h: f64, r: f64) -> tiny_skia::Path {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = 0.5522847498 * r;
    let mut pb = PathBuilder::new();
    let f = |v: f64| v as f32;
    pb.move_to(f(x + r), f(y));
    pb.line_to(f(x + w - r), f(y));
    pb.cubic_to(f(x + w - r + k), f(y), f(x + w), f(y + r - k), f(x + w), f(y + r));
    pb.line_to(f(x + w), f(y + h - r));
    pb.cubic_to(f(x + w), f(y + h - r + k), f(x + w - r + k), f(y + h), f(x + w - r), f(y + h));
    pb.line_to(f(x + r), f(y + h));
    pb.cubic_to(f(x + r - k), f(y + h), f(x), f(y + h - r + k), f(x), f(y + h - r));
    pb.line_to(f(x), f(y + r));
    pb.cubic_to(f(x), f(y + r - k), f(x + r - k), f(y), f(x + r), f(y));
    pb.close();
    pb.finish().unwrap()
}
/// An elliptical arc (rx, ry, rotation) from angle a0 to a1 as cubics.
fn ellipse_arc(rx: f64, ry: f64, rot: f64, a0: f64, a1: f64) -> tiny_skia::Path {
    let n = ((a1 - a0).abs() / (PI / 2.0)).ceil().max(1.0) as usize;
    let da = (a1 - a0) / n as f64;
    let k = 4.0 / 3.0 * (da / 4.0).tan();
    let (cr, sr) = (rot.cos(), rot.sin());
    let pt = |x: f64, y: f64| -> Point { Point::from_xy((x * cr - y * sr) as f32, (x * sr + y * cr) as f32) };
    let mut pb = PathBuilder::new();
    let p0 = pt(rx * a0.cos(), ry * a0.sin());
    pb.move_to(p0.x, p0.y);
    for i in 0..n {
        let t0 = a0 + da * i as f64;
        let t1 = t0 + da;
        let c1 = pt(rx * (t0.cos() - k * t0.sin()), ry * (t0.sin() + k * t0.cos()));
        let c2 = pt(rx * (t1.cos() + k * t1.sin()), ry * (t1.sin() - k * t1.cos()));
        let e = pt(rx * t1.cos(), ry * t1.sin());
        pb.cubic_to(c1.x, c1.y, c2.x, c2.y, e.x, e.y);
    }
    pb.finish().unwrap()
}

/* ---------- the finishing grade ---------- */
/// A grade that changes something.
pub fn grades(f: &Finish) -> bool {
    !(f.contrast == Some(1.0) && f.saturation == Some(1.0) && f.brightness == Some(1.0) && f.vignette.unwrap_or(0.0) == 0.0 && f.warmth.unwrap_or(0.0) == 0.0)
}

/// Some rows (`y0`: the first one) of a `w` x `h` picture graded, inside `clip`: contrast, saturation, brightness (CSS
/// filters, in that order), warmth (soft-light colour) and darker corners (multiply radial gradient) (thumbextras.js
/// finish).
pub fn finish_rows(d: &mut [u8], (w, h): (usize, usize), y0: usize, clip: &Area, f: &Finish) {
    let (ct, sa, br) = (f.contrast.unwrap_or(1.0), f.saturation.unwrap_or(1.0), f.brightness.unwrap_or(1.0));
    let sat = [
        [0.213 + 0.787 * sa, 0.715 - 0.715 * sa, 0.072 - 0.072 * sa],
        [0.213 - 0.213 * sa, 0.715 + 0.285 * sa, 0.072 - 0.072 * sa],
        [0.213 - 0.213 * sa, 0.715 - 0.715 * sa, 0.072 + 0.928 * sa],
    ];
    let contrast: Vec<f64> = (0..256).map(|v| ((v as f64 / 255.0 - 0.5) * ct + 0.5).clamp(0.0, 1.0)).collect();
    for r in d.chunks_exact_mut(w * 4) {
        let r = &mut r[clip.x0 as usize * 4..clip.x1 as usize * 4];
        unpremultiply(r);
        for p in r.chunks_exact_mut(4) {
            let c = [contrast[p[0] as usize], contrast[p[1] as usize], contrast[p[2] as usize]];
            for k in 0..3 {
                let s = sat[k][0] * c[0] + sat[k][1] * c[1] + sat[k][2] * c[2];
                p[k] = ((s.clamp(0.0, 1.0) * br).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
        premultiply(r);
    }
    let warmth = f.warmth.unwrap_or(0.0);
    if warmth > 0.0 {
        fill_rows(d, w, *clip, [255.0, 150.0, 60.0], warmth * 0.5, BlendMode::SoftLight);
    } else if warmth < 0.0 {
        fill_rows(d, w, *clip, [60.0, 140.0, 255.0], -warmth * 0.5, BlendMode::SoftLight);
    }
    let vig = f.vignette.unwrap_or(0.0);
    if vig != 0.0 {
        let n = d.len() / (w * 4);
        let (fw, fh) = (w as f32, h as f32);
        let center = Point::from_xy(fw / 2.0, fh / 2.0);
        let stops = vec![tiny_skia::GradientStop::new(0.0, color([0.0; 3], 0.0)), tiny_skia::GradientStop::new(1.0, color([0.0; 3], vig * 0.85))];
        if let Some(sh) = RadialGradient::new(center, fh * 0.35, center, fw * 0.62, stops, SpreadMode::Pad, Transform::identity()) {
            let p = Paint { shader: sh, blend_mode: BlendMode::Multiply, anti_alias: false, ..Default::default() };
            if let Some(r) = Rect::from_ltrb(clip.x0 as f32, y0 as f32, clip.x1 as f32, (y0 + n) as f32) {
                at_rows(d, w, y0, *clip, |c| c.fill_rect(r, &p, Transform::identity(), None));
            }
        }
    }
}
