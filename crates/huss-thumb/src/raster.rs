//! The few canvas 2D operations thumbcomp.js uses, on tiny-skia pixmaps (premultiplied RGBA8, like a canvas):
//! composite operations, drawImage with a transform, getImageData/putImageData, the CSS blur filter, tint, invert.

//!
//! Everything works on rows side by side (rayon). A pixel comes out the same however the rows are shared out: whole-pixel
//! drawings do not depend on where they start, and the others are drawn at their own place on the picture (`at_rows`).

use rayon::prelude::*;
use std::sync::{LazyLock, Mutex};
pub use tiny_skia::{BlendMode, FilterQuality, Pixmap, Transform};
use tiny_skia::{Paint, Pattern, PixmapMut, Rect, SpreadMode};

pub type Canvas = Pixmap;

/// A cleared canvas; a size of 0 becomes 1 (as a canvas has at least one pixel to draw on).
pub fn canvas(w: u32, h: u32) -> Canvas {
    Pixmap::new(w.max(1), h.max(1)).expect("canvas size")
}

/// A rectangle of whole pixels, x1 and y1 not in it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Area {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Area {
    pub fn of(c: &Canvas) -> Area {
        Area { x0: 0, y0: 0, x1: c.width() as i32, y1: c.height() as i32 }
    }
    pub fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
    pub fn and(&self, o: &Area) -> Area {
        Area { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
    /// The smallest area with both in it.
    pub fn with(&self, o: &Area) -> Area {
        if self.is_empty() {
            *o
        } else if o.is_empty() {
            *self
        } else {
            Area { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
        }
    }
    fn rect(&self) -> Option<Rect> {
        Rect::from_ltrb(self.x0 as f32, self.y0 as f32, self.x1 as f32, self.y1 as f32)
    }
}

/// The rows of some pixels (`row` bytes each) worked on side by side: `f(first row, its rows)`.
pub fn rows(data: &mut [u8], row: usize, f: impl Fn(usize, &mut [u8]) + Sync + Send) {
    if data.len() < 1 << 18 {
        return f(0, data);
    }
    let n = (data.len() / row / (rayon::current_num_threads() * 3)).max(8);
    data.par_chunks_mut(n * row).enumerate().for_each(|(i, d)| f(i * n, d));
}

/// `rows` over the rows of `area` only (the rows are whole ones).
pub fn rows_of(c: &mut Canvas, area: Area, f: impl Fn(usize, &mut [u8]) + Sync + Send) {
    let area = area.and(&Area::of(c));
    if area.is_empty() {
        return;
    }
    let row = c.width() as usize * 4;
    let y0 = area.y0 as usize;
    rows(&mut c.data_mut()[y0 * row..area.y1 as usize * row], row, |y, d| f(y0 + y, d));
}

/// Runs `f` on a canvas in which these rows (`y0` onwards, `w` pixels wide) lie where they are on the whole picture: a
/// drawing that is sampled between pixels, or a gradient, comes out exactly as drawn on the picture in one go.
pub fn at_rows(d: &mut [u8], w: usize, y0: usize, area: Area, f: impl FnOnce(&mut PixmapMut)) {
    let row = w * 4;
    let y1 = y0 + d.len() / row;
    if y0 == 0 {
        return f(&mut PixmapMut::from_bytes(d, w as u32, y1 as u32).unwrap());
    }
    // (only the rows in use are ever touched, so the part above costs nothing)
    let mut tmp = vec![0u8; row * y1];
    let (a, b) = (area.x0.max(0) as usize * 4, area.x1.clamp(0, w as i32) as usize * 4);
    if a >= b {
        return;
    }
    for (t, s) in tmp[y0 * row..].chunks_exact_mut(row).zip(d.chunks_exact(row)) {
        t[a..b].copy_from_slice(&s[a..b]);
    }
    f(&mut PixmapMut::from_bytes(&mut tmp, w as u32, y1 as u32).unwrap());
    for (t, s) in tmp[y0 * row..].chunks_exact(row).zip(d.chunks_exact_mut(row)) {
        s[a..b].copy_from_slice(&t[a..b]);
    }
}

/// A picture with its place, blend mode and opacity, ready to be drawn on any rows of a canvas.
pub struct Placed<'a> {
    src: &'a Canvas,
    tf: Transform,
    /// At whole pixels: no sampling.
    whole: bool,
    quality: FilterQuality,
    op: BlendMode,
    alpha: f32,
    /// The pixels it covers.
    pub area: Area,
}

impl<'a> Placed<'a> {
    /// At whole pixels.
    pub fn whole(src: &'a Canvas, x: i32, y: i32, op: BlendMode, alpha: f32) -> Option<Placed<'a>> {
        let area = Area { x0: x, y0: y, x1: x.saturating_add(src.width() as i32), y1: y.saturating_add(src.height() as i32) };
        (alpha > 0.0).then(|| Placed { src, tf: Transform::from_translate(x as f32, y as f32), whole: true, quality: FilterQuality::Nearest, op, alpha: alpha.min(1.0), area })
    }
    /// drawImage(src, x, y) (with fractions too).
    pub fn at(src: &'a Canvas, x: f64, y: f64, op: BlendMode, alpha: f32) -> Option<Placed<'a>> {
        if x.fract() == 0.0 && y.fract() == 0.0 && x.abs() < 1e9 && y.abs() < 1e9 {
            return Placed::whole(src, x as i32, y as i32, op, alpha);
        }
        Placed::under(src, Transform::from_translate(x as f32, y as f32), op, alpha, FilterQuality::Bilinear)
    }
    /// Under a transform (size and place; no turning).
    pub fn under(src: &'a Canvas, tf: Transform, op: BlendMode, alpha: f32, quality: FilterQuality) -> Option<Placed<'a>> {
        if alpha <= 0.0 || tf.kx != 0.0 || tf.ky != 0.0 {
            return None;
        }
        // the pixels tiny-skia's scan converter fills for this rectangle (its 26.6 rounding)
        let edge = |v: f32| ((v * 64.0) as i32).saturating_add(32) >> 6;
        let (xa, xb) = (tf.tx, src.width() as f32 * tf.sx + tf.tx);
        let (ya, yb) = (tf.ty, src.height() as f32 * tf.sy + tf.ty);
        let area = Area { x0: edge(xa.min(xb)), y0: edge(ya.min(yb)), x1: edge(xa.max(xb)), y1: edge(ya.max(yb)) };
        Some(Placed { src, tf, whole: false, quality, op, alpha: alpha.min(1.0), area })
    }

    /// Draws it on some rows of a canvas `w` pixels wide (`y0`: the first one), inside `clip` only.
    pub fn onto(&self, d: &mut [u8], w: usize, y0: usize, clip: &Area) {
        let row = w * 4;
        let band = Area { x0: 0, y0: y0 as i32, x1: w as i32, y1: (y0 + d.len() / row) as i32 };
        let a = self.area.and(clip).and(&band);
        if a.is_empty() {
            return;
        }
        let d = &mut d[(a.y0 as usize - y0) * row..(a.y1 as usize - y0) * row];
        if self.whole && matches!(self.op, BlendMode::SourceOver | BlendMode::Plus) {
            let (sw, sd, n) = (self.src.width() as usize * 4, self.src.data(), (a.x1 - a.x0) as usize * 4);
            let c = (self.alpha * 255.0 + 0.5) as u32;
            for (i, r) in d.chunks_exact_mut(row).enumerate() {
                let so = (a.y0 - self.area.y0) as usize * sw + i * sw + (a.x0 - self.area.x0) as usize * 4;
                let dp = a.x0 as usize * 4;
                blend_row(&sd[so..so + n], &mut r[dp..dp + n], self.op == BlendMode::Plus, c);
            }
            return;
        }
        let paint = |tf: Transform| Paint { shader: Pattern::new(self.src.as_ref(), SpreadMode::Pad, self.quality, self.alpha, tf), blend_mode: self.op, anti_alias: false, ..Default::default() };
        if self.whole {
            // at whole pixels the rows can be a small canvas of their own
            let up = a.y0 as f32;
            let r = Area { y0: 0, y1: a.y1 - a.y0, ..a }.rect().unwrap();
            let h = (a.y1 - a.y0) as u32;
            PixmapMut::from_bytes(d, w as u32, h).unwrap().fill_rect(r, &paint(Transform::from_translate(self.tf.tx, self.tf.ty - up)), Transform::identity(), None);
        } else {
            at_rows(d, w, a.y0 as usize, a, |c| c.fill_rect(a.rect().unwrap(), &paint(self.tf), Transform::identity(), None));
        }
    }
    /// Draws it on a canvas.
    pub fn draw(&self, dst: &mut Canvas) {
        let (w, all) = (dst.width() as usize, Area::of(dst));
        rows_of(dst, self.area, |y, d| self.onto(d, w, y, &all));
    }
}

/// Canvas blend names (thumbcomp.js BLEND): Photoshop's blend name to a composite operation.
pub fn blend_of(name: Option<&str>) -> BlendMode {
    match name.unwrap_or("normal") {
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "soft light" => BlendMode::SoftLight,
        "hard light" => BlendMode::HardLight,
        "color dodge" => BlendMode::ColorDodge,
        "color burn" => BlendMode::ColorBurn,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        "linear dodge" => BlendMode::Plus,
        _ => BlendMode::SourceOver,
    }
}

/// Several drawings one over the other.
pub fn draw_all(dst: &mut Canvas, all: &[Placed]) {
    let (w, a) = (dst.width() as usize, Area::of(dst));
    rows_of(dst, all.iter().fold(Area::default(), |a, p| a.with(&p.area)), |y, d| {
        for p in all {
            p.onto(d, w, y, &a);
        }
    });
}

/// drawImage(src, x, y) at whole pixels with globalCompositeOperation and globalAlpha.
pub fn draw(dst: &mut Canvas, src: &Canvas, x: i32, y: i32, op: BlendMode, alpha: f32) {
    if let Some(p) = Placed::whole(src, x, y, op, alpha) {
        p.draw(dst);
    }
}

/// x / 255, rounded.
#[inline(always)]
fn div255(v: u32) -> u32 {
    (v + 128 + ((v + 128) >> 8)) >> 8
}

/// Source-over or plus, straight on the premultiplied bytes, `c`: the opacity 0..255. Most layers of a thumbnail are
/// drawn this way, and tiny-skia's general path (a pattern shader) is several times slower.
fn blend_row(s: &[u8], d: &mut [u8], plus: bool, c: u32) {
    for (sp, dp) in s.chunks_exact(4).zip(d.chunks_exact_mut(4)) {
        let mut sa = sp[3] as u32;
        if sa == 0 && !plus {
            continue;
        }
        let mut sv = [sp[0] as u32, sp[1] as u32, sp[2] as u32];
        if c < 255 {
            for v in &mut sv {
                *v = div255(*v * c);
            }
            sa = div255(sa * c);
        }
        if plus {
            for i in 0..3 {
                dp[i] = (sv[i] + dp[i] as u32).min(255) as u8;
            }
            dp[3] = (sa + dp[3] as u32).min(255) as u8;
        } else if sa == 255 {
            dp[0] = sv[0] as u8;
            dp[1] = sv[1] as u8;
            dp[2] = sv[2] as u8;
            dp[3] = 255;
        } else {
            let k = 255 - sa;
            for i in 0..3 {
                dp[i] = (sv[i] + div255(dp[i] as u32 * k)) as u8;
            }
            dp[3] = (sa + div255(dp[3] as u32 * k)) as u8;
        }
    }
}

/// drawImage(src, x, y) where x, y may have fractions.
pub fn draw_at(dst: &mut Canvas, src: &Canvas, x: f64, y: f64, op: BlendMode, alpha: f32) {
    if let Some(p) = Placed::at(src, x, y, op, alpha) {
        p.draw(dst);
    }
}

/// drawImage under a transform (src pixel space to dst; size and place only).
pub fn draw_tf(dst: &mut Canvas, src: &Canvas, tf: Transform, op: BlendMode, alpha: f32, q: FilterQuality) {
    if let Some(p) = Placed::under(src, tf, op, alpha, q) {
        p.draw(dst);
    }
}

/// drawImage(src, sx, sy, sw, sh, dx, dy, dw, dh)-style: src scaled into the rectangle (x, y, w, h) under `tf`.
pub fn draw_rect(dst: &mut Canvas, src: &Canvas, tf: Transform, x: f64, y: f64, w: f64, h: f64, op: BlendMode, alpha: f32, q: FilterQuality) {
    let sx = w / src.width() as f64;
    let sy = h / src.height() as f64;
    let t = tf.pre_concat(Transform::from_row(sx as f32, 0.0, 0.0, sy as f32, x as f32, y as f32));
    // a whole-pixel copy needs no filtering
    let exact = sx == 1.0 && sy == 1.0 && tf.sx == 1.0 && tf.sy == 1.0 && tf.kx == 0.0 && tf.ky == 0.0 && t.tx.fract() == 0.0 && t.ty.fract() == 0.0;
    if exact {
        return draw(dst, src, t.tx as i32, t.ty as i32, op, alpha);
    }
    draw_tf(dst, src, t, op, alpha, q);
}

/// fillRect over the whole canvas with a straight colour (0..255) and alpha 0..1.
pub fn fill_all(c: &mut Canvas, rgb: [f64; 3], a: f64, op: BlendMode) {
    let (w, all) = (c.width() as usize, Area::of(c));
    rows_of(c, all, |_, d| fill_rows(d, w, all, rgb, a, op));
}
/// fill_all on some rows, between the left and right side of `clip`.
pub fn fill_rows(d: &mut [u8], w: usize, clip: Area, rgb: [f64; 3], a: f64, op: BlendMode) {
    let mut p = Paint::default();
    p.set_color(crate::text::color(rgb, a));
    p.blend_mode = op;
    p.anti_alias = false;
    let h = d.len() / (w * 4);
    if let Some(r) = (Area { y0: 0, y1: h as i32, ..clip }).rect() {
        PixmapMut::from_bytes(d, w as u32, h as u32).unwrap().fill_rect(r, &p, Transform::identity(), None);
    }
}

/// Skia's premultiplied to straight conversion (getImageData): round(c * 255 / a).
pub fn get_image_data(c: &Canvas) -> Vec<u8> {
    let mut d = c.data().to_vec();
    rows(&mut d, c.width() as usize * 4, |_, d| unpremultiply(d));
    d
}
pub fn unpremultiply(d: &mut [u8]) {
    for p in d.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a == 0 {
            p[0] = 0;
            p[1] = 0;
            p[2] = 0;
        } else if a < 255 {
            for v in &mut p[..3] {
                *v = ((*v as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}
/// putImageData: straight to premultiplied, round(c * a / 255).
pub fn put_image_data(c: &mut Canvas, d: &[u8]) {
    let row = c.width() as usize * 4;
    rows(c.data_mut(), row, |y, out| {
        out.copy_from_slice(&d[y * row..y * row + out.len()]);
        premultiply(out);
    });
}
/// getImageData, a change to the pixels, putImageData.
pub fn edit_image_data(c: &mut Canvas, f: impl Fn(&mut [u8]) + Sync + Send) {
    let row = c.width() as usize * 4;
    rows(c.data_mut(), row, |_, d| {
        unpremultiply(d);
        f(d);
        premultiply(d);
    });
}
pub fn premultiply(d: &mut [u8]) {
    for p in d.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a < 255 {
            for v in &mut p[..3] {
                *v = ((*v as u32 * a + 127) / 255) as u8;
            }
        }
    }
}

/// A straight RGBA picture as a canvas.
pub fn from_rgba(img: &crate::image::Rgba) -> Canvas {
    let mut c = canvas(img.width, img.height);
    if img.width > 0 && img.height > 0 {
        put_image_data(&mut c, &img.data);
    }
    c
}
/// The canvas as straight RGBA.
pub fn to_rgba(c: &Canvas) -> crate::image::Rgba {
    crate::image::Rgba { width: c.width(), height: c.height(), data: get_image_data(c) }
}

/// The box width of a blur: three passes of it come close to a Gaussian of that sigma (as Skia's CPU blur).
fn window_of(sigma: f64) -> usize {
    ((sigma * 3.0 * (2.0 * std::f64::consts::PI).sqrt() / 4.0 + 0.5).floor() as usize).max(1)
}

/// The CSS blur(sigma px) filter over a whole canvas (premultiplied), as Skia's CPU blur does it: three box passes
/// whose width approximates a Gaussian of that sigma, pixels outside the canvas transparent.
pub fn blur(c: &mut Canvas, sigma: f64) {
    if !(sigma > 0.01) {
        return;
    }
    let (w, h) = (c.width() as usize, c.height() as usize);
    let window = window_of(sigma);
    if window <= 1 {
        // too small for a box: a 3-tap Gaussian of that sigma
        small_blur(c, sigma);
        return;
    }
    box_blur::<4>(c.data_mut(), w, h, window);
}

/// Values whose columns are blurred together.
const LANES: usize = 64;

/// The three box passes over rows, then columns. C: values per pixel, 4 (premultiplied RGBA: a colour never ends up
/// above its alpha) or 1 (alpha alone).
fn box_blur<const C: usize>(px: &mut [u8], w: usize, h: usize, window: usize) {
    // (left reach, right reach) of each pass
    let passes: [(usize, usize); 3] = if window % 2 == 1 {
        let r = (window - 1) / 2;
        [(r, r), (r, r), (r, r)]
    } else {
        let r = window / 2;
        [(r, r - 1), (r - 1, r), (r, r)]
    };
    let row = w * C;
    // kept for the next blur when it is not too big: fresh memory costs more than the sums
    static SPARE: Mutex<Vec<f32>> = Mutex::new(Vec::new());
    let spare = || SPARE.lock().unwrap_or_else(|e| e.into_inner());
    let mut buf = std::mem::take(&mut *spare());
    buf.resize(px.len(), 0.0);
    // the rows, as many at once as fill the lanes (turned on their side)
    let per = LANES / C;
    buf.par_chunks_mut(row * per).zip(px.par_chunks(row * per)).for_each(|(buf, px)| {
        let mut line = vec![0f32; w * LANES];
        let mut tmp = vec![0f32; w * LANES];
        for (r, s) in px.chunks_exact(row).enumerate() {
            for (o, s) in line.chunks_exact_mut(LANES).zip(s.chunks_exact(C)) {
                for c in 0..C {
                    o[r * C + c] = s[c] as f32;
                }
            }
        }
        for &(l, r) in &passes {
            box_pass::<LANES>(&line, &mut tmp, w, l, r);
            std::mem::swap(&mut line, &mut tmp);
        }
        for (r, d) in buf.chunks_exact_mut(row).enumerate() {
            for (s, d) in line.chunks_exact(LANES).zip(d.chunks_exact_mut(C)) {
                d.copy_from_slice(&s[r * C..r * C + C]);
            }
        }
    });
    // the columns, LANES values at a time
    let strips: Vec<Vec<u8>> = (0..row.div_ceil(LANES))
        .into_par_iter()
        .map(|s| {
            let x = s * LANES;
            let n = LANES.min(row - x);
            let mut line = vec![0f32; h * LANES];
            let mut tmp = vec![0f32; h * LANES];
            for y in 0..h {
                line[y * LANES..y * LANES + n].copy_from_slice(&buf[y * row + x..y * row + x + n]);
            }
            for &(l, r) in &passes {
                box_pass::<LANES>(&line, &mut tmp, h, l, r);
                std::mem::swap(&mut line, &mut tmp);
            }
            let mut out = vec![0u8; h * n];
            for (o, v) in out.chunks_exact_mut(n).zip(line.chunks_exact(LANES)) {
                if C == 1 {
                    for (o, v) in o.iter_mut().zip(v) {
                        *o = (v + 0.5).clamp(0.0, 255.0) as u8;
                    }
                } else {
                    for (o, v) in o.chunks_exact_mut(4).zip(v.chunks_exact(4)) {
                        let a = (v[3] + 0.5).clamp(0.0, 255.0);
                        o[3] = a as u8;
                        for k in 0..3 {
                            o[k] = (v[k] + 0.5).clamp(0.0, a) as u8;
                        }
                    }
                }
            }
            out
        })
        .collect();
    if buf.len() <= 4 << 20 {
        *spare() = buf;
    }
    rows(px, row, |y0, d| {
        for (y, d) in d.chunks_exact_mut(row).enumerate() {
            for (d, s) in d.chunks_mut(LANES).zip(&strips) {
                let n = d.len();
                d.copy_from_slice(&s[(y0 + y) * n..(y0 + y + 1) * n]);
            }
        }
    });
}

/// One box pass over a line of n pixels of C values: out[i] = mean(src[i - l ..= i + r]) with zeros outside.
#[inline(always)]
fn box_pass<const C: usize>(src: &[f32], out: &mut [f32], n: usize, l: usize, r: usize) {
    let k = 1.0 / (l + r + 1) as f32;
    let mut sum = [0f32; C];
    // window for i = 0: [-l, r]
    for j in 0..=r.min(n.saturating_sub(1)) {
        let s = &src[j * C..(j + 1) * C];
        for c in 0..C {
            sum[c] += s[c];
        }
    }
    for i in 0..n {
        let o = &mut out[i * C..(i + 1) * C];
        for c in 0..C {
            o[c] = sum[c] * k;
        }
        // slide: add i + r + 1, drop i - l
        let add = i + r + 1;
        if add < n {
            let s = &src[add * C..(add + 1) * C];
            for c in 0..C {
                sum[c] += s[c];
            }
        }
        if i >= l {
            let s = &src[(i - l) * C..(i - l + 1) * C];
            for c in 0..C {
                sum[c] -= s[c];
            }
        }
    }
}

fn small_blur(c: &mut Canvas, sigma: f64) {
    let r = (sigma * 3.0).ceil().max(1.0) as i32;
    let mut k: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f64 / (2.0 * sigma * sigma)).exp() as f32).collect();
    let s: f32 = k.iter().sum();
    for v in &mut k {
        *v /= s;
    }
    let (w, h) = (c.width() as i32, c.height() as i32);
    let src: Vec<f32> = c.data().iter().map(|&v| v as f32).collect();
    let mut mid = vec![0f32; src.len()];
    for y in 0..h {
        for x in 0..w {
            for (j, kv) in k.iter().enumerate() {
                let xx = x + j as i32 - r;
                if xx < 0 || xx >= w {
                    continue;
                }
                let si = ((y * w + xx) * 4) as usize;
                let di = ((y * w + x) * 4) as usize;
                for ch in 0..4 {
                    mid[di + ch] += src[si + ch] * kv;
                }
            }
        }
    }
    let mut out = vec![0f32; src.len()];
    for y in 0..h {
        for x in 0..w {
            for (j, kv) in k.iter().enumerate() {
                let yy = y + j as i32 - r;
                if yy < 0 || yy >= h {
                    continue;
                }
                let si = ((yy * w + x) * 4) as usize;
                let di = ((y * w + x) * 4) as usize;
                for ch in 0..4 {
                    out[di + ch] += mid[si + ch] * kv;
                }
            }
        }
    }
    for (o, v) in c.data_mut().chunks_exact_mut(4).zip(out.chunks_exact(4)) {
        let a = (v[3] + 0.5).clamp(0.0, 255.0);
        o[3] = a as u8;
        for ch in 0..3 {
            o[ch] = (v[ch] + 0.5).clamp(0.0, a) as u8;
        }
    }
}

/// A copy of `src` drawn at (dx, dy) with a blur (thumbcomp.js blurred: the filter is on the drawing).
pub fn blurred(src: &Canvas, sigma: f64, dx: f64, dy: f64) -> Canvas {
    let mut c = canvas(src.width(), src.height());
    draw_at(&mut c, src, dx, dy, BlendMode::SourceOver, 1.0);
    if sigma > 0.01 {
        blur(&mut c, sigma);
    }
    c
}

/// What each alpha becomes when the shape is filled with a colour (source-in fillRect).
fn tint_table(color: [f64; 3], alpha: f64) -> Vec<[u8; 4]> {
    let mut t = canvas(256, 1);
    for (a, p) in t.data_mut().chunks_exact_mut(4).enumerate() {
        p[3] = a as u8;
    }
    fill_all(&mut t, color, alpha, BlendMode::SourceIn);
    t.data().chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect()
}

/// The shape in one colour: its alpha times `alpha` (thumbcomp.js tinted: drawImage then source-in fillRect).
pub fn tinted(shape: &Canvas, color: [f64; 3], alpha: f64) -> Canvas {
    Plane::of(shape).tinted(color, alpha, None)
}

/// A glow or shadow of a shape: moved, blurred, its alpha stretched by 1 / range (`ranged`), in one colour. Only the
/// alpha counts, so only that is worked on: the same as tinted(ranged(blurred(shape))).
pub fn soft(shape: &Canvas, sigma: f64, (dx, dy): (f64, f64), range: Option<f64>, color: [f64; 3], alpha: f64) -> Canvas {
    if sigma > 0.01 && window_of(sigma) <= 1 {
        return tinted(&ranged(blurred(shape, sigma, dx, dy), range.or(Some(1.0))), color, alpha);
    }
    let mut p = Plane::of(shape);
    if dx != 0.0 || dy != 0.0 {
        p = p.stamped(&[(dx, dy)]);
    }
    p.blur(sigma);
    p.tinted(color, alpha, range)
}

/// A shape without a colour: one alpha per pixel. What has no colour yet (masks, shadows, outlines) is worked on like
/// this, with the same numbers coming out as from a whole canvas (the tables are made by drawing on one).
pub struct Plane {
    pub w: usize,
    pub h: usize,
    pub a: Vec<u8>,
}

/// What two alphas make (`[src << 8 | dst]`) drawn over each other by tiny-skia.
fn table(op: BlendMode) -> Vec<u8> {
    let (mut s, mut d) = (canvas(256, 256), canvas(256, 256));
    for (i, (s, d)) in s.data_mut().chunks_exact_mut(4).zip(d.data_mut().chunks_exact_mut(4)).enumerate() {
        s[3] = (i >> 8) as u8;
        d[3] = i as u8;
    }
    d.draw_pixmap(0, 0, s.as_ref(), &tiny_skia::PixmapPaint { blend_mode: op, ..Default::default() }, Transform::identity(), None);
    Plane::of(&d).a
}
static OVER: LazyLock<Vec<u8>> = LazyLock::new(|| table(BlendMode::SourceOver));
static IN: LazyLock<Vec<u8>> = LazyLock::new(|| table(BlendMode::DestinationIn));

impl Plane {
    pub fn of(c: &Canvas) -> Plane {
        let (w, h) = (c.width() as usize, c.height() as usize);
        let mut a = vec![0u8; w * h];
        let d = c.data();
        rows(&mut a, w, |y, a| {
            for (v, p) in a.iter_mut().zip(d[y * w * 4..].chunks_exact(4)) {
                *v = p[3];
            }
        });
        Plane { w, h, a }
    }
    fn coloured(&self, t: &[[u8; 4]]) -> Canvas {
        let mut c = canvas(self.w as u32, self.h as u32);
        rows(c.data_mut(), self.w * 4, |y, d| {
            for (p, a) in d.chunks_exact_mut(4).zip(&self.a[y * self.w..]) {
                p.copy_from_slice(&t[*a as usize]);
            }
        });
        c
    }
    /// As a canvas, black.
    pub fn black(&self) -> Canvas {
        self.coloured(&(0..256).map(|a| [0, 0, 0, a as u8]).collect::<Vec<_>>())
    }
    /// In one colour, the alpha stretched by 1 / range first (`ranged`).
    pub fn tinted(&self, color: [f64; 3], alpha: f64, range: Option<f64>) -> Canvas {
        let mut t = tint_table(color, alpha);
        if let Some(r) = range.map(|r| r.clamp(0.05, 1.0)).filter(|r| *r < 0.999) {
            t = (0..256).map(|a| t[crate::color::clamp_u8((a as f64 / r).min(255.0)) as usize]).collect();
        }
        self.coloured(&t)
    }
    /// `blur` (for a sigma that takes a box).
    pub fn blur(&mut self, sigma: f64) {
        if sigma > 0.01 {
            box_blur::<1>(&mut self.a, self.w, self.h, window_of(sigma));
        }
    }
    /// The shape drawn at each of these places, one over the other.
    pub fn stamped(&self, places: &[(f64, f64)]) -> Plane {
        let (w, h) = (self.w, self.h);
        let mut out = vec![0u8; w * h];
        // whole pixels are drawn with `blend_row`'s rounding, the rest with tiny-skia's: from the nearest pixel
        let whole: Vec<u8> = (0..65536u32).map(|i| ((i >> 8) + div255((i & 255) * (255 - (i >> 8)))) as u8).collect();
        let size = canvas(1, 1);
        let all: Vec<(Area, Vec<usize>, Vec<usize>, &[u8])> = places
            .iter()
            .map(|&(x, y)| {
                let p = Placed::at(&size, x, y, BlendMode::SourceOver, 1.0).unwrap();
                let near = |at: f64, n: usize| (0..n).map(|i| ((i as f32 + 0.5) - at as f32).clamp(0.0, f32::from_bits((n as f32).to_bits() - 1)) as usize).collect::<Vec<_>>();
                let edge = |v: f32| ((v * 64.0) as i32 + 32) >> 6;
                let area = Area { x1: edge(w as f32 + x as f32), y1: edge(h as f32 + y as f32), ..p.area }.and(&Area { x0: 0, y0: 0, x1: w as i32, y1: h as i32 });
                (area, near(x, w), near(y, h), if p.whole { &whole[..] } else { &OVER[..] })
            })
            .collect();
        rows(&mut out, w, |y0, d| {
            for (area, xs, ys, t) in &all {
                for (i, d) in d.chunks_exact_mut(w).enumerate() {
                    let y = (y0 + i) as i32;
                    if y < area.y0 || y >= area.y1 || area.is_empty() {
                        continue;
                    }
                    let s = &self.a[ys[y as usize] * w..][..w];
                    let cols = area.x0 as usize..area.x1 as usize;
                    for (d, x) in d[cols.clone()].iter_mut().zip(&xs[cols]) {
                        let a = s[*x];
                        if a != 0 && *d != 255 {
                            *d = t[(a as usize) << 8 | *d as usize];
                        }
                    }
                }
            }
        });
        Plane { w, h, a: out }
    }
    /// Another one of the same size drawn over it.
    pub fn over(&mut self, o: &Plane) {
        let w = self.w;
        rows(&mut self.a, w, |y, d| {
            for (d, s) in d.iter_mut().zip(&o.a[y * w..]) {
                *d = (*s as u32 + div255(*d as u32 * (255 - *s as u32))) as u8;
            }
        });
    }
    /// The shape enlarged onto a cleared `w` x `h` plane: draw_tf with FilterQuality::Bicubic, pixel for pixel, but
    /// only the alpha, and each of its rows looked up once for all the rows it ends up in.
    pub fn enlarged(&self, tf: Transform, w: usize, h: usize) -> Plane {
        let mut out = vec![0u8; w * h];
        let size = canvas(1, 1);
        let (Some(p), Some(back)) = (Placed::under(&size, tf, BlendMode::SourceOver, 1.0, FilterQuality::Bicubic), tf.invert()) else { return Plane { w, h, a: out } };
        let edge = |v: f32| ((v * 64.0) as i32).saturating_add(32) >> 6;
        let area = Area { x1: edge(self.w as f32 * tf.sx + tf.tx), y1: edge(self.h as f32 * tf.sy + tf.ty), ..p.area }.and(&Area { x0: 0, y0: 0, x1: w as i32, y1: h as i32 });
        if area.is_empty() {
            return Plane { w, h, a: out };
        }
        // the four source pixels on one axis for a place on the picture, and their weights
        let four = |at: i32, scale: f32, shift: f32, n: usize| {
            let p = (at as f32 + 0.5) * scale + shift;
            let f = (p + 0.5) - (p + 0.5).floor();
            let near = |t: f32| t * (t * ((-21.0 / 18.0) * t + 27.0 / 18.0) + 9.0 / 18.0) + 1.0 / 18.0;
            let far = |t: f32| (t * t) * ((7.0 / 18.0) * t + -6.0 / 18.0);
            let last = f32::from_bits((n as f32).to_bits() - 1);
            let mut x = p + -1.5;
            let ix = [(); 4].map(|_| {
                let i = x.clamp(0.0, last) as usize;
                x += 1.0;
                i
            });
            (ix, [far(1.0 - f), near(1.0 - f), near(f), far(f)])
        };
        let n = (area.x1 - area.x0) as usize;
        let (mut xs, mut wx) = (vec![0usize; 4 * n], vec![0f32; 4 * n]);
        for x in 0..n {
            let (ix, w) = four(area.x0 + x as i32, back.sx, back.tx, self.w);
            for i in 0..4 {
                xs[i * n + x] = ix[i];
                wx[i * n + x] = w[i];
            }
        }
        rows(&mut out[area.y0 as usize * w..area.y1 as usize * w], w, |y0, d| {
            // source rows spread out over the picture's columns (four to a pixel), None for an empty one
            let mut kept: Vec<(usize, Option<Vec<f32>>)> = Vec::new();
            let mut sum = vec![0f32; n];
            for (i, d) in d.chunks_exact_mut(w).enumerate() {
                let (iy, wy) = four(area.y0 + (y0 + i) as i32, back.sy, back.ty, self.h);
                kept.retain(|(r, _)| iy.contains(r));
                sum.fill(0.0);
                for (r, wy) in iy.into_iter().zip(wy) {
                    if !kept.iter().any(|k| k.0 == r) {
                        let s = &self.a[r * self.w..(r + 1) * self.w];
                        kept.push((r, s.iter().any(|a| *a != 0).then(|| xs.iter().map(|x| s[*x] as f32 * (1.0 / 255.0)).collect())));
                    }
                    let Some(s) = &kept.iter().find(|k| k.0 == r).unwrap().1 else { continue };
                    for (s, wx) in s.chunks_exact(n).zip(wx.chunks_exact(n)) {
                        for ((o, s), wx) in sum.iter_mut().zip(s).zip(wx) {
                            *o = (wx * wy) * s + *o;
                        }
                    }
                }
                for (d, v) in d[area.x0 as usize..].iter_mut().zip(&sum) {
                    *d = (v.clamp(0.0, 1.0) * 255.0).round_ties_even() as u8;
                }
            }
        });
        Plane { w, h, a: out }
    }
}

/// White everywhere the shape is not (thumbcomp.js inverted).
pub fn inverted(shape: &Canvas) -> Canvas {
    let mut c = canvas(shape.width(), shape.height());
    fill_all(&mut c, [255.0; 3], 1.0, BlendMode::SourceOver);
    draw(&mut c, shape, 0, 0, BlendMode::DestinationOut, 1.0);
    c
}

/// A glow's range: alpha stretched by 1 / range (thumbcomp.js ranged, through getImageData).
pub fn ranged(mut c: Canvas, range: Option<f64>) -> Canvas {
    let r = range.unwrap_or(0.5).clamp(0.05, 1.0);
    if r >= 0.999 {
        return c;
    }
    edit_image_data(&mut c, |d| {
        for p in d.chunks_exact_mut(4) {
            p[3] = crate::color::clamp_u8((p[3] as f64 / r).min(255.0));
        }
    });
    c
}

/// A picture with a mask of the same size put on (thumbcomp.js withMask: destination-in), into `out`.
pub fn with_mask(c: &Canvas, mask: &Plane, out: &mut Canvas) {
    let (row, s) = (c.width() as usize * 4, c.data());
    rows(out.data_mut(), row, |y, d| {
        for ((d, s), m) in d.chunks_exact_mut(4).zip(s[y * row..].chunks_exact(4)).zip(&mask.a[y * mask.w..]) {
            match *m {
                255 => d.copy_from_slice(s),
                0 => d.fill(0),
                m => {
                    for (d, s) in d.iter_mut().zip(s) {
                        *d = IN[(m as usize) << 8 | *s as usize];
                    }
                }
            }
        }
    });
}

/// The bounding box of alpha > `min` (x, y, w, h), or None when empty.
pub fn alpha_box(c: &Canvas, min: u8) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = (c.width(), c.height());
    let d = c.data();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    let mut any = false;
    for y in 0..h {
        for x in 0..w {
            if d[((y * w + x) * 4 + 3) as usize] > min {
                any = true;
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
    }
    any.then(|| (x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}
