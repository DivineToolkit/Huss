//! Decoded images for the native exporter: PNG writing by channel set (like VRF's ToPngImageChannels), ORM
//! packing (TexturePacker), and a small thread pool helper.

use std::collections::HashMap;
use std::path::Path;

#[derive(Clone)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub px: Vec<[u8; 4]>,
}

impl From<crate::vtex::Rgba> for Image {
    fn from(r: crate::vtex::Rgba) -> Image {
        Image { width: r.width, height: r.height, px: r.px }
    }
}

impl Image {
    pub fn map(&self, f: impl Fn([u8; 4]) -> [u8; 4]) -> Image {
        Image { width: self.width, height: self.height, px: self.px.iter().map(|&p| f(p)).collect() }
    }

    /// Bilinear resize, sampling at pixel centres with clamped edges.
    pub fn resized(&self, w: usize, h: usize) -> Image {
        if w == self.width && h == self.height {
            return self.clone();
        }
        let sx = self.width as f32 / w as f32;
        let sy = self.height as f32 / h as f32;
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            let fy = ((y as f32 + 0.5) * sy - 0.5).max(0.0);
            let y0 = (fy as usize).min(self.height - 1);
            let y1 = (y0 + 1).min(self.height - 1);
            let ty = fy - y0 as f32;
            for x in 0..w {
                let fx = ((x as f32 + 0.5) * sx - 0.5).max(0.0);
                let x0 = (fx as usize).min(self.width - 1);
                let x1 = (x0 + 1).min(self.width - 1);
                let tx = fx - x0 as f32;
                let p = |xx: usize, yy: usize| self.px[yy * self.width + xx];
                let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
                let mut o = [0u8; 4];
                for k in 0..4 {
                    let top = a[k] as f32 + (b[k] as f32 - a[k] as f32) * tx;
                    let bot = c[k] as f32 + (d[k] as f32 - c[k] as f32) * tx;
                    o[k] = (top + (bot - top) * ty).round().clamp(0.0, 255.0) as u8;
                }
                px.push(o);
            }
        }
        Image { width: w, height: h, px }
    }
}

fn save(file: &Path, w: usize, h: usize, data: &[u8], color: image::ExtendedColorType) -> Result<(), String> {
    use image::ImageEncoder;
    let f = std::fs::File::create(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let enc = image::codecs::png::PngEncoder::new_with_quality(std::io::BufWriter::new(f), image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Sub);
    enc.write_image(data, w as u32, h as u32, color).map_err(|e| format!("{}: {e}", file.display()))
}

/// A PNG of some channels: one channel as grey, RG/RGB opaque, RGBA as is, other sets swizzled.
pub fn write_channels(file: &Path, img: &Image, ch: &[u8]) -> Result<(), String> {
    let (w, h) = (img.width, img.height);
    if ch.len() == 1 {
        let d: Vec<u8> = img.px.iter().map(|p| p[ch[0] as usize]).collect();
        return save(file, w, h, &d, image::ExtendedColorType::L8);
    }
    if ch == [0, 1] || ch == [0, 1, 2] {
        let d: Vec<u8> = img.px.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        return save(file, w, h, &d, image::ExtendedColorType::Rgb8);
    }
    if ch == [0, 1, 2, 3] {
        let d: Vec<u8> = img.px.iter().flat_map(|p| *p).collect();
        return save(file, w, h, &d, image::ExtendedColorType::Rgba8);
    }
    let d: Vec<u8> = img
        .px
        .iter()
        .flat_map(|p| {
            let mut o = [0u8, 0, 0, 255];
            for (j, &c) in ch.iter().enumerate() {
                o[j] = p[c as usize];
            }
            o
        })
        .collect();
    save(file, w, h, &d, image::ExtendedColorType::Rgba8)
}

/// What the exporter writes for a texture it could not read: a 1x1 image (the viewer treats it as none).
pub fn write_placeholder(file: &Path) -> Result<(), String> {
    save(file, 1, 1, &[0, 0, 0, 0], image::ExtendedColorType::Rgba8)
}

/// Packs single channels of several images into one, scaling to the largest.
pub struct Packer {
    default: [u8; 4],
    pub image: Option<Image>,
}

impl Packer {
    pub fn new(default: [u8; 4]) -> Packer {
        Packer { default, image: None }
    }

    pub fn collect(&mut self, src: &Image, from: u8, to: u8) {
        let img = self.image.get_or_insert_with(|| Image { width: src.width, height: src.height, px: vec![self.default; src.width * src.height] });
        if img.width < src.width || img.height < src.height {
            *img = img.resized(src.width, src.height);
        }
        let scaled;
        let s = if img.width > src.width || img.height > src.height {
            scaled = src.resized(img.width, img.height);
            &scaled
        } else {
            src
        };
        for (d, p) in img.px.iter_mut().zip(&s.px) {
            d[to as usize] = p[from as usize];
        }
    }
}

fn threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16)
}

/// `f` over every item on a few threads, results in item order.
pub fn parallel_vec<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<R>>> = items.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads().min(items.len().max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= items.len() {
                    break;
                }
                let r = f(&items[i]);
                *slots[i].lock().unwrap() = Some(r);
            });
        }
    });
    slots.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect()
}

pub fn parallel<R: Send>(keys: &[String], f: impl Fn(&str) -> R + Sync) -> HashMap<String, R> {
    let rs = parallel_vec(keys, |k| f(k));
    keys.iter().cloned().zip(rs).collect()
}
