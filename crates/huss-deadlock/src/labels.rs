//! The pickups' names as the game writes them above the pickups (1.2.7 pickups.js nameSprite): white 600-weight
//! Segoe UI on a 64 px tall canvas, font 0.62 of it, with a 6 px rgba(0,0,0,0.75) outline under it.

use ttf_parser::{Face, OutlineBuilder};

/// Line segments of a glyph outline, in pixels.
struct Lines {
    pts: Vec<[f32; 2]>,
    segs: Vec<([f32; 2], [f32; 2])>,
    scale: f32,
    at: [f32; 2],
}

impl Lines {
    fn p(&self, x: f32, y: f32) -> [f32; 2] {
        [self.at[0] + x * self.scale, self.at[1] - y * self.scale]
    }
    fn line_to_px(&mut self, q: [f32; 2]) {
        if let Some(&last) = self.pts.last() {
            self.segs.push((last, q));
        }
        self.pts.push(q);
    }
}

impl OutlineBuilder for Lines {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.pts.clear();
        let q = self.p(x, y);
        self.pts.push(q);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let q = self.p(x, y);
        self.line_to_px(q);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let a = *self.pts.last().unwrap_or(&[0.0, 0.0]);
        let (b, c) = (self.p(x1, y1), self.p(x, y));
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            let u = 1.0 - t;
            self.line_to_px([u * u * a[0] + 2.0 * u * t * b[0] + t * t * c[0], u * u * a[1] + 2.0 * u * t * b[1] + t * t * c[1]]);
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let a = *self.pts.last().unwrap_or(&[0.0, 0.0]);
        let (b, c, d) = (self.p(x1, y1), self.p(x2, y2), self.p(x, y));
        for i in 1..=10 {
            let t = i as f32 / 10.0;
            let u = 1.0 - t;
            let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            self.line_to_px([k[0] * a[0] + k[1] * b[0] + k[2] * c[0] + k[3] * d[0], k[0] * a[1] + k[1] * b[1] + k[2] * c[1] + k[3] * d[1]]);
        }
    }
    fn close(&mut self) {
        if let (Some(&first), Some(&last)) = (self.pts.first(), self.pts.last()) {
            if first != last {
                self.segs.push((last, first));
            }
        }
        self.pts.clear();
    }
}

fn font() -> Option<Vec<u8>> {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    ["seguisb.ttf", "segoeuib.ttf", "segoeui.ttf", "arialbd.ttf", "arial.ttf"].iter().find_map(|f| std::fs::read(std::path::Path::new(&dir).join("Fonts").join(f)).ok())
}

/// The label as an RGBA8 picture (straight alpha, sRGB): (width, height, pixels).
pub fn label(text: &str) -> Option<(u32, u32, Vec<u8>)> {
    let data = font()?;
    let face = Face::parse(&data, 0).ok()?;
    let h = 64u32;
    let size = h as f32 * 0.62;
    let scale = size / face.units_per_em() as f32;
    let glyphs: Vec<_> = text.chars().filter_map(|c| face.glyph_index(c)).collect();
    let width_text: f32 = glyphs.iter().map(|&g| face.glyph_hor_advance(g).unwrap_or(0) as f32 * scale).sum();
    let w = (width_text + 24.0).ceil() as u32;
    // textAlign center, textBaseline middle (the middle of the em box)
    let baseline = h as f32 / 2.0 + (face.ascender() as f32 + face.descender() as f32) / 2.0 * scale;
    let mut lines = Lines { pts: Vec::new(), segs: Vec::new(), scale, at: [(w as f32 - width_text) / 2.0, baseline] };
    for &g in &glyphs {
        face.outline_glyph(g, &mut lines);
        lines.close();
        lines.at[0] += face.glyph_hor_advance(g).unwrap_or(0) as f32 * scale;
    }
    // coverage by nonzero winding, 4 x 4 samples a pixel
    const N: usize = 4;
    let mut cover = vec![0f32; (w * h) as usize];
    for y in 0..h {
        for sy in 0..N {
            let py = y as f32 + (sy as f32 + 0.5) / N as f32;
            let mut xs: Vec<(f32, i32)> = lines
                .segs
                .iter()
                .filter_map(|&(a, b)| {
                    if (a[1] <= py) == (b[1] <= py) {
                        return None;
                    }
                    let t = (py - a[1]) / (b[1] - a[1]);
                    Some((a[0] + t * (b[0] - a[0]), if b[1] > a[1] { 1 } else { -1 }))
                })
                .collect();
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            for x in 0..w {
                for sx in 0..N {
                    let px = x as f32 + (sx as f32 + 0.5) / N as f32;
                    let wind: i32 = xs.iter().take_while(|e| e.0 < px).map(|e| e.1).sum();
                    if wind != 0 {
                        cover[(y * w + x) as usize] += 1.0 / (N * N) as f32;
                    }
                }
            }
        }
    }
    // the outline: 6 px wide (3 outside the shape), from the coverage around each pixel
    let r = 3.0f32;
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let mut stroke = 0f32;
            for dy in -4..=4 {
                for dx in -4..=4 {
                    let d = ((dx * dx + dy * dy) as f32).sqrt();
                    let (xx, yy) = (x + dx, y + dy);
                    if d > r + 0.5 || xx < 0 || yy < 0 || xx >= w as i32 || yy >= h as i32 {
                        continue;
                    }
                    let c = cover[(yy as u32 * w + xx as u32) as usize] * (r + 0.5 - d).clamp(0.0, 1.0);
                    stroke = stroke.max(c);
                }
            }
            let fill = cover[(y as u32 * w + x as u32) as usize];
            // white over the outline (rgba(0,0,0,0.75))
            let sa = stroke * 0.75;
            let a = fill + sa * (1.0 - fill);
            let c = if a > 0.0 { fill / a } else { 0.0 };
            let i = ((y as u32 * w + x as u32) * 4) as usize;
            out[i] = (c * 255.0).round() as u8;
            out[i + 1] = out[i];
            out[i + 2] = out[i];
            out[i + 3] = (a * 255.0).round() as u8;
        }
    }
    Some((w, h, out))
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_a_label() {
        let Some((w, h, px)) = super::label("Movement") else { return };
        assert_eq!(h, 64);
        assert!(w > 100);
        assert!(px.chunks_exact(4).any(|p| p[0] == 255 && p[3] == 255));
        assert!(px.chunks_exact(4).any(|p| p[0] == 0 && p[3] > 150));
    }
}
