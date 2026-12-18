//! Compiled textures (vtex_c) with every slice and face: the map's lightmaps, probe volumes (3D textures), the
//! cubemap array and the sky, in float where the texture is HDR. vtex.rs keeps decoding the first slice of the
//! heroes' textures to RGBA8; this reads the same header (VRF Texture.cs, ValveResourceFormat, MIT) and keeps
//! all of the top mip.

use crate::resource::Resource;

pub const DXT1: u8 = 1;
pub const DXT5: u8 = 2;
pub const I8: u8 = 3;
pub const RGBA8888: u8 = 4;
pub const R16F: u8 = 8;
pub const RG1616F: u8 = 9;
pub const RGBA16161616F: u8 = 10;
pub const R32F: u8 = 11;
pub const RGBA32323232F: u8 = 14;
pub const PNG_RGBA8888: u8 = 16;
pub const PNG_DXT5: u8 = 18;
pub const BC6H: u8 = 19;
pub const BC7: u8 = 20;
pub const ATI2N: u8 = 21;
pub const IA88: u8 = 22;
pub const ATI1N: u8 = 27;
pub const BGRA8888: u8 = 28;
pub const R8_UNORM: u8 = 33;

pub const CUBE: u16 = 0x0010;
pub const VOLUME: u16 = 0x0020;

/// Bytes per 4x4 block (block formats) or per pixel.
fn unit(format: u8) -> Option<(usize, bool)> {
    Some(match format {
        DXT1 | ATI1N => (8, true),
        DXT5 | ATI2N | BC6H | BC7 => (16, true),
        I8 | R8_UNORM => (1, false),
        IA88 | R16F => (2, false),
        RGBA8888 | BGRA8888 | RG1616F | R32F => (4, false),
        RGBA16161616F => (8, false),
        RGBA32323232F => (16, false),
        _ => return None,
    })
}

fn mip(size: usize, level: usize) -> usize {
    (size >> level).max(1)
}

fn mip_bytes(format: u8, w: usize, h: usize, d: usize) -> usize {
    let (bs, block) = unit(format).unwrap_or((4, false));
    if block {
        w.div_ceil(4) * h.div_ceil(4) * d * bs
    } else {
        w * h * d * bs
    }
}

fn u16_at(d: &[u8], o: usize) -> Result<u16, String> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| "texture header is cut short".to_string())
}
fn u32_at(d: &[u8], o: usize) -> Result<u32, String> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| "texture header is cut short".to_string())
}

pub struct Tex {
    pub width: usize,
    pub height: usize,
    /// Slices (volume / array) or cubemaps in a cube array.
    pub depth: usize,
    pub format: u8,
    pub flags: u16,
    /// The top mip: every slice (and face), as stored.
    raw: Vec<u8>,
    /// A PNG-compressed texture, decoded.
    png: Option<Vec<[u8; 4]>>,
    res: Resource,
    /// The picture's own size when it is smaller than the stored one (METADATA), else 0.
    disp: (usize, usize),
    /// A sprite sheet (SHEET extra data): Source 2 Viewer also writes its sequences.
    pub sheet: bool,
}

impl Tex {
    pub fn open(bytes: Vec<u8>) -> Result<Tex, String> {
        let res = Resource::parse(bytes)?;
        let blk = res.block("DATA").ok_or("texture has no DATA block")?;
        let d = &res.data;
        let o = blk.offset;
        if u16_at(d, o)? != 1 {
            return Err("unknown vtex version".into());
        }
        let flags = u16_at(d, o + 2)?;
        let width = u16_at(d, o + 20)? as usize;
        let height = u16_at(d, o + 22)? as usize;
        let depth = (u16_at(d, o + 24)? as usize).max(1);
        let format = d[o + 26];
        let mips = (d[o + 27] as usize).max(1);
        let extra_off = u32_at(d, o + 32)? as usize;
        let extra_count = u32_at(d, o + 36)? as usize;
        let mut compressed: Option<(u32, Vec<usize>)> = None;
        let mut disp = (0, 0);
        let mut sheet = false;
        let mut eo = o + 32 + extra_off;
        for _ in 0..extra_count {
            let kind = u32_at(d, eo)?;
            let off = eo + 4 + u32_at(d, eo + 4)? as usize;
            sheet |= kind == 2;
            if kind == 3 {
                let w = u16_at(d, off + 2)? as usize;
                let h = u16_at(d, off + 4)? as usize;
                if w > 0 && h > 0 && width >= w && height >= h {
                    disp = (w, h);
                }
            }
            if kind == 4 {
                let method = u32_at(d, off)?;
                let mo = off + 4 + u32_at(d, off + 4)? as usize;
                let n = u32_at(d, off + 8)? as usize;
                let sizes = (0..n).map(|i| u32_at(d, mo + i * 4).map(|v| v as usize)).collect::<Result<Vec<_>, _>>()?;
                compressed = Some((method, sizes));
            }
            eo += 12;
        }
        let data_start = blk.offset + blk.size;
        if format == PNG_RGBA8888 || format == PNG_DXT5 {
            let img = image::load_from_memory_with_format(&d[data_start..], image::ImageFormat::Png).map_err(|e| format!("texture PNG: {e}"))?.to_rgba8();
            let (w, h) = img.dimensions();
            let px = img.into_raw().chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
            return Ok(Tex { width: w as usize, height: h as usize, depth: 1, format, flags, raw: Vec::new(), png: Some(px), res, disp: (0, 0), sheet });
        }
        if unit(format).is_none() {
            return Err(format!("texture format {format} is not supported"));
        }
        let faces = if flags & CUBE != 0 { 6 } else { 1 };
        let dep = |l: usize| (if flags & VOLUME != 0 { mip(depth, l) } else { depth }) * faces;
        let mut pos = data_start;
        for l in (1..mips).rev() {
            let mut size = mip_bytes(format, mip(width, l), mip(height, l), dep(l));
            if let Some((_, c)) = &compressed {
                if let Some(&cs) = c.get(l) {
                    size = size.min(cs);
                }
            }
            pos += size;
        }
        let size0 = mip_bytes(format, width, height, dep(0));
        let raw: Vec<u8> = match &compressed {
            Some((method, c)) if c.first().is_some_and(|&cs| cs < size0) => {
                let src = d.get(pos..pos + c[0]).ok_or("texture data is cut short")?;
                match method {
                    1 => crate::lz4::decode(src, size0)?,
                    2 => zstd::bulk::decompress(src, size0).map_err(|e| format!("texture zstd: {e}"))?,
                    _ => src.to_vec(),
                }
            }
            _ => d.get(pos..pos + size0).ok_or("texture data is cut short")?.to_vec(),
        };
        if raw.len() < size0 {
            return Err("texture data is cut short".into());
        }
        Ok(Tex { width, height, depth, format, flags, raw, png: None, res, disp, sheet })
    }

    pub fn is_cube(&self) -> bool {
        self.flags & CUBE != 0
    }

    /// VRF's IsHighDynamicRange (the formats Source 2 Viewer writes as .exr).
    pub fn is_hdr(&self) -> bool {
        matches!(self.format, 5..=14 | BC6H)
    }

    /// Whether Source 2 Viewer decodes it to half floats (its .exr then stores halves).
    pub fn is_half(&self) -> bool {
        matches!(self.format, R16F | RG1616F | RGBA16161616F | BC6H)
    }

    /// The stored bytes of one slice / face (top mip).
    pub fn part(&self, depth: usize, face: usize) -> Result<&[u8], String> {
        let faces = if self.is_cube() { 6 } else { 1 };
        let one = mip_bytes(self.format, self.width, self.height, 1);
        let at = (depth * faces + face) * one;
        self.raw.get(at..at + one).ok_or_else(|| format!("slice {depth} face {face} is past the texture's data"))
    }

    /// One slice / face as RGBA float (HDR formats keep their range; 8-bit ones are 0..1).
    pub fn rgba_f32(&self, depth: usize, face: usize) -> Result<Vec<[f32; 4]>, String> {
        let (w, h) = (self.width, self.height);
        let raw = self.part(depth, face)?;
        let hf = |c: &[u8], k: usize| half::f16::from_bits(u16::from_le_bytes([c[k], c[k + 1]])).to_f32();
        let ff = |c: &[u8], k: usize| f32::from_le_bytes([c[k], c[k + 1], c[k + 2], c[k + 3]]);
        Ok(match self.format {
            BC6H => crate::bc6h::decode(raw, w, h)?
                .into_iter()
                .map(|p| [half::f16::from_bits(p[0]).to_f32(), half::f16::from_bits(p[1]).to_f32(), half::f16::from_bits(p[2]).to_f32(), 1.0])
                .collect(),
            RGBA16161616F => raw.chunks_exact(8).take(w * h).map(|c| [hf(c, 0), hf(c, 2), hf(c, 4), hf(c, 6)]).collect(),
            RG1616F => raw.chunks_exact(4).take(w * h).map(|c| [hf(c, 0), hf(c, 2), 0.0, 1.0]).collect(),
            R16F => raw.chunks_exact(2).take(w * h).map(|c| [hf(c, 0), 0.0, 0.0, 1.0]).collect(),
            R32F => raw.chunks_exact(4).take(w * h).map(|c| [ff(c, 0), 0.0, 0.0, 1.0]).collect(),
            RGBA32323232F => raw.chunks_exact(16).take(w * h).map(|c| [ff(c, 0), ff(c, 4), ff(c, 8), ff(c, 12)]).collect(),
            _ => self.rgba8(depth, face)?.into_iter().map(|p| p.map(|v| v as f32 / 255.0)).collect(),
        })
    }

    /// One slice / face as RGBA8 (HDR formats clamped), before any of the hero textures' channel conversions.
    pub fn rgba8(&self, depth: usize, face: usize) -> Result<Vec<[u8; 4]>, String> {
        if let Some(px) = &self.png {
            return Ok(px.clone());
        }
        let (w, h) = (self.width, self.height);
        let raw = self.part(depth, face)?;
        let to8 = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
        Ok(match self.format {
            ATI1N | ATI2N => {
                let two = self.format == ATI2N;
                let bs = if two { 16 } else { 8 };
                let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
                if raw.len() < bw * bh * bs {
                    return Err("texture data is cut short".into());
                }
                let mut out = vec![[0u8, 0, 0, 255]; w * h];
                for by in 0..bh {
                    for bx in 0..bw {
                        let o = (by * bw + bx) * bs;
                        let r = bc4_block(&raw[o..o + 8]);
                        let g = if two { bc4_block(&raw[o + 8..o + 16]) } else { r };
                        for k in 0..16 {
                            let (x, y) = (bx * 4 + k % 4, by * 4 + k / 4);
                            if x < w && y < h {
                                // one channel reads as grey; two as red and green
                                out[y * w + x] = if two { [r[k], g[k], 0, 255] } else { [r[k], r[k], r[k], 255] };
                            }
                        }
                    }
                }
                out
            }
            DXT1 | DXT5 => {
                let bs = if self.format == DXT5 { 16 } else { 8 };
                let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
                if raw.len() < bw * bh * bs {
                    return Err("texture data is cut short".into());
                }
                let mut out = vec![[0u8; 4]; w * h];
                for by in 0..bh {
                    for bx in 0..bw {
                        let o = (by * bw + bx) * bs;
                        let px = if bs == 16 {
                            // BC3: BC4 alpha, then a four-colour BC1 block
                            let a = bc4_block(&raw[o..o + 8]);
                            let mut c = bc1_colors(&raw[o + 8..o + 16], true);
                            for (k, p) in c.iter_mut().enumerate() {
                                p[3] = a[k];
                            }
                            c
                        } else {
                            bc1_block(&raw[o..o + 8])
                        };
                        for k in 0..16 {
                            let (x, y) = (bx * 4 + k % 4, by * 4 + k / 4);
                            if x < w && y < h {
                                out[y * w + x] = px[k];
                            }
                        }
                    }
                }
                out
            }
            BC7 => {
                let mut img = vec![0u32; w * h];
                texture2ddecoder::decode_bc7(raw, w, h, &mut img).map_err(|e| format!("texture: {e}"))?;
                img.iter()
                    .map(|&c| {
                        let b = c.to_le_bytes();
                        [b[2], b[1], b[0], b[3]]
                    })
                    .collect()
            }
            RGBA8888 => raw.chunks_exact(4).take(w * h).map(|c| [c[0], c[1], c[2], c[3]]).collect(),
            BGRA8888 => raw.chunks_exact(4).take(w * h).map(|c| [c[2], c[1], c[0], c[3]]).collect(),
            I8 => raw.iter().take(w * h).map(|&v| [v, v, v, 255]).collect(),
            R8_UNORM => raw.iter().take(w * h).map(|&v| [v, 0, 0, 255]).collect(),
            IA88 => raw.chunks_exact(2).take(w * h).map(|c| [c[0], c[0], c[0], c[1]]).collect(),
            _ => self.rgba_f32(depth, face)?.into_iter().map(|p| p.map(to8)).collect(),
        })
    }

    /// The first slice as Source 2 Viewer exports it to PNG: RGBA8 with the compile settings' channel conversions
    /// (vtex.rs), cut to the picture's own size.
    pub fn image(&self) -> Result<crate::vtex::Rgba, String> {
        let mut px = self.rgba8(0, 0)?;
        let (w, h) = (self.width, self.height);
        crate::vtex::apply(&mut px, crate::vtex::codec_of(&self.res, self.format));
        let (dw, dh) = self.disp;
        let aw = if dw > 0 && (dw != 1 || w == 4) { dw } else { w };
        let ah = if dh > 0 && (dh != 1 || h == 4) { dh } else { h };
        if self.png.is_none() && (aw != w || ah != h) {
            let mut out = Vec::with_capacity(aw * ah);
            for y in 0..ah {
                out.extend_from_slice(&px[y * w..y * w + aw]);
            }
            px = out;
            return Ok(crate::vtex::Rgba { width: aw, height: ah, px });
        }
        Ok(crate::vtex::Rgba { width: w, height: h, px })
    }

    pub fn resource(&self) -> &Resource {
        &self.res
    }
}

/// A BC1 block's 16 pixels as TinyBCSharp (VRF) decodes them: the end colours and the in-between ones worked out
/// from the 5/6-bit values in float and rounded once.
fn bc1_block(b: &[u8]) -> [[u8; 4]; 16] {
    bc1_colors(b, false)
}

/// `four`: always the four-colour mode (BC2 / BC3 colour blocks).
fn bc1_colors(b: &[u8], four: bool) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([b[0], b[1]]) as u32;
    let c1 = u16::from_le_bytes([b[2], b[3]]) as u32;
    let raw = |c: u32| -> [f32; 3] { [((c >> 11) & 31) as f32 / 31.0, ((c >> 5) & 63) as f32 / 63.0, (c & 31) as f32 / 31.0] };
    let (fa, fz) = (raw(c0), raw(c1));
    let q = |v: f32| (v * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
    let mix = |wa: f32, wz: f32, d: f32| [q((wa * fa[0] + wz * fz[0]) / d), q((wa * fa[1] + wz * fz[1]) / d), q((wa * fa[2] + wz * fz[2]) / d), 255];
    let pal = if four || c0 > c1 {
        [mix(1.0, 0.0, 1.0), mix(0.0, 1.0, 1.0), mix(2.0, 1.0, 3.0), mix(1.0, 2.0, 3.0)]
    } else {
        [mix(1.0, 0.0, 1.0), mix(0.0, 1.0, 1.0), mix(1.0, 1.0, 2.0), [0, 0, 0, 0]]
    };
    let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    std::array::from_fn(|i| pal[((bits >> (2 * i)) & 3) as usize])
}

/// A BC4 block's 16 values, the in-between steps rounded to nearest.
fn bc4_block(b: &[u8]) -> [u8; 16] {
    let (a0, a1) = (b[0] as u32, b[1] as u32);
    let mut pal = [a0, a1, 0, 0, 0, 0, 0, 0];
    if a0 > a1 {
        for i in 1..7u32 {
            pal[i as usize + 1] = ((7 - i) * a0 + i * a1 + 3) / 7;
        }
    } else {
        for i in 1..5u32 {
            pal[i as usize + 1] = ((5 - i) * a0 + i * a1 + 2) / 5;
        }
        pal[6] = 0;
        pal[7] = 255;
    }
    let mut bits = u64::from_le_bytes([b[2], b[3], b[4], b[5], b[6], b[7], 0, 0]);
    let mut out = [0u8; 16];
    for v in out.iter_mut() {
        *v = pal[(bits & 7) as usize] as u8;
        bits >>= 3;
    }
    out
}
