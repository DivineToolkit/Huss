//! Compiled textures (vtex_c): the top mip decoded to RGBA8, with the conversions their compile settings call
//! for (YCoCg colour, hemi-octahedral and two-channel normal maps, roughness moved to alpha), as VRF's
//! Texture.GenerateBitmap does (ValveResourceFormat, MIT). Block formats decode through texture2ddecoder.

use crate::resource::Resource;

pub struct Rgba {
    pub width: usize,
    pub height: usize,
    /// RGBA, row by row.
    pub px: Vec<[u8; 4]>,
}

const DXT1: u8 = 1;
const DXT5: u8 = 2;
const I8: u8 = 3;
const RGBA8888: u8 = 4;
const RGBA16161616F: u8 = 10;
const PNG_RGBA8888: u8 = 16;
const PNG_DXT5: u8 = 18;
const BC6H: u8 = 19;
const BC7: u8 = 20;
const ATI2N: u8 = 21;
const IA88: u8 = 22;
const ATI1N: u8 = 27;
const BGRA8888: u8 = 28;
const R8_UNORM: u8 = 33;

const CUBE: u16 = 0x0010;
const VOLUME: u16 = 0x0020;

fn block_size(format: u8) -> Option<(usize, bool)> {
    Some(match format {
        DXT1 | ATI1N => (8, true),
        DXT5 | ATI2N | BC6H | BC7 => (16, true),
        I8 | R8_UNORM => (1, false),
        IA88 => (2, false),
        RGBA8888 | BGRA8888 => (4, false),
        RGBA16161616F => (8, false),
        _ => return None,
    })
}

fn mip(size: usize, level: usize) -> usize {
    (size >> level).max(1)
}

fn mip_bytes(format: u8, w: usize, h: usize, d: usize) -> usize {
    let (bs, block) = block_size(format).unwrap_or((4, false));
    if block {
        let w = w.div_ceil(4) * 4;
        let h = h.div_ceil(4) * 4;
        let d = if d > 1 && d < 4 { 4 } else { d };
        (w * h / 16) * d * bs
    } else {
        w * h * d * bs
    }
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Codec {
    ycocg: bool,
    hemi_oct: bool,
    blue_to_alpha: bool,
    reconstruct_z: bool,
    swap_ra: bool,
}

pub(crate) fn codec_of(res: &Resource, format: u8) -> Codec {
    let mut c = Codec::default();
    let (mut normal, mut aniso_rg) = (false, false);
    for (s, comp) in res.special_deps() {
        if comp != "CompileTexture" {
            continue;
        }
        normal |= s == "Texture Compiler Version Image NormalizeNormals";
        aniso_rg |= s == "Texture Compiler Version Mip AnisoRoughness_RG";
        match s.as_str() {
            "Texture Compiler Version Image YCoCg Conversion" => c.ycocg = true,
            "Texture Compiler Version Mip HemiOctNormal" => c.hemi_oct = true,
            "Texture Compiler Version Mip HemiOctIsoRoughness_RG_B" | "Texture Compiler Version Mip HemiOctAnisoRoughness" => {
                c.hemi_oct = true;
                c.blue_to_alpha = true;
            }
            _ => {}
        }
    }
    if aniso_rg {
        normal = false;
        c.hemi_oct = false;
        c.blue_to_alpha = false;
    }
    if format == ATI2N {
        c.blue_to_alpha = false;
    }
    if normal && !c.hemi_oct {
        match format {
            DXT5 => {
                c.swap_ra = true;
                c.reconstruct_z = true;
            }
            ATI2N => c.reconstruct_z = true,
            _ => {}
        }
    }
    c
}

fn unorm8(v: f32) -> u8 {
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}

pub(crate) fn apply(px: &mut [[u8; 4]], c: Codec) {
    for p in px.iter_mut() {
        if c.swap_ra {
            p.swap(0, 3);
        }
        if c.ycocg {
            let (r, g, b, a) = (p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0);
            let scale = b * (255.0 / 8.0) + 1.0;
            let co = (r - 128.0 / 255.0) / scale;
            let cg = (g - 128.0 / 255.0) / scale;
            let to = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            *p = [to(a + co - cg), to(a + cg), to(a - co - cg), 255];
        }
        if c.blue_to_alpha {
            p[3] = p[2];
        }
        if c.hemi_oct {
            let x = (p[0] as f32 + p[1] as f32) / 255.0 - 1.003922;
            let y = (p[0] as f32 - p[1] as f32) / 255.0;
            let z = 1.0 - x.abs() - y.abs();
            let l = (x * x + y * y + z * z).sqrt();
            p[0] = unorm8(x / l * 0.5 + 0.5);
            p[1] = unorm8(y / l * 0.5 + 0.5);
            p[2] = unorm8(z / l * 0.5 + 0.5);
        }
        if c.reconstruct_z {
            let x = p[0] as f32 / 255.0 * 2.0 - 1.0;
            let y = p[1] as f32 / 255.0 * 2.0 - 1.0;
            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
            p[2] = unorm8(z * 0.5 + 0.5);
        }
    }
}

fn u16_at(d: &[u8], o: usize) -> Result<u16, String> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| "texture header is cut short".to_string())
}
fn u32_at(d: &[u8], o: usize) -> Result<u32, String> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| "texture header is cut short".to_string())
}

pub fn decode(bytes: Vec<u8>) -> Result<Rgba, String> {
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
    let depth = u16_at(d, o + 24)? as usize;
    let format = d[o + 26];
    let mips = d[o + 27] as usize;
    let extra_off = u32_at(d, o + 32)? as usize;
    let extra_count = u32_at(d, o + 36)? as usize;
    let (mut disp_w, mut disp_h) = (0usize, 0usize);
    let mut compressed: Option<(u32, Vec<usize>)> = None;
    let mut eo = o + 32 + extra_off;
    for _ in 0..extra_count {
        let kind = u32_at(d, eo)?;
        let off = eo + 4 + u32_at(d, eo + 4)? as usize;
        match kind {
            // METADATA
            3 => {
                let w = u16_at(d, off + 2)? as usize;
                let h = u16_at(d, off + 4)? as usize;
                if w > 0 && h > 0 && width >= w && height >= h {
                    disp_w = w;
                    disp_h = h;
                }
            }
            // COMPRESSED_MIP_SIZE
            4 => {
                let method = u32_at(d, off)?;
                let mo = off + 4 + u32_at(d, off + 4)? as usize;
                let n = u32_at(d, off + 8)? as usize;
                let sizes = (0..n).map(|i| u32_at(d, mo + i * 4).map(|v| v as usize)).collect::<Result<Vec<_>, _>>()?;
                compressed = Some((method, sizes));
            }
            _ => {}
        }
        eo += 12;
    }
    let actual_w = if disp_w > 0 && (disp_w != 1 || width == 4) { disp_w } else { width };
    let actual_h = if disp_h > 0 && (disp_h != 1 || height == 4) { disp_h } else { height };
    let data_start = blk.offset + blk.size;

    if format == PNG_RGBA8888 || format == PNG_DXT5 {
        let img = image::load_from_memory_with_format(&d[data_start..], image::ImageFormat::Png).map_err(|e| format!("texture PNG: {e}"))?.to_rgba8();
        let (w, h) = img.dimensions();
        let px = img.into_raw().chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
        return Ok(Rgba { width: w as usize, height: h as usize, px });
    }
    if block_size(format).is_none() {
        return Err(format!("texture format {format} is not supported"));
    }
    let faces = if flags & CUBE != 0 { 6 } else { 1 };
    let dep = |l: usize| (if flags & VOLUME != 0 { mip(depth, l) } else { depth }) * faces;
    // mips are stored smallest first
    let mut pos = data_start;
    if mips > 1 {
        for l in (1..mips).rev() {
            let mut size = mip_bytes(format, mip(width, l), mip(height, l), dep(l));
            if let Some((_, c)) = &compressed {
                if let Some(&cs) = c.get(l) {
                    size = size.min(cs);
                }
            }
            pos += size;
        }
    }
    let size0 = mip_bytes(format, width, height, dep(0));
    let raw: Vec<u8> = match &compressed {
        Some((method, c)) if c.first().is_some_and(|&cs| cs < size0) => {
            let cs = c[0];
            let src = d.get(pos..pos + cs).ok_or("texture data is cut short")?;
            match method {
                1 => crate::lz4::decode(src, size0)?,
                2 => zstd::bulk::decompress(src, size0).map_err(|e| format!("texture zstd: {e}"))?,
                _ => src.to_vec(),
            }
        }
        _ => d.get(pos..pos + size0).ok_or("texture data is cut short")?.to_vec(),
    };
    // the first slice / face
    let slice = mip_bytes(format, width, height, 1);
    let raw = &raw[..slice.min(raw.len())];

    let (w, h) = (width, height);
    let mut px: Vec<[u8; 4]> = match format {
        DXT1 | DXT5 | ATI1N | ATI2N | BC7 | BC6H => {
            let mut img = vec![0u32; w * h];
            let r = match format {
                DXT1 => texture2ddecoder::decode_bc1(raw, w, h, &mut img),
                DXT5 => texture2ddecoder::decode_bc3(raw, w, h, &mut img),
                ATI1N => texture2ddecoder::decode_bc4(raw, w, h, &mut img),
                ATI2N => texture2ddecoder::decode_bc5(raw, w, h, &mut img),
                BC7 => texture2ddecoder::decode_bc7(raw, w, h, &mut img),
                _ => texture2ddecoder::decode_bc6(raw, w, h, &mut img, false),
            };
            r.map_err(|e| format!("texture: {e}"))?;
            img.iter().map(|&c| {
                let b = c.to_le_bytes();
                [b[2], b[1], b[0], b[3]]
            }).collect()
        }
        RGBA8888 => raw.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect(),
        BGRA8888 => raw.chunks_exact(4).map(|c| [c[2], c[1], c[0], c[3]]).collect(),
        I8 | R8_UNORM => raw.iter().map(|&v| if format == I8 { [v, v, v, 255] } else { [v, 0, 0, 255] }).collect(),
        IA88 => raw.chunks_exact(2).map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        RGBA16161616F => raw
            .chunks_exact(8)
            .map(|c| {
                let f = |k: usize| half::f16::from_bits(u16::from_le_bytes([c[k], c[k + 1]])).to_f32();
                [unorm8(f(0)), unorm8(f(2)), unorm8(f(4)), unorm8(f(6))]
            })
            .collect(),
        _ => unreachable!(),
    };
    if px.len() < w * h {
        return Err("texture data is cut short".into());
    }
    apply(&mut px, codec_of(&res, format));
    // the display rect (top left)
    if actual_w != w || actual_h != h {
        let mut out = Vec::with_capacity(actual_w * actual_h);
        for y in 0..actual_h {
            out.extend_from_slice(&px[y * w..y * w + actual_w]);
        }
        px = out;
    }
    Ok(Rgba { width: actual_w, height: actual_h, px })
}
