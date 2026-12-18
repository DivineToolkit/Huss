//! Layer records, channel pixels and the layer tree (ag-psd psdReader.js), then thumbtemplate.js walk().

use super::descriptor::{self as desc, Obj, D};
use super::engine_data;
use super::reader::{R, Reader};
use super::Extracted;
use crate::image::Rgba;
use crate::model::{self, Effects, ImageRef, Kind, Layer, MaskRef, Model};

#[derive(Debug, Clone)]
pub struct Img {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Mask {
    pub top: i32,
    pub left: i32,
    pub bottom: i32,
    pub right: i32,
    pub default_color: u8,
    pub disabled: bool,
    pub image: Option<Img>,
}

#[derive(Debug, Clone)]
pub enum Adjustment {
    Hue { colorize: bool, hue: f64, saturation: f64, lightness: f64 },
    Levels { channels: Vec<[f64; 5]> },
    /// point lists (input, output) per channel; None for a curve drawn as a map
    Curves { channels: Option<Vec<Vec<(f64, f64)>>> },
    Balance { shadows: [f64; 3], midtones: [f64; 3], highlights: [f64; 3], keep_light: bool },
    Other(&'static str),
}

#[derive(Debug, Clone)]
pub struct Text {
    pub transform: [f64; 6],
    pub info: engine_data::TextInfo,
}

#[derive(Debug, Clone, Default)]
pub struct PsdLayer {
    pub top: i32,
    pub left: i32,
    pub bottom: i32,
    pub right: i32,
    pub blend: String,
    pub opacity: f64,
    pub clipping: bool,
    pub hidden: bool,
    pub name: String,
    pub mask: Option<Mask>,
    pub section: Option<(u32, Option<String>)>,
    pub effects: Option<Obj>,
    pub adjustment: Option<Adjustment>,
    pub text: Option<Text>,
    pub placed: bool,
    pub vector_fill: bool,
    pub image: Option<Img>,
    pub children: Option<Vec<PsdLayer>>,
}

pub struct Psd {
    pub width: u32,
    pub height: u32,
    pub children: Vec<PsdLayer>,
    pub composite: Option<Img>,
}

fn blend_of(key: &str) -> Option<&'static str> {
    Some(match key {
        "pass" => "pass through",
        "norm" => "normal",
        "diss" => "dissolve",
        "dark" => "darken",
        "mul " => "multiply",
        "idiv" => "color burn",
        "lbrn" => "linear burn",
        "dkCl" => "darker color",
        "lite" => "lighten",
        "scrn" => "screen",
        "div " => "color dodge",
        "lddg" => "linear dodge",
        "lgCl" => "lighter color",
        "over" => "overlay",
        "sLit" => "soft light",
        "hLit" => "hard light",
        "vLit" => "vivid light",
        "lLit" => "linear light",
        "pLit" => "pin light",
        "hMix" => "hard mix",
        "diff" => "difference",
        "smud" => "exclusion",
        "fsub" => "subtract",
        "fdiv" => "divide",
        "hue " => "hue",
        "sat " => "saturation",
        "colr" => "color",
        "lum " => "luminosity",
        _ => return None,
    })
}

const LARGE_KEYS: &[&str] = &["LMsk", "Lr16", "Lr32", "Layr", "Mt16", "Mt32", "Mtrn", "Alph", "FMsk", "lnk2", "FEid", "FXid", "PxSD", "cinf", "lnk3", "lnkE", "pths", "extd", "extn", "FELS", "artd"];
const LARGE_OBSERVED: &[&str] = &["lnk3", "lnkE", "pths", "extd", "extn", "FELS", "artd"];

struct Ctx {
    large: bool,
    bits: u16,
    color_mode: u16,
}

struct RawChannel<'a> {
    id: i16,
    compression: u16,
    data: Option<&'a [u8]>,
}

/// Reads the document: size, the layer tree (bottom first) with pixels, and the composite.
pub fn read_psd(bytes: &[u8]) -> R<Psd> {
    let mut r = Reader::new(bytes);
    if r.sig()? != "8BPS" {
        return Err("Not a PSD file".into());
    }
    let version = r.u16()?;
    if version != 1 && version != 2 {
        return Err(format!("Invalid PSD file version: {version}"));
    }
    r.skip(6);
    let channels = r.u16()?;
    let height = r.u32()?;
    let width = r.u32()?;
    let bits = r.u16()?;
    let color_mode = r.u16()?;
    if bits != 8 {
        return Err(format!("Only 8-bit templates are read here (this one is {bits}-bit)"));
    }
    if color_mode != 1 && color_mode != 3 {
        return Err(format!("Only RGB or grayscale templates are read here (colour mode {color_mode})"));
    }
    let ctx = Ctx { large: version == 2, bits, color_mode };

    // colour mode data
    r.section(1, false, true, |_, _| Ok(()))?;
    // image resources: only the alpha channel names matter (which composite channel is transparency)
    let mut alpha_names = 0usize;
    r.section(1, false, true, |r, end| {
        while end.saturating_sub(r.pos) >= 12 {
            realign(r, |s| matches!(s, b"8BIM" | b"MeSa" | b"AgHg" | b"PHUT" | b"DCSR"))?;
            let id = r.u16()?;
            let nl = r.u8()? as usize;
            r.skip(nl);
            r.skip((nl + 1) % 2);
            r.section(2, false, true, |r, end| {
                if id == 1006 {
                    while r.pos < end {
                        r.pascal(1)?;
                        alpha_names += 1;
                    }
                }
                Ok(())
            })?;
        }
        Ok(())
    })?;

    // layer and mask info
    let mut global_alpha = false;
    let mut layers: Vec<PsdLayer> = Vec::new();
    r.section(1, ctx.large, true, |r, end| {
        r.section(2, ctx.large, true, |r, _| {
            let (l, ga) = read_layer_info(r, &ctx)?;
            layers = l;
            global_alpha = ga;
            Ok(())
        })?;
        if end > r.pos {
            r.section(1, false, true, |_, _| Ok(()))?; // global layer mask info
        }
        while end > r.pos {
            while end > r.pos && r.peek_u8()? == 0 {
                r.skip(1);
            }
            if end.saturating_sub(r.pos) >= 12 {
                read_additional(r, &ctx, &mut PsdLayer::default(), true)?;
            } else {
                r.pos = end;
            }
        }
        Ok(())
    })?;

    // the tree: bottom first, groups closed by their bounding dividers
    let mut stack: Vec<PsdLayer> = vec![PsdLayer { children: Some(Vec::new()), ..Default::default() }];
    for mut l in layers.into_iter().rev() {
        let ty = l.section.as_ref().map(|s| s.0).unwrap_or(0);
        if ty == 1 || ty == 2 {
            l.children = Some(Vec::new());
            l.image = None;
            if let Some(k) = l.section.as_ref().and_then(|s| s.1.as_deref()).and_then(blend_of) {
                l.blend = k.to_string();
            }
            stack.push(l);
        } else if ty == 3 {
            if stack.len() > 1 {
                let g = stack.pop().unwrap();
                stack.last_mut().unwrap().children.as_mut().unwrap().insert(0, g);
            }
        } else {
            stack.last_mut().unwrap().children.as_mut().unwrap().insert(0, l);
        }
    }
    // groups never closed (ag-psd adds them to their parent when they open)
    while stack.len() > 1 {
        let g = stack.pop().unwrap();
        stack.last_mut().unwrap().children.as_mut().unwrap().insert(0, g);
    }
    let children = stack.pop().unwrap().children.unwrap();

    // composite
    let composite = if r.pos + 2 <= r.len() { Some(read_composite(&mut r, &ctx, width, height, channels as usize, global_alpha, alpha_names)?) } else { None };
    Ok(Psd { width, height, children, composite })
}

fn realign(r: &mut Reader, valid: impl Fn(&[u8]) -> bool) -> R<String> {
    let start = r.pos;
    for off in [0isize, 1, -1, 2, -2, 3, -3, 4, -4] {
        let at = start as isize + off;
        if at < 0 {
            continue;
        }
        if let Some(s) = r.sig_at(at as usize) {
            if valid(s) {
                r.pos = at as usize + 4;
                return Ok(s.iter().map(|&b| b as char).collect());
            }
        }
    }
    Err(format!("PSD: invalid signature at 0x{start:x}"))
}

fn read_layer_info(r: &mut Reader, ctx: &Ctx) -> R<(Vec<PsdLayer>, bool)> {
    let mut count = r.i16()? as i32;
    let mut global_alpha = false;
    if count < 0 {
        global_alpha = true;
        count = -count;
    }
    let mut layers = Vec::new();
    let mut chans = Vec::new();
    for _ in 0..count {
        let (l, c) = read_layer_record(r, ctx)?;
        layers.push(l);
        chans.push(c);
    }
    for (l, cs) in layers.iter_mut().zip(chans) {
        let mut raws = Vec::new();
        for (id, length) in cs {
            let start = r.pos;
            let mut compression = 0u16;
            let mut data = None;
            if length >= 2 {
                compression = r.u16()?;
                if compression > 3 {
                    r.pos -= 1;
                    compression = r.u16()?;
                }
                if compression > 3 {
                    r.pos -= 4;
                    compression = r.u16()?;
                }
                if compression > 3 {
                    return Err(format!("Invalid compression: {compression}"));
                }
                if length > 2 {
                    data = Some(r.bytes(length - 2)?);
                }
            }
            r.pos = start + length;
            raws.push(RawChannel { id, compression, data });
        }
        // a layer whose pixels can't be read keeps going without them (as ag-psd)
        let _ = decode_layer(l, &raws, ctx);
    }
    Ok((layers, global_alpha))
}

fn read_layer_record(r: &mut Reader, ctx: &Ctx) -> R<(PsdLayer, Vec<(i16, usize)>)> {
    let mut l = PsdLayer { top: r.i32()?, left: r.i32()?, bottom: r.i32()?, right: r.i32()?, ..Default::default() };
    let n = r.u16()?;
    let mut chans = Vec::new();
    for _ in 0..n {
        let id = r.i16()?;
        let mut len = r.u32()? as usize;
        if ctx.large {
            if len != 0 {
                return Err("Sizes larger than 4GB are not supported".into());
            }
            len = r.u32()? as usize;
        }
        chans.push((id, len));
    }
    if r.sig()? != "8BIM" {
        return Err("PSD: invalid layer record signature".into());
    }
    let bm = r.sig()?;
    l.blend = blend_of(&bm).unwrap_or("normal").to_string();
    l.opacity = r.u8()? as f64 / 255.0;
    l.clipping = r.u8()? == 1;
    let flags = r.u8()?;
    l.hidden = flags & 2 != 0;
    r.skip(1);
    r.section(1, false, true, |r, end| {
        // mask
        r.section(1, false, true, |r, _| {
            let m = Mask {
                top: r.i32()?,
                left: r.i32()?,
                bottom: r.i32()?,
                right: r.i32()?,
                default_color: r.u8()?,
                disabled: {
                    let f = r.u8()?;
                    f & 2 != 0
                },
                image: None,
            };
            l.mask = Some(m);
            Ok(())
        })?;
        // blending ranges
        r.section(1, false, true, |_, _| Ok(()))?;
        l.name = r.pascal(1)?;
        while end.saturating_sub(r.pos) > 4 && !matches!(r.sig_at(r.pos), Some(b"8BIM") | Some(b"8B64")) {
            r.pos += 1;
        }
        while end.saturating_sub(r.pos) >= 12 {
            read_additional(r, ctx, &mut l, false)?;
        }
        Ok(())
    })?;
    Ok((l, chans))
}

fn read_additional(r: &mut Reader, ctx: &Ctx, l: &mut PsdLayer, global: bool) -> R<()> {
    let sig = realign(r, |s| matches!(s, b"8BIM" | b"8B64"))?;
    let key = r.sig()?;
    let mut u64 = sig == "8B64" || (ctx.large && LARGE_KEYS.contains(&key.as_str()));
    if ctx.large && sig == "8BIM" && LARGE_OBSERVED.contains(&key.as_str()) {
        let next = r.data.get(r.pos + 4..r.pos + 8).map(|b| u32::from_be_bytes(b.try_into().unwrap())).unwrap_or(0);
        let next_sig = next == 0x3842494d || next == 0x38423634;
        let cur = r.data.get(r.pos..r.pos + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap())).unwrap_or(1);
        u64 = cur == 0 && !next_sig;
    }
    r.section(2, u64, false, |r, end| {
        if !global {
            layer_info(r, &key, l, end)?;
        }
        Ok(())
    })?;
    Ok(())
}

fn layer_info(r: &mut Reader, key: &str, l: &mut PsdLayer, end: usize) -> R<()> {
    let left = |r: &Reader| end.saturating_sub(r.pos);
    match key {
        "luni" => {
            if left(r) > 4 {
                let n = r.u32()? as usize;
                if left(r) >= n * 2 {
                    l.name = r.utf16(n, false)?;
                }
            }
        }
        "lsct" | "lsdk" => {
            let ty = r.u32()?;
            let mut k = None;
            if left(r) > 0 {
                if r.sig()? != "8BIM" {
                    return Err("PSD: invalid section divider".into());
                }
                k = Some(r.sig()?);
            }
            l.section = Some((ty, k));
        }
        "lfx2" | "lmfx" => {
            if r.u32()? != 0 {
                return Err(format!("Invalid {key} version"));
            }
            l.effects = Some(desc::read_version_and_descriptor(r)?);
        }
        "TySh" => {
            if r.i16()? != 1 {
                return Err("Invalid TySh version".into());
            }
            let mut t = [0f64; 6];
            for v in t.iter_mut() {
                *v = r.f64()?;
            }
            if r.i16()? != 50 {
                return Err("Invalid TySh text version".into());
            }
            let text = desc::read_version_and_descriptor(r)?;
            let mut info = engine_data::TextInfo {
                text: match text.get("Txt ") {
                    Some(D::Text(s)) => s.replace('\r', "\n"),
                    _ => String::new(),
                },
                ..Default::default()
            };
            if let Some(D::Raw(ed)) = text.get("EngineData") {
                let v = engine_data::parse(ed)?;
                info = engine_data::decode(&v)?;
            }
            l.text = Some(Text { transform: t, info });
        }
        "SoLd" | "PlLd" | "plLd" | "SoLE" => l.placed = true,
        "SoCo" | "GdFl" | "PtFl" | "vscg" => l.vector_fill = true,
        "hue2" | "hue " => {
            if r.u16()? != 2 {
                return Err("Invalid hue2 version".into());
            }
            let colorize = r.u8()? != 0;
            r.skip(1);
            r.skip(6);
            l.adjustment = Some(Adjustment::Hue { colorize, hue: r.i16()? as f64, saturation: r.i16()? as f64, lightness: r.i16()? as f64 });
        }
        "levl" => {
            if r.u16()? != 2 {
                return Err("Invalid levl version".into());
            }
            let ch = |r: &mut Reader| -> R<[f64; 5]> { Ok([r.i16()? as f64, r.i16()? as f64, r.i16()? as f64, r.i16()? as f64, r.i16()? as f64 / 100.0]) };
            let mut channels = Vec::new();
            let mut i = 0;
            while i < 29 && left(r) >= 10 {
                channels.push(ch(r)?);
                i += 1;
            }
            if left(r) >= 8 {
                let s = r.bytes(4)?;
                let total = if s == b"ls\x00\x03" {
                    r.u16()? as usize
                } else {
                    if s != b"Lvls" {
                        return Err("Invalid levl signature".into());
                    }
                    if r.u16()? != 3 {
                        return Err("Invalid levl version".into());
                    }
                    r.u16()? as usize
                };
                while channels.len() < total && left(r) >= 10 {
                    channels.push(ch(r)?);
                }
            }
            while channels.last().is_some_and(|c| *c == [0.0, 255.0, 0.0, 255.0, 1.0]) {
                channels.pop();
            }
            l.adjustment = Some(Adjustment::Levels { channels });
        }
        "curv" => {
            let is_map = r.u8()? != 0;
            let version = r.u16()?;
            if version != 1 && version != 4 {
                return Err("Invalid curv version".into());
            }
            let mask = r.u32()?;
            let mut channels: Vec<Vec<(f64, f64)>> = Vec::new();
            let read = |r: &mut Reader| -> R<Vec<(f64, f64)>> {
                if is_map {
                    r.skip(256);
                    return Ok(Vec::new());
                }
                let n = r.u16()?;
                let mut c = Vec::new();
                for _ in 0..n {
                    let out = r.i16()? as f64;
                    let inp = r.i16()? as f64;
                    c.push((inp, out));
                }
                Ok(c)
            };
            if version == 1 {
                for i in 0..32 {
                    if mask & (1 << i) != 0 {
                        while channels.len() < i {
                            channels.push(Vec::new());
                        }
                        channels.push(read(r)?);
                    }
                }
            } else {
                if mask > 64 {
                    return Err("Invalid curv channel count".into());
                }
                for _ in 0..mask {
                    channels.push(read(r)?);
                }
            }
            if version == 1 && left(r) >= 10 && r.sig()? == "Crv " {
                r.u16()?;
                let count = r.u32()?;
                let mut i = 0;
                while i < count && left(r) >= 2 {
                    let index = r.u16()? as usize;
                    let c = read(r)?;
                    while channels.len() < index {
                        channels.push(Vec::new());
                    }
                    if index < channels.len() {
                        channels[index] = c;
                    } else {
                        channels.push(c);
                    }
                    i += 1;
                }
            }
            l.adjustment = Some(Adjustment::Curves { channels: if is_map { None } else { Some(channels) } });
        }
        "blnc" => {
            let tone = |r: &mut Reader| -> R<[f64; 3]> { Ok([r.i16()? as f64, r.i16()? as f64, r.i16()? as f64]) };
            let shadows = tone(r)?;
            let midtones = tone(r)?;
            let highlights = tone(r)?;
            let keep_light = r.u8()? != 0;
            l.adjustment = Some(Adjustment::Balance { shadows, midtones, highlights, keep_light });
        }
        "brit" => l.adjustment = Some(Adjustment::Other("brightness/contrast")),
        "expA" => l.adjustment = Some(Adjustment::Other("exposure")),
        "vibA" => l.adjustment = Some(Adjustment::Other("vibrance")),
        "blwh" => l.adjustment = Some(Adjustment::Other("black & white")),
        "phfl" => l.adjustment = Some(Adjustment::Other("photo filter")),
        "mixr" => l.adjustment = Some(Adjustment::Other("channel mixer")),
        "clrL" => l.adjustment = Some(Adjustment::Other("color lookup")),
        "nvrt" => l.adjustment = Some(Adjustment::Other("invert")),
        "post" => l.adjustment = Some(Adjustment::Other("posterize")),
        "thrs" => l.adjustment = Some(Adjustment::Other("threshold")),
        "grdm" => l.adjustment = Some(Adjustment::Other("gradient map")),
        "selc" => l.adjustment = Some(Adjustment::Other("selective color")),
        _ => {}
    }
    Ok(())
}

/* ---------- pixels ---------- */

fn decode_layer(l: &mut PsdLayer, chans: &[RawChannel], ctx: &Ctx) -> R<()> {
    let w = (l.right - l.left).max(0) as usize;
    let h = (l.bottom - l.top).max(0) as usize;
    let mut img = if w > 0 && h > 0 { Some(vec![0u8; w * h * 4]) } else { None };
    let mut alpha = false;
    for c in chans {
        let Some(data) = c.data else { continue };
        if c.id == -2 {
            if let Some(m) = l.mask.as_mut() {
                let mw = (m.right - m.left).max(0) as usize;
                let mh = (m.bottom - m.top).max(0) as usize;
                if mw > 0 && mh > 0 {
                    let mut px = vec![0u8; mw * mh * 4];
                    read_data(data, c.compression, &mut px, mw, mh, 0, ctx.large)?;
                    for p in px.chunks_exact_mut(4) {
                        p[1] = p[0];
                        p[2] = p[0];
                        p[3] = 255;
                    }
                    m.image = Some(Img { width: mw as u32, height: mh as u32, data: px });
                }
            }
            continue;
        }
        if c.id == -3 {
            continue;
        }
        let offset = match c.id {
            0 => 0,
            1 => 1,
            2 => 2,
            -1 => 3,
            id => (id as i32 + 1) as usize,
        };
        if let Some(px) = img.as_mut() {
            if offset < 4 {
                read_data(data, c.compression, px, w, h, offset, ctx.large)?;
            }
        }
        if c.id == -1 {
            alpha = true;
        }
    }
    if let Some(mut px) = img {
        if ctx.color_mode == 1 {
            for p in px.chunks_exact_mut(4) {
                p[1] = p[0];
                p[2] = p[0];
            }
        }
        if !alpha {
            for p in px.chunks_exact_mut(4) {
                p[3] = 255;
            }
        }
        let _ = ctx.bits;
        l.image = Some(Img { width: w as u32, height: h as u32, data: px });
    }
    Ok(())
}

/// One channel's data into every 4th byte of `px` from `offset`.
fn read_data(data: &[u8], compression: u16, px: &mut [u8], w: usize, h: usize, offset: usize, large: bool) -> R<()> {
    match compression {
        0 => {
            let n = (w * h).min(data.len());
            for (i, &b) in data[..n].iter().enumerate() {
                px[i * 4 + offset] = b;
            }
        }
        1 => {
            let ls = if large { 4 } else { 2 };
            if h * ls > data.len() {
                return Err("RLE row lengths exceed buffer length".into());
            }
            let mut lengths = Vec::with_capacity(h);
            for y in 0..h {
                let b = &data[y * ls..y * ls + ls];
                lengths.push(if large { u32::from_be_bytes(b.try_into().unwrap()) as usize } else { u16::from_be_bytes([b[0], b[1]]) as usize });
            }
            let mut pos = h * ls;
            for (y, &n) in lengths.iter().enumerate() {
                let start = pos.min(data.len());
                pos += n;
                let end = pos.min(data.len());
                rle_row(&data[start..end], &mut px[y * w * 4..(y + 1) * w * 4], offset, w);
            }
        }
        2 | 3 => {
            use std::io::Read;
            let mut out = Vec::with_capacity(w * h);
            let mut z = flate2::read::ZlibDecoder::new(data).take((w * h) as u64);
            if z.read_to_end(&mut out).is_err() {
                // zeroed checksum: raw deflate after the 2-byte header
                out.clear();
                let mut d = flate2::read::DeflateDecoder::new(data.get(2..).unwrap_or(&[])).take((w * h) as u64);
                d.read_to_end(&mut out).map_err(|e| format!("Invalid zip data: {e}"))?;
            }
            out.resize(w * h, 0);
            for y in 0..h {
                let mut prev = 0u8;
                for x in 0..w {
                    let mut v = out[y * w + x];
                    if compression == 3 {
                        v = prev.wrapping_add(v);
                        prev = v;
                    }
                    px[(y * w + x) * 4 + offset] = v;
                }
            }
        }
        c => return Err(format!("Invalid Compression type: {c}")),
    }
    Ok(())
}

fn rle_row(src: &[u8], row: &mut [u8], offset: usize, w: usize) {
    let (mut i, mut x) = (0usize, 0usize);
    while i < src.len() && x < w {
        let header = src[i];
        i += 1;
        if header > 128 {
            if i >= src.len() {
                break;
            }
            let v = src[i];
            i += 1;
            let n = (257 - header as usize).min(w - x);
            for k in 0..n {
                row[(x + k) * 4 + offset] = v;
            }
            x += n;
        } else if header < 128 {
            let n = (header as usize + 1).min(w - x).min(src.len() - i);
            for k in 0..n {
                row[(x + k) * 4 + offset] = src[i + k];
            }
            i += n;
            x += n;
        }
    }
}

fn read_composite(r: &mut Reader, ctx: &Ctx, w: u32, h: u32, channels: usize, global_alpha: bool, alpha_names: usize) -> R<Img> {
    let compression = r.u16()?;
    if compression > 1 {
        return Err(format!("Compression type not supported: {compression}"));
    }
    let (w, h) = (w as usize, h as usize);
    let mut px = vec![0u8; w * h * 4];
    for p in px.chunks_exact_mut(4) {
        p[3] = 255;
    }
    let color = if ctx.color_mode == 1 { 1 } else { 3 };
    let has_t = global_alpha || channels.saturating_sub(color) > alpha_names;
    let offsets: Vec<isize> = (0..channels).map(|i| if i < color { i as isize } else if i == color && has_t { 3 } else { -1 }).collect();
    if compression == 0 {
        for &o in &offsets {
            let d = r.bytes(w * h).or_else(|_| r.bytes(r.len() - r.pos))?;
            if o >= 0 {
                read_data(d, 0, &mut px, w, h, o as usize, false)?;
            }
        }
    } else {
        let ls = if ctx.large { 4 } else { 2 };
        let rows = offsets.len() * h;
        let lb = r.bytes(rows * ls)?;
        let lengths: Vec<usize> = lb.chunks_exact(ls).map(|b| if ctx.large { u32::from_be_bytes(b.try_into().unwrap()) as usize } else { u16::from_be_bytes([b[0], b[1]]) as usize }).collect();
        let mut pos = r.pos;
        for (c, &o) in offsets.iter().enumerate() {
            for y in 0..h {
                let start = pos.min(r.len());
                pos += lengths[c * h + y];
                let end = pos.min(r.len());
                if o >= 0 {
                    rle_row(&r.data[start..end], &mut px[y * w * 4..(y + 1) * w * 4], o as usize, w);
                }
            }
        }
        r.pos = pos;
    }
    if ctx.color_mode == 1 {
        for p in px.chunks_exact_mut(4) {
            p[1] = p[0];
            p[2] = p[0];
        }
    }
    if global_alpha {
        // un-premultiply from the white matte
        for p in px.chunks_exact_mut(4) {
            let pa = p[3];
            if pa != 0 && pa != 255 {
                let a = pa as f64 / 255.0;
                let ra = 1.0 / a;
                let inv = 255.0 * (1.0 - ra);
                for c in p.iter_mut().take(3) {
                    *c = clamp_u8(*c as f64 * ra + inv);
                }
            }
        }
    }
    Ok(Img { width: w as u32, height: h as u32, data: px })
}

/// Uint8ClampedArray assignment: clamp and round half to even.
fn clamp_u8(v: f64) -> u8 {
    if v.is_nan() || v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        v.round_ties_even() as u8
    }
}

/* ---------- thumbtemplate.js walk() ---------- */

fn js_round(v: f64) -> f64 {
    (v + 0.5).floor()
}

fn rgb(c: Option<[f64; 3]>) -> Option<model::Rgb> {
    c.map(|c| [js_round(c[0]), js_round(c[1]), js_round(c[2])])
}

/// Cuts an image to the document.
fn crop_to_doc(img: &Img, left: i32, top: i32, dw: i32, dh: i32) -> Option<(i32, i32, Rgba)> {
    if img.width == 0 || img.height == 0 {
        return None;
    }
    let x0 = left.max(0);
    let y0 = top.max(0);
    let x1 = dw.min(left + img.width as i32);
    let y1 = dh.min(top + img.height as i32);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let s = (((y as i32 + y0 - top) * img.width as i32 + (x0 - left)) * 4) as usize;
        out[y * w * 4..(y + 1) * w * 4].copy_from_slice(&img.data[s..s + w * 4]);
    }
    Some((x0, y0, Rgba { width: w as u32, height: h as u32, data: out }))
}

/// effectsOf(parseEffects(lfx2)) in one go.
fn effects_of(o: &Obj) -> R<Option<Effects>> {
    if !o.truthy("masterFXSwitch") {
        return Ok(None);
    }
    // a single effect (DrSh) or the list form (dropShadowMulti); the list wins when both are there
    let list = |single: &str, multi: &str| -> Vec<&Obj> {
        let mut v = Vec::new();
        if let Some(D::Obj(x)) = o.get(single) {
            v = vec![x];
        }
        if let Some(D::List(items)) = o.get(multi) {
            v = items.iter().filter_map(|d| if let D::Obj(x) = d { Some(x) } else { None }).collect();
        }
        v.into_iter().filter(|x| x.truthy("enab")).collect()
    };
    let opt_percent = |x: &Obj, k: &str| -> R<Option<f64>> { if x.has(k) { Ok(Some(desc::percent(x.get(k))?)) } else { Ok(None) } };
    let opt_blend = |x: &Obj| -> R<Option<String>> { if x.has("Md  ") { Ok(Some(desc::decode_enum(x.get("Md  "), "normal", desc::BLNM)?)) } else { Ok(None) } };
    let opt_angle = |x: &Obj| -> R<Option<f64>> {
        // 'lagl' and 'Angl' both set the angle; the later key wins
        let mut a = None;
        let mut seen: Vec<&str> = Vec::new();
        for (k, _) in &x.items {
            if (k == "lagl" || k == "Angl") && !seen.contains(&k.as_str()) {
                seen.push(k);
            }
        }
        for k in seen {
            a = Some(desc::angle(x.get(k))?);
        }
        Ok(a)
    };
    let shadow = |x: &Obj| -> R<model::Shadow> {
        Ok(model::Shadow {
            color: rgb(desc::color(x.get("Clr "))),
            opacity: opt_percent(x, "Opct")?,
            blend: opt_blend(x)?,
            angle: opt_angle(x)?,
            distance: desc::units_value(x.get("Dstn")),
            size: desc::units_value(x.get("blur")),
            choke: desc::units_value(x.get("Ckmt")),
        })
    };
    let glow = |x: &Obj, inner: bool| -> R<model::Glow> {
        Ok(model::Glow {
            color: rgb(desc::color(x.get("Clr "))),
            opacity: opt_percent(x, "Opct")?,
            blend: opt_blend(x)?,
            size: desc::units_value(x.get("blur")),
            choke: desc::units_value(x.get("Ckmt")),
            source: if inner && x.has("glwS") { Some(desc::decode_enum(x.get("glwS"), "edge", desc::IGSR)?) } else { None },
            range: Some(opt_percent(x, "Inpr")?.unwrap_or(0.5)),
        })
    };
    let mut out = Effects::default();
    let ds = list("DrSh", "dropShadowMulti");
    if !ds.is_empty() {
        out.drop_shadow = Some(ds.into_iter().map(shadow).collect::<R<_>>()?);
    }
    let is = list("IrSh", "innerShadowMulti");
    if !is.is_empty() {
        out.inner_shadow = Some(is.into_iter().map(shadow).collect::<R<_>>()?);
    }
    let og = list("OrGl", "");
    if !og.is_empty() {
        out.outer_glow = Some(og.into_iter().map(|x| glow(x, false)).collect::<R<_>>()?);
    }
    let ig = list("IrGl", "");
    if !ig.is_empty() {
        out.inner_glow = Some(ig.into_iter().map(|x| glow(x, true)).collect::<R<_>>()?);
    }
    let sf = list("SoFi", "solidFillMulti");
    if !sf.is_empty() {
        out.solid_fill = Some(
            sf.into_iter()
                .map(|x| Ok(model::SolidFill { color: rgb(desc::color(x.get("Clr "))), opacity: opt_percent(x, "Opct")?, blend: opt_blend(x)? }))
                .collect::<R<_>>()?,
        );
    }
    let go = list("GrFl", "gradientFillMulti");
    if !go.is_empty() {
        let mut v = Vec::new();
        for x in go {
            let mut stops = Vec::new();
            let mut alpha = Vec::new();
            if let Some(g) = x.obj("Grad") {
                if matches!(g.get("GrdF"), Some(D::Enum(s)) if s == "GrdF.CstS") {
                    if let Some(D::List(cs)) = g.get("Clrs") {
                        for s in cs {
                            if let D::Obj(s) = s {
                                let c = desc::color(s.get("Clr ")).or(if s.has("Clr ") { None } else { Some([0.0, 0.0, 0.0]) });
                                stops.push(model::ColorStop { at: s.num("Lctn").unwrap_or(f64::NAN) / 4096.0, color: rgb(c) });
                            }
                        }
                    }
                    if let Some(D::List(ts)) = g.get("Trns") {
                        for s in ts {
                            if let D::Obj(s) = s {
                                alpha.push(model::AlphaStop { at: s.num("Lctn").unwrap_or(f64::NAN) / 4096.0, opacity: desc::percent(s.get("Opct"))? });
                            }
                        }
                    }
                }
            }
            let offset = match x.obj("Ofst") {
                Some(of) => model::Offset { x: desc::percent(of.get("Hrzn"))?, y: desc::percent(of.get("Vrtc"))? },
                None => model::Offset { x: 0.0, y: 0.0 },
            };
            v.push(model::GradientOverlay {
                opacity: opt_percent(x, "Opct")?,
                blend: opt_blend(x)?,
                angle: opt_angle(x)?,
                kind: if x.has("Type") { Some(desc::decode_enum(x.get("Type"), "linear", desc::GRDT)?) } else { None },
                reverse: match x.get("Rvrs") {
                    Some(D::Bool(b)) => Some(*b),
                    Some(_) => Some(x.truthy("Rvrs")),
                    None => None,
                },
                scale: Some(opt_percent(x, "Scl ")?.unwrap_or(1.0)),
                offset: Some(offset),
                stops,
                alpha,
            });
        }
        out.gradient_overlay = Some(v);
    }
    let st = list("FrFX", "frameFXMulti");
    if !st.is_empty() {
        out.stroke = Some(
            st.into_iter()
                .map(|x| {
                    Ok(model::Stroke {
                        color: rgb(desc::color(x.get("Clr "))),
                        opacity: Some(desc::percent(x.get("Opct"))?),
                        size: desc::units_value(x.get("Sz  ")),
                        position: Some(desc::decode_enum(x.get("Styl"), "outside", desc::FSTL)?),
                        blend: Some(desc::decode_enum(x.get("Md  "), "normal", desc::BLNM)?),
                    })
                })
                .collect::<R<_>>()?,
        );
    }
    let empty = out == Effects::default();
    Ok(if empty { None } else { Some(out) })
}

/// A Curves point list to a 256-entry table (thumbtemplate.js curveTable, natural cubic spline).
pub fn curve_table(points: &[(f64, f64)]) -> Option<Vec<f64>> {
    let mut p = points.to_vec();
    p.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    if p.len() < 2 {
        return None;
    }
    let n = p.len();
    let x: Vec<f64> = p.iter().map(|q| q.0).collect();
    let y: Vec<f64> = p.iter().map(|q| q.1).collect();
    let mut m = vec![0f64; n];
    let mut u = vec![0f64; n];
    for i in 1..n - 1 {
        let s = (x[i] - x[i - 1]) / (x[i + 1] - x[i - 1]);
        let q = s * m[i - 1] + 2.0;
        m[i] = (s - 1.0) / q;
        u[i] = (6.0 * ((y[i + 1] - y[i]) / (x[i + 1] - x[i]) - (y[i] - y[i - 1]) / (x[i] - x[i - 1])) / (x[i + 1] - x[i - 1]) - s * u[i - 1]) / q;
    }
    for i in (0..=n - 2).rev() {
        m[i] = m[i] * m[i + 1] + u[i];
    }
    let mut out = Vec::with_capacity(256);
    for v in 0..256 {
        let v = v as f64;
        if v <= x[0] {
            out.push(js_round(y[0]));
            continue;
        }
        if v >= x[n - 1] {
            out.push(js_round(y[n - 1]));
            continue;
        }
        let mut k = 0;
        while x[k + 1] < v {
            k += 1;
        }
        let h = x[k + 1] - x[k];
        let a = (x[k + 1] - v) / h;
        let b = (v - x[k]) / h;
        let val = a * y[k] + b * y[k + 1] + ((a * a * a - a) * m[k] + (b * b * b - b) * m[k + 1]) * h * h / 6.0;
        out.push(js_round(val).clamp(0.0, 255.0));
    }
    Some(out)
}

pub fn to_model(psd: Psd, psd_name: &str) -> R<Extracted> {
    let (dw, dh) = (psd.width as i32, psd.height as i32);
    let mut files: Vec<(String, Rgba)> = Vec::new();
    let mut n = 0u32;
    fn save(files: &mut Vec<(String, Rgba)>, name: String, x: i32, y: i32, img: Rgba) -> ImageRef {
        let r = ImageRef { file: name.clone(), x, y, w: img.width, h: img.height };
        files.push((name, img));
        r
    }
    fn walk(list: Vec<PsdLayer>, n: &mut u32, files: &mut Vec<(String, Rgba)>, dw: i32, dh: i32) -> R<Vec<Layer>> {
        let mut out = Vec::new();
        for l in list {
            *n += 1;
            let id = format!("L{n}");
            let mut mask = None;
            if let Some(m) = &l.mask {
                if !m.disabled {
                    if let Some(img) = &m.image {
                        if let Some((x, y, mut c)) = crop_to_doc(img, m.left, m.top, dw, dh) {
                            for p in c.data.chunks_exact_mut(4) {
                                p[1] = p[0];
                                p[2] = p[0];
                                p[3] = 255;
                            }
                            let r = save(files, format!("{id}_mask.png"), x, y, c);
                            mask = Some(MaskRef { file: r.file, x: r.x, y: r.y, w: r.w, h: r.h, outside: m.default_color as f64 });
                        }
                    }
                }
            }
            let kind = if let Some(children) = l.children {
                Kind::Group { children: walk(children, n, files, dw, dh)? }
            } else if let Some(a) = &l.adjustment {
                match a {
                    Adjustment::Hue { colorize, hue, saturation, lightness } => Kind::Hue { hue: *hue, saturation: *saturation, lightness: *lightness, colorize: *colorize },
                    Adjustment::Levels { channels } => {
                        let c = channels.first().copied().unwrap_or([0.0, 255.0, 0.0, 255.0, 1.0]);
                        Kind::Levels { in_black: c[0], in_white: c[1], gamma: c[4], out_black: c[2], out_white: c[3] }
                    }
                    Adjustment::Curves { channels } => {
                        let ch = channels.clone().unwrap_or_default();
                        let t = |i: usize| ch.get(i).and_then(|c| curve_table(c));
                        Kind::Curves { rgb: t(0), r: t(1), g: t(2), b: t(3) }
                    }
                    Adjustment::Balance { shadows, midtones, highlights, keep_light } => Kind::Balance { shadows: *shadows, midtones: *midtones, highlights: *highlights, keep_light: *keep_light },
                    Adjustment::Other(t) => Kind::AdjustUnsupported { kind: t.to_string() },
                }
            } else if let Some(t) = &l.text {
                let s = &t.info;
                let reference = match &l.image {
                    Some(img) => crop_to_doc(img, l.left, l.top, dw, dh).map(|(x, y, c)| save(files, format!("{id}_ref.png"), x, y, c)),
                    None => None,
                };
                Kind::Text(model::TextLayer {
                    text: s.text.clone(),
                    transform: Some(t.transform),
                    font: s.font.clone(),
                    size: s.font_size.unwrap_or(0.0),
                    caps: s.font_caps == Some(2.0),
                    tracking: s.tracking.filter(|v| *v != 0.0 && !v.is_nan()).unwrap_or(0.0),
                    color: rgb(s.fill_color).unwrap_or([255.0, 255.0, 255.0]),
                    justify: s.justification.clone().unwrap_or_else(|| "left".into()),
                    effects: match &l.effects {
                        Some(o) => effects_of(o)?,
                        None => None,
                    },
                    reference,
                })
            } else {
                let image = match &l.image {
                    Some(img) => crop_to_doc(img, l.left, l.top, dw, dh).map(|(x, y, c)| save(files, format!("{id}.png"), x, y, c)),
                    None => None,
                };
                let p = model::Picture {
                    image,
                    effects: match &l.effects {
                        Some(o) => effects_of(o)?,
                        None => None,
                    },
                };
                if l.placed {
                    Kind::Smart(p)
                } else if l.vector_fill {
                    Kind::Fill(p)
                } else {
                    Kind::Pixel(p)
                }
            };
            out.push(Layer { id, name: l.name, hidden: l.hidden, opacity: l.opacity, blend: l.blend, clip: l.clipping, mask, kind });
        }
        Ok(out)
    }
    let layers = walk(psd.children, &mut n, &mut files, dw, dh)?;
    if let Some(c) = psd.composite {
        files.push(("composite.png".into(), Rgba { width: c.width, height: c.height, data: c.data }));
    }
    Ok(Extracted { model: Model { width: psd.width, height: psd.height, psd: psd_name.to_string(), layers, key: None }, files })
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_curve_is_identity() {
        let t = curve_table(&[(0.0, 0.0), (255.0, 255.0)]).unwrap();
        assert!(t.iter().enumerate().all(|(i, v)| *v == i as f64));
        assert!(curve_table(&[(10.0, 20.0)]).is_none());
    }

    #[test]
    fn packbits_rows() {
        // 3 literal bytes, then 4 repeats of 9
        let src = [2u8, 1, 2, 3, 253, 9];
        let mut row = vec![0u8; 7 * 4];
        rle_row(&src, &mut row, 1, 7);
        let got: Vec<u8> = row.chunks(4).map(|p| p[1]).collect();
        assert_eq!(got, [1, 2, 3, 9, 9, 9, 9]);
    }

    #[test]
    fn engine_data_text_and_style() {
        let ed = b"<< /EngineDict << /Editor << /Text (\xfe\xff\x00H\x00i\x00\\\r) >> /StyleRun << /RunArray [ << /StyleSheet << /StyleSheetData << /Font 0 /FontSize 99.5 /FontCaps 2 /FillColor << /Type 1 /Values [ 1.0 1.0 .5 0.0 ] >> >> >> >> ] /RunLengthArray [ 3 ] >> /ParagraphRun << /RunArray [ << /ParagraphSheet << /Properties << /Justification 1 >> >> >> ] /RunLengthArray [ 3 ] >> >> /ResourceDict << /FontSet [ << /Name (\xfe\xff\x00A) /Script 0 /FontType 1 /Synthetic 0 >> ] >> >>";
        let v = engine_data::parse(ed).unwrap();
        let t = engine_data::decode(&v).unwrap();
        assert_eq!(t.text, "Hi");
        assert_eq!(t.font.as_deref(), Some("A"));
        assert_eq!(t.font_size, Some(99.5));
        assert_eq!(t.font_caps, Some(2.0));
        assert_eq!(t.fill_color, Some([255.0, 127.5, 0.0]));
        assert_eq!(t.justification.as_deref(), Some("right"));
    }
}
