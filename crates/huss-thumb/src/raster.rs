//! The few canvas 2D operations thumbcomp.js uses, on tiny-skia pixmaps (premultiplied RGBA8, like a canvas):
//! composite operations, drawImage with a transform, getImageData/putImageData, the CSS blur filter, tint, invert.

pub use tiny_skia::{BlendMode, FilterQuality, Pixmap, Transform};
use tiny_skia::{Paint, PixmapPaint, Rect};

pub type Canvas = Pixmap;

/// A cleared canvas; a size of 0 becomes 1 (as a canvas has at least one pixel to draw on).
pub fn canvas(w: u32, h: u32) -> Canvas {
    Pixmap::new(w.max(1), h.max(1)).expect("canvas size")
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

/// drawImage(src, x, y) at whole pixels with globalCompositeOperation and globalAlpha.
pub fn draw(dst: &mut Canvas, src: &Canvas, x: i32, y: i32, op: BlendMode, alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    if matches!(op, BlendMode::SourceOver | BlendMode::Plus) {
        blend_fast(dst, src, x, y, op == BlendMode::Plus, alpha.min(1.0));
        return;
    }
    let paint = PixmapPaint { opacity: alpha.min(1.0), blend_mode: op, quality: FilterQuality::Nearest };
    dst.draw_pixmap(x, y, src.as_ref(), &paint, Transform::identity(), None);
}

/// x / 255, rounded.
#[inline(always)]
fn div255(v: u32) -> u32 {
    (v + 128 + ((v + 128) >> 8)) >> 8
}

/// Source-over or plus at a whole-pixel offset, straight on the premultiplied bytes. Most layers of a thumbnail are
/// drawn this way every frame, and tiny-skia's general path (a pattern shader) took 7-8 ms per 1920x1080 layer.
fn blend_fast(dst: &mut Canvas, src: &Canvas, x: i32, y: i32, plus: bool, alpha: f32) {
    let (dw, dh, sw, sh) = (dst.width() as i64, dst.height() as i64, src.width() as i64, src.height() as i64);
    let (x, y) = (x as i64, y as i64);
    let (x0, y0, x1, y1) = (x.max(0), y.max(0), (x + sw).min(dw), (y + sh).min(dh));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let c = (alpha * 255.0 + 0.5) as u32;
    let n = ((x1 - x0) * 4) as usize;
    let sd = src.data();
    let dd = dst.data_mut();
    for row in y0..y1 {
        let so = (((row - y) * sw + (x0 - x)) * 4) as usize;
        let d0 = ((row * dw + x0) * 4) as usize;
        let (s, d) = (&sd[so..so + n], &mut dd[d0..d0 + n]);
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
}

/// drawImage(src, x, y) where x, y may have fractions (then it is sampled bilinearly, as a canvas does).
pub fn draw_at(dst: &mut Canvas, src: &Canvas, x: f64, y: f64, op: BlendMode, alpha: f32) {
    if x.fract() == 0.0 && y.fract() == 0.0 && x.abs() < 1e9 && y.abs() < 1e9 {
        return draw(dst, src, x as i32, y as i32, op, alpha);
    }
    draw_tf(dst, src, Transform::from_translate(x as f32, y as f32), op, alpha, FilterQuality::Bilinear);
}

/// drawImage under a transform (src pixel space to dst).
pub fn draw_tf(dst: &mut Canvas, src: &Canvas, tf: Transform, op: BlendMode, alpha: f32, q: FilterQuality) {
    if alpha <= 0.0 {
        return;
    }
    let paint = PixmapPaint { opacity: alpha.min(1.0), blend_mode: op, quality: q };
    dst.draw_pixmap(0, 0, src.as_ref(), &paint, tf, None);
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
    let mut p = Paint::default();
    p.set_color(crate::text::color(rgb, a));
    p.blend_mode = op;
    p.anti_alias = false;
    let r = Rect::from_xywh(0.0, 0.0, c.width() as f32, c.height() as f32).unwrap();
    c.fill_rect(r, &p, Transform::identity(), None);
}

/// Skia's premultiplied to straight conversion (getImageData): round(c * 255 / a).
pub fn get_image_data(c: &Canvas) -> Vec<u8> {
    let mut d = c.data().to_vec();
    unpremultiply(&mut d);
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
    let out = c.data_mut();
    out.copy_from_slice(d);
    premultiply(out);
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

/// The CSS blur(sigma px) filter over a whole canvas (premultiplied), as Skia's CPU blur does it: three box passes
/// whose width approximates a Gaussian of that sigma, pixels outside the canvas transparent.
pub fn blur(c: &mut Canvas, sigma: f64) {
    if !(sigma > 0.01) {
        return;
    }
    let (w, h) = (c.width() as usize, c.height() as usize);
    let window = ((sigma * 3.0 * (2.0 * std::f64::consts::PI).sqrt() / 4.0 + 0.5).floor() as usize).max(1);
    if window <= 1 {
        // too small for a box: a 3-tap Gaussian of that sigma
        small_blur(c, sigma);
        return;
    }
    // (left reach, right reach) of each pass
    let passes: [(usize, usize); 3] = if window % 2 == 1 {
        let r = (window - 1) / 2;
        [(r, r), (r, r), (r, r)]
    } else {
        let r = window / 2;
        [(r, r - 1), (r - 1, r), (r, r)]
    };
    let mut buf: Vec<f32> = c.data().iter().map(|&v| v as f32).collect();
    let mut line = vec![0f32; w.max(h) * 4];
    let mut tmp = vec![0f32; w.max(h) * 4];
    // rows
    for y in 0..h {
        let row = &mut buf[y * w * 4..(y + 1) * w * 4];
        line[..w * 4].copy_from_slice(row);
        for &(l, r) in &passes {
            box_pass(&line[..w * 4], &mut tmp[..w * 4], w, l, r);
            line[..w * 4].copy_from_slice(&tmp[..w * 4]);
        }
        row.copy_from_slice(&line[..w * 4]);
    }
    // columns
    for x in 0..w {
        for y in 0..h {
            let i = (y * w + x) * 4;
            line[y * 4..y * 4 + 4].copy_from_slice(&buf[i..i + 4]);
        }
        for &(l, r) in &passes {
            box_pass(&line[..h * 4], &mut tmp[..h * 4], h, l, r);
            line[..h * 4].copy_from_slice(&tmp[..h * 4]);
        }
        for y in 0..h {
            let i = (y * w + x) * 4;
            buf[i..i + 4].copy_from_slice(&line[y * 4..y * 4 + 4]);
        }
    }
    let out = c.data_mut();
    for (o, v) in out.chunks_exact_mut(4).zip(buf.chunks_exact(4)) {
        let a = (v[3] + 0.5).clamp(0.0, 255.0);
        o[3] = a as u8;
        for k in 0..3 {
            o[k] = (v[k] + 0.5).clamp(0.0, a) as u8;
        }
    }
}

/// One box pass over a line of n RGBA pixels: out[i] = mean(src[i - l ..= i + r]) with zeros outside.
fn box_pass(src: &[f32], out: &mut [f32], n: usize, l: usize, r: usize) {
    let k = 1.0 / (l + r + 1) as f32;
    let mut sum = [0f32; 4];
    // window for i = 0: [-l, r]
    for j in 0..=r.min(n.saturating_sub(1)) {
        for c in 0..4 {
            sum[c] += src[j * 4 + c];
        }
    }
    for i in 0..n {
        for c in 0..4 {
            out[i * 4 + c] = sum[c] * k;
        }
        // slide: add i + r + 1, drop i - l
        let add = i + r + 1;
        if add < n {
            for c in 0..4 {
                sum[c] += src[add * 4 + c];
            }
        }
        if i >= l {
            let drop = i - l;
            for c in 0..4 {
                sum[c] -= src[drop * 4 + c];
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

/// The shape in one colour: its alpha times `alpha` (thumbcomp.js tinted: drawImage then source-in fillRect).
pub fn tinted(shape: &Canvas, color: [f64; 3], alpha: f64) -> Canvas {
    let mut c = shape.clone();
    fill_all(&mut c, color, alpha, BlendMode::SourceIn);
    c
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
    let mut d = get_image_data(&c);
    for p in d.chunks_exact_mut(4) {
        p[3] = crate::color::clamp_u8((p[3] as f64 / r).min(255.0));
    }
    put_image_data(&mut c, &d);
    c
}

/// A copy with a full-frame alpha mask put on (thumbcomp.js withMask: destination-in, mask stretched to fit).
pub fn with_mask(c: &Canvas, mask: &Canvas) -> Canvas {
    let mut d = c.clone();
    if mask.width() == c.width() && mask.height() == c.height() {
        draw(&mut d, mask, 0, 0, BlendMode::DestinationIn, 1.0);
    } else {
        draw_rect(&mut d, mask, Transform::identity(), 0.0, 0.0, c.width() as f64, c.height() as f64, BlendMode::DestinationIn, 1.0, FilterQuality::Bilinear);
    }
    d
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
