//! Text layers drawn again from their words and font with their layer styles (thumbcomp.js textBox, fitted,
//! textShape, drawText).

use crate::color::{hex_to_rgb, Shift};
use crate::edits::LayerEdit;
use crate::fonts::{shape, FontData, Metrics};
use crate::model::{Effects, TextLayer};
use crate::raster::*;
use tiny_skia::{FillRule, GradientStop, LinearGradient, Paint, Point, Rect, Shader, SpreadMode};

/// A 2D affine matrix [a, b, c, d, e, f] (DOMMatrix): (x, y) -> (a x + c y + e, b x + d y + f).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat(pub [f64; 6]);

impl Mat {
    pub const ID: Mat = Mat([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    /// self × other (other applied first).
    pub fn mul(&self, o: &Mat) -> Mat {
        let [a, b, c, d, e, f] = self.0;
        let [a2, b2, c2, d2, e2, f2] = o.0;
        Mat([a * a2 + c * b2, b * a2 + d * b2, a * c2 + c * d2, b * c2 + d * d2, a * e2 + c * f2 + e, b * e2 + d * f2 + f])
    }
    pub fn scale(&self, s: f64) -> Mat {
        self.mul(&Mat([s, 0.0, 0.0, s, 0.0, 0.0]))
    }
    pub fn translate(&self, x: f64, y: f64) -> Mat {
        self.mul(&Mat([1.0, 0.0, 0.0, 1.0, x, y]))
    }
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }
    pub fn sk(&self) -> Transform {
        let [a, b, c, d, e, f] = self.0;
        Transform::from_row(a as f32, b as f32, c as f32, d as f32, e as f32, f as f32)
    }
}

/// x, y, w, h (picture px).
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize)]
pub struct Box2 {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub fn text_of(t: &TextLayer, e: &LayerEdit) -> String {
    let s = e.text.clone().unwrap_or_else(|| t.text.clone());
    if t.caps {
        s.to_uppercase()
    } else {
        s
    }
}
fn spacing(t: &TextLayer) -> f64 {
    if t.tracking != 0.0 {
        t.tracking / 1000.0 * t.size
    } else {
        0.0
    }
}
/// Photoshop's text transform, then the layer's own size (not its move).
pub fn text_matrix(t: &TextLayer, e: &LayerEdit) -> Mat {
    Mat(t.transform.unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])).scale(e.scale.unwrap_or(1.0))
}

pub fn measure(t: &TextLayer, e: &LayerEdit, font: &FontData) -> Metrics {
    shape(font, &text_of(t, e), t.size, spacing(t)).metrics(font)
}

/// The box of the letters in the picture, before the layer is moved (thumbcomp.js textBox).
pub fn text_box(t: &TextLayer, e: &LayerEdit, font: &FontData) -> Box2 {
    let m = measure(t, e, font);
    let mm = text_matrix(t, e);
    let pts = [(-m.left, -m.ascent), (m.right, -m.ascent), (-m.left, m.descent), (m.right, m.descent)].map(|(x, y)| mm.apply(x, y));
    let xs = pts.map(|p| p.0);
    let ys = pts.map(|p| p.1);
    let (x0, x1) = (xs.iter().cloned().fold(f64::MAX, f64::min), xs.iter().cloned().fold(f64::MIN, f64::max));
    let (y0, y1) = (ys.iter().cloned().fold(f64::MAX, f64::min), ys.iter().cloned().fold(f64::MIN, f64::max));
    Box2 { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
}

/// A long name made to fit: the size lowered until the words are no wider than e.fitW (thumbcomp.js fitted).
pub fn fitted(t: &TextLayer, e: &LayerEdit, font: &FontData) -> LayerEdit {
    let Some(fw) = e.fit_w.filter(|w| *w > 0.0) else { return e.clone() };
    let mut e1 = e.clone();
    e1.scale = Some(e.scale.unwrap_or(1.0));
    let b = text_box(t, &e1, font);
    if b.w > fw {
        let mut o = e.clone();
        o.scale = Some(e.scale.unwrap_or(1.0) * (fw / b.w));
        o
    } else {
        e.clone()
    }
}

/// The words as white shapes on a canvas covering `region` (thumbcomp.js textShape).
pub fn text_shape(t: &TextLayer, e: &LayerEdit, font: &FontData, region: (i64, i64, u32, u32)) -> Canvas {
    let mut c = canvas(region.2, region.3);
    let s = shape(font, &text_of(t, e), t.size, spacing(t));
    if let Some(path) = s.path(font) {
        let m = Mat::ID.translate(-region.0 as f64, -region.1 as f64).mul(&text_matrix(t, e));
        let mut p = Paint::default();
        p.set_color_rgba8(255, 255, 255, 255);
        p.anti_alias = true;
        c.fill_path(&path, &p, FillRule::Winding, m.sk(), None);
    }
    c
}

/// Photoshop's "size" of a soft effect as a Gaussian sigma (thumbcomp.js sigmaOf, k = 2.3).
pub fn sigma_of(size: f64) -> f64 {
    size.max(0.0) / 2.3
}
pub fn offset_of(angle: f64, distance: f64) -> (f64, f64) {
    let a = angle.to_radians();
    (-a.cos() * distance, a.sin() * distance)
}

pub struct Drawn {
    pub canvas: Canvas,
    pub x: f64,
    pub y: f64,
    pub bounds: Box2,
}

fn black(c: Option<[f64; 3]>) -> [f64; 3] {
    c.unwrap_or([0.0; 3])
}

/// A text layer with its styles, on a canvas around the letters (thumbcomp.js drawText). `shift` turns the
/// colours to the accent.
pub fn draw_text(t: &TextLayer, e: &LayerEdit, font: &FontData, shift: &Shift) -> Drawn {
    let empty = Effects::default();
    let fx: &Effects = e.fx.as_ref().or(t.effects.as_ref()).unwrap_or(&empty);
    let sc = e.scale.unwrap_or(1.0);
    let bx = text_box(t, e, font);
    let mut reach: f64 = 4.0;
    for s in fx.drop_shadow.iter().flatten() {
        reach = reach.max((s.size * 1.25 + s.distance) * sc);
    }
    for g in fx.outer_glow.iter().flatten() {
        reach = reach.max((g.size * 1.25) * sc);
    }
    for s in fx.stroke.iter().flatten() {
        reach = reach.max((s.size * 1.25) * sc);
    }
    let rx = (bx.x - reach).floor();
    let ry = (bx.y - reach).floor();
    let rw = ((bx.w + reach * 2.0).ceil() + 2.0).max(1.0) as u32;
    let rh = ((bx.h + reach * 2.0).ceil() + 2.0).max(1.0) as u32;
    let region = (rx as i64, ry as i64, rw, rh);
    let shape = text_shape(t, e, font, region);
    let mut out = canvas(rw, rh);
    let put = |o: &mut Canvas, img: &Canvas, blend: Option<&str>, opacity: Option<f64>| {
        draw(o, img, 0, 0, blend_of(blend), opacity.unwrap_or(1.0) as f32);
    };
    // below the letters: drop shadows, then outer glows
    for ds in fx.drop_shadow.iter().flatten() {
        let (dx, dy) = offset_of(ds.angle.unwrap_or(0.0), ds.distance * sc);
        put(&mut out, &soft(&shape, sigma_of(ds.size * sc), (dx, dy), None, shift.apply(black(ds.color)), 1.0), ds.blend.as_deref(), ds.opacity);
    }
    for og in fx.outer_glow.iter().flatten() {
        put(&mut out, &soft(&shape, sigma_of(og.size * sc), (0.0, 0.0), Some(og.range.unwrap_or(0.5)), shift.apply(black(og.color)), 1.0), og.blend.as_deref(), og.opacity);
    }
    // the letters: their fill, then colour and gradient overlays, all inside the shape
    let fill = match &e.color {
        Some(h) if !h.is_empty() => hex_to_rgb(h),
        _ => shift.apply(t.color),
    };
    let mut body = tinted(&shape, fill, 1.0);
    for sf in fx.solid_fill.iter().flatten() {
        put(&mut body, &tinted(&shape, shift.apply(black(sf.color)), 1.0), sf.blend.as_deref(), sf.opacity);
    }
    let gb = Box2 { x: bx.x - rx, y: bx.y - ry, w: bx.w, h: bx.h };
    for go in fx.gradient_overlay.iter().flatten() {
        let ang = go.angle.unwrap_or(0.0).to_radians();
        let (ux, uy) = (ang.cos(), -ang.sin());
        let gs = go.scale.filter(|s| *s != 0.0).unwrap_or(1.0);
        let half = ((ux.abs() * gb.w + uy.abs() * gb.h) / 2.0) * gs;
        let off = go.offset.clone().unwrap_or(crate::model::Offset { x: 0.0, y: 0.0 });
        let cx = gb.x + gb.w / 2.0 + off.x * gb.w;
        let cy = gb.y + gb.h / 2.0 + off.y * gb.h;
        let mut stops: Vec<(f64, [f64; 3])> = go.stops.iter().map(|s| (if go.reverse == Some(true) { 1.0 - s.at } else { s.at }, shift.apply(black(s.color)))).collect();
        // canvas keeps stops in offset order, equal offsets in the order added
        stops.sort_by(|a, b| a.0.clamp(0.0, 1.0).partial_cmp(&b.0.clamp(0.0, 1.0)).unwrap());
        let mut g = canvas(rw, rh);
        fill_gradient(&mut g, (cx - ux * half, cy - uy * half), (cx + ux * half, cy + uy * half), &stops);
        draw(&mut g, &shape, 0, 0, BlendMode::DestinationIn, 1.0);
        put(&mut body, &g, go.blend.as_deref(), go.opacity);
    }
    // the user's own gradient: over the fill and the style's overlays, under the inner glows and shadows
    if let Some(fg) = e.gradient.as_ref().filter(|g| !g.colors.is_empty()) {
        let ang = fg.angle.unwrap_or(90.0).to_radians();
        let (ux, uy) = (ang.cos(), -ang.sin());
        let half = (ux.abs() * gb.w + uy.abs() * gb.h) / 2.0;
        let (cx, cy) = (gb.x + gb.w / 2.0, gb.y + gb.h / 2.0);
        let n = (fg.colors.len() - 1).max(1) as f64;
        let stops: Vec<(f64, [f64; 3])> = fg.colors.iter().enumerate().map(|(i, c)| (i as f64 / n, hex_to_rgb(c))).collect();
        let mut g = canvas(rw, rh);
        fill_gradient(&mut g, (cx - ux * half, cy - uy * half), (cx + ux * half, cy + uy * half), &stops);
        draw(&mut g, &shape, 0, 0, BlendMode::DestinationIn, 1.0);
        draw(&mut body, &g, 0, 0, BlendMode::SourceOver, 1.0);
    }
    // inside the edges: inner glows (from the edge) and inner shadows
    let inv = if fx.inner_glow.is_some() || fx.inner_shadow.is_some() { Some(inverted(&shape)) } else { None };
    for ig in fx.inner_glow.iter().flatten() {
        let mut g = soft(inv.as_ref().unwrap(), sigma_of(ig.size * sc), (0.0, 0.0), Some(ig.range.unwrap_or(0.5)), shift.apply(black(ig.color)), 1.0);
        draw(&mut g, &shape, 0, 0, BlendMode::DestinationIn, 1.0);
        put(&mut body, &g, ig.blend.as_deref(), ig.opacity);
    }
    for is in fx.inner_shadow.iter().flatten() {
        let (dx, dy) = offset_of(is.angle.unwrap_or(0.0), is.distance * sc);
        let mut g = soft(inv.as_ref().unwrap(), sigma_of(is.size * sc), (dx, dy), None, shift.apply(black(is.color)), 1.0);
        draw(&mut g, &shape, 0, 0, BlendMode::DestinationIn, 1.0);
        put(&mut body, &g, is.blend.as_deref(), is.opacity);
    }
    draw(&mut out, &body, 0, 0, BlendMode::SourceOver, 1.0);
    for st in fx.stroke.iter().flatten() {
        let r = st.size * sc;
        let mut ring = stamps(&Plane::of(&shape), r, 24, 0.0, 1.0);
        if st.position.as_deref() != Some("outside") {
            let mut c = ring.black();
            draw(&mut c, &shape, 0, 0, BlendMode::DestinationOut, 1.0);
            ring = Plane::of(&c);
        }
        put(&mut out, &ring.tinted(shift.apply(black(st.color)), 1.0, None), st.blend.as_deref(), st.opacity);
    }
    Drawn { canvas: out, x: region.0 as f64, y: region.1 as f64, bounds: bx }
}

/// The shape drawn `n` times around a circle of radius r (the 24-stamp stroke).
pub fn stamps(shape: &Plane, r: f64, n: usize, phase: f64, k: f64) -> Plane {
    let at = |i: usize| (i as f64 / n as f64) * std::f64::consts::PI * 2.0 + phase;
    shape.stamped(&(0..n).map(|i| (at(i).cos() * r * k, at(i).sin() * r * k)).collect::<Vec<_>>())
}

/// fillRect with a linear gradient (pad at both ends), opaque stops (0..255).
pub fn fill_gradient(c: &mut Canvas, p0: (f64, f64), p1: (f64, f64), stops: &[(f64, [f64; 3])]) {
    fill_gradient_a(c, p0, p1, &stops.iter().map(|(at, col)| (*at, *col, 1.0)).collect::<Vec<_>>(), BlendMode::SourceOver)
}
pub fn fill_gradient_a(c: &mut Canvas, p0: (f64, f64), p1: (f64, f64), stops: &[(f64, [f64; 3], f64)], op: BlendMode) {
    if stops.is_empty() {
        return;
    }
    let gs: Vec<GradientStop> = stops.iter().map(|(at, col, a)| GradientStop::new(at.clamp(0.0, 1.0) as f32, color(*col, *a))).collect();
    let shader = if stops.len() == 1 || (p0.0 == p1.0 && p0.1 == p1.1) {
        // a canvas gradient of zero length paints the last stop's colour
        Some(Shader::SolidColor(color(stops[stops.len() - 1].1, stops[stops.len() - 1].2)))
    } else {
        LinearGradient::new(Point::from_xy(p0.0 as f32, p0.1 as f32), Point::from_xy(p1.0 as f32, p1.1 as f32), gs, SpreadMode::Pad, Transform::identity())
    };
    let Some(shader) = shader else { return };
    let mut p = Paint::default();
    p.shader = shader;
    p.blend_mode = op;
    p.anti_alias = false;
    let (w, all) = (c.width() as usize, Area::of(c));
    rows_of(c, all, |y, d| {
        let r = Rect::from_xywh(0.0, y as f32, w as f32, (d.len() / (w * 4)) as f32).unwrap();
        at_rows(d, w, y, all, |c| c.fill_rect(r, &p, Transform::identity(), None));
    });
}

/// A CSS rgba() colour (channels rounded to bytes as CSS does, alpha kept as a fraction).
pub fn color(c: [f64; 3], a: f64) -> tiny_skia::Color {
    let ch = |v: f64| v.round().clamp(0.0, 255.0) as f32 / 255.0;
    tiny_skia::Color::from_rgba(ch(c[0]), ch(c[1]), ch(c[2]), a.clamp(0.0, 1.0) as f32).unwrap()
}
