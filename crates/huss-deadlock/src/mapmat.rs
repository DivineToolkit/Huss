//! A map's materials as glTF materials and PNG textures, the way Source 2 Viewer's glTF exporter writes them with
//! texture adapting on (GltfModelExporter.Material.cs, ValveResourceFormat, MIT): base colour, normal, an ORM
//! texture packed from occlusion / roughness / metalness, and the self-illumination mask as emissive.
//!
//! Which channel of which texture holds what comes from the compiled shaders in VRF. The shaders Deadlock's maps
//! use are written out here (checked against Source 2 Viewer's output for the maps in maps.rs); others take VRF's
//! generic fallback (each texture parameter as its own "Texture..." input).
//!
//! The PNGs are written already shrunk to at most 1024 px wide (maps.rs shrink_png does the same to
//! Source 2 Viewer's files).

use crate::bkv3::KV;
use crate::vdecode::{self, Image};
use crate::vpkfs::Loader;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

type Ch = &'static [u8];
const R: Ch = &[0];
const G: Ch = &[1];
const B: Ch = &[2];
const A: Ch = &[3];
const RG: Ch = &[0, 1];
const RGB: Ch = &[0, 1, 2];
const RGBA: Ch = &[0, 1, 2, 3];

#[derive(Clone, Copy, PartialEq, Debug)]
struct Instr {
    kind: &'static str,
    valve: Ch,
    gltf: Ch,
    aniso: bool,
}

const MAPPINGS: &[(&str, &[(Ch, &str)])] = &[
    ("BaseColor", &[(RGB, "TextureColor"), (A, "TextureTranslucency")]),
    ("Normal", &[(RGB, "TextureNormal")]),
    ("MetallicRoughness", &[(G, "TextureRoughness"), (B, "TextureMetalness")]),
    ("SpecularFactor", &[(A, "TextureSpecularMask")]),
    ("Occlusion", &[(R, "TextureAmbientOcclusion")]),
    ("Emissive", &[(RGB, "TextureSelfIllumMask")]),
];

/// VRF's LayeredTextureNameComparer: names match ignoring trailing digits (TextureColor1 == TextureColor).
fn same_name(a: &str, b: &str) -> bool {
    a.trim_end_matches(|c: char| c.is_ascii_digit()) == b.trim_end_matches(|c: char| c.is_ascii_digit())
}

pub struct Vmat {
    pub name: String,
    pub shader: String,
    ints: Vec<(String, i64)>,
    floats: Vec<(String, f64)>,
    vectors: Vec<(String, [f64; 4])>,
    textures: Vec<(String, String)>,
    int_attrs: Vec<(String, i64)>,
    /// The vertex inputs (D3D semantic name and index) the shader reads as lightmap coordinates (INSG block).
    pub lightmap_inputs: Vec<(String, i64)>,
}

impl Vmat {
    fn int(&self, k: &str) -> i64 {
        self.ints.iter().rev().find(|(n, _)| n == k).map(|x| x.1).unwrap_or(0)
    }
    fn float(&self, k: &str) -> Option<f64> {
        self.floats.iter().rev().find(|(n, _)| n == k).map(|x| x.1)
    }
    fn vector(&self, k: &str) -> Option<[f64; 4]> {
        self.vectors.iter().rev().find(|(n, _)| n == k).map(|x| x.1)
    }
    fn has_texture(&self, k: &str) -> bool {
        self.textures.iter().any(|(n, _)| n == k)
    }
    fn shader_stem(&self) -> &str {
        self.shader.strip_suffix(".vfx").unwrap_or(&self.shader)
    }

    pub fn parse(kv: &KV) -> Vmat {
        let list = |k: &str, vk: &str| -> Vec<(String, KV)> { kv.at(k).arr().iter().map(|e| (e.at("m_name").str().to_string(), e.at(vk).clone())).collect() };
        Vmat {
            name: kv.at("m_materialName").str().to_string(),
            shader: kv.at("m_shaderName").str().to_string(),
            ints: list("m_intParams", "m_nValue").into_iter().map(|(k, v)| (k, v.int())).collect(),
            floats: list("m_floatParams", "m_flValue").into_iter().map(|(k, v)| (k, v.f64().unwrap_or(0.0))).collect(),
            vectors: list("m_vectorParams", "m_value").into_iter().map(|(k, v)| (k, [0, 1, 2, 3].map(|i| v.idx(i).f64().unwrap_or(0.0)))).collect(),
            textures: list("m_textureParams", "m_pValue").into_iter().map(|(k, v)| (k, v.str().to_string())).collect(),
            int_attrs: list("m_intAttributes", "m_nValue").into_iter().map(|(k, v)| (k, v.int())).collect(),
            lightmap_inputs: Vec::new(),
        }
    }

    /// Tool materials (nodraw, clips, triggers) are left out of map exports (VRF SkipToolsMaterials).
    pub fn is_tools(&self) -> bool {
        self.int_attrs.iter().any(|(k, _)| k == "tools.toolsmaterial")
    }

    /// VRF's BasicShaderDataProvider.GetBlendState: (blending on, alpha to coverage).
    fn blend(&self) -> (bool, bool) {
        let s = self.shader_stem();
        if s == "csgo_decalmodulate" {
            return (true, false);
        }
        let mode = if s.ends_with("static_overlay") || s == "csgo_unlitgeneric" { self.int("F_BLEND_MODE") } else { 0 };
        match mode {
            2 => (false, true),
            m if m > 0 => (true, false),
            _ => {
                const TRANSLUCENT: [&str; 6] = ["vr_glass", "vr_glass_markable", "vr_energy_field", "csgo_glass", "csgo_effects", "citadel_overlay"];
                if (s == "vr_energy_field" && self.int("F_TRANSLUCENT") == 3)
                    || self.int("F_TRANSLUCENT") == 1
                    || self.int("F_ADDITIVE_BLEND") == 1
                    || (TRANSLUCENT.contains(&s) && self.int("F_OPAQUE_CUBEMAP_REFRACTION") != 1)
                    || self.int_attrs.iter().any(|(k, _)| k == "mapbuilder.water")
                {
                    (true, false)
                } else {
                    (false, self.int("F_ALPHA_TEST") > 0)
                }
            }
        }
    }

    fn translucent(&self) -> bool {
        let s = self.shader_stem();
        self.blend().0 || self.int_attrs.iter().any(|(k, v)| k == "translucent" && *v == 1) || s == "cosmic_veil"
    }

    pub fn overlay(&self) -> bool {
        let s = self.shader_stem();
        let depth_bias = self.int("F_DEPTHBIAS") == 1 || self.int("F_DEPTH_BIAS") == 1;
        self.int_attrs.iter().any(|(k, v)| k == "overlay" && *v == 1) || self.int("F_OVERLAY") == 1 || s.ends_with("static_overlay") || s == "citadel_overlay" || depth_bias
    }

    /// What each channel of a texture parameter holds (the compiled shaders' input tables, written out).
    fn inputs(&self, key: &str) -> Vec<(Ch, String)> {
        let s = self.shader_stem();
        let v: Option<Vec<(Ch, &str)>> = match s {
            "pbr" => {
                let alpha_is_opacity = self.int("F_ALPHA_TEST") > 0 || self.int("F_TRANSLUCENT") > 0;
                Some(match key {
                    "g_tColor" => vec![(RGB, "TextureColor"), (A, if alpha_is_opacity { "TextureTranslucency" } else { "TextureMetalness" })],
                    "g_tNormalRoughness" => vec![(RGB, "TextureNormal"), (A, "TextureRoughness")],
                    "g_tAmbientOcclusion" => vec![(R, "TextureAmbientOcclusion")],
                    "g_tMetalness" => vec![(R, "TextureMetalness")],
                    "g_tSelfIllumMask" => vec![(R, "TextureSelfIllumMask")],
                    _ => vec![],
                })
            }
            "citadel_overlay" => Some(match key {
                "g_tColor" => vec![(RGB, "TextureColor"), (A, "TextureTranslucency")],
                "g_tNormalRoughness" => vec![(RGB, "TextureNormal"), (A, "TextureRoughness")],
                _ => vec![],
            }),
            "environment_blend" | "environment_layer" => Some(match key {
                "g_tColor1" => vec![(RGB, "TextureColor1")],
                "g_tNormalRoughness1" => vec![(RGB, "TextureNormal1"), (A, "TextureRoughness1")],
                "g_tPacked1" => vec![(G, "TextureMetalness1")],
                _ => vec![],
            }),
            "environment_parallax_layered" => Some(match key {
                "g_tColor" => vec![(RGB, "TextureColor")],
                "g_tNormalRoughness" => vec![(RGB, "TextureNormal"), (A, "TextureRoughness")],
                _ => vec![],
            }),
            "environment_simple" => Some(match key {
                "g_tColor" => vec![(RGB, "TextureColor")],
                _ => vec![],
            }),
            "black_unlit" | "cosmic_veil" => Some(vec![]),
            _ => None,
        };
        match v {
            Some(v) => v.into_iter().map(|(c, n)| (c, n.to_string())).collect(),
            None => vec![(RGBA, key.replacen("g_t", "Texture", 1))],
        }
    }
}

fn remap(inputs: &[(Ch, String)]) -> Vec<Instr> {
    let mut out = Vec::new();
    for (kind, gin) in MAPPINGS {
        if inputs.len() == gin.len() && inputs.iter().zip(gin.iter()).all(|(a, b)| a.0 == b.0 && same_name(&a.1, b.1)) {
            out.push(if *kind == "Normal" { Instr { kind, valve: RGB, gltf: RGB, aniso: false } } else { Instr { kind, valve: RGBA, gltf: RGBA, aniso: false } });
            break;
        }
        for g in gin.iter() {
            for r in inputs {
                if same_name(&r.1, g.1) {
                    out.push(Instr { kind, valve: r.0, gltf: g.0, aniso: false });
                }
            }
        }
    }
    for r in inputs {
        if same_name(&r.1, "TextureMetalnessMask") {
            out.push(Instr { kind: "MetallicRoughness", valve: r.0, gltf: B, aniso: false });
        }
    }
    out
}

enum Job {
    /// One texture's channels as a PNG.
    Single { vtex: String, channels: Ch },
    /// The ORM texture: (texture, instructions).
    Orm(Vec<(String, Vec<Instr>)>),
}

/// A material made for a draw call: its glTF index, whether it is an overlay (pushed out along the normals) and
/// whether its vertex colour is data rather than colour.
#[derive(Clone, Copy)]
pub struct MatRef {
    pub index: usize,
    pub overlay: bool,
    pub color_is_data: bool,
}

pub struct Materials<'a> {
    loader: &'a Loader,
    out: PathBuf,
    by_key: HashMap<(String, [u32; 4]), Option<MatRef>>,
    vmats: Mutex<HashMap<String, Option<std::sync::Arc<Vmat>>>>,
    materials: Vec<Value>,
    textures: HashMap<String, usize>,
    images: Vec<(String, Job)>,
}

fn file_name(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}
fn stem(p: &str) -> &str {
    let f = file_name(p);
    f.rsplit_once('.').map(|x| x.0).unwrap_or(f)
}
fn png_name(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((s, _)) => format!("{s}.png"),
        None => format!("{name}.png"),
    }
}
pub fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Writes a PNG of some channels, shrunk like maps.rs shrink_png (lanczos to 1024 wide) when wider.
pub(crate) fn write_shrunk(file: &Path, img: &Image, ch: &[u8]) -> Result<(), String> {
    if img.width <= 1024 {
        return vdecode::write_channels(file, img, ch);
    }
    let (w, h) = (img.width as u32, img.height as u32);
    let nh = ((h as u64 * 1024 + w as u64 / 2) / w as u64).max(1) as u32;
    let filter = image::imageops::FilterType::Lanczos3;
    let dynimg: image::DynamicImage = if ch.len() == 1 {
        image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, img.px.iter().map(|p| p[ch[0] as usize]).collect()).unwrap())
    } else if ch == [0, 1] || ch == [0, 1, 2] {
        image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, img.px.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()).unwrap())
    } else {
        let px: Vec<u8> = if ch == [0, 1, 2, 3] {
            img.px.iter().flat_map(|p| *p).collect()
        } else {
            img.px
                .iter()
                .flat_map(|p| {
                    let mut o = [0u8, 0, 0, 255];
                    for (j, &c) in ch.iter().enumerate() {
                        o[j] = p[c as usize];
                    }
                    o
                })
                .collect()
        };
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(w, h, px).unwrap())
    };
    let small = dynimg.resize_exact(1024, nh, filter);
    let f = std::fs::File::create(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let enc = image::codecs::png::PngEncoder::new_with_quality(std::io::BufWriter::new(f), image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Sub);
    small.write_with_encoder(enc).map_err(|e| format!("{}: {e}", file.display()))
}

impl<'a> Materials<'a> {
    pub fn new(loader: &'a Loader, out: &Path) -> Materials<'a> {
        Materials { loader, out: out.to_path_buf(), by_key: HashMap::new(), vmats: Mutex::new(HashMap::new()), materials: Vec::new(), textures: HashMap::new(), images: Vec::new() }
    }

    /// The parsed material at a game path (cached), None when missing or unreadable.
    pub fn vmat(&self, path: &str) -> Option<std::sync::Arc<Vmat>> {
        if let Some(v) = self.vmats.lock().unwrap().get(path) {
            return v.clone();
        }
        let v = self.loader.read_compiled(path).and_then(|b| crate::resource::Resource::parse(b).ok()).and_then(|r| {
            let mut vm = Vmat::parse(&r.kv("DATA").ok()?);
            if let Ok(insg) = r.kv("INSG") {
                vm.lightmap_inputs = insg
                    .at("m_elems")
                    .arr()
                    .iter()
                    .filter(|e| matches!(e.at("m_pName").str(), "vLightmapUV" | "vLightmapUVW"))
                    .map(|e| (e.at("m_pD3DSemanticName").str().to_uppercase(), e.at("m_nD3DSemanticIndex").int()))
                    .collect();
            }
            Some(std::sync::Arc::new(vm))
        });
        self.vmats.lock().unwrap().insert(path.to_string(), v.clone());
        v
    }

    pub fn is_tools(&self, path: &str) -> bool {
        self.vmat(path).is_some_and(|v| v.is_tools())
    }

    fn texture(&mut self, name: &str, job: Job) -> usize {
        if let Some(&t) = self.textures.get(name) {
            return t;
        }
        self.images.push((name.to_string(), job));
        let t = self.images.len() - 1;
        self.textures.insert(name.to_string(), t);
        t
    }

    /// The glTF material for a material path with the model and draw call tint (gamma space, with alpha).
    pub fn material(&mut self, path: &str, tint: [f32; 4]) -> Option<MatRef> {
        let key = (path.to_string(), tint.map(f32::to_bits));
        if let Some(m) = self.by_key.get(&key) {
            return *m;
        }
        let got = self.vmat(path).map(|vm| self.build(path, &vm, tint));
        self.by_key.insert(key, got);
        got
    }

    fn build(&mut self, path: &str, vm: &Vmat, tint: [f32; 4]) -> MatRef {
        let (_, a2c) = vm.blend();
        let alpha = if vm.translucent() {
            "BLEND"
        } else if a2c {
            "MASK"
        } else {
            "OPAQUE"
        };
        let mut m = json!({ "name": stem(path) });
        if alpha != "OPAQUE" {
            m["alphaMode"] = json!(alpha);
        }
        if alpha == "MASK" {
            if let Some(c) = vm.float("g_flAlphaTestReference").or_else(|| vm.float("g_flAlphaTestReference1")) {
                m["alphaCutoff"] = json!(c);
            }
        }
        if vm.int("F_RENDER_BACKFACES") > 0 {
            m["doubleSided"] = json!(true);
        }
        let mut base = [srgb_to_linear(tint[0] as f64), srgb_to_linear(tint[1] as f64), srgb_to_linear(tint[2] as f64), tint[3] as f64];
        if let Some(t) = vm.float("g_flModelTintAmount") {
            for c in base.iter_mut() {
                *c = 1.0 + (*c - 1.0) * t;
            }
        }
        if let Some(v) = vm.vector("g_vColorTint") {
            for k in 0..3 {
                base[k] *= srgb_to_linear(v[k]);
            }
            base[3] = 1.0;
        }
        let base = base.map(|c| c.clamp(0.0, 1.0));
        let metal = vm.float("g_flMetalness").map(|x| x.clamp(0.0, 1.0)).unwrap_or(0.0);
        let mut pbr = json!({ "baseColorFactor": base, "metallicFactor": metal, "roughnessFactor": 1.0 });

        let emissive_tint =
            vm.vector("g_vSelfIllumTint").or_else(|| vm.vector("g_vSelfIllumTint1")).map(|v| [0, 1, 2].map(|k| srgb_to_linear(v[k]).clamp(0.0, 1.0))).unwrap_or([1.0; 3]);
        let illum_scale = vm.float("g_flSelfIllumScale").or_else(|| vm.float("g_flSelfIllumScale1")).unwrap_or(1.0);
        let self_illum = vm.int("F_SELF_ILLUM") != 0 && illum_scale > 0.0;

        let aniso = vm.int("F_ANISOTROPIC_GLOSS") == 1 && vm.has_texture("g_tAnisoGloss");
        let mut by_path: Vec<(String, Vec<Instr>)> = Vec::new();
        for (key, tpath) in &vm.textures {
            let inputs = vm.inputs(key);
            let mut ins = remap(&inputs);
            if aniso {
                ins.retain(|i| !(i.kind == "MetallicRoughness" && i.gltf == G));
                if key == "g_tAnisoGloss" {
                    ins.push(Instr { kind: "MetallicRoughness", valve: RG, gltf: G, aniso: true });
                }
            }
            if !self_illum {
                ins.retain(|i| i.kind != "Emissive");
            }
            if ins.is_empty() {
                continue;
            }
            if let Some(e) = by_path.iter_mut().find(|(p, _)| p == tpath) {
                e.1 = ins;
            } else {
                by_path.push((tpath.clone(), ins));
            }
        }
        let orm_red_ao = by_path.iter().flat_map(|(_, i)| i.iter()).any(|i| i.kind == "MetallicRoughness");
        let mut orm: Vec<(String, Vec<Instr>)> = Vec::new();
        for (p, ins) in by_path.iter_mut() {
            let o: Vec<Instr> = ins.iter().copied().filter(|i| i.kind == "Occlusion" || i.kind == "MetallicRoughness").collect();
            if !o.is_empty() {
                ins.retain(|i| !(i.kind == "Occlusion" || i.kind == "MetallicRoughness"));
                orm.push((p.clone(), o));
            }
        }
        for (p, ins) in &by_path {
            let Some(main) = ins.first() else { continue };
            let mut ch = main.valve;
            if main.valve == RGBA && main.gltf == RGB && (main.kind != "BaseColor" || alpha == "OPAQUE") {
                ch = RGB;
            }
            let t = self.texture(file_name(p), Job::Single { vtex: p.clone(), channels: ch });
            match main.kind {
                "BaseColor" => pbr["baseColorTexture"] = json!({ "index": t }),
                "Normal" => m["normalTexture"] = json!({ "index": t }),
                "Occlusion" => m["occlusionTexture"] = json!({ "index": t }),
                "Emissive" => {
                    m["emissiveTexture"] = json!({ "index": t });
                    m["emissiveFactor"] = json!(emissive_tint);
                }
                _ => {}
            }
        }
        if !orm.is_empty() {
            let mut paths: Vec<&str> = orm.iter().map(|(p, _)| p.as_str()).collect();
            paths.sort();
            let joined: Vec<u8> = paths.join("|").encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
            let hash = xxhash_rust::xxh32::xxh32(&joined, 0);
            let name = format!("{}_orm_{hash}.png", stem(paths[0]));
            let t = self.texture(&name, Job::Orm(orm));
            pbr["metallicFactor"] = json!(1.0);
            pbr["metallicRoughnessTexture"] = json!({ "index": t });
            if orm_red_ao {
                m["occlusionTexture"] = json!({ "index": t });
            }
        }
        m["pbrMetallicRoughness"] = pbr;
        let obj = |v: Vec<(String, Value)>| Value::Object(v.into_iter().collect());
        // single floats, written the shortest way like Source 2 Viewer's JSON
        let num = |v: f64| {
            let f = v as f32;
            if f.fract() == 0.0 && f.abs() < 1e15 {
                json!(f as i64)
            } else {
                json!(format!("{f}").parse::<f64>().unwrap_or(v))
            }
        };
        m["extras"] = json!({ "vmat": {
            "Name": vm.name,
            "ShaderName": vm.shader,
            "IntParams": obj(vm.ints.iter().map(|(k, v)| (k.clone(), json!(v))).collect()),
            "FloatParams": obj(vm.floats.iter().map(|(k, v)| (k.clone(), num(*v))).collect()),
            "VectorParams": obj(vm.vectors.iter().map(|(k, v)| (k.clone(), json!(v.map(num)))).collect()),
            "TextureParams": obj(vm.textures.iter().map(|(k, v)| (k.clone(), json!(v))).collect()),
        }});
        self.materials.push(m);
        MatRef { index: self.materials.len() - 1, overlay: vm.overlay(), color_is_data: vm.shader == "csgo_foliage.vfx" }
    }

    /// Writes the PNGs (in parallel) and returns the materials, textures and images arrays.
    pub fn finish(self) -> Result<(Vec<Value>, Vec<Value>, Vec<Value>), String> {
        let mut wanted: Vec<String> = Vec::new();
        for (_, job) in &self.images {
            match job {
                Job::Single { vtex, .. } => wanted.push(vtex.clone()),
                Job::Orm(list) => wanted.extend(list.iter().map(|(p, _)| p.clone())),
            }
        }
        wanted.sort();
        wanted.dedup();
        let loader = self.loader;
        let decoded: HashMap<String, Option<Image>> = vdecode::parallel(&wanted, |p| {
            loader.read_compiled(p).and_then(|b| crate::vtexf::Tex::open(b).and_then(|t| t.image()).map_err(|e| eprintln!("texture {p}: {e}")).ok()).map(Image::from)
        });
        let out = &self.out;
        let results: Vec<Result<(), String>> = vdecode::parallel_vec(&self.images, |(name, job)| {
            let file = out.join(png_name(name));
            match job {
                Job::Single { vtex, channels } => match decoded.get(vtex).and_then(|x| x.as_ref()) {
                    Some(img) => write_shrunk(&file, img, channels),
                    None => vdecode::write_placeholder(&file),
                },
                Job::Orm(list) => {
                    let mut packer = vdecode::Packer::new([255, 255, 0, 255]);
                    for (p, ins) in list {
                        let Some(img) = decoded.get(p).and_then(|x| x.as_ref()) else {
                            continue;
                        };
                        for i in ins {
                            if i.aniso {
                                let avg = img.map(|p| {
                                    let mut q = p;
                                    q[0] = ((p[0] as u16 + p[1] as u16 + 1) / 2) as u8;
                                    q
                                });
                                packer.collect(&avg, 0, 1);
                                continue;
                            }
                            let src = if i.valve.len() == 1 { i.valve[0] } else { 0 };
                            let dst = if i.gltf.len() == 1 { i.gltf[0] } else { 0 };
                            packer.collect(img, src, dst);
                        }
                    }
                    match packer.image {
                        Some(img) => write_shrunk(&file, &img, RGB),
                        None => vdecode::write_placeholder(&file),
                    }
                }
            }
        });
        for r in results {
            r?;
        }
        let textures: Vec<Value> = self.images.iter().enumerate().map(|(i, (name, _))| json!({ "name": name, "sampler": 0, "source": i })).collect();
        let images: Vec<Value> = self.images.iter().map(|(name, _)| json!({ "name": name, "uri": png_name(name) })).collect();
        Ok((self.materials, textures, images))
    }
}
