//! The character on the GPU: vertex streams, bone matrices, per-part materials, and the
//! scene / shadow / ground pipelines (character.js materials + three.js lights).

use crate::envmap;
use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use huss_core::model::{Alpha, Image, Model, Role};
use std::collections::HashMap;
use wgpu::util::DeviceExt;

pub const SCENE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub const KEY_SHADOW_SIZE: u32 = 2048;
pub const SKY_SHADOW_SIZE: u32 = 1024;
/// Bytes per per-sample uniform slot (dynamic offset).
pub const FRAME_STRIDE: u64 = 512;
/// Slots in the per-sample uniform ring: samples encoded before one submit.
pub const FRAME_SLOTS: u64 = 64;

/// One render sample's uniforms (model.wgsl `Frame`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct FrameUniform {
    pub view: [[f32; 4]; 4],
    pub proj: [[f32; 4]; 4],
    pub key_shadow: [[f32; 4]; 4],
    pub sky_shadow: [[f32; 4]; 4],
    pub key_dir: [f32; 4],
    pub key_color: [f32; 4],
    pub fill_dir: [f32; 4],
    pub fill_color: [f32; 4],
    pub sky_dir: [f32; 4],
    pub sky_color: [f32; 4],
    pub ambient: [f32; 4],
    pub shadow: [f32; 4],
    pub rim_a_color: [f32; 4],
    pub rim_a_dir: [f32; 4],
    pub rim_b_color: [f32; 4],
    pub rim_b_dir: [f32; 4],
    pub look: [f32; 4],
    pub ground: [f32; 4],
    pub ground2: [f32; 4],
    pub game: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PartUniform {
    color: [f32; 4],
    flags: [f32; 4],
    pbr: [f32; 4],
    /// x: drawn this many units nearer the camera
    extra: [f32; 4],
    /// x: the ZZZ shader that draws it (0 none, huss_core GameShader), y light map, z material map, w normal map
    game: [f32; 4],
}

/// `GameMaterial::params` as the shader reads them.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GameUniform {
    v: [[f32; 4]; huss_core::model::GAME_PARAMS],
}

/// How a part treats alpha, as Model > Parts sets it (character.js setPartAlpha).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AlphaMode {
    Opaque,
    Cutout(f32),
    Blend,
}

pub struct GpuPart {
    pub name: String,
    pub start: u32,
    pub count: u32,
    pub visible: bool,
    pub is_effect: bool,
    pub alpha: AlphaMode,
    /// The model marks it double sided (hair cards, thin cloth).
    pub two_sided: bool,
    /// Model > Double sided turns every part double sided.
    pub force_two_sided: bool,
    color: [f32; 4],
    pbr: f32,
    rim: f32,
    has_normal: bool,
    has_orm: bool,
    vertex_color: bool,
    front: f32,
    flat: bool,
    pub role: Role,
    /// The ZZZ shader that draws it (0: Huss's own), and which of its maps it has.
    game: [f32; 4],
    uniform: wgpu::Buffer,
    /// Its game material's values (zeros without one).
    _game_buf: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

impl GpuPart {
    /// The blend its scene pipeline uses (see Scene::pipeline).
    fn blend_mode(&self) -> u8 {
        match self.role {
            Role::Multiply | Role::EyeShadow => 2,
            Role::Highlight => 3,
            Role::EyeLayer => 4,
            Role::SeeThrough => 1,
            _ => (self.alpha == AlphaMode::Blend) as u8,
        }
    }

    pub fn double_sided(&self) -> bool {
        self.two_sided || self.force_two_sided
    }

    fn write(&self, queue: &wgpu::Queue) {
        let cutoff = if let AlphaMode::Cutout(c) = self.alpha {
            c
        } else {
            0.0
        };
        let u = PartUniform {
            color: self.color,
            flags: [
                cutoff,
                self.has_normal as u32 as f32,
                self.has_orm as u32 as f32,
                self.vertex_color as u32 as f32,
            ],
            pbr: [
                self.pbr,
                self.rim,
                self.double_sided() as u32 as f32,
                (self.alpha == AlphaMode::Blend) as u32 as f32,
            ],
            // y: lit flat; z: outlined (toon models: not the face's eye layers); w: its Role
            extra: [self.front, self.flat as u32 as f32, (self.front <= 0.0 && self.role == Role::Normal) as u32 as f32, self.role as u8 as f32],
            game: self.game,
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&u));
    }
}

pub struct GpuModel {
    pos: wgpu::Buffer,
    nor: wgpu::Buffer,
    uv: wgpu::Buffer,
    color: wgpu::Buffer,
    joints: wgpu::Buffer,
    weights: wgpu::Buffer,
    index: wgpu::Buffer,
    /// Posed positions/normals from the CPU (delta mush), drawn unskinned instead of the bind mesh.
    deformed: Option<(wgpu::Buffer, wgpu::Buffer)>,
    bones: wgpu::Buffer,
    pub bone_count: usize,
    info: wgpu::Buffer,
    model_bind: wgpu::BindGroup,
    pub parts: Vec<GpuPart>,
    pub vertex_count: usize,
    skinned: bool,
    /// Lit for real (Deadlock): PBR, room reflections.
    pub lit: bool,
    /// Cel shaded with outlines (ZZZ).
    pub toon: bool,
}

pub struct Scene {
    frame_layout: wgpu::BindGroupLayout,
    model_layout: wgpu::BindGroupLayout,
    part_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    pipelines: HashMap<(u8, bool, u8, u32), wgpu::RenderPipeline>,
    pub frame_buf: wgpu::Buffer,
    pub key_map: wgpu::TextureView,
    pub sky_map: wgpu::TextureView,
    shadow_samp: wgpu::Sampler,
    clamp_samp: wgpu::Sampler,
    tex_samp: wgpu::Sampler,
    dfg: wgpu::TextureView,
    env: wgpu::TextureView,
    env_ready: bool,
    dummy_depth: (wgpu::TextureView, wgpu::TextureView),
    /// The character's depth from the camera (the rim light reads it), and its size.
    rim: wgpu::TextureView,
    rim_size: (u32, u32),
    white: wgpu::TextureView,
    flat_normal: wgpu::TextureView,
    mipper: crate::mipgen::Mipper,
    pub frame_bind: wgpu::BindGroup,
    /// group 0 for the shadow passes: dummy maps instead of the ones being drawn
    pub frame_bind_shadow: wgpu::BindGroup,
    pub model: Option<GpuModel>,
}

fn tex2d(
    device: &wgpu::Device,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
    label: &str,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w.max(1),
            height: h.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn srgb_lut() -> &'static [f32; 256] {
    static L: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    L.get_or_init(|| std::array::from_fn(|i| huss_core::settings::srgb_to_linear(i as f32 / 255.0)))
}

fn linear_to_srgb8_exact(c: f32) -> u8 {
    let s = if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

/// For each byte k (1..=255), the smallest non-negative float that `linear_to_srgb8_exact` turns into k or more.
/// The function only grows with c, so these steps give exactly its answers without a powf per texel (mip
/// building was most of a model's upload time).
fn srgb8_steps() -> &'static [f32; 255] {
    static T: std::sync::OnceLock<[f32; 255]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        std::array::from_fn(|i| {
            let k = i as u8 + 1;
            // bisect over the bit patterns of non-negative floats (ordered like the floats themselves)
            let (mut lo, mut hi) = (0u32, 2.0f32.to_bits());
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if linear_to_srgb8_exact(f32::from_bits(mid)) >= k {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            f32::from_bits(lo)
        })
    })
}

/// `linear_to_srgb8_exact` for the non-negative values mips() averages.
#[cfg(test)]
fn linear_to_srgb8(c: f32) -> u8 {
    if !(0.0..=2.0).contains(&c) {
        return linear_to_srgb8_exact(c);
    }
    srgb8_steps().partition_point(|&t| t <= c) as u8
}

/// Box-filtered mip chain, largest first. sRGB colour is averaged in linear light (as WebGL's
/// generateMipmap does for sRGB textures); data maps are averaged as they are. The GPU builds these now
/// (mipgen.rs); this stays as the reference its test compares against.
#[cfg(test)]
fn mips(img: &Image, srgb: bool) -> Vec<(u32, u32, Vec<u8>)> {
    let lut = srgb_lut();
    let mut out = vec![(img.width, img.height, img.rgba.clone())];
    loop {
        let (w, h, src) = out.last().unwrap();
        let (w, h) = (*w, *h);
        if w <= 1 && h <= 1 {
            break;
        }
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut dst = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4u32 {
                    let mut sum = 0.0f32;
                    let mut isum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(w - 1);
                        let sy = (y * 2 + dy).min(h - 1);
                        let v = src[((sy * w + sx) * 4 + c) as usize];
                        sum += lut[v as usize];
                        isum += v as u32;
                    }
                    dst[((y * nw + x) * 4 + c) as usize] = if srgb && c < 3 {
                        linear_to_srgb8(sum * 0.25)
                    } else {
                        ((isum + 2) / 4) as u8
                    };
                }
            }
        }
        out.push((nw, nh, dst));
    }
    out
}

/// Every (picture, as sRGB colour) `set_model` puts on the GPU for `m` (huss_core::wire::wanted_views).
pub fn wanted_views(m: &Model) -> Vec<(u32, bool)> {
    huss_core::wire::wanted_views(m)
}

/// The mip builder, with this engine's own sRGB tables.
pub(crate) fn mipper(device: &wgpu::Device) -> crate::mipgen::Mipper {
    crate::mipgen::Mipper::new(device, srgb_lut(), srgb8_steps())
}

/// A `w` x `h` RGBA8 texture whose level 0 `write` fills (`write_texture` at level 0); its other levels are made
/// from it on the GPU. sRGB colour is sampled through an sRGB view.
pub(crate) fn upload_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mipper: &crate::mipgen::Mipper,
    w: u32,
    h: u32,
    srgb: bool,
    write: impl FnOnce(&wgpu::Texture),
) -> wgpu::TextureView {
    let levels = crate::mipgen::level_count(w, h);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("texture"),
        size: wgpu::Extent3d {
            width: w.max(1),
            height: h.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: crate::mipgen::FORMAT,
        // (read back only by the test)
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::RENDER_ATTACHMENT | if cfg!(test) { wgpu::TextureUsages::COPY_SRC } else { wgpu::TextureUsages::empty() },
        view_formats: if srgb { &[wgpu::TextureFormat::Rgba8UnormSrgb] } else { &[] },
        texture_binding_view_dimension: None,
    });
    write(&tex);
    if levels > 1 {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("mips") });
        mipper.generate(device, &mut enc, &tex, srgb);
        queue.submit([enc.finish()]);
    }
    tex.create_view(&wgpu::TextureViewDescriptor {
        format: Some(if srgb { wgpu::TextureFormat::Rgba8UnormSrgb } else { wgpu::TextureFormat::Rgba8Unorm }),
        ..Default::default()
    })
}

fn upload_image(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mipper: &crate::mipgen::Mipper,
    img: &Image,
    srgb: bool,
) -> wgpu::TextureView {
    upload_rgba(device, queue, mipper, img.width, img.height, srgb, |tex| {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &img.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(img.width * 4),
                rows_per_image: Some(img.height),
            },
            wgpu::Extent3d {
                width: img.width,
                height: img.height,
                depth_or_array_layers: 1,
            },
        );
    })
}

fn pixel(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mipper: &crate::mipgen::Mipper,
    rgba: [u8; 4],
    srgb: bool,
) -> wgpu::TextureView {
    upload_image(
        device,
        queue,
        mipper,
        &Image {
            width: 1,
            height: 1,
            has_alpha: false,
            linear: !srgb,
            rgba: rgba.to_vec(),
        },
        srgb,
    )
}

/// The room reflections as uploaded: every level's six faces as RGBA16F texels, largest level first.
pub fn env_data(levels: &[envmap::Cube]) -> Vec<u8> {
    let data: Vec<u16> = levels
        .iter()
        .flat_map(|c| c.data.iter())
        .flat_map(|p| [envmap::f16(p[0]), envmap::f16(p[1]), envmap::f16(p[2]), 0x3c00])
        .collect();
    bytemuck::cast_slice(&data).to_vec()
}

/// Bytes of `env_data` for the room's levels (to check data handed in from outside).
pub fn env_data_len() -> usize {
    (0..envmap::LEVELS).map(|l| (envmap::SIZE >> l).max(1).pow(2) * 6 * 8).sum()
}

fn upload_env(device: &wgpu::Device, queue: &wgpu::Queue, data: Option<&[u8]>) -> wgpu::TextureView {
    let size = if data.is_some() { envmap::SIZE as u32 } else { 1 };
    let count = if data.is_some() { envmap::LEVELS as u32 } else { 1 };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("room environment"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6,
        },
        mip_level_count: count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::Cube),
    });
    if let Some(all) = data {
        let mut at = 0usize;
        for lod in 0..envmap::LEVELS {
            let n = (envmap::SIZE >> lod).max(1);
            let len = n * n * 6 * 8;
            let data = &all[at..at + len];
            at += len;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: lod as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(n as u32 * 8),
                    rows_per_image: Some(n as u32),
                },
                wgpu::Extent3d {
                    width: n as u32,
                    height: n as u32,
                    depth_or_array_layers: 6,
                },
            );
        }
    } else {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&[0u16; 24]),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 6,
            },
        );
    }
    tex.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    })
}

fn entry(
    binding: u32,
    vis: wgpu::ShaderStages,
    ty: wgpu::BindingType,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty,
        count: None,
    }
}

fn tex_entry(
    binding: u32,
    sample_type: wgpu::TextureSampleType,
    dim: wgpu::TextureViewDimension,
) -> wgpu::BindGroupLayoutEntry {
    entry(
        binding,
        wgpu::ShaderStages::FRAGMENT,
        wgpu::BindingType::Texture {
            sample_type,
            view_dimension: dim,
            multisampled: false,
        },
    )
}

const VF: wgpu::ShaderStages = wgpu::ShaderStages::VERTEX_FRAGMENT;

impl Scene {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let d2 = wgpu::TextureViewDimension::D2;
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[
                entry(
                    0,
                    VF,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<FrameUniform>() as u64,
                        ),
                    },
                ),
                tex_entry(1, wgpu::TextureSampleType::Depth, d2),
                tex_entry(2, wgpu::TextureSampleType::Depth, d2),
                entry(
                    3,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                ),
                tex_entry(4, float, d2),
                tex_entry(5, float, wgpu::TextureViewDimension::Cube),
                entry(
                    6,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                // the character's own depth, for the depth-gap rim light
                tex_entry(7, wgpu::TextureSampleType::Depth, d2),
            ],
        });
        let model_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("model"),
            entries: &[
                entry(
                    0,
                    wgpu::ShaderStages::VERTEX,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                // the fragment stage reads the toon flag
                entry(
                    1,
                    VF,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let part_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("part"),
            entries: &[
                entry(
                    0,
                    VF,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                tex_entry(1, float, d2),
                tex_entry(2, float, d2),
                tex_entry(3, float, d2),
                entry(
                    4,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                // ZZZ's own material: its light map (or face shadow map), material map and values
                tex_entry(5, float, d2),
                tex_entry(6, float, d2),
                // the vertex stage reads it too (a face's facing: its root bone)
                entry(
                    7,
                    VF,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("model"),
            bind_group_layouts: &[Some(&frame_layout), Some(&model_layout), Some(&part_layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("model"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/model.wgsl").into()),
        });
        let frame_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame slots"),
            size: FRAME_STRIDE * FRAME_SLOTS,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let depth_usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let key_map = tex2d(
            device,
            KEY_SHADOW_SIZE,
            KEY_SHADOW_SIZE,
            DEPTH,
            depth_usage,
            "key shadow",
        )
        .create_view(&Default::default());
        let sky_map = tex2d(
            device,
            SKY_SHADOW_SIZE,
            SKY_SHADOW_SIZE,
            DEPTH,
            depth_usage,
            "sky shadow",
        )
        .create_view(&Default::default());
        let dummy_depth = (
            tex2d(device, 1, 1, DEPTH, depth_usage, "no shadow").create_view(&Default::default()),
            tex2d(device, 1, 1, DEPTH, depth_usage, "no shadow").create_view(&Default::default()),
        );
        let shadow_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let clamp_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let tex_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("texture"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let dfg_tex = tex2d(
            device,
            16,
            16,
            wgpu::TextureFormat::Rg16Float,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            "dfg lut",
        );
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &dfg_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&crate::dfg_lut::DFG_LUT),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(16 * 4),
                rows_per_image: Some(16),
            },
            wgpu::Extent3d {
                width: 16,
                height: 16,
                depth_or_array_layers: 1,
            },
        );
        let dfg = dfg_tex.create_view(&Default::default());
        let env = upload_env(device, queue, None);
        let mipper = mipper(device);
        let white = pixel(device, queue, &mipper, [255; 4], true);
        let flat_normal = pixel(device, queue, &mipper, [128, 128, 255, 255], false);
        let (frame_bind, frame_bind_shadow) = frame_binds(
            device,
            &frame_layout,
            &frame_buf,
            (&key_map, &sky_map),
            (&dummy_depth.0, &dummy_depth.1),
            &shadow_samp,
            &dfg,
            &env,
            &clamp_samp,
            &dummy_depth.0,
        );
        Self {
            rim: dummy_depth.0.clone(),
            rim_size: (1, 1),
            frame_bind,
            frame_bind_shadow,
            frame_layout,
            model_layout,
            part_layout,
            pipeline_layout,
            shader,
            pipelines: HashMap::new(),
            frame_buf,
            key_map,
            sky_map,
            shadow_samp,
            clamp_samp,
            tex_samp,
            dfg,
            env,
            env_ready: false,
            dummy_depth,
            white,
            flat_normal,
            mipper,
            model: None,
        }
    }

    fn rebuild_frame_binds(&mut self, device: &wgpu::Device) {
        let (a, b) = frame_binds(
            device,
            &self.frame_layout,
            &self.frame_buf,
            (&self.key_map, &self.sky_map),
            (&self.dummy_depth.0, &self.dummy_depth.1),
            &self.shadow_samp,
            &self.dfg,
            &self.env,
            &self.clamp_samp,
            &self.rim,
        );
        self.frame_bind = a;
        self.frame_bind_shadow = b;
    }

    /// The character's depth texture at the picture's size (made when the size changes).
    pub fn ensure_rim(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        if self.rim_size == (w, h) {
            return;
        }
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        self.rim = tex2d(device, w.max(1), h.max(1), DEPTH, usage, "rim depth").create_view(&Default::default());
        self.rim_size = (w, h);
        self.rebuild_frame_binds(device);
    }

    /// Builds the room reflections (once) for lit models, unless `set_env_data` already gave them.
    fn ensure_env(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self.env_ready {
            return;
        }
        let data = env_data(&envmap::build());
        self.set_env_data(device, queue, &data);
    }

    /// The room reflections built ahead of time (`env_data(&envmap::build())`, made elsewhere or kept from an earlier
    /// run), so the first lit model does not build them. False when they are already there or the data is not theirs.
    pub fn set_env_data(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[u8]) -> bool {
        if self.env_ready || data.len() != env_data_len() {
            return false;
        }
        self.env = upload_env(device, queue, Some(data));
        self.env_ready = true;
        self.rebuild_frame_binds(device);
        true
    }

    /// Mip count of the room reflections when the model uses them (0: no env map).
    pub fn env_max_lod(&self) -> f32 {
        match &self.model {
            Some(m) if m.lit && self.env_ready => envmap::MAX_LOD,
            _ => 0.0,
        }
    }

    pub fn set_model(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, m: &Model) {
        let views = wanted_views(m).into_iter().map(|(t, srgb)| ((t, srgb), upload_image(device, queue, &self.mipper, &m.images[t as usize], srgb))).collect();
        self.set_model_views(device, queue, m, views);
    }

    /// The mip builder (to upload a model's pictures from elsewhere, see `upload_rgba`).
    pub fn mipper(&self) -> &crate::mipgen::Mipper {
        &self.mipper
    }

    /// `set_model` with the pictures already on the GPU: `views` holds every (image, sRGB) of `wanted_views(m)`.
    pub fn set_model_views(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, m: &Model, views: HashMap<(u32, bool), wgpu::TextureView>) {
        if m.lit {
            self.ensure_env(device, queue);
        }
        let n = m.positions.len();
        let buf = |data: &[u8], usage: wgpu::BufferUsages, label: &str| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: data,
                usage,
            })
        };
        let vb = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
        let normals: Vec<[f32; 3]> = (0..n)
            .map(|i| m.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]))
            .collect();
        let uvs: Vec<[f32; 2]> = (0..n)
            .map(|i| m.uvs.get(i).copied().unwrap_or([0.0; 2]))
            .collect();
        let colors: Vec<[u8; 4]> = (0..n)
            .map(|i| m.colors.get(i).copied().unwrap_or([255; 4]))
            .collect();
        let skinned = !m.bones.is_empty() && m.joints.len() == n && m.weights.len() == n;
        let joints: Vec<[u16; 4]> = if skinned {
            m.joints
                .iter()
                .map(|j| j.map(|b| b.min(m.bones.len() as u16 - 1)))
                .collect()
        } else {
            vec![[0; 4]; n]
        };
        let weights: Vec<[f32; 4]> = if skinned {
            m.weights.clone()
        } else {
            vec![[1.0, 0.0, 0.0, 0.0]; n]
        };
        let bone_count = m.bones.len().max(1);
        let ident: Vec<[[f32; 4]; 4]> = vec![Mat4::IDENTITY.to_cols_array_2d(); bone_count];
        let bones = buf(
            bytemuck::cast_slice(&ident),
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            "bones",
        );
        let info = buf(
            bytemuck::cast_slice(&[skinned as u32 as f32, m.toon as u32 as f32, 0.0, 0.0]),
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            "model info",
        );
        let model_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("model"),
            layout: &self.model_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: bones.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: info.as_entire_binding(),
                },
            ],
        });

        // textures: colour as sRGB, normal / ORM maps as data; Deadlock's placeholders (1x1, clear black) are left out,
        // other 1x1 images are a skin's solid colours
        let mut views = views;
        let usable = |t: Option<u32>| huss_core::wire::usable(m, t);
        let mut view = |t: u32, srgb: bool| -> wgpu::TextureView {
            debug_assert!(views.contains_key(&(t, srgb)), "picture {t} (sRGB {srgb}) is not among wanted_views");
            views
                .entry((t, srgb))
                // every wanted view is handed in; this only covers a caller that left one out
                .or_insert_with(|| upload_image(device, queue, &self.mipper, &m.images[t as usize], srgb))
                .clone()
        };
        let untextured = huss_core::settings::hex_linear("#8a8794");
        let parts = m
            .parts
            .iter()
            .map(|p| {
                let tex = usable(p.texture);
                let normal = usable(p.normal_tex);
                let orm = usable(p.orm_tex);
                let map = tex.map(|t| view(t, true));
                let nmap = normal.map(|t| view(t, false));
                let omap = orm.map(|t| view(t, false));
                // a real normal map marks a proper PBR material (character.js)
                let has_orm = orm.is_some() && (normal.is_some() || m.lit);
                let mut pbr = if normal.is_some() || (m.lit && orm.is_some()) {
                    1.0
                } else {
                    0.0
                };
                let mut rim = 1.0;
                let mut color = if tex.is_some() {
                    [1.0, 1.0, 1.0, 1.0]
                } else {
                    [untextured[0], untextured[1], untextured[2], 1.0]
                };
                if m.lit {
                    pbr = 1.0;
                    rim = 0.15;
                    color = [1.65, 1.65, 1.65, 1.0];
                }
                // alpha: the model's mode, and any texture with real transparency becomes a cut-out
                let has_alpha = tex.is_some_and(|t| m.images[t as usize].has_alpha);
                let mut alpha = match p.alpha {
                    Alpha::Opaque => AlphaMode::Opaque,
                    Alpha::Cutout => AlphaMode::Cutout(if p.cutoff > 0.0 { p.cutoff } else { 0.3 }),
                    Alpha::Blend => AlphaMode::Blend,
                };
                if alpha == AlphaMode::Opaque && has_alpha && !matches!(p.role, Role::Eye | Role::Highlight | Role::Multiply | Role::EyeShadow | Role::EyeLayer) {
                    alpha = AlphaMode::Cutout(0.3);
                }
                let uniform = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("part"),
                    size: std::mem::size_of::<PartUniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                // ZZZ: the game's material (its maps are data, not colour)
                let gm = p.game_material.as_deref().filter(|_| m.toon);
                let light = gm.and_then(|g| usable(g.light_tex));
                let matmap = gm.and_then(|g| usable(g.material_tex));
                let lmap = light.map(|t| view(t, false));
                let mmap = matmap.map(|t| view(t, false));
                let mut gu = GameUniform::zeroed();
                if let Some(g) = gm {
                    for (d, v) in gu.v.iter_mut().zip(&g.params) {
                        *d = *v;
                    }
                }
                let game_buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("game material"),
                    size: std::mem::size_of::<GameUniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                queue.write_buffer(&game_buf, 0, bytemuck::bytes_of(&gu));
                let game = [
                    gm.map_or(0.0, |g| g.shader as u8 as f32),
                    light.is_some() as u32 as f32,
                    matmap.is_some() as u32 as f32,
                    normal.is_some() as u32 as f32,
                ];
                let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("part"),
                    layout: &self.part_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: uniform.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(
                                map.as_ref().unwrap_or(&self.white),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(
                                nmap.as_ref().unwrap_or(&self.flat_normal),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(
                                omap.as_ref().filter(|_| has_orm).unwrap_or(&self.white),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::Sampler(&self.tex_samp),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(lmap.as_ref().unwrap_or(&self.white)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: wgpu::BindingResource::TextureView(mmap.as_ref().unwrap_or(&self.white)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 7,
                            resource: game_buf.as_entire_binding(),
                        },
                    ],
                });
                let start = p.start_index.min(m.indices.len() as u32);
                let gp = GpuPart {
                    name: p.name.clone(),
                    start,
                    count: p.index_count.min(m.indices.len() as u32 - start),
                    visible: p.visible,
                    is_effect: p.is_effect,
                    alpha,
                    two_sided: p.double_sided,
                    force_two_sided: false,
                    color,
                    pbr,
                    rim,
                    has_normal: normal.is_some(),
                    has_orm,
                    vertex_color: p.vertex_color && !m.colors.is_empty(),
                    front: p.front,
                    flat: p.flat,
                    role: p.role,
                    game,
                    uniform,
                    _game_buf: game_buf,
                    bind,
                };
                gp.write(queue);
                gp
            })
            .collect();
        self.model = Some(GpuModel {
            pos: buf(bytemuck::cast_slice(&m.positions), vb, "positions"),
            nor: buf(bytemuck::cast_slice(&normals), vb, "normals"),
            uv: buf(bytemuck::cast_slice(&uvs), vb, "uvs"),
            color: buf(bytemuck::cast_slice(&colors), vb, "colors"),
            joints: buf(bytemuck::cast_slice(&joints), vb, "joints"),
            weights: buf(bytemuck::cast_slice(&weights), vb, "weights"),
            index: buf(
                bytemuck::cast_slice(&m.indices),
                wgpu::BufferUsages::INDEX,
                "indices",
            ),
            deformed: None,
            bones,
            bone_count,
            info,
            model_bind,
            parts,
            vertex_count: n,
            skinned,
            lit: m.lit,
            toon: m.toon,
        });
    }

    /// Bone matrices (world * inverse bind) for the GPU skinning; extra or missing ones are ignored.
    pub fn set_skin_matrices(&mut self, queue: &wgpu::Queue, mats: &[Mat4]) {
        if let Some(m) = &self.model {
            let n = mats.len().min(m.bone_count);
            let data: Vec<[[f32; 4]; 4]> = mats[..n].iter().map(|m| m.to_cols_array_2d()).collect();
            queue.write_buffer(&m.bones, 0, bytemuck::cast_slice(&data));
        }
    }

    /// Bind positions for a span of vertices (blend shapes applied on the CPU), from `first` on.
    pub fn set_morphed(&mut self, queue: &wgpu::Queue, first: usize, positions: &[[f32; 3]]) {
        if let Some(m) = &self.model
            && first + positions.len() <= m.vertex_count
            && !positions.is_empty()
        {
            queue.write_buffer(&m.pos, (first * 12) as u64, bytemuck::cast_slice(positions));
        }
    }

    /// Posed positions and normals from the CPU (smooth bends): drawn as they are, without skinning.
    /// `None` goes back to GPU skinning.
    pub fn set_deformed(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: Option<(&[[f32; 3]], &[[f32; 3]])>,
    ) {
        let Some(m) = self.model.as_mut() else { return };
        match data {
            Some((p, n)) if p.len() == m.vertex_count && n.len() == m.vertex_count => {
                if m.deformed.is_none() {
                    let make = |label| {
                        device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some(label),
                            size: (m.vertex_count * 12).max(12) as u64,
                            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        })
                    };
                    m.deformed = Some((make("posed positions"), make("posed normals")));
                }
                let (bp, bn) = m.deformed.as_ref().unwrap();
                queue.write_buffer(bp, 0, bytemuck::cast_slice(p));
                queue.write_buffer(bn, 0, bytemuck::cast_slice(n));
                queue.write_buffer(&m.info, 0, bytemuck::cast_slice(&[0.0f32, 0.0, 0.0, 0.0]));
            }
            _ => {
                m.deformed = None;
                queue.write_buffer(
                    &m.info,
                    0,
                    bytemuck::cast_slice(&[m.skinned as u32 as f32, 0.0, 0.0, 0.0]),
                );
            }
        }
    }

    pub fn parts_visible(&self) -> Vec<bool> {
        self.model.as_ref().map(|m| m.parts.iter().map(|p| p.visible).collect()).unwrap_or_default()
    }

    pub fn set_part_visible(&mut self, part: usize, visible: bool) {
        if let Some(p) = self.model.as_mut().and_then(|m| m.parts.get_mut(part)) {
            p.visible = visible;
        }
    }

    /// The alpha mode a part draws with now (the model's own, or what set_part_alpha chose).
    pub fn part_alpha(&self, part: usize) -> Option<AlphaMode> {
        self.model.as_ref().and_then(|m| m.parts.get(part)).map(|p| p.alpha)
    }

    pub fn set_part_alpha(&mut self, queue: &wgpu::Queue, part: usize, mode: AlphaMode) {
        if let Some(p) = self.model.as_mut().and_then(|m| m.parts.get_mut(part)) {
            p.alpha = mode;
            p.write(queue);
        }
    }

    pub fn set_double_sided(&mut self, queue: &wgpu::Queue, on: bool) {
        if let Some(m) = self.model.as_mut() {
            for p in &mut m.parts {
                p.force_two_sided = on;
                p.write(queue);
            }
        }
    }

    /// kind: 0 scene, 1 key shadow, 2 sky shadow, 3 ground, 4 outline, 5 eye white depth pushed back
    /// (so the irises draw only there), 6 eye white depth put back.
    /// blend: 0 none, 1 alpha, 2 multiply, 3 highlight (colour + under * under).
    fn pipeline(
        &mut self,
        device: &wgpu::Device,
        kind: u8,
        two_sided: bool,
        blend: u8,
        msaa: u32,
    ) -> &wgpu::RenderPipeline {
        let key = (kind, two_sided, blend, msaa);
        if !self.pipelines.contains_key(&key) {
            let attrs = [
                (12u64, wgpu::VertexFormat::Float32x3, 0u32),
                (12, wgpu::VertexFormat::Float32x3, 1),
                (8, wgpu::VertexFormat::Float32x2, 2),
                (4, wgpu::VertexFormat::Unorm8x4, 3),
                (8, wgpu::VertexFormat::Uint16x4, 4),
                (16, wgpu::VertexFormat::Float32x4, 5),
            ];
            let attr_list: Vec<[wgpu::VertexAttribute; 1]> = attrs
                .iter()
                .map(|&(_, format, loc)| {
                    [wgpu::VertexAttribute {
                        format,
                        offset: 0,
                        shader_location: loc,
                    }]
                })
                .collect();
            let buffers: Vec<Option<wgpu::VertexBufferLayout>> = attrs
                .iter()
                .zip(&attr_list)
                .map(|(&(stride, _, _), a)| {
                    Some(wgpu::VertexBufferLayout {
                        array_stride: stride,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: a,
                    })
                })
                .collect();
            let (vs, fs) = match kind {
                0 => ("vs_scene", Some("fs_scene")),
                4 => ("vs_outline", Some("fs_outline")),
                5 => ("vs_scene", Some("fs_push_back")),
                6 | 7 => ("vs_scene", Some("fs_depth")),
                1 => ("vs_shadow_key", Some("fs_shadow")),
                2 => ("vs_shadow_sky", Some("fs_shadow")),
                _ => ("vs_ground", Some("fs_ground")),
            };
            let shadow = kind == 1 || kind == 2 || kind == 7;
            // three.js draws single-sided parts' back faces into the shadow map (shadowSide)
            // an outline is the mesh blown up a little with only its back faces drawn (inverted hull)
            let cull = if kind == 4 {
                Some(wgpu::Face::Front)
            } else if two_sided {
                None
            } else if shadow && kind != 7 {
                Some(wgpu::Face::Front)
            } else {
                Some(wgpu::Face::Back)
            };
            let (src, dst) = match blend {
                2 => (wgpu::BlendFactor::Dst, wgpu::BlendFactor::Zero),
                3 => (wgpu::BlendFactor::One, wgpu::BlendFactor::Dst),
                _ => (wgpu::BlendFactor::SrcAlpha, wgpu::BlendFactor::OneMinusSrcAlpha),
            };
            let blend_state = wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: src,
                    dst_factor: dst,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
            };
            let targets = [Some(wgpu::ColorTargetState {
                format: SCENE_FORMAT,
                blend: if blend > 0 { Some(blend_state) } else { None },
                write_mask: if kind == 5 || kind == 6 { wgpu::ColorWrites::empty() } else { wgpu::ColorWrites::ALL },
            })];
            let p = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some(vs),
                    buffers: if kind == 3 { &[] } else { &buffers },
                    compilation_options: Default::default(),
                },
                fragment: fs.map(|fs| wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some(fs),
                    targets: if shadow { &[] } else { &targets },
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: cull,
                    front_face: wgpu::FrontFace::Ccw,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    // layers laid over others leave the depth as it was
                    depth_write_enabled: Some(kind != 3 && blend < 2),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: if shadow { 1 } else { msaa },
                    ..Default::default()
                },
                multiview_mask: None,
                cache: None,
            });
            self.pipelines.insert(key, p);
        }
        &self.pipelines[&key]
    }

    fn bind_vertices<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, m: &'a GpuModel) {
        let (pos, nor) = m
            .deformed
            .as_ref()
            .map_or((&m.pos, &m.nor), |(p, n)| (p, n));
        pass.set_vertex_buffer(0, pos.slice(..));
        pass.set_vertex_buffer(1, nor.slice(..));
        pass.set_vertex_buffer(2, m.uv.slice(..));
        pass.set_vertex_buffer(3, m.color.slice(..));
        pass.set_vertex_buffer(4, m.joints.slice(..));
        pass.set_vertex_buffer(5, m.weights.slice(..));
        pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
        pass.set_bind_group(1, &m.model_bind, &[]);
    }

    /// Builds the `step`th of the pipelines models usually need ahead of time (start-up, while nothing is open), so
    /// the first model's first frames do not wait for their shaders to compile. False once every one is built.
    pub fn prewarm(&mut self, device: &wgpu::Device, step: usize) -> bool {
        // (kind, two-sided, blend, msaa): the picture view and stills draw at 4x, accumulated stills at 1x
        let mut list: Vec<(u8, bool, u8, u32)> = Vec::new();
        for msaa in [4u32, 1] {
            list.push((3, false, 1, msaa));
            for ds in [false, true] {
                for blend in 0..=1u8 {
                    list.push((0, ds, blend, msaa));
                }
            }
        }
        for ds in [false, true] {
            for kind in [1u8, 2, 7] {
                list.push((kind, ds, 0, 1));
            }
        }
        let Some(&(k, ds, b, s)) = list.get(step) else { return false };
        self.pipeline(device, k, ds, b, s);
        step + 1 < list.len()
    }

    /// Makes sure every pipeline a sample needs exists (pipelines are built lazily, before the passes borrow them).
    pub fn prepare_pipelines(&mut self, device: &wgpu::Device, msaa: u32) {
        let mut wanted = vec![(3u8, false, 1u8, msaa)];
        if let Some(m) = &self.model {
            if m.toon {
                wanted.push((4, false, 0, msaa));
            }
            for p in &m.parts {
                let ds = p.double_sided();
                wanted.push((0, ds, p.blend_mode(), msaa));
                if p.role == Role::EyeWhite {
                    wanted.push((5, ds, 0, msaa));
                    wanted.push((6, ds, 0, msaa));
                }
                wanted.push((1, ds, 0, 1));
                wanted.push((2, ds, 0, 1));
                wanted.push((7, ds, 0, 1));
            }
        }
        for (k, ds, b, s) in wanted {
            self.pipeline(device, k, ds, b, s);
        }
    }

    /// One shadow map: kind 1 key, 2 sky.
    pub fn draw_shadow(&self, enc: &mut wgpu::CommandEncoder, kind: u8, slot: u64) {
        let Some(m) = &self.model else { return };
        let view = if kind == 1 {
            &self.key_map
        } else {
            &self.sky_map
        };
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.frame_bind_shadow, &[(slot * FRAME_STRIDE) as u32]);
        self.bind_vertices(&mut pass, m);
        // the face's overlay layers cast no shadow
        for p in m.parts.iter().filter(|p| p.visible && p.count > 0 && !matches!(p.role, Role::Multiply | Role::Highlight | Role::SeeThrough | Role::EyeShadow | Role::EyeLayer)) {
            pass.set_pipeline(&self.pipelines[&(kind, p.double_sided(), 0, 1)]);
            pass.set_bind_group(2, &p.bind, &[]);
            pass.draw_indexed(p.start..p.start + p.count, 0, 0..1);
        }
    }

    /// The character (opaque parts, then the ground's shadow, then blended parts) into the scene target.
    pub fn draw_scene(
        &self,
        enc: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        resolve: Option<&wgpu::TextureView>,
        depth: &wgpu::TextureView,
        msaa: u32,
        slot: u64,
        ground: bool,
    ) {
        // the character's depth alone first: the rim light looks a few pixels out along each surface for a drop in it
        if let Some(m) = &self.model {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rim depth"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.rim,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.frame_bind_shadow, &[(slot * FRAME_STRIDE) as u32]);
            self.bind_vertices(&mut pass, m);
            if m.toon {
                for p in m.parts.iter().filter(|p| p.visible && p.count > 0 && p.alpha != AlphaMode::Blend && matches!(p.role, Role::Normal)) {
                    pass.set_pipeline(&self.pipelines[&(7, p.double_sided(), 0, 1)]);
                    pass.set_bind_group(2, &p.bind, &[]);
                    pass.draw_indexed(p.start..p.start + p.count, 0, 0..1);
                }
            }
        }
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
                resolve_target: resolve,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: if resolve.is_some() {
                        wgpu::StoreOp::Discard
                    } else {
                        wgpu::StoreOp::Store
                    },
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.frame_bind, &[(slot * FRAME_STRIDE) as u32]);
        if let Some(m) = &self.model {
            self.bind_vertices(&mut pass, m);
            let shown = |r: Role| m.parts.iter().filter(move |p| p.visible && p.count > 0 && p.role == r);
            let draw = |pass: &mut wgpu::RenderPass, p: &GpuPart, kind: u8, blend: u8| {
                pass.set_pipeline(&self.pipelines[&(kind, p.double_sided(), blend, msaa)]);
                pass.set_bind_group(2, &p.bind, &[]);
                pass.draw_indexed(p.start..p.start + p.count, 0, 0..1);
            };
            for p in m.parts.iter().filter(|p| p.visible && p.count > 0 && p.alpha != AlphaMode::Blend && matches!(p.role, Role::Normal | Role::EyeWhite)) {
                draw(&mut pass, p, 0, 0);
            }
            // a toon model's outlines (not on the face's eye layers)
            if m.toon {
                for p in m.parts.iter().filter(|p| p.visible && p.count > 0 && p.alpha != AlphaMode::Blend && p.front <= 0.0 && p.role == Role::Normal) {
                    draw(&mut pass, p, 4, 0);
                }
            }
            // anime eyes: the irises, their highlights and the lid's shadow show only where the eye white is in view (the game
            // masks them the same way), so lids that close over the whites hide them: the visible eye white
            // is pushed to the back, the eyes drawn, then the eye white's depth put back
            for p in shown(Role::EyeWhite) {
                draw(&mut pass, p, 5, 0);
            }
            for p in shown(Role::Eye) {
                draw(&mut pass, p, 0, 0);
            }
            for p in shown(Role::Highlight) {
                draw(&mut pass, p, 0, 3);
            }
            // the game's eye layers, in the game's order (blend 4: over by alpha, no depth write)
            for p in shown(Role::EyeLayer) {
                draw(&mut pass, p, 0, 4);
            }
            // the eyelid's shadow on the eye belongs to the same masked group
            for r in [Role::EyeShadow, Role::Multiply] {
                for p in shown(r) {
                    draw(&mut pass, p, 0, 2);
                }
            }
            for p in shown(Role::EyeWhite) {
                draw(&mut pass, p, 6, 0);
            }
            if let Some(first) = m.parts.first().filter(|_| ground) {
                // the ground reads no part values, but the layout has the group
                pass.set_pipeline(&self.pipelines[&(3, false, 1, msaa)]);
                pass.set_bind_group(2, &first.bind, &[]);
                pass.draw(0..6, 0..1);
            }
            for p in m.parts.iter().filter(|p| p.visible && p.count > 0 && p.alpha == AlphaMode::Blend && matches!(p.role, Role::Normal | Role::EyeWhite)) {
                draw(&mut pass, p, 0, 1);
            }
            for p in shown(Role::SeeThrough) {
                draw(&mut pass, p, 0, 1);
            }
        }
    }

    pub fn has_model(&self) -> bool {
        self.model.as_ref().is_some_and(|m| !m.parts.is_empty())
    }
}

/// The frame bind group for the scene pass, and the one the shadow passes use (dummy maps, since a
/// shadow map can't be bound while it is the depth attachment).
#[allow(clippy::too_many_arguments)]
fn frame_binds(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buf: &wgpu::Buffer,
    maps: (&wgpu::TextureView, &wgpu::TextureView),
    dummy: (&wgpu::TextureView, &wgpu::TextureView),
    shadow_samp: &wgpu::Sampler,
    dfg: &wgpu::TextureView,
    env: &wgpu::TextureView,
    clamp_samp: &wgpu::Sampler,
    rim: &wgpu::TextureView,
) -> (wgpu::BindGroup, wgpu::BindGroup) {
    let make = |key: &wgpu::TextureView, sky: &wgpu::TextureView, rim: &wgpu::TextureView| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: buf,
                        offset: 0,
                        size: wgpu::BufferSize::new(std::mem::size_of::<FrameUniform>() as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(key),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(sky),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(shadow_samp),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(dfg),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(env),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(clamp_samp),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(rim),
                },
            ],
        })
    };
    (make(maps.0, maps.1, rim), make(dummy.0, dummy.1, dummy.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The GPU's mip chains are byte for byte the CPU box filter's: sRGB colour and data maps, square, odd and
    /// one-pixel-wide sizes, noise and every byte value (skipped when the machine has no GPU adapter).
    #[test]
    fn gpu_mips_match_cpu() {
        use crate::readback::{block_on, read_buffer};
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::PRIMARY, ..wgpu::InstanceDescriptor::new_without_display_handle() });
        let Ok(adapter) = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() })) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: None, required_limits: adapter.limits(), ..Default::default() })).expect("device");
        assert!(srgb_lut().iter().all(|v| v.to_bits() >> 31 == 0), "the table must be non-negative floats");
        let mipper = mipper(&device);
        let mut seed = 0x2545f4914f6cdd1du64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let sizes = [(1, 1), (2, 2), (3, 5), (7, 1), (1, 9), (64, 64), (100, 37), (257, 129), (513, 1024), (1024, 768)];
        let mut checked = 0usize;
        for (n, &(w, h)) in sizes.iter().enumerate() {
            for srgb in [false, true] {
                let rgba: Vec<u8> = match n % 3 {
                    // every byte value side by side (each average of the table's neighbours)
                    0 => (0..w * h * 4).map(|i| (i % 256) as u8).collect(),
                    // runs of equal bytes with a few strays: exact steps of the table
                    1 => (0..w * h * 4).map(|i| if rnd() % 17 == 0 { rnd() as u8 } else { ((i / 64) % 256) as u8 }).collect(),
                    _ => (0..w * h * 4).map(|_| rnd() as u8).collect(),
                };
                let img = Image { width: w, height: h, has_alpha: true, linear: !srgb, rgba };
                let want = mips(&img, srgb);
                let view = upload_image(&device, &queue, &mipper, &img, srgb);
                let tex = view.texture();
                assert_eq!(tex.mip_level_count() as usize, want.len(), "{w}x{h} levels");
                for (l, (lw, lh, data)) in want.iter().enumerate() {
                    let row = (lw * 4).div_ceil(256) * 256;
                    let buf = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * lh) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
                    let mut enc = device.create_command_encoder(&Default::default());
                    enc.copy_texture_to_buffer(
                        wgpu::TexelCopyTextureInfo { texture: tex, mip_level: l as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                        wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(*lh) } },
                        wgpu::Extent3d { width: *lw, height: *lh, depth_or_array_layers: 1 },
                    );
                    queue.submit([enc.finish()]);
                    let got = block_on(read_buffer(&device, &buf)).unwrap();
                    for y in 0..*lh as usize {
                        let a = &got[y * row as usize..][..*lw as usize * 4];
                        let b = &data[y * *lw as usize * 4..][..*lw as usize * 4];
                        if a != b {
                            let x = a.iter().zip(b).position(|(p, q)| p != q).unwrap();
                            panic!("{w}x{h} srgb {srgb} level {l} row {y} byte {x}: gpu {} cpu {}", a[x], b[x]);
                        }
                    }
                    checked += data.len();
                }
            }
        }
        eprintln!("{checked} mip bytes equal on {}", adapter.get_info().name);
    }

    /// The step table answers exactly like the powf formula: around every step, and across [0, 1.01] in strides
    /// (HUSS_SRGB_EXHAUSTIVE=1 checks every float in that range).
    #[test]
    fn srgb8_steps_match_formula() {
        for &t in srgb8_steps().iter() {
            let b = t.to_bits();
            for d in -3i64..=3 {
                let c = f32::from_bits((b as i64 + d).max(0) as u32);
                assert_eq!(linear_to_srgb8(c), linear_to_srgb8_exact(c), "at {c}");
            }
        }
        let end = 1.01f32.to_bits();
        let stride = if std::env::var("HUSS_SRGB_EXHAUSTIVE").is_ok() { 1 } else { 9973 };
        let mut b = 0u32;
        while b <= end {
            let c = f32::from_bits(b);
            assert_eq!(linear_to_srgb8(c), linear_to_srgb8_exact(c), "at {c}");
            b += stride;
        }
    }
}
