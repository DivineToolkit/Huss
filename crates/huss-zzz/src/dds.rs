//! DDS textures as ZZMI mods ship them (BC7 sRGB for colour, BC1/BC3/BC5, BC6H and plain RGBA8 too): the top mip,
//! decoded to RGBA8.

use huss_core::model::Image;

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Fmt {
    Bc1,
    Bc2,
    Bc3,
    Bc4,
    Bc5,
    Bc6u,
    Bc6s,
    Bc7,
    Rgba8,
    Bgra8,
    Bgrx8,
    /// One byte a pixel (R8, A8 or legacy luminance): grey.
    R8,
    /// Two bytes a pixel (R8G8): red and green.
    Rg8,
    /// Half floats, four a pixel.
    Rgba16f,
    /// 16-bit unsigned, four a pixel.
    Rgba16,
    /// 10:10:10:2 packed.
    Rgb10a2,
    /// 5:6:5 packed, blue low.
    B5g6r5,
    /// Legacy 24-bit, blue first.
    Bgr8,
    /// 32-bit floats, four a pixel.
    Rgba32f,
}

/// A half float as 0..255.
fn half(h: u16) -> u8 {
    let (e, m) = ((h >> 10) & 0x1f, (h & 0x3ff) as f32);
    let v = if h & 0x8000 != 0 { 0.0 } else if e == 0 { m / 1024.0 / 16384.0 } else if e == 31 { 1.0 } else { (1.0 + m / 1024.0) * 2f32.powi(e as i32 - 15) };
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Block-compressed pixels as RGBA8, in bands of block rows decoded side by side (one 4K BC7 map is 16 million
/// pixels: one thread takes about half a second on it).
fn decode_blocks(fmt: Fmt, data: &[u8], width: usize, height: usize, bsize: usize) -> Result<Vec<u8>, String> {
    let rows = height.div_ceil(4);
    let row_bytes = width.div_ceil(4) * bsize;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    let bands = (rows / 16).clamp(1, threads);
    let mut out = vec![0u8; width * height * 4];
    let one = |r0: usize, r1: usize, dst: &mut [u8]| -> Result<(), String> {
        let h = (r1 * 4).min(height) - r0 * 4;
        let src = &data[r0 * row_bytes..r1 * row_bytes];
        let mut px = vec![0u32; width * h];
        let r = match fmt {
            Fmt::Bc1 => texture2ddecoder::decode_bc1(src, width, h, &mut px),
            Fmt::Bc2 => texture2ddecoder::decode_bc2(src, width, h, &mut px),
            Fmt::Bc3 => texture2ddecoder::decode_bc3(src, width, h, &mut px),
            Fmt::Bc4 => texture2ddecoder::decode_bc4(src, width, h, &mut px),
            Fmt::Bc5 => texture2ddecoder::decode_bc5(src, width, h, &mut px),
            _ => texture2ddecoder::decode_bc7(src, width, h, &mut px),
        };
        r.map_err(|e| format!("DDS: {e}"))?;
        // texture2ddecoder writes BGRA in a little-endian u32
        for (d, &c) in dst.chunks_exact_mut(4).zip(&px) {
            let b = c.to_le_bytes();
            d.copy_from_slice(&[b[2], b[1], b[0], b[3]]);
        }
        Ok(())
    };
    if bands == 1 {
        one(0, rows, &mut out)?;
        return Ok(out);
    }
    let mut parts: Vec<(usize, usize, &mut [u8])> = Vec::with_capacity(bands);
    let mut rest: &mut [u8] = &mut out;
    for k in 0..bands {
        let (r0, r1) = (k * rows / bands, (k + 1) * rows / bands);
        let len = ((r1 * 4).min(height) - r0 * 4) * width * 4;
        let (a, b) = std::mem::take(&mut rest).split_at_mut(len);
        parts.push((r0, r1, a));
        rest = b;
    }
    let errs: Vec<Result<(), String>> = std::thread::scope(|sc| {
        let hs: Vec<_> = parts.into_iter().map(|(r0, r1, d)| sc.spawn(move || one(r0, r1, d))).collect();
        hs.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("DDS: the decoder failed".into()))).collect()
    });
    errs.into_iter().collect::<Result<(), String>>()?;
    Ok(out)
}

/// Decodes a .dds. `alpha`: keep the alpha channel (else it reads 255: a ZZZ colour map's alpha is a mask for
/// the game's shader, not see-through).
pub fn decode(bytes: &[u8], alpha: bool) -> Result<Image, String> {
    // 3DMigoto loads PNG and JPEG textures too (some exporters and toggle mods write them)
    if bytes.starts_with(b"\x89PNG") || bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        let mut img = if bytes[0] == 0x89 { crate::material::png_from(std::io::Cursor::new(bytes), false)? } else { jpeg(bytes)? };
        if !alpha {
            for a in img.rgba.iter_mut().skip(3).step_by(4) {
                *a = 255;
            }
        }
        img.has_alpha = alpha;
        return Ok(img);
    }
    if bytes.len() < 128 || &bytes[..4] != b"DDS " {
        return Err("not a DDS texture".into());
    }
    let height = u32_at(bytes, 12) as usize;
    let width = u32_at(bytes, 16) as usize;
    let pf_flags = u32_at(bytes, 80);
    let fourcc = &bytes[84..88];
    let (fmt, start) = if fourcc == b"DX10" {
        if bytes.len() < 148 {
            return Err("DDS header cut short".into());
        }
        let f = match u32_at(bytes, 128) {
            70..=72 => Fmt::Bc1,
            73..=75 => Fmt::Bc2,
            76..=78 => Fmt::Bc3,
            79..=81 => Fmt::Bc4,
            82..=84 => Fmt::Bc5,
            95 => Fmt::Bc6u,
            96 => Fmt::Bc6s,
            97..=99 => Fmt::Bc7,
            27..=32 => Fmt::Rgba8,
            87 | 90 | 91 => Fmt::Bgra8,
            88 | 92 | 93 => Fmt::Bgrx8,
            60..=65 => Fmt::R8,
            48..=52 => Fmt::Rg8,
            10 => Fmt::Rgba16f,
            2 => Fmt::Rgba32f,
            11 | 12 => Fmt::Rgba16,
            23..=25 => Fmt::Rgb10a2,
            85 => Fmt::B5g6r5,
            other => return Err(format!("DDS format {other} is not supported")),
        };
        (f, 148)
    } else if pf_flags & 0x4 != 0 {
        let f = match fourcc {
            b"DXT1" => Fmt::Bc1,
            b"DXT2" | b"DXT3" => Fmt::Bc2,
            b"DXT4" | b"DXT5" => Fmt::Bc3,
            b"ATI1" | b"BC4U" => Fmt::Bc4,
            b"ATI2" | b"BC5U" => Fmt::Bc5,
            b"BC4S" => Fmt::Bc4,
            b"BC5S" => Fmt::Bc5,
            // D3D9 format numbers in the fourcc: A16B16G16R16, A16B16G16R16F, A32B32G32R32F
            [36, 0, 0, 0] => Fmt::Rgba16,
            [113, 0, 0, 0] => Fmt::Rgba16f,
            [116, 0, 0, 0] => Fmt::Rgba32f,
            _ => return Err(format!("DDS format {} is not supported", String::from_utf8_lossy(fourcc))),
        };
        (f, 128)
    } else if u32_at(bytes, 88) == 32 {
        // uncompressed 32-bit: red where its mask says
        (if u32_at(bytes, 92) == 0x00ff_0000 { if pf_flags & 0x1 != 0 { Fmt::Bgra8 } else { Fmt::Bgrx8 } } else { Fmt::Rgba8 }, 128)
    } else if u32_at(bytes, 88) == 24 {
        (Fmt::Bgr8, 128)
    } else if u32_at(bytes, 88) == 16 && u32_at(bytes, 92) == 0xf800 {
        (Fmt::B5g6r5, 128)
    } else if u32_at(bytes, 88) == 16 {
        // luminance + alpha (or R8G8)
        (Fmt::Rg8, 128)
    } else if u32_at(bytes, 88) == 8 {
        (Fmt::R8, 128)
    } else {
        return Err("DDS pixel format is not supported".into());
    };
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return Err("DDS size is out of range".into());
    }
    let data = &bytes[start..];
    let block = |b: usize| width.div_ceil(4) * height.div_ceil(4) * b;
    let need = match fmt {
        Fmt::Bc1 | Fmt::Bc4 => block(8),
        Fmt::Bc2 | Fmt::Bc3 | Fmt::Bc5 | Fmt::Bc6u | Fmt::Bc6s | Fmt::Bc7 => block(16),
        Fmt::R8 => width * height,
        Fmt::Rg8 | Fmt::B5g6r5 => width * height * 2,
        Fmt::Bgr8 => width * height * 3,
        Fmt::Rgba16f | Fmt::Rgba16 => width * height * 8,
        Fmt::Rgba32f => width * height * 16,
        _ => width * height * 4,
    };
    if data.len() < need {
        return Err("DDS texture is cut short".into());
    }
    let data = &data[..need];
    let mut rgba: Vec<u8> = match fmt {
        Fmt::Rgba8 => data.to_vec(),
        // half floats (huss_core's decoder: the crate's panics on some blocks), read as 0..1: light and material maps
        // keep their values in that range
        Fmt::Bc6u | Fmt::Bc6s => huss_core::bc6h::decode(data, width, height)?.iter().flat_map(|p| [half(p[0]), half(p[1]), half(p[2]), 255]).collect(),
        Fmt::Bgra8 | Fmt::Bgrx8 => data.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], if fmt == Fmt::Bgrx8 { 255 } else { c[3] }]).collect(),
        Fmt::R8 => data.iter().flat_map(|&v| [v, v, v, 255]).collect(),
        Fmt::Rg8 => data.chunks_exact(2).flat_map(|c| [c[0], c[1], 0, 255]).collect(),
        Fmt::Bgr8 => data.chunks_exact(3).flat_map(|c| [c[2], c[1], c[0], 255]).collect(),
        Fmt::B5g6r5 => data
            .chunks_exact(2)
            .flat_map(|c| {
                let v = u16::from_le_bytes([c[0], c[1]]);
                let (r, g, b) = ((v >> 11) & 31, (v >> 5) & 63, v & 31);
                [(r * 255 / 31) as u8, (g * 255 / 63) as u8, (b * 255 / 31) as u8, 255]
            })
            .collect(),
        Fmt::Rgba16f => data.chunks_exact(2).map(|c| half(u16::from_le_bytes([c[0], c[1]]))).collect(),
        Fmt::Rgba16 => data.chunks_exact(2).map(|c| c[1]).collect(),
        Fmt::Rgba32f => data.chunks_exact(4).map(|c| (f32::from_le_bytes([c[0], c[1], c[2], c[3]]).clamp(0.0, 1.0) * 255.0 + 0.5) as u8).collect(),
        Fmt::Rgb10a2 => data
            .chunks_exact(4)
            .flat_map(|c| {
                let v = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                [((v & 1023) >> 2) as u8, (((v >> 10) & 1023) >> 2) as u8, (((v >> 20) & 1023) >> 2) as u8, ((v >> 30) * 85) as u8]
            })
            .collect(),
        _ => {
            let bsize = if matches!(fmt, Fmt::Bc1 | Fmt::Bc4) { 8 } else { 16 };
            decode_blocks(fmt, data, width, height, bsize)?
        }
    };
    if !alpha {
        for a in rgba.iter_mut().skip(3).step_by(4) {
            *a = 255;
        }
    }
    Ok(Image { width: width as u32, height: height as u32, has_alpha: alpha, linear: false, rgba })
}

fn jpeg(bytes: &[u8]) -> Result<Image, String> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut dec = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), opts);
    let rgba = dec.decode().map_err(|e| format!("JPEG: {e:?}"))?;
    let info = dec.info().ok_or("JPEG: no size")?;
    let (w, h) = (info.width as u32, info.height as u32);
    if rgba.len() != (w * h * 4) as usize {
        return Err("JPEG: unexpected pixel layout".into());
    }
    Ok(Image { width: w, height: h, has_alpha: false, linear: false, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(fourcc: &[u8; 4], w: u32, h: u32) -> Vec<u8> {
        let mut b = vec![0u8; 128];
        b[..4].copy_from_slice(b"DDS ");
        b[12..16].copy_from_slice(&h.to_le_bytes());
        b[16..20].copy_from_slice(&w.to_le_bytes());
        b[80..84].copy_from_slice(&4u32.to_le_bytes());
        b[84..88].copy_from_slice(fourcc);
        b
    }

    #[test]
    fn bc1_block() {
        // one 4x4 block, all colour0 = pure red (565: 0xF800)
        let mut b = header(b"DXT1", 4, 4);
        b.extend_from_slice(&[0x00, 0xF8, 0x00, 0x00, 0, 0, 0, 0]);
        let img = decode(&b, false).unwrap();
        assert_eq!((img.width, img.height), (4, 4));
        assert_eq!(&img.rgba[..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn bands_match_one_pass() {
        // 64 x 198 of noise as BC1 (and BC7): decoded in bands, the same pixels as in one go
        let (w, h) = (64usize, 198usize);
        for (fmt, bs) in [(Fmt::Bc1, 8usize), (Fmt::Bc7, 16)] {
            let n = w.div_ceil(4) * h.div_ceil(4) * bs;
            let mut x: u32 = 12345;
            let data: Vec<u8> = (0..n).map(|_| { x = x.wrapping_mul(1103515245).wrapping_add(12345); (x >> 16) as u8 }).collect();
            let mut px = vec![0u32; w * h];
            if fmt == Fmt::Bc1 { texture2ddecoder::decode_bc1(&data, w, h, &mut px).unwrap() } else { texture2ddecoder::decode_bc7(&data, w, h, &mut px).unwrap() }
            let want: Vec<u8> = px.iter().flat_map(|&c| { let b = c.to_le_bytes(); [b[2], b[1], b[0], b[3]] }).collect();
            assert_eq!(decode_blocks(fmt, &data, w, h, bs).unwrap(), want);
        }
    }

    #[test]
    fn plain_formats() {
        let dx10 = |f: u32, w: u32, px: &[u8]| {
            let mut b = header(b"DX10", w, 1);
            b.extend_from_slice(&f.to_le_bytes());
            b.extend_from_slice(&[3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
            b.extend_from_slice(px);
            decode(&b, true).unwrap().rgba
        };
        assert_eq!(dx10(61, 1, &[200]), [200, 200, 200, 255]);
        assert_eq!(dx10(49, 1, &[10, 20]), [10, 20, 0, 255]);
        // half floats 1.0, 0.5, 0, 1
        assert_eq!(dx10(10, 1, &[0x00, 0x3c, 0x00, 0x38, 0, 0, 0x00, 0x3c]), [255, 128, 0, 255]);
        assert_eq!(dx10(85, 1, &[0x00, 0xf8]), [255, 0, 0, 255]);
        // a D3D9 format number in the fourcc: A16B16G16R16F
        let mut b = header(&[113, 0, 0, 0], 1, 1);
        b.extend_from_slice(&[0x00, 0x3c, 0x00, 0x00, 0x00, 0x3c, 0x00, 0x3c]);
        assert_eq!(decode(&b, true).unwrap().rgba, [255, 0, 255, 255]);
    }

    #[test]
    fn reads_png() {
        // a 1x1 red PNG
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 1, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&[255, 0, 0, 128]).unwrap();
        }
        let img = decode(&out, false).unwrap();
        assert_eq!((img.width, img.height, &img.rgba[..]), (1, 1, &[255, 0, 0, 255][..]));
        assert_eq!(decode(&out, true).unwrap().rgba[3], 128);
    }

    #[test]
    fn rejects_junk() {
        assert!(decode(b"nope", false).is_err());
        let b = header(b"DXT1", 4, 4); // no data
        assert!(decode(&b, false).is_err());
    }
}
