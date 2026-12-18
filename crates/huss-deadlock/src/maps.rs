//! Deadlock maps as video backgrounds (deadlock.js prepareMap and helpers). Everything lands in the same cache
//! folders with the same tags as 1.2.7 (%LOCALAPPDATA%\SkinShot Studio\deadlock\maps\<name>, ...\assets), so maps
//! 1.2.7 prepared are used as they are. ffmpeg's image work (shrinking textures, reading .exr) is done with the
//! `image` crate here.

use crate::game;
use crate::kv3;
use crate::s2v;
use crate::skin::{mtime_ms, walk};
use image::GenericImageView;
use regex::Regex;
use serde::Serialize;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Maps that work as backgrounds: small enough to decode into one .glb (Midtown is over 2 GB of geometry).
pub const MAPS: [(&str, &str); 2] = [("hero_testing", "Sandbox"), ("new_player_basics", "Tutorial")];

const LIGHTMAPS: [&str; 3] = ["directional_irradiance_sh2_dc", "directional_irradiance_sh2_lum", "direct_light_shadows"];
const ASSET_MODELS: [&str; 2] = ["models/props_gameplay/powerup/powerup_01", "models/npc/sewer_beast/sewer"];
const EFFECT_ROOTS: [&str; 1] = ["particles/environment/powerup_spawner_ambient.vpcf"];

#[derive(Debug, Clone, Serialize)]
pub struct MapInfo {
    pub name: &'static str,
    pub label: &'static str,
}

pub fn list() -> Vec<MapInfo> {
    MAPS.iter().map(|&(name, label)| MapInfo { name, label }).collect()
}

/// The baked light files, relative to the cache (`map_file`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Lightmaps {
    /// Irradiance (.exr).
    pub dc: String,
    /// Its direction (.png).
    pub lum: String,
    /// The baked shadows of the stationary lights (.png).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadows: Option<String>,
    /// The probe grid: RGBA half floats, x fastest, then y, then slice (.bin).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probes: Option<String>,
    /// The grid's baked shadows, RGBA8 laid out like the grid (.bin).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probe_shadows: Option<String>,
    /// `{ width, height, depth }` of the probe grid, or null.
    pub probe_size: Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct Assets {
    /// The sewer beast's .glb (relative to the cache).
    pub base: String,
    /// Folder (relative, ending in /) with decompiled effects (<path>.json), their textures and models at game paths.
    pub effects: String,
}

/// What prepareMap returned in 1.2.7. Every path is relative to the Deadlock cache: read them with `file`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedMap {
    pub name: String,
    pub label: String,
    pub glb: String,
    pub lightmaps: Option<Lightmaps>,
    /// `{ probeVolumes, lights, things, sky, reflections }` in game units, or null.
    pub entities: Value,
    pub assets: Option<Assets>,
    /// `{ cubemaps: [{ index, file, width, height }], sky: { file, width, height, brightness, tint } }`: RGBA half floats.
    pub env: Value,
    /// Folder (relative, ending in /) of the materials' textures as PNG at their game paths.
    pub material_textures: String,
}

/// A file anywhere in the cache by its path relative to it; None when the path leaves the cache or is not a
/// data file (glb, png, jpg, exr, bin, json), like deadlock.js cachePath.
pub fn cache_path(rel: &str) -> Option<PathBuf> {
    let base = game::cache_dir();
    let mut out = base.clone();
    let mut depth = 0usize;
    for c in Path::new(&rel.replace('/', "\\")).components() {
        match c {
            Component::Normal(p) => {
                out.push(p);
                depth += 1;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if depth == 0 {
                    return None;
                }
                out.pop();
                depth -= 1;
            }
            _ => return None,
        }
    }
    let ok = Regex::new(r"(?i)\.(glb|png|jpg|exr|bin|json)$").unwrap().is_match(&out.to_string_lossy());
    (depth > 0 && ok).then_some(out)
}

/// A cached file's bytes (`cache_path`).
pub fn file(rel: &str) -> Result<Vec<u8>, String> {
    let p = cache_path(rel).ok_or("That file is not in the Deadlock cache.")?;
    std::fs::read(&p).map_err(|e| format!("{rel}: {e}"))
}

fn rel(f: &Path) -> String {
    f.strip_prefix(game::cache_dir()).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_else(|_| f.to_string_lossy().into_owned())
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Runs a few jobs at a time.
fn pool<T: Sync>(items: &[T], n: usize, job: impl Fn(&T) + Sync) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|sc| {
        for _ in 0..n.min(items.len()) {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some(it) = items.get(i) else { break };
                    job(it);
                }
            });
        }
    });
}

pub fn flatten(dir: &Path) {
    for f in walk(dir) {
        if f.parent() != Some(dir) {
            let _ = std::fs::rename(&f, dir.join(f.file_name().unwrap()));
        }
    }
}

/// One preparation per map at a time: a second request waits for the first instead of deleting its folder.
fn map_lock(name: &str) -> Arc<Mutex<()>> {
    static LOCKS: Mutex<Option<HashMap<String, Arc<Mutex<()>>>>> = Mutex::new(None);
    LOCKS.lock().unwrap().get_or_insert_with(HashMap::new).entry(name.to_string()).or_default().clone()
}

/// Prepares a map once (cached until the game updates it). Warnings for parts that could not be made go to stderr,
/// like 1.2.7's console warnings; the map still opens without them.
pub fn prepare_map(name: &str, on_step: &dyn Fn(&str)) -> Result<PreparedMap, String> {
    let lock = map_lock(name);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let label = MAPS.iter().find(|m| m.0 == name).map(|m| m.1).ok_or_else(|| format!("Unknown Deadlock map: {name}"))?;
    let game = game::find_game().ok_or("Deadlock was not found.")?;
    let vpk = game.join("maps").join(format!("{name}.vpk"));
    let meta = std::fs::metadata(&vpk).map_err(|e| format!("{}: {e}", vpk.display()))?;
    // 1.2.7 added "-noffmpeg" when it could not shrink textures; images are always handled here
    let tag = format!("{}-{}", meta.len(), mtime_ms(&meta).round() as i64);
    let dir = game::cache_dir().join("maps").join(name);
    let done = dir.join("ready.txt");
    let glb = dir.join(format!("{name}.glb"));
    let fresh = |part: &str, version: u32| std::fs::read_to_string(dir.join(format!("{part}.txt"))).is_ok_and(|t| t == format!("{tag}|{version}"));
    let mark = |part: &str, version: u32| {
        let _ = std::fs::write(dir.join(format!("{part}.txt")), format!("{tag}|{version}"));
    };
    if !(std::fs::read_to_string(&done).is_ok_and(|t| t == tag) && glb.exists()) {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        on_step(&format!("Decoding the {label} map"));
        // read natively first (mapglb.rs writes the PNGs already shrunk); Source 2 Viewer when that fails or is forced
        let native = if crate::mapnative::forced_s2v() { Err("Source 2 Viewer forced".to_string()) } else { crate::mapglb::export(&vpk, game, name, &dir).map(|_| ()) };
        if let Err(e) = &native {
            if !crate::mapnative::forced_s2v() {
                eprintln!("map not read natively, using Source 2 Viewer: {e}");
            }
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        }
        let r = if native.is_ok() { Ok(String::new()) } else { s2v::run(
            &["-i", &s(&vpk), "-f", &format!("maps/{name}.vmap_c"), "-o", &s(&dir), "--gltf_export_format", "glb", "--gltf_export_materials", "--gltf_textures_adapt", "--game", &s(game), "--threads", "8", "-q"],
            Duration::from_secs(900),
        ) };
        if let Err(err) = r {
            // a texture or two the decoder cannot read does not stop the map
            if !glb.exists() && !walk(&dir).iter().any(|f| f.to_string_lossy().to_lowercase().ends_with(".glb")) {
                return Err(err);
            }
        }
        // the decoder keeps the folder structure (maps/<name>.glb): flatten it
        flatten(&dir);
        if native.is_err() {
            on_step(&format!("Preparing the {label} textures"));
            let pngs: Vec<PathBuf> = std::fs::read_dir(&dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| is_png(p)).collect()).unwrap_or_default();
            pool(&pngs, 6, |p| shrink_png(p));
        }
        std::fs::write(&done, &tag).map_err(|e| e.to_string())?;
    }
    let lm_dir = dir.join("lightmaps");
    if !fresh("light", 3) {
        on_step(&format!("Decoding the {label} light"));
        let native = !crate::mapnative::forced_s2v()
            && crate::mapnative::lightmaps(&vpk, game, name, &lm_dir, &LIGHTMAPS).map_err(|e| eprintln!("light not read natively, using Source 2 Viewer: {e}")).is_ok();
        if !native {
        let _ = std::fs::remove_dir_all(&lm_dir);
        let files: Vec<String> = LIGHTMAPS
            .iter()
            .copied()
            .chain(["env_light_probe_volume_atlas", "env_light_probe_volume_atlas_dlshd"])
            .map(|f| format!("maps/{name}/lightmaps/{f}.vtex_c"))
            .collect();
        let _ = s2v::run(&["-i", &s(&vpk), "-f", &files.join(","), "-o", &s(&lm_dir), "-d", "-q"], Duration::from_secs(600));
        let _ = std::fs::create_dir_all(&lm_dir);
        flatten(&lm_dir);
        if let Ok(rd) = std::fs::read_dir(&lm_dir) {
            for e in rd.flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
        if let Err(e) = pack_probe_atlas(&lm_dir) {
            eprintln!("probe atlas not packed: {e}");
        }
        if let Err(e) = pack_probe_shadows(&lm_dir) {
            eprintln!("probe shadows not packed: {e}");
        }
        }
        mark("light", 3);
    }
    let entities_file = dir.join("entities.json");
    if !fresh("entities", 4) {
        on_step(&format!("Reading the {label} entities"));
        let native = !crate::mapnative::forced_s2v()
            && crate::mapnative::entities(&vpk, game, name, &entities_file).map_err(|e| eprintln!("entities not read natively, using Source 2 Viewer: {e}")).is_ok();
        if native {
        } else if let Err(e) = write_entities(&vpk, name, &dir, &entities_file) {
            eprintln!("entities not read: {e}");
        }
        mark("entities", 4);
    }
    let entities: Value = std::fs::read_to_string(&entities_file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    // the reflections (one cubemap per light probe volume) and the sky (env_sky's material)
    let env_dir = dir.join("env");
    if !fresh("env", 1) {
        on_step(&format!("Decoding the {label} reflections and sky"));
        let sky = if entities["sky"].is_object() { Some(&entities["sky"]) } else { None };
        let native = !crate::mapnative::forced_s2v()
            && crate::mapnative::env(&vpk, game, name, &env_dir, sky).map_err(|e| eprintln!("reflections not read natively, using Source 2 Viewer: {e}")).is_ok();
        if native {
        } else if let Err(e) = prepare_env(&vpk, game, name, &env_dir, sky) {
            eprintln!("reflections and sky not prepared: {e}");
        }
        mark("env", 1);
    }
    // every texture the map's materials use, as PNG at its game path
    let tex_dir = dir.join("mat");
    if !fresh("textures", 1) {
        on_step(&format!("Decoding the {label} material layers"));
        let native = !crate::mapnative::forced_s2v()
            && crate::mapnative::material_textures(&vpk, game, &glb, &tex_dir).map_err(|e| eprintln!("material layers not read natively, using Source 2 Viewer: {e}")).is_ok();
        if native {
        } else if let Err(e) = prepare_material_textures(&vpk, game, &glb, &tex_dir, on_step) {
            eprintln!("material textures not prepared: {e}");
        }
        mark("textures", 1);
    }
    let mut env: Value = std::fs::read_to_string(env_dir.join("env.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    if env.is_object() {
        if let Some(cubes) = env["cubemaps"].as_array_mut() {
            for c in cubes {
                if let Some(f) = c["file"].as_str() {
                    c["file"] = json!(rel(&env_dir.join(f)));
                }
            }
        } else {
            env["cubemaps"] = json!([]);
        }
        if let Some(f) = env["sky"]["file"].as_str() {
            let r = rel(&env_dir.join(f));
            env["sky"]["file"] = json!(r);
        }
    }
    let have = |f: &str| {
        let p = lm_dir.join(f);
        p.exists().then(|| rel(&p))
    };
    let lightmaps = match (have("directional_irradiance_sh2_dc.exr"), have("directional_irradiance_sh2_lum.png")) {
        (Some(dc), Some(lum)) => Some(Lightmaps {
            dc,
            lum,
            shadows: have("direct_light_shadows.png"),
            probes: have("probes.bin"),
            probe_shadows: have("probe_shadows.bin"),
            probe_size: std::fs::read_to_string(lm_dir.join("probes.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null),
        }),
        _ => None,
    };
    let effects: Vec<String> = entities["things"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|t| t["cls"] == "info_particle_system")
                .filter_map(|t| t["effect"].as_str().filter(|e| !e.is_empty()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let assets = match prepare_assets(game, on_step, &effects) {
        Ok(a) => Some(a),
        Err(e) => {
            eprintln!("game assets not prepared: {e}");
            None
        }
    };
    Ok(PreparedMap {
        name: name.to_string(),
        label: label.to_string(),
        glb: rel(&glb),
        lightmaps,
        entities,
        assets,
        env,
        material_textures: rel(&tex_dir) + "/",
    })
}

fn is_png(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

/// Shrinks a PNG to at most 1024 px wide (lanczos, height keeping the aspect), in place. Smaller ones are left.
pub fn shrink_png(src: &Path) {
    let Ok(img) = image::open(src) else { return };
    let (w, h) = img.dimensions();
    if w <= 1024 {
        return;
    }
    // ffmpeg scale=1024:-1 rounds the height to the nearest pixel
    let nh = ((h as u64 * 1024 + w as u64 / 2) / w as u64).max(1) as u32;
    let small = img.resize_exact(1024, nh, image::imageops::FilterType::Lanczos3);
    let tmp = src.with_extension("tmp.png");
    if small.save_with_format(&tmp, image::ImageFormat::Png).is_ok() {
        let _ = std::fs::rename(&tmp, src);
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// float32 to IEEE half bits, truncating like 1.2.7 (tiny values become zero, huge ones the largest half).
pub fn half(v: f32) -> u16 {
    let x = v.to_bits();
    let sign = ((x >> 16) & 0x8000) as u16;
    let e = ((x >> 23) & 0xff) as i32 - 127 + 15;
    let m = x & 0x7f_ffff;
    if e <= 0 {
        return sign;
    }
    if e >= 31 {
        return sign | 0x7bff;
    }
    sign | ((e as u16) << 10) | ((m >> 13) as u16)
}

/// Reads an image (.exr or anything the `image` crate reads) as RGBA f32, row 0 at the top.
///
/// Matches what 1.2.7 got from ffmpeg (`-pix_fmt gbrapf32le`): a float32 .exr (the cubemaps) came through as it
/// is, but a half-float one (the probe slices, the sky) went through 16-bit integers on the way, so its values were
/// clamped to 0..1 and rounded to 1/65535 steps (ffmpeg dithered that rounding, which is not copied: values differ
/// from 1.2.7's by a step or two). Doing the same keeps freshly prepared maps identical to 1.2.7's caches
/// (and the look the renderer was tuned on).
fn read_f32(file: &Path) -> Result<(u32, u32, Vec<f32>), String> {
    let img = image::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let (w, h) = img.dimensions();
    let is_exr = file.extension().is_some_and(|e| e.eq_ignore_ascii_case("exr"));
    let mut px = img.to_rgba32f().into_raw();
    if is_exr && exr_is_half(file) {
        quantize16(&mut px);
    }
    Ok((w, h, px))
}

/// Clamps to 0..1 in 1/65535 steps. (ffmpeg also dithered, so 1.2.7's values can differ by a step or two.)
pub(crate) fn quantize16(px: &mut [f32]) {
    for v in px.iter_mut() {
        *v = (v.clamp(0.0, 1.0) * 65535.0).round() / 65535.0;
    }
}

/// Whether an .exr stores half floats (its header's channel list: name, then pixel type 1 = half).
pub fn exr_is_half(file: &Path) -> bool {
    use std::io::Read;
    let mut head = vec![0u8; 4096];
    let n = std::fs::File::open(file).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    let head = &head[..n];
    let key = b"channels\0chlist\0";
    let Some(at) = head.windows(key.len()).position(|w| w == key) else { return false };
    let mut o = at + key.len() + 4;
    while o < head.len() && head[o] != 0 {
        let e = head[o..].iter().position(|&b| b == 0).map_or(head.len(), |p| o + p);
        if head.get(e + 1..e + 5).is_some_and(|t| u32::from_le_bytes(t.try_into().unwrap()) == 1) {
            return true;
        }
        o = e + 1 + 16;
    }
    false
}

/// Area (box) resampling of RGBA f32, the way ffmpeg's flags=area averages what each output pixel covers.
pub(crate) fn resize_area(src: &[f32], w: u32, h: u32, nw: u32, nh: u32) -> Vec<f32> {
    if w == nw && h == nh {
        return src.to_vec();
    }
    // per axis: for each output index, the source indices and their weights
    fn axis(n: u32, m: u32) -> Vec<Vec<(usize, f32)>> {
        let scale = n as f64 / m as f64;
        (0..m)
            .map(|o| {
                let (a, b) = (o as f64 * scale, (o + 1) as f64 * scale);
                if scale <= 1.0 {
                    // enlarging: nearest-area blend of the one or two source pixels under this one
                    let c = (a + b) / 2.0 - 0.5;
                    let i0 = c.floor().max(0.0) as usize;
                    let i1 = (i0 + 1).min(n as usize - 1);
                    let f = (c - i0 as f64).clamp(0.0, 1.0) as f32;
                    return vec![(i0, 1.0 - f), (i1, f)];
                }
                let mut ws = Vec::new();
                let mut i = a.floor() as usize;
                while (i as f64) < b && i < n as usize {
                    let cover = (b.min(i as f64 + 1.0) - a.max(i as f64)) / scale;
                    if cover > 0.0 {
                        ws.push((i, cover as f32));
                    }
                    i += 1;
                }
                ws
            })
            .collect()
    }
    let (ax, ay) = (axis(w, nw), axis(h, nh));
    // horizontal pass, then vertical
    let mut mid = vec![0f32; (nw * h * 4) as usize];
    for y in 0..h as usize {
        for (ox, ws) in ax.iter().enumerate() {
            for c in 0..4 {
                mid[(y * nw as usize + ox) * 4 + c] = ws.iter().map(|&(i, k)| src[(y * w as usize + i) * 4 + c] * k).sum();
            }
        }
    }
    let mut out = vec![0f32; (nw * nh * 4) as usize];
    for (oy, ws) in ay.iter().enumerate() {
        for x in 0..nw as usize {
            for c in 0..4 {
                out[(oy * nw as usize + x) * 4 + c] = ws.iter().map(|&(i, k)| mid[(i * nw as usize + x) * 4 + c] * k).sum();
            }
        }
    }
    out
}

/// An image as RGBA half floats with alpha 1 (exrToHalf), optionally resized.
fn to_half(file: &Path, size: Option<(u32, u32)>) -> Result<(Vec<u8>, u32, u32), String> {
    let (w, h, mut px) = read_f32(file)?;
    let (mut ow, mut oh) = (w, h);
    if let Some((nw, nh)) = size {
        px = resize_area(&px, w, h, nw, nh);
        ow = nw;
        oh = nh;
        // ffmpeg's scaler worked in 16-bit integers too: the sky came out clamped to 0..1 (see read_f32)
        quantize16(&mut px);
    }
    let mut out = Vec::with_capacity(px.len() * 2);
    for p in px.chunks_exact(4) {
        for v in [half(p[0]), half(p[1]), half(p[2]), half(1.0)] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    Ok((out, ow, oh))
}

/// The light probe grid comes out as one .exr per depth slice: packed into one block of RGBA half floats
/// (x fastest, then y, then slice), the layout of a 3D texture.
pub fn pack_probe_atlas(lm_dir: &Path) -> Result<(), String> {
    let re = Regex::new(r"(?i)^env_light_probe_volume_atlas_z\d+\.exr$").unwrap();
    let mut slices = names(lm_dir, &re);
    slices.sort();
    if slices.is_empty() {
        return Ok(());
    }
    let mut out = Vec::new();
    let mut size = None;
    for f in &slices {
        let (w, h, px) = read_f32(&lm_dir.join(f))?;
        if *size.get_or_insert((w, h)) != (w, h) {
            return Err("unexpected slice size".into());
        }
        for v in px {
            out.extend_from_slice(&half(v).to_le_bytes());
        }
    }
    let (width, height) = size.unwrap();
    std::fs::write(lm_dir.join("probes.bin"), &out).map_err(|e| e.to_string())?;
    std::fs::write(lm_dir.join("probes.json"), json!({"width": width, "height": height, "depth": slices.len()}).to_string()).map_err(|e| e.to_string())?;
    for f in &slices {
        let _ = std::fs::remove_file(lm_dir.join(f));
    }
    Ok(())
}

/// The grid's baked shadows (one 8-bit RGBA .png per slice, a channel per live light) packed like the grid.
pub fn pack_probe_shadows(lm_dir: &Path) -> Result<(), String> {
    let re = Regex::new(r"(?i)^env_light_probe_volume_atlas_dlshd_z\d+\.png$").unwrap();
    let mut slices = names(lm_dir, &re);
    slices.sort();
    if slices.is_empty() {
        return Ok(());
    }
    let mut parts = Vec::new();
    for f in &slices {
        parts.push(image::open(lm_dir.join(f)).map_err(|e| format!("{f}: {e}"))?.to_rgba8().into_raw());
    }
    let size = parts[0].len();
    if parts.iter().any(|p| p.len() != size) {
        return Err("slices differ in size".into());
    }
    let grid: Value = serde_json::from_str(&std::fs::read_to_string(lm_dir.join("probes.json")).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let (gw, gh) = (grid["width"].as_u64().unwrap_or(0), grid["height"].as_u64().unwrap_or(0));
    if (gw * gh * 4) as usize != size {
        return Err("shadow slices do not match the grid".into());
    }
    std::fs::write(lm_dir.join("probe_shadows.bin"), parts.concat()).map_err(|e| e.to_string())?;
    std::fs::write(lm_dir.join("probe_shadows.json"), json!({"width": gw, "height": gh, "depth": slices.len()}).to_string()).map_err(|e| e.to_string())?;
    for f in &slices {
        let _ = std::fs::remove_file(lm_dir.join(f));
    }
    Ok(())
}

fn names(dir: &Path, re: &Regex) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| re.is_match(n)).collect())
        .unwrap_or_default()
}

/// JavaScript's Number(string).
fn js_num(s: &str) -> f64 {
    let t = s.trim();
    if t.is_empty() {
        return 0.0;
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return u64::from_str_radix(h, 16).map(|v| v as f64).unwrap_or(f64::NAN);
    }
    if !t.bytes().all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'+' | b'-')) {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// A number as JSON.stringify writes it: whole numbers without ".0", NaN as null.
fn jn(v: f64) -> Value {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 9.0e15 {
        json!(v as i64)
    } else {
        serde_json::Number::from_f64(v).map(Value::Number).unwrap_or(Value::Null)
    }
}

/// `+(x || d)`: a missing or empty value is the default.
fn num_or(e: &HashMap<String, String>, k: &str, d: f64) -> Value {
    match e.get(k).filter(|v| !v.is_empty()) {
        Some(v) => jn(js_num(v)),
        None => jn(d),
    }
}

fn vec_of(v: Option<&String>) -> Value {
    let v = v.map(String::as_str).unwrap_or("");
    let cleaned: String = v.chars().map(|c| if matches!(c, '[' | ']' | ',') { ' ' } else { c }).collect();
    Value::Array(cleaned.split_whitespace().map(|x| jn(js_num(x))).collect())
}

/// The entities the app uses, from the map's entity lump text (`====N====` blocks of `key value` lines).
pub fn entities_from_text(text: &str) -> Value {
    let head = Regex::new(r"^====\d+====$").unwrap();
    let kv = Regex::new(r"^(\S+)\s+(.*)$").unwrap();
    let mut ents: Vec<HashMap<String, String>> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if head.is_match(line) {
            ents.push(HashMap::new());
            continue;
        }
        let Some(cur) = ents.last_mut() else { continue };
        if let Some(m) = kv.captures(line) {
            let mut v = m[2].trim();
            v = v.strip_prefix('"').unwrap_or(v);
            v = v.strip_suffix('"').unwrap_or(v);
            let v = v.strip_prefix("resource_name:").map(|r| r.strip_prefix('"').unwrap_or(r)).unwrap_or(v);
            let v = v.strip_suffix('"').unwrap_or(v);
            cur.insert(m[1].to_lowercase(), v.to_string());
        }
    }
    let light_re = Regex::new(r"^light_").unwrap();
    let thing_re = Regex::new(r"^(prop_dynamic|citadel_shop_prop_dynamic|citadel_item_powerup_spawner|citadel_item_pickup_|citadel_pickup_spawner|info_particle_system|citadel_breakable_prop|point_prefab)").unwrap();
    let truthy = |e: &HashMap<String, String>, k: &str| e.get(k).is_some_and(|v| !v.is_empty());
    let get = |e: &HashMap<String, String>, k: &str| e.get(k).cloned().unwrap_or_default();
    let (mut probe_volumes, mut lights, mut things) = (Vec::new(), Vec::new(), Vec::new());
    let mut sky = Value::Null;
    let mut cubed: Vec<(f64, Value)> = Vec::new();
    for e in &ents {
        let cls = e.get("classname").map(String::as_str);
        let c = cls.unwrap_or("");
        if c == "env_sky" && sky.is_null() && !e.get("startdisabled").is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1") {
            sky = json!({"material": get(e, "skyname"), "brightness": num_or(e, "brightnessscale", 1.0), "tint": vec_of(e.get("tint_color"))});
        }
        if c == "env_combined_light_probe_volume" && truthy(e, "cubemaptexture") {
            let hs = e.get("handshake").filter(|v| !v.is_empty()).map(|v| js_num(v)).unwrap_or(0.0);
            cubed.push((
                hs,
                json!({"origin": vec_of(e.get("origin")), "angles": vec_of(e.get("angles")), "mins": vec_of(e.get("box_mins")), "maxs": vec_of(e.get("box_maxs")), "handshake": jn(hs), "level": num_or(e, "indoor_outdoor_level", 0.0)}),
            ));
        }
        let n = |k: &str| match e.get(k) {
            Some(v) => jn(js_num(v)),
            None => Value::Null, // +undefined is NaN
        };
        if c == "env_combined_light_probe_volume" || c == "env_light_probe_volume" {
            if !truthy(e, "light_probe_size_x") {
                continue;
            }
            probe_volumes.push(json!({
                "origin": vec_of(e.get("origin")), "angles": vec_of(e.get("angles")), "mins": vec_of(e.get("box_mins")), "maxs": vec_of(e.get("box_maxs")),
                "size": [n("light_probe_size_x"), n("light_probe_size_y"), n("light_probe_size_z")],
                "atlas": [n("light_probe_atlas_x"), n("light_probe_atlas_y"), n("light_probe_atlas_z")],
                "level": num_or(e, "indoor_outdoor_level", 0.0),
                "fade": if c == "env_combined_light_probe_volume" { vec_of(e.get("edge_fade_dists")) } else { json!([0, 0, 0]) },
            }));
        } else if light_re.is_match(c) && e.get("directlight").is_some_and(|d| d == "2" || d == "3") {
            // the lights the game draws live (2) or live with a baked shadow (3): the rest are in the lightmaps
            lights.push(json!({
                "cls": c, "origin": vec_of(e.get("origin")), "angles": vec_of(e.get("angles")), "color": vec_of(e.get("color")),
                "brightness": num_or(e, "brightness", 0.0), "range": num_or(e, "range", 0.0), "size": vec_of(e.get("size_params")),
                "shadowIndex": match e.get("bakedshadowindex") { Some(v) => jn(js_num(v)), None => json!(-1) },
                "directlight": n("directlight"), "castShadows": num_or(e, "castshadows", 0.0),
            }));
        } else if thing_re.is_match(c) {
            things.push(json!({
                "cls": c, "origin": vec_of(e.get("origin")), "angles": vec_of(e.get("angles")), "scales": vec_of(e.get("scales")),
                "model": get(e, "model"), "effect": get(e, "effect_name"), "name": get(e, "targetname"), "skin": get(e, "skin"),
            }));
        }
    }
    // the cubemap array holds one cubemap per volume, in the order of the volumes' handshakes
    cubed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let reflections: Vec<Value> = cubed
        .into_iter()
        .enumerate()
        .map(|(i, (_, mut v))| {
            v["index"] = json!(i);
            v
        })
        .collect();
    json!({"probeVolumes": probe_volumes, "lights": lights, "things": things, "sky": sky, "reflections": reflections})
}

pub fn write_entities(vpk: &Path, name: &str, dir: &Path, file: &Path) -> Result<(), String> {
    let tmp = dir.join("_ents");
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = s2v::run(&["-i", &s(vpk), "-f", &format!("maps/{name}/entities/default_ents.vents_c"), "-o", &s(&tmp), "-d", "-q"], Duration::from_secs(300));
    let src = walk(&tmp).into_iter().find(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("vents"))).ok_or("no entity lump")?;
    let text = String::from_utf8_lossy(&std::fs::read(&src).map_err(|e| e.to_string())?).into_owned();
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::write(file, entities_from_text(&text).to_string()).map_err(|e| e.to_string())
}

/// The map's reflections (the cubemap array, one panorama per cubemap) and the sky (the sky material's texture),
/// both as RGBA half floats. env.json: { cubemaps: [{ index, file, width, height }], sky }.
pub fn prepare_env(vpk: &Path, game: &Path, name: &str, env_dir: &Path, sky: Option<&Value>) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(env_dir);
    std::fs::create_dir_all(env_dir).map_err(|e| e.to_string())?;
    let tmp = env_dir.join("_src");
    let mut cubemaps = Vec::new();
    let mut sky_out = Value::Null;
    let _ = s2v::run(&["-i", &s(vpk), "-f", &format!("maps/{name}/cubemaps/env_cubemap_array.vtex_c"), "-o", &s(&tmp), "-d", "-q"], Duration::from_secs(300));
    let face_re = Regex::new(r"(?i)env_cubemap_array(_f\d+)?\.exr$").unwrap();
    let idx_re = Regex::new(r"(?i)_f(\d+)\.exr$").unwrap();
    let mut faces: Vec<PathBuf> = walk(&tmp).into_iter().filter(|f| face_re.is_match(&f.to_string_lossy())).collect();
    faces.sort();
    for f in faces {
        let fs = f.to_string_lossy().into_owned();
        let index: u32 = idx_re.captures(&fs).and_then(|m| m[1].parse().ok()).unwrap_or(0);
        let (data, width, height) = to_half(&f, None)?;
        let file = format!("cube_{index:02}.bin");
        std::fs::write(env_dir.join(&file), data).map_err(|e| e.to_string())?;
        cubemaps.push(json!({"index": index, "file": file, "width": width, "height": height}));
    }
    if let Some(material) = sky.and_then(|s| s["material"].as_str()).filter(|m| !m.is_empty()) {
        let sky = sky.unwrap();
        let pak = game.join("pak01_dir.vpk");
        let _ = s2v::run(&["-i", &s(&pak), "-f", &format!("{material}_c"), "-o", &s(&tmp), "-d", "-q"], Duration::from_secs(300));
        let base = material.rsplit(['/', '\\']).next().unwrap_or(material).to_lowercase();
        let vmat = walk(&tmp).into_iter().find(|f| f.to_string_lossy().to_lowercase().ends_with(&base));
        let mut tex = None;
        if let Some(vmat) = vmat {
            let text = String::from_utf8_lossy(&std::fs::read(&vmat).map_err(|e| e.to_string())?).into_owned();
            if let Some(m) = Regex::new(r#""SkyTexture"\s+"([^"]+)""#).unwrap().captures(&text) {
                tex = Some(tmp.join(&m[1]));
            }
        }
        if let Some(tex) = tex.filter(|t| t.exists()) {
            let (data, width, height) = to_half(&tex, Some((2048, 1024)))?;
            std::fs::write(env_dir.join("sky.bin"), data).map_err(|e| e.to_string())?;
            let brightness = if sky["brightness"].is_null() { json!(1) } else { sky["brightness"].clone() };
            let tint = match &sky["tint"] {
                Value::Array(a) => Value::Array(a.clone()),
                _ => json!([255, 255, 255]),
            };
            sky_out = json!({"file": "sky.bin", "width": width, "height": height, "brightness": brightness, "tint": tint});
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::write(env_dir.join("env.json"), json!({"cubemaps": cubemaps, "sky": sky_out}).to_string()).map_err(|e| e.to_string())
}

/// Decodes every texture the map's materials name (vmat TextureParams kept in each material's extras) into
/// `out_dir` at its game path, shrunk to at most 1024 px. They come from the game's main package or the map's own.
fn prepare_material_textures(vpk: &Path, game: &Path, glb: &Path, out_dir: &Path, on_step: &dyn Fn(&str)) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(out_dir);
    std::fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let j = crate::glb::json_of_file(glb)?;
    let mut refs: Vec<String> = Vec::new();
    let vtex = Regex::new(r"(?i)\.vtex$").unwrap();
    for m in j["materials"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        if let Some(tp) = m["extras"]["vmat"]["TextureParams"].as_object() {
            for t in tp.values().filter_map(|v| v.as_str()) {
                if vtex.is_match(t) && !refs.iter().any(|r| r == t) {
                    refs.push(t.to_string());
                }
            }
        }
    }
    let pak = game.join("pak01_dir.vpk");
    for (k, chunk) in refs.chunks(100).enumerate() {
        let part = chunk.iter().map(|t| format!("{t}_c")).collect::<Vec<_>>().join(",");
        on_step(&format!("Decoding the material layers ({} of {})", (k * 100 + 100).min(refs.len()), refs.len()));
        let _ = s2v::run(&["-i", &s(&pak), "-f", &part, "-o", &s(out_dir), "-d", "-q"], Duration::from_secs(600));
        let _ = s2v::run(&["-i", &s(vpk), "-f", &part, "-o", &s(out_dir), "-d", "-q"], Duration::from_secs(600));
    }
    let pngs: Vec<PathBuf> = walk(out_dir).into_iter().filter(|p| is_png(p)).collect();
    pool(&pngs, 6, |p| shrink_png(p));
    Ok(())
}

/// Game pieces a map spawns while the game runs (the powerup spawner, the sewer beast) and the particle systems the
/// app plays, exported once from the game's main package into the cache's `assets` folder.
fn prepare_assets(game: &Path, on_step: &dyn Fn(&str), effects: &[String]) -> Result<Assets, String> {
    let pak = game.join("pak01_dir.vpk");
    let meta = std::fs::metadata(&pak).map_err(|e| format!("{}: {e}", pak.display()))?;
    let dir = game::cache_dir().join("assets");
    let ok = Regex::new(r"(?i)^particles/[a-z0-9_./-]+\.vpcf$").unwrap();
    let mut roots: Vec<String> = EFFECT_ROOTS.iter().map(|s| s.to_string()).chain(effects.iter().filter(|e| ok.is_match(e)).cloned()).collect();
    roots.sort();
    roots.dedup();
    let hash: String = Sha1::digest(roots.join(",").as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let tag = format!("{}-{}|3|{}", meta.len(), mtime_ms(&meta).round() as i64, &hash[..8]);
    let marker = dir.join("ready.txt");
    if !std::fs::read_to_string(&marker).is_ok_and(|t| t == tag) {
        on_step("Preparing the game's effects");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let models = ASSET_MODELS.iter().map(|m| format!("{m}.vmdl_c")).collect::<Vec<_>>().join(",");
        let _ = s2v::run(&["-i", &s(&pak), "-f", &models, "-o", &s(&dir), "--gltf_export_format", "glb", "--gltf_export_materials", "--gltf_textures_adapt", "--game", &s(game), "-q"], Duration::from_secs(300));
        // particle systems and their textures natively; their models and sprite sheets still go through Source 2 Viewer
        let native = if crate::mapnative::forced_s2v() { Err("Source 2 Viewer forced".to_string()) } else { crate::mapnative::effects(game, &dir, &roots) };
        match native {
            Ok(left) => {
                if !left.sheets.is_empty() {
                    let list = left.sheets.iter().map(|t| format!("{t}_c")).collect::<Vec<_>>().join(",");
                    let _ = s2v::run(&["-i", &s(&pak), "-f", &list, "-o", &s(&dir), "-d", "-q"], Duration::from_secs(300));
                }
                if !left.models.is_empty() {
                    let list = left.models.iter().map(|m| format!("{m}_c")).collect::<Vec<_>>().join(",");
                    let _ = s2v::run(&["-i", &s(&pak), "-f", &list, "-o", &s(&dir), "--gltf_export_format", "glb", "--gltf_export_materials", "--gltf_textures_adapt", "--game", &s(game), "-q"], Duration::from_secs(300));
                }
            }
            Err(e) => {
                if !crate::mapnative::forced_s2v() {
                    eprintln!("effects not read natively, using Source 2 Viewer: {e}");
                }
                prepare_effects(&pak, game, &dir, &roots);
            }
        }
        std::fs::write(&marker, &tag).map_err(|e| e.to_string())?;
    }
    Ok(Assets { base: rel(&dir.join("models/npc/sewer_beast/sewer.glb")), effects: rel(&dir) + "/" })
}

/// Decompiles particle systems with everything they use: child systems (followed until none is left), their
/// textures (PNG) and models (.glb). Each .vpcf is kept as JSON next to its path, read with the KV3 reader.
fn prepare_effects(pak: &Path, game: &Path, dir: &Path, roots: &[String]) {
    let (vpcf, vtex, vmdl) = (Regex::new(r"(?i)\.vpcf$").unwrap(), Regex::new(r"(?i)\.vtex$").unwrap(), Regex::new(r"(?i)\.vmdl$").unwrap());
    let mut done = std::collections::HashSet::new();
    let (mut textures, mut models): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    let mut queue: Vec<String> = roots.to_vec();
    loop {
        let mut batch: Vec<String> = Vec::new();
        for r in queue.drain(..) {
            if !done.contains(&r) && !batch.contains(&r) {
                batch.push(r);
            }
        }
        if batch.is_empty() {
            break;
        }
        for r in &batch {
            done.insert(r.clone());
        }
        let list = batch.iter().map(|r| format!("{r}_c")).collect::<Vec<_>>().join(",");
        let _ = s2v::run(&["-i", &s(pak), "-f", &list, "-o", &s(dir), "-d", "-q"], Duration::from_secs(300));
        for r in &batch {
            let src = dir.join(r);
            if !src.exists() {
                continue;
            }
            let def = match std::fs::read(&src).map_err(|e| e.to_string()).and_then(|b| kv3::parse(&String::from_utf8_lossy(&b)).map_err(|e| e.to_string())) {
                Ok(d) => d,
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
            let mut out = src.clone().into_os_string();
            out.push(".json");
            let _ = std::fs::write(PathBuf::from(out), def.to_json().to_string());
            let _ = std::fs::remove_file(&src);
        }
    }
    if !textures.is_empty() {
        let list = textures.iter().map(|t| format!("{t}_c")).collect::<Vec<_>>().join(",");
        let _ = s2v::run(&["-i", &s(pak), "-f", &list, "-o", &s(dir), "-d", "-q"], Duration::from_secs(300));
    }
    if !models.is_empty() {
        let list = models.iter().map(|m| format!("{m}_c")).collect::<Vec<_>>().join(",");
        let _ = s2v::run(&["-i", &s(pak), "-f", &list, "-o", &s(dir), "--gltf_export_format", "glb", "--gltf_export_materials", "--gltf_textures_adapt", "--game", &s(game), "-q"], Duration::from_secs(300));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_truncates_like_1_2_7() {
        assert_eq!(half(1.0), 0x3c00);
        assert_eq!(half(-2.0), 0xc000);
        assert_eq!(half(0.0), 0);
        assert_eq!(half(1e-8), 0); // subnormal halves become zero
        assert_eq!(half(-1e-8), 0x8000);
        assert_eq!(half(1e6), 0x7bff); // past the largest half
        assert_eq!(half(65504.0), 0x7bff);
        // truncated, not rounded: 1 + 2^-11 + a bit would round up to 0x3c01
        assert_eq!(half(1.0 + 1.5 * 2f32.powi(-11)), 0x3c00);
    }

    #[test]
    fn entities_parse() {
        let text = "====0====\r\nclassname env_sky\r\nskyname \"resource_name:materials/skybox/sky.vmat\"\r\nbrightnessscale 40\r\ntint_color [203 215 226]\r\n====1====\nclassname light_spot\ndirectlight 2\norigin [1.5, -2, 3]\nbrightness 25\n====2====\nclassname env_combined_light_probe_volume\ncubemaptexture x\nhandshake 7\nlight_probe_size_x 120\nlight_probe_size_y 126\nlight_probe_size_z 69\nedge_fade_dists 1 2 3\n====3====\nclassname info_particle_system\neffect_name particles/a.vpcf\n====4====\nclassname light_omni\ndirectlight 1\n";
        let e = entities_from_text(text);
        assert_eq!(e["sky"]["material"], "materials/skybox/sky.vmat");
        assert_eq!(e["sky"]["brightness"], 40);
        assert_eq!(e["sky"]["tint"], json!([203, 215, 226]));
        assert_eq!(e["lights"].as_array().unwrap().len(), 1);
        assert_eq!(e["lights"][0]["origin"], json!([1.5, -2, 3]));
        assert_eq!(e["lights"][0]["shadowIndex"], -1);
        assert_eq!(e["lights"][0]["range"], 0);
        assert_eq!(e["probeVolumes"][0]["size"], json!([120, 126, 69]));
        assert_eq!(e["probeVolumes"][0]["atlas"], json!([null, null, null]));
        assert_eq!(e["probeVolumes"][0]["fade"], json!([1, 2, 3]));
        assert_eq!(e["reflections"][0]["index"], 0);
        assert_eq!(e["reflections"][0]["handshake"], 7);
        assert_eq!(e["things"][0]["effect"], "particles/a.vpcf");
    }

    #[test]
    fn cache_paths_stay_inside() {
        assert!(cache_path("maps/hero_testing/hero_testing.glb").is_some());
        assert!(cache_path("maps/../maps/x.bin").is_some());
        assert!(cache_path("../secret.json").is_none());
        assert!(cache_path("maps/x.exe").is_none());
        assert!(cache_path("C:/Windows/win.ini").is_none());
    }

    #[test]
    fn area_resize_averages() {
        let src: Vec<f32> = (0..4 * 4).flat_map(|i| [i as f32, 0., 0., 1.]).collect();
        let out = resize_area(&src, 4, 4, 2, 2);
        assert_eq!(out.len(), 16);
        assert!((out[0] - 2.5).abs() < 1e-5); // mean of 0, 1, 4, 5
    }
}
