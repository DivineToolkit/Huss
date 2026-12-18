//! League .tex and .dds textures decoded to RGBA8 on the CPU (formats/tex.js).

use crate::reader::{err, u32_at, Result};
use huss_core::model::Image;

pub fn decode(data: &[u8]) -> Result<Image> {
    if data.len() < 4 {
        return err("texture is empty");
    }
    match &data[0..4] {
        b"TEX\0" => decode_tex(data),
        b"DDS " => decode_dds(data),
        _ => err("Unsupported texture format"),
    }
}

fn decode_tex(u8s: &[u8]) -> Result<Image> {
    if u8s.len() < 12 {
        return err(".tex file is truncated");
    }
    let width = u16::from_le_bytes([u8s[4], u8s[5]]) as usize;
    let height = u16::from_le_bytes([u8s[6], u8s[7]]) as usize;
    let format = u8s[9];
    let has_mips = u8s[11] & 1 != 0;
    let blocks = width.div_ceil(4).max(1) * height.div_ceil(4).max(1);
    let size = match format {
        10 => blocks * 8,
        11 | 12 => blocks * 16,
        20 => width * height * 4,
        f => return err(format!("Unsupported .tex pixel format {f}")),
    };
    // With mipmaps the chain is stored smallest-first, so the full-size image is the tail of the file.
    let offset = if has_mips { u8s.len().checked_sub(size) } else { Some(12) };
    let offset = match offset {
        Some(o) if o >= 12 && o + size <= u8s.len() => o,
        _ => return err(".tex file is truncated"),
    };
    let mut out = vec![0u8; width * height * 4];
    match format {
        10 => bc1(u8s, offset, width, height, &mut out),
        11 => bc2(u8s, offset, width, height, &mut out),
        12 => bc3(u8s, offset, width, height, &mut out),
        _ => bgra_to_rgba(u8s, offset, width * height, &mut out),
    }
    let has_alpha = format != 10 && Image::scan_alpha(&out);
    Ok(Image { width: width as u32, height: height as u32, has_alpha, linear: false, rgba: out })
}

fn decode_dds(u8s: &[u8]) -> Result<Image> {
    if u8s.len() < 128 {
        return err(".dds file is truncated");
    }
    let height = u32_at(u8s, 12) as usize;
    let width = u32_at(u8s, 16) as usize;
    let pf_flags = u32_at(u8s, 80);
    let four_cc = &u8s[84..88];
    let bit_count = u32_at(u8s, 88);
    let mut out = vec![0u8; width * height * 4];
    let px = width * height;
    let need = |off: usize, n: usize| if off + n <= u8s.len() { Ok(()) } else { err(".dds file is truncated") };
    let blocks = width.div_ceil(4) * height.div_ceil(4);
    if pf_flags & 0x4 != 0 {
        let mut offset = 128;
        let mut dxt1 = false;
        match four_cc {
            b"DXT1" => {
                need(offset, blocks * 8)?;
                bc1(u8s, offset, width, height, &mut out);
                dxt1 = true;
            }
            b"DXT3" => {
                need(offset, blocks * 16)?;
                bc2(u8s, offset, width, height, &mut out)
            }
            b"DXT5" => {
                need(offset, blocks * 16)?;
                bc3(u8s, offset, width, height, &mut out)
            }
            b"DX10" => {
                need(128, 20)?;
                let dxgi = u32_at(u8s, 128);
                offset = 148;
                match dxgi {
                    71 | 72 => {
                        need(offset, blocks * 8)?;
                        bc1(u8s, offset, width, height, &mut out)
                    }
                    74 | 75 => {
                        need(offset, blocks * 16)?;
                        bc2(u8s, offset, width, height, &mut out)
                    }
                    77 | 78 => {
                        need(offset, blocks * 16)?;
                        bc3(u8s, offset, width, height, &mut out)
                    }
                    87 | 91 => {
                        need(offset, px * 4)?;
                        bgra_to_rgba(u8s, offset, px, &mut out)
                    }
                    28 | 29 => {
                        need(offset, px * 4)?;
                        out.copy_from_slice(&u8s[offset..offset + px * 4])
                    }
                    d => return err(format!("Unsupported DDS DXGI format {d}")),
                }
            }
            c => return err(format!("Unsupported DDS compression {}", String::from_utf8_lossy(c))),
        }
        let has_alpha = !dxt1 && Image::scan_alpha(&out);
        return Ok(Image { width: width as u32, height: height as u32, has_alpha, linear: false, rgba: out });
    }
    let offset = 128;
    match bit_count {
        32 => {
            need(offset, px * 4)?;
            if u32_at(u8s, 92) == 0x0000_00ff {
                out.copy_from_slice(&u8s[offset..offset + px * 4]);
            } else {
                bgra_to_rgba(u8s, offset, px, &mut out);
            }
            if pf_flags & 0x1 == 0 {
                out.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
            }
        }
        24 => {
            need(offset, px * 3)?;
            for i in 0..px {
                let p = offset + i * 3;
                out[i * 4..i * 4 + 4].copy_from_slice(&[u8s[p + 2], u8s[p + 1], u8s[p], 255]);
            }
        }
        b => return err(format!("Unsupported DDS bit depth {b}")),
    }
    let has_alpha = Image::scan_alpha(&out);
    Ok(Image { width: width as u32, height: height as u32, has_alpha, linear: false, rgba: out })
}

fn bgra_to_rgba(src: &[u8], off: usize, pixels: usize, out: &mut [u8]) {
    for i in 0..pixels {
        let p = off + i * 4;
        out[i * 4..i * 4 + 4].copy_from_slice(&[src[p + 2], src[p + 1], src[p], src[p + 3]]);
    }
}

/// The 4-colour palette of a BC colour block (tex.js colorBlock; integer division matches the JS Uint8Array truncation).
fn color_block(src: &[u8], p: usize, force_four: bool) -> [[u8; 4]; 4] {
    let c0 = u16::from_le_bytes([src[p], src[p + 1]]);
    let c1 = u16::from_le_bytes([src[p + 2], src[p + 3]]);
    let ex = |c: u16| {
        let (r, g, b) = ((c >> 11) & 31, (c >> 5) & 63, c & 31);
        [((r << 3) | (r >> 2)) as u32, ((g << 2) | (g >> 4)) as u32, ((b << 3) | (b >> 2)) as u32]
    };
    let (a, b) = (ex(c0), ex(c1));
    let mut pal = [[0u8; 4]; 4];
    pal[0] = [a[0] as u8, a[1] as u8, a[2] as u8, 255];
    pal[1] = [b[0] as u8, b[1] as u8, b[2] as u8, 255];
    if c0 > c1 || force_four {
        for k in 0..3 {
            pal[2][k] = ((2 * a[k] + b[k] + 1) / 3) as u8;
            pal[3][k] = ((a[k] + 2 * b[k] + 1) / 3) as u8;
        }
        pal[2][3] = 255;
        pal[3][3] = 255;
    } else {
        for k in 0..3 {
            pal[2][k] = ((a[k] + b[k]) >> 1) as u8;
        }
        pal[2][3] = 255;
        pal[3] = [0, 0, 0, 0];
    }
    pal
}

fn write_colors(src: &[u8], p: usize, pal: &[[u8; 4]; 4], x0: usize, y0: usize, w: usize, h: usize, out: &mut [u8], keep_alpha: bool) {
    for y in 0..4 {
        let py = y0 + y;
        if py >= h {
            break;
        }
        let row = src[p + 4 + y];
        for x in 0..4 {
            let px = x0 + x;
            if px >= w {
                continue;
            }
            let c = pal[((row >> (x * 2)) & 3) as usize];
            let o = (py * w + px) * 4;
            out[o..o + 3].copy_from_slice(&c[..3]);
            if !keep_alpha {
                out[o + 3] = c[3];
            }
        }
    }
}

fn bc1(src: &[u8], off: usize, w: usize, h: usize, out: &mut [u8]) {
    let mut p = off;
    for by in (0..h).step_by(4) {
        for bx in (0..w).step_by(4) {
            let pal = color_block(src, p, false);
            write_colors(src, p, &pal, bx, by, w, h, out, false);
            p += 8;
        }
    }
}

fn bc2(src: &[u8], off: usize, w: usize, h: usize, out: &mut [u8]) {
    let mut p = off;
    for by in (0..h).step_by(4) {
        for bx in (0..w).step_by(4) {
            for y in 0..4 {
                if by + y >= h {
                    break;
                }
                let row = u16::from_le_bytes([src[p + y * 2], src[p + y * 2 + 1]]);
                for x in 0..4 {
                    if bx + x >= w {
                        break;
                    }
                    out[((by + y) * w + bx + x) * 4 + 3] = (((row >> (x * 4)) & 15) * 17) as u8;
                }
            }
            let pal = color_block(src, p + 8, true);
            write_colors(src, p + 8, &pal, bx, by, w, h, out, true);
            p += 16;
        }
    }
}

fn bc3(src: &[u8], off: usize, w: usize, h: usize, out: &mut [u8]) {
    let mut p = off;
    for by in (0..h).step_by(4) {
        for bx in (0..w).step_by(4) {
            let (a0, a1) = (src[p] as u32, src[p + 1] as u32);
            let mut ap = [0u8; 8];
            ap[0] = a0 as u8;
            ap[1] = a1 as u8;
            if a0 > a1 {
                for i in 1..7u32 {
                    ap[i as usize + 1] = (((7 - i) * a0 + i * a1 + 3) / 7) as u8;
                }
            } else {
                for i in 1..5u32 {
                    ap[i as usize + 1] = (((5 - i) * a0 + i * a1 + 2) / 5) as u8;
                }
                ap[6] = 0;
                ap[7] = 255;
            }
            // 48 bits of 3-bit indices, split in two 24-bit halves
            let lo = src[p + 2] as u32 | (src[p + 3] as u32) << 8 | (src[p + 4] as u32) << 16;
            let hi = src[p + 5] as u32 | (src[p + 6] as u32) << 8 | (src[p + 7] as u32) << 16;
            for y in 0..4 {
                if by + y >= h {
                    break;
                }
                let bits = if y < 2 { lo >> (y * 12) } else { hi >> ((y - 2) * 12) };
                for x in 0..4 {
                    if bx + x >= w {
                        break;
                    }
                    out[((by + y) * w + bx + x) * 4 + 3] = ap[((bits >> (x * 3)) & 7) as usize];
                }
            }
            let pal = color_block(src, p + 8, true);
            write_colors(src, p + 8, &pal, bx, by, w, h, out, true);
            p += 16;
        }
    }
}

/// A map texture (env.js compressedTexture / plainTexture).
///
/// A BC1-3 .tex keeps its blocks: the mip chain (stored smallest first in the file) is walked back from
/// the end; with a complete chain, levels larger than `max_size` are dropped (backgrounds end up blurred).
/// With `compressed` false, or for any other format, the texture is decoded to RGBA8 (for a BC .tex the
/// level chosen above, so it is no larger than `max_size` either; one level, the renderer makes mips).
pub fn scene_texture(data: &[u8], compressed: bool, max_size: u32) -> Result<huss_core::scene::SceneTexture> {
    use huss_core::scene::{SceneTexture, TexFormat, TexLevel};
    if let Some((format, levels)) = bc_levels(data, max_size) {
        let level0 = &levels[0];
        // a BC texture's top level must be whole blocks on the GPU
        if compressed && level0.width % 4 == 0 && level0.height % 4 == 0 {
            return Ok(SceneTexture { format, has_alpha: format != TexFormat::Bc1, levels });
        }
        let (w, h) = (level0.width as usize, level0.height as usize);
        let mut out = vec![0u8; w * h * 4];
        match format {
            TexFormat::Bc1 => bc1(&level0.data, 0, w, h, &mut out),
            TexFormat::Bc2 => bc2(&level0.data, 0, w, h, &mut out),
            _ => bc3(&level0.data, 0, w, h, &mut out),
        }
        return Ok(SceneTexture {
            format: TexFormat::Rgba8,
            has_alpha: format != TexFormat::Bc1 && Image::scan_alpha(&out),
            levels: vec![TexLevel { width: w as u32, height: h as u32, data: out }],
        });
    }
    let img = decode(data)?;
    Ok(SceneTexture { format: TexFormat::Rgba8, has_alpha: img.has_alpha, levels: vec![TexLevel { width: img.width, height: img.height, data: img.rgba }] })
}

/// The BC levels env.js compressedTexture would upload, largest first; None if not a BC1-3 .tex.
fn bc_levels(u8s: &[u8], max_size: u32) -> Option<(huss_core::scene::TexFormat, Vec<huss_core::scene::TexLevel>)> {
    use huss_core::scene::{TexFormat, TexLevel};
    if u8s.len() < 12 || &u8s[0..4] != b"TEX\0" {
        return None;
    }
    let width = u16::from_le_bytes([u8s[4], u8s[5]]) as u32;
    let height = u16::from_le_bytes([u8s[6], u8s[7]]) as u32;
    let (format, block) = match u8s[9] {
        10 => (TexFormat::Bc1, 8usize),
        11 => (TexFormat::Bc2, 16),
        12 => (TexFormat::Bc3, 16),
        _ => return None,
    };
    let has_mips = u8s[11] & 1 != 0;
    let size_of = |w: u32, h: u32| ((w as usize + 3) >> 2).max(1) * ((h as usize + 3) >> 2).max(1) * block;
    let mut levels: Vec<(u32, u32, usize, usize)> = Vec::new(); // w, h, start, end
    if has_mips {
        let mut end = u8s.len();
        let (mut w, mut h) = (width, height);
        loop {
            let size = size_of(w, h);
            if end < size || end - size < 12 {
                break;
            }
            levels.push((w, h, end - size, end));
            end -= size;
            if w == 1 && h == 1 {
                break;
            }
            w = (w >> 1).max(1);
            h = (h >> 1).max(1);
        }
    } else if 12 + size_of(width, height) <= u8s.len() {
        levels.push((width, height, 12, 12 + size_of(width, height)));
    }
    let last = *levels.last()?;
    let complete = last.0 == 1 && last.1 == 1;
    let mut skip = 0;
    while complete && skip < levels.len() - 1 && levels[skip].0.max(levels[skip].1) > max_size {
        skip += 1;
    }
    let used = if complete { &levels[skip..] } else { &levels[..1] };
    Some((format, used.iter().map(|&(w, h, s, e)| TexLevel { width: w, height: h, data: u8s[s..e].to_vec() }).collect()))
}

#[cfg(test)]
mod scene_tests {
    use super::*;
    use huss_core::scene::TexFormat;

    fn tex(w: u16, h: u16, fmt: u8, mips: bool) -> Vec<u8> {
        let mut b = b"TEX\0".to_vec();
        b.extend_from_slice(&w.to_le_bytes());
        b.extend_from_slice(&h.to_le_bytes());
        b.extend_from_slice(&[1, fmt, 0, mips as u8]);
        let block = if fmt == 10 { 8 } else { 16 };
        let (mut w, mut h) = (w as usize, h as usize);
        let mut chain = Vec::new();
        loop {
            chain.push(vec![(w + h) as u8; w.div_ceil(4) * h.div_ceil(4) * block]);
            if !mips || (w == 1 && h == 1) {
                break;
            }
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        // stored smallest first
        for l in chain.iter().rev() {
            b.extend_from_slice(l);
        }
        b
    }

    #[test]
    fn mip_chain_skips_big_levels() {
        let t = scene_texture(&tex(2048, 1024, 12, true), true, 1024).unwrap();
        assert_eq!(t.format, TexFormat::Bc3);
        assert_eq!((t.levels[0].width, t.levels[0].height), (1024, 512));
        assert_eq!(t.levels.last().map(|l| (l.width, l.height)), Some((1, 1)));
        assert_eq!(t.levels[0].data[0], (1024 + 512) as u8);
        assert!(t.has_alpha);
    }

    #[test]
    fn rgba_fallback_uses_the_same_level() {
        let t = scene_texture(&tex(2048, 2048, 10, true), false, 1024).unwrap();
        assert_eq!(t.format, TexFormat::Rgba8);
        assert_eq!((t.levels[0].width, t.levels[0].height, t.levels.len()), (1024, 1024, 1));
        assert_eq!(t.levels[0].data.len(), 1024 * 1024 * 4);
        let single = scene_texture(&tex(64, 64, 10, false), true, 1024).unwrap();
        assert_eq!((single.format, single.levels.len()), (TexFormat::Bc1, 1));
    }
}
