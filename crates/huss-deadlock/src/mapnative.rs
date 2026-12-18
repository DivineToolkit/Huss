//! Native Deadlock map preparation: what maps.rs got from Source 2 Viewer (the map's geometry, baked light, entities,
//! reflections, sky and material textures, and the particle systems), read straight from the map's .vpk and the
//! game's packages and written into the same cache layout, so the rest of the app (map_scene.rs) reads either.
//!
//! The formats and export conventions follow ValveResourceFormat / Source 2 Viewer (MIT,
//! https://github.com/ValveResourceFormat/ValveResourceFormat): TextureExtract (lightmaps, slices, the latlong
//! cubemaps), EntityLump, World / WorldNode and GltfModelExporter (mapglb.rs).

use crate::bkv3::KV;
use crate::maps::{half, quantize16, resize_area};
use crate::resource::Resource;
use crate::vpkfs::Loader;
use crate::vtexf::Tex;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;

/// Whether Source 2 Viewer is forced for everything (HUSS_DEADLOCK_S2V=1).
pub fn forced_s2v() -> bool {
    std::env::var("HUSS_DEADLOCK_S2V").is_ok_and(|v| v.trim() == "1")
}

pub fn loader(vpk: &Path, game: &Path) -> Result<Loader, String> {
    Loader::new(vpk, game)
}

fn threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8)
}

/// Runs `job` over `0..n` on a few threads, results in order.
pub(crate) fn par_map<R: Send>(n: usize, job: impl Fn(usize) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out: Vec<std::sync::Mutex<Option<R>>> = (0..n).map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads().min(n.max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= n {
                    break;
                }
                let r = job(i);
                *out[i].lock().unwrap() = Some(r);
            });
        }
    });
    out.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect()
}

// ------------------------------------------------------------------ image files

/// Writes RGBA8 as PNG (fast compression: these are cache files).
pub(crate) fn write_png(file: &Path, w: usize, h: usize, rgba: &[u8]) -> Result<(), String> {
    let f = std::fs::File::create(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(rgba).map_err(|e| format!("{}: {e}", file.display()))?;
    wr.finish().map_err(|e| e.to_string())
}

/// A half-float RGBA OpenEXR (channels A, B, G, R; ZIP, 16 lines a block) like Source 2 Viewer's. `rows(y0, n)`
/// gives `n` rows from `y0` as RGBA halves.
pub fn write_exr_half(file: &Path, w: usize, h: usize, rows: &(dyn Fn(usize, usize) -> Vec<[u16; 4]> + Sync)) -> Result<(), String> {
    let mut head = Vec::new();
    head.extend_from_slice(&[0x76, 0x2f, 0x31, 0x01, 2, 0, 0, 0]);
    let attr = |head: &mut Vec<u8>, name: &str, ty: &str, val: &[u8]| {
        head.extend_from_slice(name.as_bytes());
        head.push(0);
        head.extend_from_slice(ty.as_bytes());
        head.push(0);
        head.extend_from_slice(&(val.len() as u32).to_le_bytes());
        head.extend_from_slice(val);
    };
    let mut ch = Vec::new();
    for c in ["A", "B", "G", "R"] {
        ch.extend_from_slice(c.as_bytes());
        ch.push(0);
        ch.extend_from_slice(&1i32.to_le_bytes()); // half
        ch.extend_from_slice(&[0, 0, 0, 0]);
        ch.extend_from_slice(&1i32.to_le_bytes());
        ch.extend_from_slice(&1i32.to_le_bytes());
    }
    ch.push(0);
    attr(&mut head, "channels", "chlist", &ch);
    attr(&mut head, "compression", "compression", &[3]);
    let mut bx = Vec::new();
    for v in [0i32, 0, w as i32 - 1, h as i32 - 1] {
        bx.extend_from_slice(&v.to_le_bytes());
    }
    attr(&mut head, "dataWindow", "box2i", &bx);
    attr(&mut head, "displayWindow", "box2i", &bx);
    attr(&mut head, "lineOrder", "lineOrder", &[0]);
    attr(&mut head, "pixelAspectRatio", "float", &1f32.to_le_bytes());
    attr(&mut head, "screenWindowCenter", "v2f", &[0; 8]);
    attr(&mut head, "screenWindowWidth", "float", &1f32.to_le_bytes());
    head.push(0);
    let blocks = h.div_ceil(16);
    let chunks: Vec<Vec<u8>> = par_map(blocks, |b| {
        let y0 = b * 16;
        let n = 16.min(h - y0);
        let px = rows(y0, n);
        // line by line, the channels in name order (A, B, G, R), each a run of halves
        let mut raw = Vec::with_capacity(w * n * 8);
        for y in 0..n {
            for c in [3usize, 2, 1, 0] {
                for x in 0..w {
                    raw.extend_from_slice(&px[y * w + x][c].to_le_bytes());
                }
            }
        }
        // ZIP: bytes split into even / odd halves, then a delta predictor, then zlib
        let len = raw.len();
        let mut t = vec![0u8; len];
        let (mut a, mut bb) = (0usize, len.div_ceil(2));
        let mut i = 0;
        while i < len {
            t[a] = raw[i];
            a += 1;
            i += 1;
            if i < len {
                t[bb] = raw[i];
                bb += 1;
                i += 1;
            }
        }
        let mut p = t[0];
        for v in t.iter_mut().skip(1) {
            let d = (*v as i32 - p as i32 + 128 + 256) as u8;
            p = *v;
            *v = d;
        }
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&t).unwrap();
        let z = z.finish().unwrap();
        let data = if z.len() < len { z } else { raw };
        let mut out = Vec::with_capacity(data.len() + 8);
        out.extend_from_slice(&(y0 as i32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        out
    });
    let mut f = std::io::BufWriter::new(std::fs::File::create(file).map_err(|e| format!("{}: {e}", file.display()))?);
    f.write_all(&head).map_err(|e| e.to_string())?;
    let mut off = (head.len() + blocks * 8) as u64;
    for c in &chunks {
        f.write_all(&off.to_le_bytes()).map_err(|e| e.to_string())?;
        off += c.len() as u64;
    }
    for c in &chunks {
        f.write_all(c).map_err(|e| e.to_string())?;
    }
    f.flush().map_err(|e| e.to_string())
}

/// The top mip of a 2D texture written the way Source 2 Viewer's `-d` does: HDR as a half .exr, the rest as PNG.
/// Returns the file written.
fn write_texture(tex: &Tex, dir: &Path, stem: &str) -> Result<std::path::PathBuf, String> {
    let (w, h) = (tex.width, tex.height);
    if tex.is_hdr() {
        if tex.format != crate::vtexf::BC6H && !tex.is_half() {
            return Err("float32 textures are left to Source 2 Viewer".into());
        }
        let file = dir.join(format!("{stem}.exr"));
        let px = tex.rgba_f32(0, 0)?;
        let one = half::f16::from_f32(1.0).to_bits();
        write_exr_half(&file, w, h, &|y0, n| {
            px[y0 * w..(y0 + n) * w]
                .iter()
                .map(|p| {
                    [
                        half::f16::from_f32(p[0]).to_bits(),
                        half::f16::from_f32(p[1]).to_bits(),
                        half::f16::from_f32(p[2]).to_bits(),
                        if tex.format == crate::vtexf::BC6H { one } else { half::f16::from_f32(p[3]).to_bits() },
                    ]
                })
                .collect()
        })?;
        return Ok(file);
    }
    let file = dir.join(format!("{stem}.png"));
    let px = tex.rgba8(0, 0)?;
    write_png(&file, w, h, &px.concat())?;
    Ok(file)
}

// ------------------------------------------------------------------ baked light

/// The lightmaps and the probe grid into `lm_dir` (maps.rs: `light` part): `<name>.exr` / `.png`, `probes.bin` +
/// `probes.json`, `probe_shadows.bin` + `probe_shadows.json`.
pub fn lightmaps(vpk: &Path, game: &Path, name: &str, lm_dir: &Path, names: &[&str]) -> Result<(), String> {
    let l = loader(vpk, game)?;
    let _ = std::fs::remove_dir_all(lm_dir);
    std::fs::create_dir_all(lm_dir).map_err(|e| e.to_string())?;
    let path = |f: &str| format!("maps/{name}/lightmaps/{f}.vtex_c");
    // the lightmaps are big (8192 square): one at a time
    for f in names {
        let Some(bytes) = l.read(&path(f)) else {
            continue;
        };
        let tex = Tex::open(bytes).map_err(|e| format!("{f}: {e}"))?;
        write_texture(&tex, lm_dir, f).map_err(|e| format!("{f}: {e}"))?;
    }
    // the probe grid: RGBA halves, x fastest, then y, then slice; values as 1.2.7 had them (see maps.rs read_f32)
    if let Some(bytes) = l.read(&path("env_light_probe_volume_atlas")) {
        let tex = Tex::open(bytes)?;
        let quant = tex.is_half();
        let slices = par_map(tex.depth, |z| -> Result<Vec<u8>, String> {
            let mut px: Vec<f32> = tex.rgba_f32(z, 0)?.concat();
            if quant {
                quantize16(&mut px);
            }
            Ok(px.iter().flat_map(|&v| half(v).to_le_bytes()).collect())
        });
        let mut out = Vec::new();
        for s in slices {
            out.extend_from_slice(&s?);
        }
        std::fs::write(lm_dir.join("probes.bin"), &out).map_err(|e| e.to_string())?;
        std::fs::write(lm_dir.join("probes.json"), json!({"width": tex.width, "height": tex.height, "depth": tex.depth}).to_string()).map_err(|e| e.to_string())?;
        if let Some(bytes) = l.read(&path("env_light_probe_volume_atlas_dlshd")) {
            let sh = Tex::open(bytes)?;
            if (sh.width, sh.height) == (tex.width, tex.height) {
                let slices = par_map(sh.depth, |z| sh.rgba8(z, 0).map(|p| p.concat()));
                let mut out = Vec::new();
                for s in slices {
                    out.extend_from_slice(&s?);
                }
                std::fs::write(lm_dir.join("probe_shadows.bin"), &out).map_err(|e| e.to_string())?;
                std::fs::write(lm_dir.join("probe_shadows.json"), json!({"width": sh.width, "height": sh.height, "depth": sh.depth}).to_string()).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ cubemaps and sky

/// VRF's CreateLatLongFromCubemapFaces: six float faces to a 4N x 2N latlong panorama (RGBA f32).
pub fn latlong(faces: &[Vec<[f32; 4]>], fw: usize, fh: usize) -> (usize, usize, Vec<[f32; 4]>) {
    let (w, h) = (fw * 4, fh * 2);
    let rows = par_map(h, |y| {
        let v = (y as f32 + 0.5) / h as f32 * std::f32::consts::PI;
        let (sin_v, cos_v) = v.sin_cos();
        let mut row = Vec::with_capacity(w);
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32 * std::f32::consts::TAU;
            let (sin_u, cos_u) = u.sin_cos();
            row.push(sample_cube(faces, fw, fh, [sin_v * cos_u, cos_v, sin_v * sin_u]));
        }
        row
    });
    (w, h, rows.concat())
}

fn sample_cube(faces: &[Vec<[f32; 4]>], fw: usize, fh: usize, d: [f32; 3]) -> [f32; 4] {
    let a = [d[0].abs(), d[1].abs(), d[2].abs()];
    let m = a[0].max(a[1]).max(a[2]);
    let (face, mut uc, mut vc);
    if m == a[0] {
        if d[0] > 0.0 {
            face = 0;
            uc = -d[2] / a[0];
            vc = -d[1] / a[0];
        } else {
            face = 1;
            uc = d[2] / a[0];
            vc = -d[1] / a[0];
        }
    } else if m == a[1] {
        if d[1] > 0.0 {
            face = 4;
            uc = d[0] / a[1];
            vc = d[2] / a[1];
        } else {
            face = 5;
            uc = d[0] / a[1];
            vc = -d[2] / a[1];
        }
    } else if d[2] > 0.0 {
        face = 3;
        uc = d[0] / a[2];
        vc = -d[1] / a[2];
    } else {
        face = 2;
        uc = -d[0] / a[2];
        vc = -d[1] / a[2];
    }
    uc = (uc + 1.0) / 2.0;
    vc = (vc + 1.0) / 2.0;
    (uc, vc) = match face {
        0 => (vc, 1.0 - uc),
        1 => (1.0 - vc, uc),
        2 | 5 => (1.0 - uc, 1.0 - vc),
        _ => (uc, vc),
    };
    let fx = uc * fw as f32 - 0.5;
    let fy = vc * fh as f32 - 0.5;
    let (x0, y0) = (fx.floor() as i64, fy.floor() as i64);
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let px = &faces[face];
    let at = |x: i64, y: i64| px[(y.clamp(0, fh as i64 - 1) as usize) * fw + x.clamp(0, fw as i64 - 1) as usize];
    let (c00, c10, c01, c11) = (at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1));
    let mut out = [0f32; 4];
    for k in 0..4 {
        out[k] = c00[k] * (1.0 - tx) * (1.0 - ty) + c10[k] * tx * (1.0 - ty) + c01[k] * (1.0 - tx) * ty + c11[k] * tx * ty;
    }
    out
}

/// RGBA f32 to the cache's RGBA halves with alpha 1 (maps.rs to_half).
fn halves(px: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(px.len() * 2);
    for p in px.chunks_exact(4) {
        for v in [half(p[0]), half(p[1]), half(p[2]), half(1.0)] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

/// A cube texture's latlong panorama (Source 2 Viewer writes these as float .exr), or a 2D texture as it is
/// (float when HDR, else 0..1).
fn panorama(tex: &Tex, depth: usize) -> Result<(usize, usize, Vec<[f32; 4]>, bool), String> {
    if tex.is_cube() {
        let faces = (0..6).map(|f| tex.rgba_f32(depth, f)).collect::<Result<Vec<_>, _>>()?;
        let (w, h, px) = latlong(&faces, tex.width, tex.height);
        return Ok((w, h, px, false));
    }
    Ok((tex.width, tex.height, tex.rgba_f32(depth, 0)?, tex.is_half()))
}

/// The reflections and the sky (maps.rs `env` part): `cube_NN.bin`, `sky.bin`, `env.json`.
pub fn env(vpk: &Path, game: &Path, name: &str, env_dir: &Path, sky: Option<&Value>) -> Result<(), String> {
    let l = loader(vpk, game)?;
    let _ = std::fs::remove_dir_all(env_dir);
    std::fs::create_dir_all(env_dir).map_err(|e| e.to_string())?;
    let mut cubemaps = Vec::new();
    if let Some(bytes) = l.read(&format!("maps/{name}/cubemaps/env_cubemap_array.vtex_c")) {
        let tex = Tex::open(bytes)?;
        if !tex.is_cube() || !tex.is_hdr() {
            return Err("the cubemap array is not an HDR cube texture".into());
        }
        for d in 0..tex.depth {
            let (w, h, px, _) = panorama(&tex, d)?;
            let file = format!("cube_{d:02}.bin");
            std::fs::write(env_dir.join(&file), halves(&px.concat())).map_err(|e| e.to_string())?;
            cubemaps.push(json!({"index": d, "file": file, "width": w, "height": h}));
        }
    }
    let mut sky_out = Value::Null;
    if let Some(material) = sky.and_then(|s| s["material"].as_str()).filter(|m| !m.is_empty()) {
        let sky = sky.unwrap();
        let bytes = l.read_compiled(material).ok_or_else(|| format!("{material} is not in the game"))?;
        let mat = Resource::parse(bytes)?.kv("DATA")?;
        let tex_name =
            mat.at("m_textureParams").arr().iter().find(|t| t.at("m_name").str() == "g_tSkyTexture").map(|t| t.at("m_pValue").str().to_string()).filter(|t| !t.is_empty());
        if let Some(tex_name) = tex_name {
            let tex = Tex::open(l.read_compiled(&tex_name).ok_or_else(|| format!("{tex_name} is not in the game"))?)?;
            let (w, h, px, is_half) = panorama(&tex, 0)?;
            let mut px: Vec<f32> = px.concat();
            if is_half {
                quantize16(&mut px);
            }
            let mut px = resize_area(&px, w as u32, h as u32, 2048, 1024);
            quantize16(&mut px);
            std::fs::write(env_dir.join("sky.bin"), halves(&px)).map_err(|e| e.to_string())?;
            let brightness = if sky["brightness"].is_null() { json!(1) } else { sky["brightness"].clone() };
            let tint = match &sky["tint"] {
                Value::Array(a) => Value::Array(a.clone()),
                _ => json!([255, 255, 255]),
            };
            sky_out = json!({"file": "sky.bin", "width": 2048, "height": 1024, "brightness": brightness, "tint": tint});
        }
    }
    std::fs::write(env_dir.join("env.json"), json!({"cubemaps": cubemaps, "sky": sky_out}).to_string()).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------ entities

/// A KV3 entity value as Source 2 Viewer's entity lump text writes it (numbers with six decimals).
fn ent_value(v: &KV) -> String {
    let num = |d: f64| {
        if d.fract() == 0.0 && d.abs() < 1e15 {
            format!("{}", d as i64)
        } else {
            format!("{d:.6}")
        }
    };
    match v {
        KV::Null => String::new(),
        KV::Bool(b) => if *b { "true" } else { "false" }.into(),
        KV::Int(i) => i.to_string(),
        KV::UInt(u) => u.to_string(),
        KV::Double(d) => num(*d),
        KV::Str(s) => s.clone(),
        KV::Arr(a) => format!("[{}]", a.iter().map(ent_value).collect::<Vec<_>>().join(" ")),
        KV::Bytes(b) => format!("[{}]", b.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" ")),
        KV::Blob(_) | KV::Obj(_) => String::new(),
    }
}

/// The entity lump as the `====N====` text maps.rs reads.
pub fn entity_text(vents: &[u8]) -> Result<String, String> {
    let data = Resource::parse(vents.to_vec())?.kv("DATA")?;
    let mut out = String::new();
    for (i, e) in data.at("m_entityKeyValues").arr().iter().enumerate() {
        out.push_str(&format!("===={i}====\n"));
        let kv3 = e.get("keyValues3Data").or_else(|| e.get("m_keyValues3Data"));
        let values = match kv3 {
            Some(k) => k.at("values"),
            None => {
                if e.at("m_keyValuesData").bytes().is_some_and(|b| !b.is_empty()) {
                    return Err("entities in the older binary keyvalues are left to Source 2 Viewer".into());
                }
                continue;
            }
        };
        for (k, v) in values.obj() {
            let s = ent_value(v);
            if s.contains('\n') {
                continue;
            }
            out.push_str(&format!("{k} {s}\n"));
        }
    }
    Ok(out)
}

/// entities.json (maps.rs `entities` part).
pub fn entities(vpk: &Path, game: &Path, name: &str, file: &Path) -> Result<(), String> {
    let l = loader(vpk, game)?;
    let bytes = l.read(&format!("maps/{name}/entities/default_ents.vents_c")).ok_or("no entity lump")?;
    let text = entity_text(&bytes)?;
    std::fs::write(file, crate::maps::entities_from_text(&text).to_string()).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------ material layers

/// Every texture the map's materials name (vmat TextureParams kept in the .glb's material extras), as PNG at its
/// game path under `out_dir`, shrunk to at most 1024 px wide (what maps.rs got from Source 2 Viewer's decompile).
pub fn material_textures(vpk: &Path, game: &Path, glb: &Path, out_dir: &Path) -> Result<usize, String> {
    let l = loader(vpk, game)?;
    let j = crate::glb::json_of_file(glb)?;
    let mut refs: Vec<String> = Vec::new();
    for m in j["materials"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        if let Some(tp) = m["extras"]["vmat"]["TextureParams"].as_object() {
            for t in tp.values().filter_map(|v| v.as_str()) {
                if t.to_lowercase().ends_with(".vtex") && !refs.iter().any(|r| r == t) {
                    refs.push(t.to_string());
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(out_dir);
    std::fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let done = par_map(refs.len(), |i| -> Result<bool, String> {
        let t = &refs[i];
        let Some(bytes) = l.read_compiled(t) else {
            return Ok(false);
        };
        let img = match Tex::open(bytes).and_then(|x| x.image()) {
            Ok(img) => crate::vdecode::Image::from(img),
            Err(e) => {
                eprintln!("material layer {t}: {e}");
                return Ok(false);
            }
        };
        let file = out_dir.join(format!("{}.png", &t[..t.len() - 5]));
        if let Some(p) = file.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        crate::mapmat::write_shrunk(&file, &img, &[0, 1, 2, 3])?;
        Ok(true)
    });
    let mut n = 0;
    for d in done {
        n += d? as usize;
    }
    Ok(n)
}

// ------------------------------------------------------------------ particle systems

/// Numbers as Source 2 Viewer's KV3 text has them (at most six decimals; whole ones as integers).
fn six_decimals(v: Value) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => {
            let r: f64 = format!("{:.6}", n.as_f64().unwrap_or(0.0)).parse().unwrap_or(0.0);
            if r.fract() == 0.0 && r.abs() < 9.0e15 { json!(r as i64) } else { json!(r) }
        }
        Value::Array(a) => Value::Array(a.into_iter().map(six_decimals).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, six_decimals(v))).collect()),
        v => v,
    }
}

/// What `effects` leaves to Source 2 Viewer: models (.glb) and sprite-sheet textures (their .mks and sequences).
pub struct EffectsLeft {
    pub models: Vec<String>,
    pub sheets: Vec<String>,
}

/// Particle systems with everything they use, like maps.rs prepare_effects: child systems followed until none is
/// left, each .vpcf kept as `<path>.json` (its KV3), and the textures as PNG at their game paths.
pub fn effects(game: &Path, dir: &Path, roots: &[String]) -> Result<EffectsLeft, String> {
    let l = loader(&game.join("pak01_dir.vpk"), game)?;
    let (vpcf, vtex, vmdl) = (regex::Regex::new(r"(?i)\.vpcf$").unwrap(), regex::Regex::new(r"(?i)\.vtex$").unwrap(), regex::Regex::new(r"(?i)\.vmdl$").unwrap());
    let mut done = std::collections::HashSet::new();
    let (mut textures, mut models): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    let mut queue: Vec<String> = roots.to_vec();
    while let Some(r) = queue.pop() {
        if !done.insert(r.clone()) {
            continue;
        }
        let Some(bytes) = l.read_compiled(&r) else {
            continue;
        };
        let def = match Resource::parse(bytes).and_then(|res| res.kv("DATA")) {
            Ok(kv) => kv.to_kv3(),
            Err(e) => {
                eprintln!("effect not read: {r} {e}");
                continue;
            }
        };
        let mut strs = Vec::new();
        def.strings(&mut strs);
        for st in strs {
            if vpcf.is_match(st) {
                queue.push(st.to_string());
            } else if vtex.is_match(st) {
                if !textures.iter().any(|t| t == st) {
                    textures.push(st.to_string());
                }
            } else if vmdl.is_match(st) && !models.iter().any(|m| m == st) {
                models.push(st.to_string());
            }
        }
        let out = dir.join(format!("{r}.json"));
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        std::fs::write(&out, six_decimals(def.to_json()).to_string()).map_err(|e| e.to_string())?;
    }
    let sheets = par_map(textures.len(), |i| -> Option<String> {
        let t = &textures[i];
        let tex = Tex::open(l.read_compiled(t)?).map_err(|e| eprintln!("effect texture {t}: {e}")).ok()?;
        if tex.sheet {
            return Some(t.clone());
        }
        let img = tex.image().map_err(|e| eprintln!("effect texture {t}: {e}")).ok()?;
        let file = dir.join(format!("{}.png", &t[..t.len() - 5]));
        let _ = std::fs::create_dir_all(file.parent()?);
        let px: Vec<u8> = img.px.iter().flatten().copied().collect();
        if let Err(e) = write_png(&file, img.width, img.height, &px) {
            eprintln!("effect texture {t}: {e}");
        }
        None
    });
    Ok(EffectsLeft { models, sheets: sheets.into_iter().flatten().collect() })
}
