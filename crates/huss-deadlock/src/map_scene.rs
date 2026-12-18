//! A Deadlock map for the 2.0 renderer: the decoded .glb (maps.rs prepare_map, 1.2.7's cache layout) turned into a
//! `huss_core::scene::Scene` (geometry at the heroes' scale, game materials, textures capped by the map detail and
//! BC-compressed), plus the map's own baked light as a `huss_core::baked::Baked` (1.2.7 env.js loadDeadlock +
//! bakedlight.js loadBakedLight / loadReflections / loadSky, decoded here instead of in the page).

use crate::maps::{self, PreparedMap};
use crate::surfaces;
use glam::{Mat3, Mat4, Quat, Vec3, Vec4};
use huss_core::baked::{Baked, BakedFormat, BakedTex, Moon, PointLight, ProbeVolume, Reflection};
use huss_core::model::Alpha;
use huss_core::scene::{Glow, Scene, SceneMaterial, SceneMesh, SceneSubmesh, SceneTexture, Shading, TexFormat, TexLevel};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Scene units per map file metre (glbhero.js DEADLOCK_SCALE).
pub const DEADLOCK_SCALE: f32 = 75.0;
const MAX_VOLUMES: usize = 16;
const IRRADIANCE_SCALE: f32 = std::f32::consts::PI;
const MOON_SCALE: f32 = 1.75;
const LIVE_LIGHT_SCALE: f32 = 12.0;
const BOUNDS_EXTEND: f32 = 0.1;

/// texmem.js MAP_DETAIL: (colour texture cap, other texture cap, lightmap cap).
pub fn detail_caps(detail: &str) -> (u32, u32, u32) {
    match detail {
        "full" => (4096, 4096, 8192),
        "light" => (512, 256, 2048),
        _ => (1024, 512, 4096),
    }
}

/// The converter's own version: bump it when build_scene / build_baked change what they make, so the scenes kept in
/// the maps' cache folders are made again.
pub const CONVERTER_VERSION: u32 = 2;

/// Loads a Deadlock map ("hero_testing", "new_player_basics"): its scene and, where the map has lightmaps, its baked
/// light. `near` is the shot's spot in game units (x, y): the reflections and live lamps around it are picked.
pub fn load(name: &str, near: Option<[f32; 2]>, bc: bool, detail: &str, progress: &dyn Fn(&str)) -> Result<(Scene, Option<Baked>), String> {
    let (bytes, baked) = load_packed(name, near, bc, detail, progress)?;
    Ok((huss_core::scene::unpack_scene(&bytes)?, baked))
}

/// [`load`] with the scene as packed bytes (huss_core::scene::pack_scene), kept in the map's cache folder
/// (`huss2/`) so the next load only reads them: made again when the map's cache or the converter changes.
pub fn load_packed(name: &str, near: Option<[f32; 2]>, bc: bool, detail: &str, progress: &dyn Fn(&str)) -> Result<(Vec<u8>, Option<Baked>), String> {
    let prepared = maps::prepare_map(name, progress)?;
    let kept = Kept::of(&prepared);
    let file = format!("scene-{detail}-{}.husc", if bc { "bc" } else { "rgba" });
    let bytes = match kept.as_ref().and_then(|k| k.read(&file)) {
        Some(b) => b,
        None => {
            progress(&format!("Building the {} map", prepared.label));
            let scene = build_scene(&prepared, bc, detail, progress)?;
            let b = huss_core::scene::pack_scene(&scene);
            drop(scene);
            if let Some(k) = &kept {
                k.write(&file, &b);
            }
            b
        }
    };
    let baked = if prepared.lightmaps.is_some() {
        progress(&format!("Loading the {} light", prepared.label));
        match baked_for(&prepared, kept.as_ref(), near.unwrap_or([0.0, 0.0]), detail) {
            Ok(b) => Some(b),
            Err(e) => {
                eprintln!("baked light not loaded: {e}");
                None
            }
        }
    } else {
        None
    };
    Ok((bytes, baked))
}

/// Only the baked light (another spot on the same map picks other reflections and lamps).
pub fn load_baked(name: &str, near: Option<[f32; 2]>, detail: &str, progress: &dyn Fn(&str)) -> Result<Option<Baked>, String> {
    let prepared = maps::prepare_map(name, progress)?;
    if prepared.lightmaps.is_none() {
        return Ok(None);
    }
    let kept = Kept::of(&prepared);
    baked_for(&prepared, kept.as_ref(), near.unwrap_or([0.0, 0.0]), detail).map(Some)
}

/// The baked light around a spot; its lightmaps (the slow part, the same for every spot) come from the kept copy.
fn baked_for(p: &PreparedMap, kept: Option<&Kept>, near: [f32; 2], detail: &str) -> Result<Baked, String> {
    let file = format!("lightmaps-{detail}.husb");
    let maps = match kept.and_then(|k| k.read(&file)).and_then(|b| huss_core::baked::unpack_baked(&b).ok()) {
        Some(m) => m,
        None => {
            let m = lightmaps(p, detail)?;
            if let Some(k) = kept {
                k.write(&file, &huss_core::baked::pack_baked(&m));
            }
            m
        }
    };
    build_baked(p, maps, near)
}

/// The folder of a map's converted scenes and light (`<map>/huss2/`) and what they were made from: the map cache's
/// own tags (ready, light, entities, env, textures; the shared assets), the formats and the converter.
struct Kept {
    dir: PathBuf,
    tag: String,
}

impl Kept {
    fn of(p: &PreparedMap) -> Option<Kept> {
        let map_dir = path_of(&p.glb).ok()?.parent()?.to_path_buf();
        let mut tag = format!("converter {CONVERTER_VERSION} scene {} baked {}\n", huss_core::scene::VERSION, huss_core::baked::VERSION);
        let glb = std::fs::metadata(path_of(&p.glb).ok()?).ok()?;
        let modified = glb.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        tag += &format!("glb {} {modified}\n", glb.len());
        for f in ["ready.txt", "light.txt", "entities.txt", "env.txt", "textures.txt"] {
            let t = std::fs::read_to_string(map_dir.join(f)).unwrap_or_default();
            tag += &format!("{f} {}\n", t.trim());
        }
        let assets = std::fs::read_to_string(crate::game::cache_dir().join("assets").join("ready.txt")).unwrap_or_default();
        tag += &format!("assets {}\n", assets.trim());
        let k = Kept { dir: map_dir.join("huss2"), tag };
        // anything made from another cache or by another converter goes
        if std::fs::read_to_string(k.dir.join("tag.txt")).ok().as_deref() != Some(k.tag.as_str()) && k.dir.exists() {
            let _ = std::fs::remove_dir_all(&k.dir);
        }
        Some(k)
    }

    fn read(&self, file: &str) -> Option<Vec<u8>> {
        if std::fs::read_to_string(self.dir.join("tag.txt")).ok()? != self.tag {
            return None;
        }
        std::fs::read(self.dir.join(file)).ok()
    }

    fn write(&self, file: &str, bytes: &[u8]) {
        let tmp = self.dir.join(format!("{file}.tmp"));
        let ok = std::fs::create_dir_all(&self.dir).is_ok()
            && std::fs::write(self.dir.join("tag.txt"), &self.tag).is_ok()
            && std::fs::write(&tmp, bytes).is_ok()
            && std::fs::rename(&tmp, self.dir.join(file)).is_ok();
        if !ok {
            let _ = std::fs::remove_file(&tmp);
            eprintln!("could not keep {file} in {}", self.dir.display());
        }
    }
}

/// A folder of the cache by its relative path (prepareMap's folders end in /).
fn cache_dir_of(rel: &str) -> Option<PathBuf> {
    (!rel.is_empty() && !rel.split(['/', '\\']).any(|c| c == "..")).then(|| crate::game::cache_dir().join(rel.trim_end_matches('/')))
}

fn path_of(rel: &str) -> Result<PathBuf, String> {
    maps::cache_path(rel).ok_or_else(|| format!("{rel} is not in the Deadlock cache"))
}

// ------------------------------------------------------------------ glb

struct Bin<'a> {
    json: &'a Value,
    bin: &'a [u8],
}

fn n_comps(t: &str) -> usize {
    match t {
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        _ => 1,
    }
}

impl Bin<'_> {
    /// (count, components, component type, normalized, start, stride)
    fn layout(&self, index: usize) -> Result<(usize, usize, u64, bool, usize, usize), String> {
        let a = &self.json["accessors"][index];
        let ct = a["componentType"].as_u64().ok_or("accessor without a component type")?;
        let count = a["count"].as_u64().unwrap_or(0) as usize;
        let n = n_comps(a["type"].as_str().unwrap_or("SCALAR"));
        let view = &self.json["bufferViews"][a["bufferView"].as_u64().ok_or("sparse accessors are not read")? as usize];
        let size = match ct {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            _ => 4,
        };
        let stride = view["byteStride"].as_u64().map(|s| s as usize).filter(|&s| s > 0).unwrap_or(n * size);
        let start = view["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        if count > 0 && start + (count - 1) * stride + n * size > self.bin.len() {
            return Err("an accessor reaches past the .glb's data".into());
        }
        Ok((count, n, ct, a["normalized"].as_bool().unwrap_or(false), start, stride))
    }

    /// Element `i`'s component `c` as f32 (normalised integers to 0..1 / -1..1 when `norm`).
    #[inline]
    fn get(&self, l: &(usize, usize, u64, bool, usize, usize), i: usize, c: usize) -> f32 {
        let (_, _, ct, normalized, start, stride) = *l;
        let b = self.bin;
        match ct {
            5126 => {
                let o = start + i * stride + c * 4;
                f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
            }
            5121 => {
                let v = b[start + i * stride + c] as f32;
                if normalized { v / 255.0 } else { v }
            }
            5120 => {
                let v = b[start + i * stride + c] as i8 as f32;
                if normalized { (v / 127.0).max(-1.0) } else { v }
            }
            5123 => {
                let o = start + i * stride + c * 2;
                let v = u16::from_le_bytes([b[o], b[o + 1]]) as f32;
                if normalized { v / 65535.0 } else { v }
            }
            5122 => {
                let o = start + i * stride + c * 2;
                let v = i16::from_le_bytes([b[o], b[o + 1]]) as f32;
                if normalized { (v / 32767.0).max(-1.0) } else { v }
            }
            _ => {
                let o = start + i * stride + c * 4;
                u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as f32
            }
        }
    }

    fn index(&self, l: &(usize, usize, u64, bool, usize, usize), i: usize) -> u32 {
        let (_, _, ct, _, start, stride) = *l;
        let b = self.bin;
        let o = start + i * stride;
        match ct {
            5121 => b[o] as u32,
            5123 => u16::from_le_bytes([b[o], b[o + 1]]) as u32,
            _ => u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]),
        }
    }
}

fn node_local(n: &Value) -> Mat4 {
    if let Some(m) = n["matrix"].as_array() {
        let a: Vec<f32> = m.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect();
        if a.len() == 16 {
            return Mat4::from_cols_slice(&a);
        }
    }
    let v = |k: &str, d: &[f32]| -> Vec<f32> { n[k].as_array().map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect()).unwrap_or_else(|| d.to_vec()) };
    let t = v("translation", &[0.0, 0.0, 0.0]);
    let r = v("rotation", &[0.0, 0.0, 0.0, 1.0]);
    let s = v("scale", &[1.0, 1.0, 1.0]);
    Mat4::from_scale_rotation_translation(Vec3::new(s[0], s[1], s[2]), Quat::from_xyzw(r[0], r[1], r[2], r[3]).normalize(), Vec3::new(t[0], t[1], t[2]))
}

/// The teleporters' doors stand open in the game: each leaf (teleporter_box unnamed_2 / unnamed_3, 49 units wide)
/// swings 90 degrees inward on its outer hinge (env.js loadDeadlock).
fn door_swing(name: &str, parent: Option<&str>, re: &Regex) -> Option<Mat4> {
    let m = re.captures(name)?;
    if parent.is_some_and(|p| re.is_match(p)) {
        return None;
    }
    const U: f32 = 0.0254;
    let side = if &m[1] == "2" { 1.0 } else { -1.0 };
    let hinge = Vec3::new(side * 49.0 * U, 0.0, 61.0 * U);
    Some(Mat4::from_translation(hinge) * Mat4::from_rotation_y(-side * std::f32::consts::FRAC_PI_2) * Mat4::from_translation(-hinge))
}

// ------------------------------------------------------------------ materials and textures

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn f(v: &Value, d: f32) -> f32 {
    v.as_f64().map(|x| x as f32).unwrap_or(d)
}

fn arr(v: &Value, d: &[f32]) -> Vec<f32> {
    v.as_array().map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect()).unwrap_or_else(|| d.to_vec())
}

/// Which pictures the scene needs, and how they are used (colour, or data like roughness).
#[derive(Default)]
struct Images {
    /// (file, colour for the layered surfaces' own textures / None for the glb's) -> scene texture index
    map: HashMap<(PathBuf, Option<bool>), u32>,
    /// scene texture -> (file, is colour)
    list: Vec<(PathBuf, bool)>,
}

impl Images {
    /// A picture of the glb (its colour use wins when it is used both ways, like three.js's shared texture).
    fn add(&mut self, j: &Value, dir: &Path, texture: &Value, colour: bool) -> Option<u32> {
        let ti = texture["index"].as_u64()? as usize;
        let img = j["textures"][ti]["source"].as_u64()? as usize;
        let file = dir.join(j["images"][img]["uri"].as_str()?);
        if let Some(&k) = self.map.get(&(file.clone(), None)) {
            if colour {
                self.list[k as usize].1 = true;
            }
            return Some(k);
        }
        let k = self.list.len() as u32;
        self.list.push((file.clone(), colour));
        self.map.insert((file, None), k);
        Some(k)
    }
    /// A picture by file, kept apart per use (gamesurfaces.js caches colour and data copies separately).
    fn file(&mut self, file: PathBuf, colour: bool) -> Option<u32> {
        if !file.exists() {
            return None;
        }
        if let Some(&k) = self.map.get(&(file.clone(), Some(colour))) {
            return Some(k);
        }
        let k = self.list.len() as u32;
        self.list.push((file.clone(), colour));
        self.map.insert((file, Some(colour)), k);
        Some(k)
    }
}

/// The scene material of a glb material (bakedlight.js gameMaterial / veilMaterial / glowOf, gamesurfaces.js layer 1).
#[allow(clippy::too_many_arguments)]
fn material(j: &Value, dir: &Path, mi: usize, vertex_colors: bool, images: &mut Images, mat_dir: Option<&Path>, index: usize, pending: &mut Vec<surfaces::PendingCorrect>) -> SceneMaterial {
    let m = &j["materials"][mi];
    let vm = &m["extras"]["vmat"];
    let shader = vm["ShaderName"].as_str().unwrap_or("");
    let pbr = &m["pbrMetallicRoughness"];
    let alpha = match m["alphaMode"].as_str() {
        Some("BLEND") => Alpha::Blend,
        Some("MASK") => Alpha::Cutout,
        _ => Alpha::Opaque,
    };
    let veil = Regex::new(r"(?i)cosmic_veil|refract").unwrap().is_match(shader);
    let layered = surfaces::is_layered(shader);
    let texture = images.add(j, dir, &pbr["baseColorTexture"], true);
    let mut color = arr(&pbr["baseColorFactor"], &[1.0, 1.0, 1.0, 1.0]);
    // Valve's layered world surfaces drawn in full where the map's material textures are there (with baked light)
    let surface = match mat_dir {
        Some(md) if layered => {
            let mut tex = |r: &str, colour: bool| images.file(md.join(Regex::new(r"(?i)\.vtex$").unwrap().replace(r, ".png").as_ref()), colour);
            surfaces::surface(vm, [color[0], color[1], color[2]], index, &mut tex, pending)
        }
        _ => None,
    };
    if layered {
        // Valve's layered world surfaces: 1.2.7 blends the layers in the shader (gamesurfaces.js); here layer 1 with
        // its tint (MatrixColorTint3 modes 0 and 2) stands for the surface
        let t = arr(&vm["VectorParams"]["g_vColorTint1"], &[1.0, 1.0, 1.0]);
        let k = if vm["IntParams"]["g_nTextureColorTintMode1"].as_i64() == Some(2) { 2.0 } else { 1.0 };
        color = vec![srgb_to_linear(t[0]) * k, srgb_to_linear(t[1]) * k, srgb_to_linear(t[2]) * k, 1.0];
    }
    let orm = images.add(j, dir, &pbr["metallicRoughnessTexture"], false);
    let glow = (|| {
        let et = &m["emissiveTexture"];
        if !et.is_object() || !vm.is_object() {
            return None;
        }
        let (fp, ip) = (&vm["FloatParams"], &vm["IntParams"]);
        let on = f(&ip["F_SELF_ILLUM"], 0.0) != 0.0 || f(&fp["g_flSelfIllumScale1"], 0.0) != 0.0 || f(&fp["g_flSelfIllumScale"], 0.0) != 0.0;
        if !on {
            return None;
        }
        let scale = fp["g_flSelfIllumScale1"].as_f64().or(fp["g_flSelfIllumScale"].as_f64()).unwrap_or(1.0) as f32;
        let albedo = fp["g_flSelfIllumAlbedoFactor1"].as_f64().or(fp["g_flSelfIllumAlbedoFactor"].as_f64()).unwrap_or(1.0) as f32;
        let vp = &vm["VectorParams"];
        let t = if vp["g_vSelfIllumTint1"].is_array() { arr(&vp["g_vSelfIllumTint1"], &[1.0; 3]) } else { arr(&vp["g_vSelfIllumTint"], &[1.0; 3]) };
        // three.js's emissive is black unless the glTF gives a factor
        let e = arr(&m["emissiveFactor"], &[0.0, 0.0, 0.0]);
        if !(scale > 0.0) {
            return None;
        }
        Some(Glow { texture: images.add(j, dir, et, false), tint: [t[0] * e[0], t[1] * e[1], t[2] * e[2]], scale, albedo })
    })();
    SceneMaterial {
        name: m["name"].as_str().unwrap_or("").to_string(),
        texture,
        alpha,
        cutoff: f(&m["alphaCutoff"], 0.5),
        double_sided: m["doubleSided"].as_bool().unwrap_or(false),
        ground: false,
        shading: if veil { Shading::Veil } else { Shading::Game },
        color: [color[0], color[1], color[2], color.get(3).copied().unwrap_or(1.0)],
        vertex_colors: vertex_colors && !layered,
        roughness: f(&pbr["roughnessFactor"], 1.0),
        metalness: f(&pbr["metallicFactor"], 1.0),
        orm: orm.filter(|_| texture.is_some()),
        glow,
        surface,
    }
}

/// Halves an RGBA8 picture (box filter; odd edges repeat).
fn half_rgba(src: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        for x in 0..nw {
            for c in 0..4 {
                let mut s = 0u32;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let sx = (x * 2 + dx).min(w - 1);
                    let sy = (y * 2 + dy).min(h - 1);
                    s += src[((sy * w + sx) * 4 + c) as usize] as u32;
                }
                out[((y * nw + x) * 4 + c) as usize] = ((s + 2) / 4) as u8;
            }
        }
    }
    (out, nw, nh)
}

/// A map picture: capped to the detail, sized to whole 4x4 blocks, BC1/BC3 with every mip when `bc`.
fn scene_texture(file: &Path, cap: u32, bc: bool) -> Result<(SceneTexture, [f32; 3]), String> {
    let img = image::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut img = img.to_rgba8();
    let (w, h) = img.dimensions();
    let big = w.max(h);
    let k = if big > cap { cap as f32 / big as f32 } else { 1.0 };
    let (mut nw, mut nh) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
    if bc {
        nw = nw.div_ceil(4) * 4;
        nh = nh.div_ceil(4) * 4;
    }
    if (nw, nh) != (w, h) {
        img = image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Triangle);
    }
    let rgba = img.into_raw();
    let avg = surfaces::average_linear(&rgba, nw, nh);
    let has_alpha = rgba.chunks_exact(4).any(|p| p[3] < 250);
    if !bc {
        return Ok((SceneTexture { format: TexFormat::Rgba8, has_alpha, levels: vec![TexLevel { width: nw, height: nh, data: rgba }] }, avg));
    }
    let mut levels = Vec::new();
    let (mut cur, mut cw, mut ch) = (rgba, nw, nh);
    loop {
        levels.push(TexLevel { width: cw, height: ch, data: crate::bc::encode(&cur, cw, ch, has_alpha) });
        if cw == 1 && ch == 1 {
            break;
        }
        let (n, a, b) = half_rgba(&cur, cw, ch);
        cur = n;
        cw = a;
        ch = b;
    }
    Ok((SceneTexture { format: if has_alpha { TexFormat::Bc3 } else { TexFormat::Bc1 }, has_alpha, levels }, avg))
}

/// Runs `job` over `items` on a few threads, keeping the order of the results.
fn parallel<T: Sync, R: Send>(items: &[T], job: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out: Vec<std::sync::Mutex<Option<R>>> = items.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= items.len() {
                    break;
                }
                let r = job(&items[i]);
                *out[i].lock().unwrap() = Some(r);
            });
        }
    });
    out.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect()
}

// ------------------------------------------------------------------ the scene

fn build_scene(p: &PreparedMap, bc: bool, detail: &str, progress: &dyn Fn(&str)) -> Result<Scene, String> {
    let glb_path = path_of(&p.glb)?;
    let dir = glb_path.parent().unwrap().to_path_buf();
    let buf = std::fs::read(&glb_path).map_err(|e| format!("{}: {e}", glb_path.display()))?;
    if buf.len() < 20 || &buf[0..4] != b"glTF" {
        return Err("The map is not a .glb file".into());
    }
    // chunks: JSON then BIN, read in place (the file is ~200 MB)
    let mut o = 12usize;
    let (mut json, mut bin) = (None, (0usize, 0usize));
    while o + 8 <= buf.len() {
        let len = u32::from_le_bytes(buf[o..o + 4].try_into().unwrap()) as usize;
        let ty = u32::from_le_bytes(buf[o + 4..o + 8].try_into().unwrap());
        let end = (o + 8 + len).min(buf.len());
        if ty == 0x4e4f_534a {
            json = Some(serde_json::from_slice::<Value>(&buf[o + 8..end]).map_err(|e| format!("The map's JSON is damaged: {e}"))?);
        } else if ty == 0x004e_4942 {
            bin = (o + 8, end);
        }
        o += 8 + len;
    }
    let j = json.ok_or("The map has no JSON")?;
    let g = Bin { json: &j, bin: &buf[bin.0..bin.1] };

    // node world matrices (file metres), with the teleporter doors opened
    let nodes = j["nodes"].as_array().cloned().unwrap_or_default();
    let mut parent = vec![usize::MAX; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        for c in n["children"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
            if let Some(c) = c.as_u64() {
                parent[c as usize] = i;
            }
        }
    }
    let door = Regex::new(r"teleporter_box\.?unnamed_([23])(_\d+)?$").unwrap();
    let mut world: Vec<Option<Mat4>> = vec![None; nodes.len()];
    fn world_of(i: usize, nodes: &[Value], parent: &[usize], door: &Regex, world: &mut Vec<Option<Mat4>>) -> Mat4 {
        if let Some(m) = world[i] {
            return m;
        }
        let n = &nodes[i];
        let mut local = node_local(n);
        let pname = (parent[i] != usize::MAX).then(|| nodes[parent[i]]["name"].as_str().unwrap_or(""));
        if let Some(swing) = door_swing(n["name"].as_str().unwrap_or(""), pname, door) {
            local *= swing;
        }
        let m = if parent[i] == usize::MAX { local } else { world_of(parent[i], nodes, parent, door, world) * local };
        world[i] = Some(m);
        m
    }
    let drop = Regex::new(r"(?i)^(reflectivity_\d+|black_unlit|tools|nodraw)").unwrap();
    let mut images = Images::default();
    // the layered surfaces' own textures (1.2.7 draws them only with the map's baked light)
    let mat_dir = if p.lightmaps.is_some() { cache_dir_of(&p.material_textures).filter(|d| d.is_dir()) } else { None };
    let mut pending: Vec<surfaces::PendingCorrect> = Vec::new();
    let mut mat_of: HashMap<(usize, bool), u32> = HashMap::new();
    let mut materials: Vec<SceneMaterial> = Vec::new();
    let mut meshes: Vec<SceneMesh> = Vec::new();
    let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    let mut dropped = 0usize;
    for ni in 0..nodes.len() {
        let Some(mesh) = nodes[ni]["mesh"].as_u64() else { continue };
        let w = Mat4::from_scale(Vec3::splat(DEADLOCK_SCALE)) * world_of(ni, &nodes, &parent, &door, &mut world);
        let nm = Mat3::from_mat4(w).inverse().transpose();
        let flip = Mat3::from_mat4(w).determinant() < 0.0;
        let prims = j["meshes"][mesh as usize]["primitives"].as_array().cloned().unwrap_or_default();
        // primitives sharing a vertex buffer become one mesh with a submesh each
        let mut groups: Vec<(u64, Vec<&Value>)> = Vec::new();
        for pr in &prims {
            let mi = pr["material"].as_u64().unwrap_or(0) as usize;
            if drop.is_match(j["materials"][mi]["name"].as_str().unwrap_or("")) {
                dropped += 1;
                continue;
            }
            if pr["mode"].as_u64().is_some_and(|m| m != 4) || pr["indices"].is_null() {
                continue;
            }
            let Some(pos) = pr["attributes"]["POSITION"].as_u64() else { continue };
            match groups.iter_mut().find(|g| g.0 == pos) {
                Some(g) => g.1.push(pr),
                None => groups.push((pos, vec![pr])),
            }
        }
        for (pos, group) in groups {
            let attrs = &group[0]["attributes"];
            let pl = g.layout(pos as usize)?;
            let count = pl.0;
            // only the vertices the triangles use
            let mut remap = vec![u32::MAX; count];
            let mut used: Vec<u32> = Vec::new();
            let mut indices: Vec<u32> = Vec::new();
            let mut submeshes = Vec::new();
            let has_color = attrs["COLOR_0"].is_u64();
            for pr in &group {
                let il = g.layout(pr["indices"].as_u64().unwrap() as usize)?;
                let start = indices.len() as u32;
                for t in 0..il.0 / 3 {
                    let mut tri = [0u32; 3];
                    for (k, v) in tri.iter_mut().enumerate() {
                        let src = g.index(&il, t * 3 + k) as usize;
                        if src >= count {
                            return Err("a triangle points past its vertices".into());
                        }
                        if remap[src] == u32::MAX {
                            remap[src] = used.len() as u32;
                            used.push(src as u32);
                        }
                        *v = remap[src];
                    }
                    if flip {
                        tri.swap(1, 2);
                    }
                    indices.extend_from_slice(&tri);
                }
                let mi = pr["material"].as_u64().unwrap_or(0) as usize;
                let key = (mi, has_color);
                let material = *mat_of.entry(key).or_insert_with(|| {
                    let index = materials.len();
                    materials.push(material(&j, &dir, mi, has_color, &mut images, mat_dir.as_deref(), index, &mut pending));
                    index as u32
                });
                submeshes.push(SceneSubmesh { material, start, count: indices.len() as u32 - start });
            }
            if used.is_empty() {
                continue;
            }
            let mut m = SceneMesh { indices, submeshes, ..Default::default() };
            let (mut mlo, mut mhi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
            m.positions = used
                .iter()
                .map(|&i| {
                    let p = w.transform_point3(Vec3::new(g.get(&pl, i as usize, 0), g.get(&pl, i as usize, 1), g.get(&pl, i as usize, 2)));
                    mlo = mlo.min(p);
                    mhi = mhi.max(p);
                    p.to_array()
                })
                .collect();
            m.bounds_min = mlo.to_array();
            m.bounds_max = mhi.to_array();
            lo = lo.min(mlo);
            hi = hi.max(mhi);
            if let Some(a) = attrs["NORMAL"].as_u64() {
                let l = g.layout(a as usize)?;
                m.normals = used.iter().map(|&i| (nm * Vec3::new(g.get(&l, i as usize, 0), g.get(&l, i as usize, 1), g.get(&l, i as usize, 2))).normalize_or_zero().to_array()).collect();
            }
            if let Some(a) = attrs["TEXCOORD_0"].as_u64() {
                let l = g.layout(a as usize)?;
                m.uvs = used.iter().map(|&i| [g.get(&l, i as usize, 0), g.get(&l, i as usize, 1)]).collect();
            }
            if let Some(a) = attrs["COLOR_0"].as_u64() {
                let l = g.layout(a as usize)?;
                let n = l.1;
                m.colors = used
                    .iter()
                    .map(|&i| {
                        let c = |k: usize| if k < n { (g.get(&l, i as usize, k).clamp(0.0, 1.0) * 255.0).round() as u8 } else { 255 };
                        [c(0), c(1), c(2), c(3)]
                    })
                    .collect();
            }
            // the layered surfaces' streams (gamesurfaces.js surfaceAttributes): the second UV set, the blend paint, tangents
            if m.submeshes.iter().any(|sm| materials[sm.material as usize].surface.is_some()) {
                let w3 = Mat3::from_mat4(w);
                let read = |name: &str| attrs[name].as_u64().and_then(|a| g.layout(a as usize).ok());
                m.uv1 = match read("TEXCOORD_1") {
                    Some(l) => used.iter().map(|&i| [g.get(&l, i as usize, 0), g.get(&l, i as usize, 1)]).collect(),
                    None => m.uvs.clone(),
                };
                m.blend = match read("_TEXCOORD_4") {
                    Some(l) => used.iter().map(|&i| std::array::from_fn(|k| if k < l.1 { g.get(&l, i as usize, k) } else { 0.0 })).collect(),
                    None => vec![[0.0; 4]; used.len()],
                };
                m.tangents = match read("TANGENT") {
                    Some(l) => used
                        .iter()
                        .map(|&i| {
                            let t = (w3 * Vec3::new(g.get(&l, i as usize, 0), g.get(&l, i as usize, 1), g.get(&l, i as usize, 2))).normalize_or_zero();
                            [t.x, t.y, t.z, if l.1 > 3 { g.get(&l, i as usize, 3) } else { 1.0 }]
                        })
                        .collect(),
                    None => {
                        let t = (w3 * Vec3::X).normalize_or_zero();
                        vec![[t.x, t.y, t.z, 1.0]; used.len()]
                    }
                };
            }
            // the lightmap coordinates: the last extra channel that stays inside the atlas (bakedlight.js lightmapChannel)
            for name in ["TEXCOORD_3", "TEXCOORD_2", "TEXCOORD_1"] {
                let Some(a) = attrs[name].as_u64() else { continue };
                let l = g.layout(a as usize)?;
                if l.1 != 2 || l.0 == 0 {
                    continue;
                }
                let (mut lo, mut hi, mut spread) = (f32::INFINITY, f32::NEG_INFINITY, 0f32);
                let (u0, v0) = (g.get(&l, 0, 0), g.get(&l, 0, 1));
                for i in 0..l.0 {
                    let (u, v) = (g.get(&l, i, 0), g.get(&l, i, 1));
                    lo = lo.min(u.min(v));
                    hi = hi.max(u.max(v));
                    spread = spread.max((u - u0).abs() + (v - v0).abs());
                }
                if lo >= -0.001 && hi <= 1.001 && spread > 0.0 {
                    m.uvs2 = used.iter().map(|&i| [g.get(&l, i as usize, 0), g.get(&l, i as usize, 1)]).collect();
                    break;
                }
            }
            meshes.push(m);
        }
    }
    drop_unused(&mut meshes);
    if meshes.is_empty() {
        return Err("this map has no geometry this app can show".into());
    }
    // the pickups and the map's own effects (1.2.7 draws them with the map's baked light only)
    let props = match (&p.assets, p.lightmaps.is_some()) {
        (Some(a), true) => match props(p, a, &mut images, &mut materials, &mut pending) {
            Ok(pr) => Some(pr),
            Err(e) => {
                eprintln!("pickups and effects left out: {e}");
                None
            }
        },
        _ => None,
    };
    let (ccap, ocap, _) = detail_caps(detail);
    progress(&format!("Preparing the {} textures ({})", p.label, images.list.len()));
    let files = images.list.clone();
    let made: Vec<(SceneTexture, Option<[f32; 3]>)> = parallel(&files, |(file, colour)| match scene_texture(file, if *colour { ccap } else { ocap }, bc) {
        Ok((t, avg)) => (t, Some(avg)),
        Err(e) => {
            eprintln!("map texture skipped: {e}");
            (SceneTexture { format: TexFormat::Rgba8, has_alpha: false, levels: vec![TexLevel { width: 1, height: 1, data: vec![255; 4] }] }, None)
        }
    });
    let (mut textures, averages): (Vec<SceneTexture>, Vec<Option<[f32; 3]>>) = made.into_iter().unzip();
    surfaces::finish_correct(&pending, &averages, &mut materials);
    let props = props.map(|mut pr| {
        // the pickups' names, drawn here (1.2.7 drew them on a canvas)
        let mut labels = serde_json::Map::new();
        for name in ["Gun", "Movement", "Spirit", "Vitality"] {
            if let Some((w, h, data)) = crate::labels::label(name) {
                labels.insert(name.into(), textures.len().into());
                textures.push(SceneTexture { format: TexFormat::Rgba8, has_alpha: true, levels: vec![TexLevel { width: w, height: h, data }] });
            }
        }
        pr.json["labels"] = Value::Object(labels);
        pr
    });
    if dropped > 0 {
        eprintln!("{}: {dropped} helper surfaces left out", p.name);
    }
    Ok(Scene {
        id: format!("deadlock/{}", p.name),
        name: p.label.clone(),
        game: "deadlock".into(),
        meshes,
        materials,
        textures,
        bounds_min: lo.to_array(),
        bounds_max: hi.to_array(),
        // Env lays the map out by casting rays (env.js loadDeadlock), the scene's own view is a first guess
        view: [(lo.x + hi.x) / 2.0, (lo.z + hi.z) / 2.0, (hi.x - lo.x).max(hi.z - lo.z) / 2.0],
        typical_y: 0.0,
        layer: 0,
        props: props.as_ref().map(|p| p.json.to_string()).unwrap_or_default(),
        prop_meshes: props.map(|p| p.meshes).unwrap_or_default(),
    })
}

// ------------------------------------------------------------------ pickups and effects

/// What the renderer needs for the map's pickups and effects (1.2.7 pickups.js / particles.js effectAssets): see
/// `Scene::props`.
struct Props {
    json: Value,
    meshes: Vec<SceneMesh>,
}

/// A small .glb (an effect's model, the pickups' base) as meshes in its own file axes and metres, with materials.
fn prop_glb(file: &Path, images: &mut Images, materials: &mut Vec<SceneMaterial>, pending: &mut Vec<surfaces::PendingCorrect>, out: &mut Vec<SceneMesh>) -> Result<Vec<u32>, String> {
    let buf = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    if buf.len() < 20 || &buf[0..4] != b"glTF" {
        return Err(format!("{} is not a .glb", file.display()));
    }
    let mut o = 12usize;
    let (mut json, mut bin) = (None, (0usize, 0usize));
    while o + 8 <= buf.len() {
        let len = u32::from_le_bytes(buf[o..o + 4].try_into().unwrap()) as usize;
        let ty = u32::from_le_bytes(buf[o + 4..o + 8].try_into().unwrap());
        let end = (o + 8 + len).min(buf.len());
        if ty == 0x4e4f_534a {
            json = serde_json::from_slice::<Value>(&buf[o + 8..end]).ok();
        } else if ty == 0x004e_4942 {
            bin = (o + 8, end);
        }
        o += 8 + len;
    }
    let j = json.ok_or("a model without JSON")?;
    let g = Bin { json: &j, bin: &buf[bin.0..bin.1] };
    let dir = file.parent().unwrap_or(Path::new("."));
    let nodes = j["nodes"].as_array().cloned().unwrap_or_default();
    let mut parent = vec![usize::MAX; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        for c in n["children"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
            if let Some(c) = c.as_u64() {
                parent[c as usize] = i;
            }
        }
    }
    let world = |mut i: usize| {
        let mut m = Mat4::IDENTITY;
        while i != usize::MAX {
            m = node_local(&nodes[i]) * m;
            i = parent[i];
        }
        m
    };
    let mut made = Vec::new();
    let mut mat_of: HashMap<usize, u32> = HashMap::new();
    for (ni, n) in nodes.iter().enumerate() {
        let Some(mesh) = n["mesh"].as_u64() else { continue };
        // a rigged model stands in its bind pose (its vertices as they are)
        let w = if n["skin"].is_u64() { Mat4::IDENTITY } else { world(ni) };
        let nm = Mat3::from_mat4(w).inverse().transpose();
        for pr in j["meshes"][mesh as usize]["primitives"].as_array().cloned().unwrap_or_default() {
            let (Some(pos), Some(ind)) = (pr["attributes"]["POSITION"].as_u64(), pr["indices"].as_u64()) else { continue };
            let pl = g.layout(pos as usize)?;
            let il = g.layout(ind as usize)?;
            let mi = pr["material"].as_u64().unwrap_or(0) as usize;
            let material = *mat_of.entry(mi).or_insert_with(|| {
                let index = materials.len();
                materials.push(material(&j, dir, mi, false, images, None, index, pending));
                index as u32
            });
            let mut m = SceneMesh::default();
            m.positions = (0..pl.0).map(|i| w.transform_point3(Vec3::new(g.get(&pl, i, 0), g.get(&pl, i, 1), g.get(&pl, i, 2))).to_array()).collect();
            if let Some(a) = pr["attributes"]["NORMAL"].as_u64() {
                let l = g.layout(a as usize)?;
                m.normals = (0..l.0).map(|i| (nm * Vec3::new(g.get(&l, i, 0), g.get(&l, i, 1), g.get(&l, i, 2))).normalize_or_zero().to_array()).collect();
            }
            if let Some(a) = pr["attributes"]["TEXCOORD_0"].as_u64() {
                let l = g.layout(a as usize)?;
                m.uvs = (0..l.0).map(|i| [g.get(&l, i, 0), g.get(&l, i, 1)]).collect();
            }
            m.indices = (0..il.0).map(|i| g.index(&il, i)).filter(|&i| (i as usize) < pl.0).collect();
            m.indices.truncate(m.indices.len() / 3 * 3);
            m.submeshes = vec![SceneSubmesh { material, start: 0, count: m.indices.len() as u32 }];
            let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
            for p in &m.positions {
                lo = lo.min(Vec3::from(*p));
                hi = hi.max(Vec3::from(*p));
            }
            m.bounds_min = lo.to_array();
            m.bounds_max = hi.to_array();
            made.push(out.len() as u32);
            out.push(m);
        }
    }
    Ok(made)
}

/// The effects' definitions and pictures, the models they draw, the pickups' base, the spawners and the map's own
/// effects (info_particle_system), as `Scene::props`.
fn props(p: &PreparedMap, a: &maps::Assets, images: &mut Images, materials: &mut Vec<SceneMaterial>, pending: &mut Vec<surfaces::PendingCorrect>) -> Result<Props, String> {
    let base_dir = cache_dir_of(&a.effects).filter(|d| d.is_dir()).ok_or("the effects are not prepared")?;
    let mut files = Vec::new();
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.push(p);
            }
        }
    }
    walk(&base_dir, &mut files);
    files.sort();
    let rel = |f: &Path| f.strip_prefix(&base_dir).ok().map(|r| r.to_string_lossy().replace('\\', "/"));
    let mut effects = serde_json::Map::new();
    let mut textures = serde_json::Map::new();
    for f in &files {
        let Some(r) = rel(f) else { continue };
        if let Some(stem) = r.strip_suffix(".vpcf.json") {
            if let Ok(def) = std::fs::read(f).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|e| e.to_string())) {
                effects.insert(format!("{stem}.vpcf"), def);
            }
        } else if let (Some(stem), true) = (r.strip_suffix(".png"), r.starts_with("materials/")) {
            if let Some(i) = images.file(f.clone(), true) {
                textures.insert(stem.to_string(), i.into());
            }
        }
    }
    // the models the effects draw (m_ModelList)
    let model_ref = Regex::new(r#""(models/[^"]+\.vmdl)""#).unwrap();
    let mut refs: Vec<String> = effects.values().flat_map(|d| model_ref.captures_iter(&d.to_string()).map(|c| c[1].to_string()).collect::<Vec<_>>()).collect();
    refs.sort();
    refs.dedup();
    let mut meshes = Vec::new();
    let mut models = serde_json::Map::new();
    for r in refs {
        let file = base_dir.join(r.trim_end_matches(".vmdl").to_string() + ".glb");
        if file.exists() {
            match prop_glb(&file, images, materials, pending, &mut meshes) {
                Ok(m) => {
                    models.insert(r, m.into());
                }
                Err(e) => eprintln!("effect model left out: {e}"),
            }
        }
    }
    let base = match path_of(&a.base).and_then(|f| prop_glb(&f, images, materials, pending, &mut meshes)) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("pickup base left out: {e}");
            Vec::new()
        }
    };
    let things = p.entities["things"].as_array().cloned().unwrap_or_default();
    let pick = |cls: &str| -> Vec<Value> {
        things
            .iter()
            .filter(|t| t["cls"] == cls && (cls != "info_particle_system" || t["effect"].as_str().is_some_and(|e| !e.is_empty())))
            .map(|t| serde_json::json!({ "origin": t["origin"], "angles": t["angles"], "effect": t["effect"] }))
            .collect()
    };
    Ok(Props {
        json: serde_json::json!({
            "effects": effects,
            "textures": textures,
            "models": models,
            "base": base,
            "spawners": pick("citadel_item_powerup_spawner"),
            "mapEffects": pick("info_particle_system"),
        }),
        meshes,
    })
}

fn drop_unused(meshes: &mut Vec<SceneMesh>) {
    meshes.retain(|m| !m.indices.is_empty());
}

// ------------------------------------------------------------------ baked light

/// Source's AngleMatrix: yaw about z, pitch about y, roll about x (degrees), then moved to `origin`.
fn angle_matrix(angles: &[f32], origin: &[f32]) -> Mat4 {
    let d = std::f32::consts::PI / 180.0;
    let (p, y, r) = (angles.first().copied().unwrap_or(0.0), angles.get(1).copied().unwrap_or(0.0), angles.get(2).copied().unwrap_or(0.0));
    let mut m = Mat4::from_rotation_z(y * d) * Mat4::from_rotation_y(p * d) * Mat4::from_rotation_x(r * d);
    if origin.len() >= 3 {
        m.w_axis = Vec4::new(origin[0], origin[1], origin[2], 1.0);
    }
    m
}

fn v3(v: &Value) -> Vec3 {
    let a = arr(v, &[0.0, 0.0, 0.0]);
    Vec3::new(a.first().copied().unwrap_or(0.0), a.get(1).copied().unwrap_or(0.0), a.get(2).copied().unwrap_or(0.0))
}

fn box_size(v: &Value) -> f32 {
    let s = v3(&v["maxs"]) - v3(&v["mins"]);
    s.x * s.y * s.z
}

/// A probe volume's sampling data (bakedlight.js probeVolume).
fn probe_volume(v: &Value, width: f32, height: f32, depth: f32) -> ProbeVolume {
    let mins = v3(&v["mins"]);
    let size = v3(&v["maxs"]) - mins;
    let fade = arr(&v["fade"], &[0.0, 0.0, 0.0]);
    let inv = |i: usize| if fade.get(i).copied().unwrap_or(0.0) > 0.0 { size[i] / fade[i] } else { 1e9 };
    let transform = angle_matrix(&arr(&v["angles"], &[0.0; 3]), &arr(&v["origin"], &[0.0; 3]));
    let to_local = Mat4::from_scale(Vec3::ONE / size) * Mat4::from_translation(-mins) * transform.inverse();
    let atlas_size = v3(&v["size"]);
    let atlas_offset = v3(&v["atlas"]);
    let dims = Vec3::new(width, height, depth / 6.0);
    let dd = Vec3::new(1.0, 1.0, 1.0 / 6.0);
    let border_min = Vec3::splat(0.5) * dd / atlas_size;
    let border_max = (atlas_size - 0.5) * dd / atlas_size;
    let level = f(&v["level"], 0.0);
    ProbeVolume {
        to_local: to_local.to_cols_array(),
        scale: (atlas_size / dims).extend(0.0).to_array(),
        offset: (atlas_offset / dims).extend(level).to_array(),
        border_min: border_min.extend(0.0).to_array(),
        border_max: border_max.extend(0.0).to_array(),
        inv_edge: [inv(0), inv(1), inv(2), 0.0],
        extend: [BOUNDS_EXTEND / size.x, BOUNDS_EXTEND / size.y, BOUNDS_EXTEND / size.z, 0.0],
    }
}

fn light_color(l: &Value) -> Vec3 {
    let c = arr(&l["color"], &[255.0, 255.0, 255.0]);
    let ch = |i: usize| srgb_to_linear(c.get(i).copied().unwrap_or(255.0) / 255.0);
    Vec3::new(ch(0), ch(1), ch(2)) * 2f32.powf(f(&l["brightness"], 0.0))
}

/// The map's sky light: the biggest light_barn drawn live with a baked shadow (bakedlight.js skyLight).
fn sky_light(lights: &[Value]) -> Option<Moon> {
    let l = lights
        .iter()
        .filter(|l| l["cls"] == "light_barn" && l["directlight"].as_i64() == Some(3))
        .max_by(|a, b| f(&a["range"], 0.0).total_cmp(&f(&b["range"], 0.0)))?;
    let d = std::f32::consts::PI / 180.0;
    let a = arr(&l["angles"], &[0.0; 3]);
    let (pitch, yaw) = (a.first().copied().unwrap_or(0.0) * d, a.get(1).copied().unwrap_or(0.0) * d);
    let forward = Vec3::new(pitch.cos() * yaw.cos(), pitch.cos() * yaw.sin(), -pitch.sin());
    let mut channel = [0.0; 4];
    let si = l["shadowIndex"].as_i64().unwrap_or(-1);
    if (0..4).contains(&si) {
        channel[si as usize] = 1.0;
    }
    Some(Moon { to_light: (-forward).to_array(), color: (light_color(l) * MOON_SCALE).to_array(), channel })
}

fn half_to_f32(h: u16) -> f32 {
    let s = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = ((h >> 10) & 31) as i32;
    let m = (h & 1023) as f32;
    if e == 0 {
        s * 2f32.powi(-14) * (m / 1024.0)
    } else if e == 31 {
        0.0
    } else {
        s * 2f32.powi(e - 15) * (1.0 + m / 1024.0)
    }
}

/// RGBA half panorama with its box-filtered mips (for rough reflections).
fn half_mips(data: Vec<u8>, w: u32, h: u32) -> BakedTex {
    let mut out = data.clone();
    let mut cur: Vec<f32> = data.chunks_exact(2).map(|b| half_to_f32(u16::from_le_bytes([b[0], b[1]]))).collect();
    let (mut cw, mut ch) = (w, h);
    let mut levels = 1;
    while cw > 1 || ch > 1 {
        let (nw, nh) = ((cw / 2).max(1), (ch / 2).max(1));
        let mut next = vec![0f32; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut s = 0.0;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(cw - 1);
                        let sy = (y * 2 + dy).min(ch - 1);
                        s += cur[((sy * cw + sx) * 4 + c) as usize];
                    }
                    next[((y * nw + x) * 4 + c) as usize] = s / 4.0;
                }
            }
        }
        for v in &next {
            out.extend_from_slice(&maps::half(*v).to_le_bytes());
        }
        cur = next;
        cw = nw;
        ch = nh;
        levels += 1;
    }
    BakedTex { width: w, height: h, depth: 1, levels, format: BakedFormat::Rgba16F, data: out }
}

/// Shared-exponent RGB (GL_RGB9_E5 / Rgb9e5Ufloat).
pub fn rgb9e5(r: f32, g: f32, b: f32) -> u32 {
    const MAX: f32 = 65408.0;
    let (r, g, b) = (r.clamp(0.0, MAX), g.clamp(0.0, MAX), b.clamp(0.0, MAX));
    let m = r.max(g).max(b);
    if m <= 0.0 {
        return 0;
    }
    let mut e = (m.log2().floor() as i32).max(-16) + 1 + 15;
    let mut denom = 2f32.powi(e - 15 - 9);
    if (m / denom + 0.5).floor() as i32 == 512 {
        e += 1;
        denom *= 2.0;
    }
    let q = |c: f32| ((c / denom + 0.5).floor() as u32).min(511);
    q(r) | (q(g) << 9) | (q(b) << 18) | ((e.clamp(0, 31) as u32) << 27)
}

/// A big picture shrunk by a whole factor while it is read (box filter), as RGBA f32.
struct Shrink {
    w: u32,
    h: u32,
    k: u32,
    acc: Vec<f32>,
}

impl Shrink {
    fn new(w: u32, h: u32, cap: u32) -> Shrink {
        let mut k = 1;
        while w.max(h) / k > cap {
            k *= 2;
        }
        let (nw, nh) = ((w / k).max(1), (h / k).max(1));
        Shrink { w: nw, h: nh, k, acc: vec![0.0; (nw * nh * 4) as usize] }
    }
    #[inline]
    fn add(&mut self, x: u32, y: u32, px: [f32; 4]) {
        let (ox, oy) = ((x / self.k).min(self.w - 1), (y / self.k).min(self.h - 1));
        let i = ((oy * self.w + ox) * 4) as usize;
        for c in 0..4 {
            self.acc[i + c] += px[c];
        }
    }
    fn finish(mut self) -> (u32, u32, Vec<f32>) {
        let n = (self.k * self.k) as f32;
        for v in &mut self.acc {
            *v /= n;
        }
        (self.w, self.h, self.acc)
    }
}

fn read_exr_shrunk(file: &Path, cap: u32) -> Result<(u32, u32, Vec<f32>), String> {
    use exr::prelude::*;
    let img = read_first_rgba_layer_from_file(
        file,
        move |res: Vec2<usize>, _| Shrink::new(res.0 as u32, res.1 as u32, cap),
        |s: &mut Shrink, p: Vec2<usize>, (r, g, b, a): (f32, f32, f32, f32)| s.add(p.0 as u32, p.1 as u32, [r, g, b, a]),
    )
    .map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(img.layer_data.channel_data.pixels.finish())
}

/// A PNG shrunk while it is read row by row, as RGBA8.
fn read_png_shrunk(file: &Path, cap: u32) -> Result<(u32, u32, Vec<u8>), String> {
    let f = std::fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut dec = png::Decoder::new_with_limits(std::io::BufReader::new(f), png::Limits { bytes: usize::MAX });
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = dec.read_info().map_err(|e| format!("{}: {e}", file.display()))?;
    let (w, h) = (r.info().width, r.info().height);
    if r.info().interlaced {
        // rare: read whole
        let img = image::open(file).map_err(|e| e.to_string())?.to_rgba8();
        let mut s = Shrink::new(w, h, cap);
        for (x, y, p) in img.enumerate_pixels() {
            s.add(x, y, [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32]);
        }
        let (a, b, d) = s.finish();
        return Ok((a, b, d.iter().map(|v| v.round() as u8).collect()));
    }
    let (ct, _) = r.output_color_type();
    let n = ct.samples();
    let mut s = Shrink::new(w, h, cap);
    let mut y = 0u32;
    while let Some(row) = r.next_row().map_err(|e| format!("{}: {e}", file.display()))? {
        let d = row.data();
        for x in 0..w {
            let p = &d[(x as usize) * n..(x as usize + 1) * n];
            let px = match n {
                1 => [p[0], p[0], p[0], 255],
                2 => [p[0], p[0], p[0], p[1]],
                3 => [p[0], p[1], p[2], 255],
                _ => [p[0], p[1], p[2], p[3]],
            };
            s.add(x, y, [px[0] as f32, px[1] as f32, px[2] as f32, px[3] as f32]);
        }
        y += 1;
    }
    let (a, b, d) = s.finish();
    Ok((a, b, d.iter().map(|v| v.round().clamp(0.0, 255.0) as u8).collect()))
}

/// The map's lightmaps at a detail (the same for every spot).
fn lightmaps(p: &PreparedMap, detail: &str) -> Result<Baked, String> {
    let lm = p.lightmaps.as_ref().ok_or("no lightmaps")?;
    let (_, _, cap) = detail_caps(detail);
    let mut k = Baked { gain: IRRADIANCE_SCALE, scale: DEADLOCK_SCALE, sky_scale: [1.0; 3], ..Default::default() };
    // lightmaps (rows top-down like the PNGs, so no flip)
    let (w, h, dc) = read_exr_shrunk(&path_of(&lm.dc)?, cap)?;
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for px in dc.chunks_exact(4) {
        data.extend_from_slice(&rgb9e5(px[0], px[1], px[2]).to_le_bytes());
    }
    k.dc = Some(BakedTex { width: w, height: h, depth: 1, levels: 1, format: BakedFormat::Rgb9e5, data });
    k.flip_dc = false;
    let png8 = |rel: &str| -> Result<BakedTex, String> {
        let (w, h, data) = read_png_shrunk(&path_of(rel)?, cap)?;
        Ok(BakedTex { width: w, height: h, depth: 1, levels: 1, format: BakedFormat::Rgba8, data })
    };
    k.lum = Some(png8(&lm.lum)?);
    k.shadows = match &lm.shadows {
        Some(s) => png8(s).map_err(|e| eprintln!("lightmap shadows not loaded: {e}")).ok(),
        None => None,
    };
    Ok(k)
}

/// The baked light around a spot: the lightmaps (from [`lightmaps`]), the probe grid, the sky light, the live lamps
/// and the reflection near it, the sky.
fn build_baked(p: &PreparedMap, mut k: Baked, near: [f32; 2]) -> Result<Baked, String> {
    let lm = p.lightmaps.as_ref().ok_or("no lightmaps")?;
    k.near = near;
    // the probe grid and its shadows
    let entities = &p.entities;
    let probe_volumes = entities["probeVolumes"].as_array().cloned().unwrap_or_default();
    let size = &lm.probe_size;
    let (pw, ph, pd) = (size["width"].as_u64().unwrap_or(0) as u32, size["height"].as_u64().unwrap_or(0) as u32, size["depth"].as_u64().unwrap_or(0) as u32);
    if let (Some(rel), true) = (&lm.probes, pw > 0 && !probe_volumes.is_empty()) {
        let data = maps::file(rel)?;
        if data.len() == (pw * ph * pd * 8) as usize {
            k.probes = Some(BakedTex { width: pw, height: ph, depth: pd, levels: 1, format: BakedFormat::Rgba16F, data });
            let mut vols = probe_volumes.clone();
            vols.sort_by(|a, b| f(&b["level"], 0.0).total_cmp(&f(&a["level"], 0.0)).then(box_size(a).total_cmp(&box_size(b))));
            k.volumes = vols.iter().take(MAX_VOLUMES).map(|v| probe_volume(v, pw as f32, ph as f32, pd as f32)).collect();
            if let Some(rel) = &lm.probe_shadows {
                if let Ok(data) = maps::file(rel) {
                    if data.len() == (pw * ph * (pd / 6) * 4) as usize {
                        k.probe_shadows = Some(BakedTex { width: pw, height: ph, depth: pd / 6, levels: 1, format: BakedFormat::Rgba8, data });
                    }
                }
            }
        }
    }
    let lights = entities["lights"].as_array().cloned().unwrap_or_default();
    k.moon = sky_light(&lights);
    // the map's own live lamps near the shot (not in the lightmaps)
    let omni = Regex::new(r"^light_omni").unwrap();
    k.lights = lights
        .iter()
        .filter(|l| {
            let cls = l["cls"].as_str().unwrap_or("");
            let o = arr(&l["origin"], &[0.0; 3]);
            (omni.is_match(cls) || (cls == "light_barn" && f(&l["range"], 0.0) < 2000.0)) && (o[0] - near[0]).hypot(o[1] - near[1]) < 2500.0
        })
        .map(|l| {
            let r = f(&l["range"], 0.0);
            PointLight { pos: v3(&l["origin"]).to_array(), range: if r > 0.0 { r } else { 256.0 }, color: (light_color(l) * LIVE_LIGHT_SCALE).to_array() }
        })
        .collect();
    // reflections: the cubemap of the volume around the shot
    let env = &p.env;
    let reflections = entities["reflections"].as_array().cloned().unwrap_or_default();
    let cubes = env["cubemaps"].as_array().cloned().unwrap_or_default();
    if !reflections.is_empty() && !cubes.is_empty() {
        let spot = Vec3::new(near[0], near[1], 64.0);
        let mut pick: Option<(&Value, Mat4, bool, f32, f32)> = None;
        let mut cands: Vec<(&Value, Mat4, bool, f32, f32)> = reflections
            .iter()
            .map(|r| {
                let to_local = angle_matrix(&arr(&r["angles"], &[0.0; 3]), &arr(&r["origin"], &[0.0; 3])).inverse();
                let l = to_local.transform_point3(spot);
                let (mn, mx) = (v3(&r["mins"]), v3(&r["maxs"]));
                let ok = l.cmpge(mn).all() && l.cmple(mx).all();
                (r, to_local, ok, box_size(r), spot.distance(v3(&r["origin"])))
            })
            .collect();
        let mut inside: Vec<_> = cands.iter().filter(|c| c.2).cloned().collect();
        inside.sort_by(|a, b| f(&b.0["level"], 0.0).total_cmp(&f(&a.0["level"], 0.0)).then(a.3.total_cmp(&b.3)));
        if let Some(c) = inside.first() {
            pick = Some(c.clone());
        } else {
            cands.sort_by(|a, b| a.4.total_cmp(&b.4));
            pick = pick.or(cands.first().cloned());
        }
        if let Some((r, to_local, ..)) = pick {
            let index = r["index"].as_i64().unwrap_or(-1);
            if let Some(c) = cubes.iter().find(|c| c["index"].as_i64() == Some(index)) {
                let (cw, chh) = (c["width"].as_u64().unwrap_or(0) as u32, c["height"].as_u64().unwrap_or(0) as u32);
                if let Ok(data) = maps::file(c["file"].as_str().unwrap_or("")) {
                    if data.len() == (cw * chh * 8) as usize && cw > 0 {
                        // its irradiance as a linear function of the normal (L0 and L1 of its luminance)
                        let (mut wsum, mut sx, mut sy, mut sz, mut mean) = (0f64, 0f64, 0f64, 0f64, 0f64);
                        let px = |i: usize| half_to_f32(u16::from_le_bytes([data[i * 2], data[i * 2 + 1]])) as f64;
                        for y in (0..chh).step_by(4) {
                            let v = (y as f64 + 0.5) / chh as f64;
                            let solid = ((0.5 - v) * std::f64::consts::PI).cos();
                            for x in (0..cw).step_by(4) {
                                let i = ((y * cw + x) * 4) as usize;
                                let l = 0.2126 * px(i) + 0.7152 * px(i + 1) + 0.0722 * px(i + 2);
                                let u = (x as f64 + 0.5) / cw as f64;
                                let (a, e) = ((0.25 - u) * 2.0 * std::f64::consts::PI, (0.5 - v) * std::f64::consts::PI);
                                let d = [e.cos() * a.cos(), e.cos() * a.sin(), e.sin()];
                                wsum += solid;
                                mean += l * solid;
                                sx += l * d[0] * solid;
                                sy += l * d[1] * solid;
                                sz += l * d[2] * solid;
                            }
                        }
                        let tau = 2.0 * std::f64::consts::PI;
                        k.reflection = Some(Reflection {
                            to_local: to_local.to_cols_array(),
                            to_world: to_local.inverse().to_cols_array(),
                            box_min: v3(&r["mins"]).to_array(),
                            box_max: v3(&r["maxs"]).to_array(),
                            sh: [(tau * sx / wsum) as f32, (tau * sy / wsum) as f32, (tau * sz / wsum) as f32, (std::f64::consts::PI * mean / wsum) as f32],
                            last_mip: (cw.max(chh) as f32).log2() - 2.0,
                        });
                        k.env = Some(half_mips(data, cw, chh));
                    }
                }
            }
        }
    }
    // the map's sky
    let sky = &env["sky"];
    if let Some(file) = sky["file"].as_str() {
        let (sw, sh) = (sky["width"].as_u64().unwrap_or(0) as u32, sky["height"].as_u64().unwrap_or(0) as u32);
        if let Ok(data) = maps::file(file) {
            if data.len() == (sw * sh * 8) as usize && sw > 0 {
                k.sky = Some(BakedTex { width: sw, height: sh, depth: 1, levels: 1, format: BakedFormat::Rgba16F, data });
                let t = arr(&sky["tint"], &[255.0, 255.0, 255.0]);
                let b = f(&sky["brightness"], 1.0);
                k.sky_scale = [0, 1, 2].map(|i| srgb_to_linear(t.get(i).copied().unwrap_or(255.0) / 255.0) * b);
            }
        }
    }
    Ok(k)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb9e5_decode(v: u32) -> [f32; 3] {
        let e = (v >> 27) as i32 - 15 - 9;
        let s = 2f32.powi(e);
        [(v & 511) as f32 * s, ((v >> 9) & 511) as f32 * s, ((v >> 18) & 511) as f32 * s]
    }

    #[test]
    fn rgb9e5_round_trips() {
        for c in [[1.0, 0.5, 0.25], [0.001, 0.002, 0.0], [300.0, 2.0, 0.0], [0.0, 0.0, 0.0]] {
            let d = rgb9e5_decode(rgb9e5(c[0], c[1], c[2]));
            let m = c[0].max(c[1]).max(c[2]);
            for i in 0..3 {
                assert!((d[i] - c[i]).abs() <= m / 256.0 + 1e-6, "{c:?} -> {d:?}");
            }
        }
    }

    #[test]
    fn angle_matrix_is_source_order() {
        // yaw 90: game +x turns to +y
        let m = angle_matrix(&[0.0, 90.0, 0.0], &[10.0, 0.0, 0.0]);
        let p = m.transform_point3(Vec3::X);
        assert!((p - Vec3::new(10.0, 1.0, 0.0)).length() < 1e-5, "{p}");
        // pitch 90 points forward (x) down
        let d = angle_matrix(&[90.0, 0.0, 0.0], &[]).transform_vector3(Vec3::X);
        assert!((d - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5, "{d}");
    }

    #[test]
    fn shrink_averages() {
        let mut s = Shrink::new(4, 4, 2);
        for y in 0..4 {
            for x in 0..4 {
                s.add(x, y, [x as f32, y as f32, 0.0, 1.0]);
            }
        }
        let (w, h, d) = s.finish();
        assert_eq!((w, h), (2, 2));
        assert_eq!(&d[0..4], &[0.5, 0.5, 0.0, 1.0]);
    }
}
