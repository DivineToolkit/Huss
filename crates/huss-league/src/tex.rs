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
