//! Straight-alpha RGBA8 pictures and PNG in/out.

use std::path::Path;

/// A picture: RGBA8, straight (not premultiplied) alpha, rows top first.
#[derive(Debug, Clone, PartialEq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Rgba {
    pub fn new(width: u32, height: u32) -> Self {
        Rgba { width, height, data: vec![0; width as usize * height as usize * 4] }
    }
    pub fn from_raw(width: u32, height: u32, data: Vec<u8>) -> Result<Self, String> {
        if data.len() != width as usize * height as usize * 4 {
            return Err(format!("expected {}x{} RGBA ({} bytes), got {} bytes", width, height, width as usize * height as usize * 4, data.len()));
        }
        Ok(Rgba { width, height, data })
    }
    /// Rows the other way up (a GPU read-back is bottom first).
    pub fn flip_rows(&mut self) {
        let row = self.width as usize * 4;
        let h = self.height as usize;
        for y in 0..h / 2 {
            let (a, b) = self.data.split_at_mut((h - 1 - y) * row);
            a[y * row..y * row + row].swap_with_slice(&mut b[..row]);
        }
    }
    pub fn to_png(&self) -> Vec<u8> {
        encode_png(self.width, self.height, &self.data)
    }
}

/// PNG bytes of an RGBA8 picture (fast compression: the editor asks for one per change).
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut w = enc.write_header().expect("png header");
        w.write_image_data(rgba).expect("png data");
    }
    out
}

/// Any 8-bit PNG (grey, grey+alpha, RGB, RGBA, palette) as RGBA8.
pub fn decode_png(bytes: &[u8]) -> Result<Rgba, String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; r.output_buffer_size().ok_or("png too large")?];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width, info.height);
    buf.truncate(info.buffer_size());
    let n = (w * h) as usize;
    let data = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => {
            let mut d = Vec::with_capacity(n * 4);
            for p in buf.chunks_exact(3) {
                d.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
            d
        }
        png::ColorType::GrayscaleAlpha => {
            let mut d = Vec::with_capacity(n * 4);
            for p in buf.chunks_exact(2) {
                d.extend_from_slice(&[p[0], p[0], p[0], p[1]]);
            }
            d
        }
        png::ColorType::Grayscale => {
            let mut d = Vec::with_capacity(n * 4);
            for &p in &buf {
                d.extend_from_slice(&[p, p, p, 255]);
            }
            d
        }
        png::ColorType::Indexed => return Err("unexpanded palette png".into()),
    };
    Rgba::from_raw(w, h, data)
}

pub fn read_png(path: &Path) -> Result<Rgba, String> {
    let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    decode_png(&b).map_err(|e| format!("{}: {e}", path.display()))
}
