//! GPU side of the background: uniforms, pipelines, uploaded meshes and textures.

use bytemuck::{Pod, Zeroable};
use huss_core::model::Alpha;
use huss_core::scene::{Scene, SceneTexture, Shading, TexFormat};
use std::collections::HashMap;

/// One draw's camera (env.wgsl `View`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct ViewU {
    pub view: [[f32; 4]; 4],
    pub proj: [[f32; 4]; 4],
    pub inv_vp: [[f32; 4]; 4],
    pub model: [[f32; 4]; 4],
    pub cam: [f32; 4],
    pub opts: [f32; 4],
}

pub const VIEW_STRIDE: u64 = 512;
pub const VIEW_SLOTS: u64 = 8;

/// Everything the background's look depends on (env.wgsl `World`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct WorldU {
    pub tint: [f32; 4],
    pub fog: [f32; 4],
    pub sun_dir: [f32; 4],
    pub sun_haze: [f32; 4],
    pub sky_top: [f32; 4],
    pub sky_low: [f32; 4],
    pub sun_color: [f32; 4],
    pub cloud: [f32; 4],
    pub moon_dir: [f32; 4],
    pub moon_color: [f32; 4],
    pub sun_disc: [f32; 4],
    pub wall_top: [f32; 4],
    pub wall_low: [f32; 4],
    pub haze: [f32; 4],
    pub floor: [f32; 4],
    pub pool: [f32; 4],
    pub ring: [f32; 4],
    pub lit_sun: [f32; 4],
    pub lit_sky: [f32; 4],
    pub lit_ground: [f32; 4],
    pub fog2: [f32; 4],
    pub file_from_world: [[f32; 4]; 4],
    pub file_rot: [[f32; 4]; 4],
    pub lm_moon_dir: [f32; 4],
    pub lm_moon_color: [f32; 4],
    pub lm_moon_channel: [f32; 4],
    pub lm: [f32; 4],
    pub pt: [f32; 4],
    pub pt_pos: [[f32; 4]; 8],
    pub pt_color: [[f32; 4]; 8],
    pub vol_to_local: [[[f32; 4]; 4]; 16],
    pub vol_scale: [[f32; 4]; 16],
    pub vol_offset: [[f32; 4]; 16],
    pub vol_bmin: [[f32; 4]; 16],
    pub vol_bmax: [[f32; 4]; 16],
    pub vol_inv_edge: [[f32; 4]; 16],
    pub vol_extend: [[f32; 4]; 16],
    pub env_to_local: [[f32; 4]; 4],
    pub env_to_world: [[f32; 4]; 4],
    pub env_box_min: [f32; 4],
    pub env_box_max: [f32; 4],
    pub env_sh: [f32; 4],
    pub game_sky: [f32; 4],
}

impl Default for WorldU {
    fn default() -> Self {
        Zeroable::zeroed()
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct MatU {
    pub color: [f32; 4],
    pub p: [f32; 4],
    pub glow: [f32; 4],
    pub p2: [f32; 4],
}

/// The fragment program of a draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Prog {
    Sky,
    GameSky,
    Map,
    Studio,
    Lightmap,
    Probes,
    Veil,
    Lit,
    /// A pickup's crystal (premultiplied, no depth write).
    Crystal,
}

impl Prog {
    fn entry(self) -> &'static str {
        match self {
            Prog::Sky => "fs_sky",
            Prog::GameSky => "fs_game_sky",
            Prog::Map => "fs_map",
            Prog::Studio => "fs_studio",
            Prog::Lightmap => "fs_lightmap",
            Prog::Probes => "fs_probes",
            Prog::Veil => "fs_veil",
            Prog::Lit => "fs_lit",
            Prog::Crystal => "fs_crystal",
        }
    }
    fn plain(self) -> bool {
        matches!(self, Prog::Map | Prog::Studio)
    }
    fn full_screen(self) -> bool {
        matches!(self, Prog::Sky | Prog::GameSky)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PipeKey {
    pub prog: Prog,
    pub blend: bool,
    pub cull: bool,
    pub format: wgpu::TextureFormat,
}

/// A layered surface's own bind group (group 2 of env/surface.rs) and which program it needs.
pub struct SurfMat {
    pub bind: wgpu::BindGroup,
    pub surface: huss_core::scene::Surface,
}

pub struct GpuMaterial {
    pub bind: wgpu::BindGroup,
    pub surf: Option<SurfMat>,
    pub alpha: Alpha,
    pub double_sided: bool,
    pub shading: Shading,
    /// A floor to stand on (the minimap frames and tones the floors).
    pub ground: bool,
}

/// A run of meshes sharing vertex and index buffers.
pub struct Chunk {
    /// plain: [pos, uv]; lit: [pos, normal, uv, lm uv, colour] (+ [uv1, blend, tangent] with layered surfaces)
    pub vbs: Vec<wgpu::Buffer>,
    pub ib: wgpu::Buffer,
}

#[derive(Debug, Clone, Copy)]
pub struct Draw {
    pub chunk: u32,
    pub base_vertex: i32,
    pub first: u32,
    pub count: u32,
    pub material: u32,
    pub lightmapped: bool,
}

pub struct GpuScene {
    pub lit: bool,
    pub chunks: Vec<Chunk>,
    pub draws: Vec<Draw>,
    pub materials: Vec<GpuMaterial>,
    /// The scene's textures (the effects' sprites draw with them).
    pub textures: Vec<Option<wgpu::TextureView>>,
    pub bytes: u64,
}

pub struct Shared {
    pub module: wgpu::ShaderModule,
    pub bgl0: wgpu::BindGroupLayout,
    pub bgl1: wgpu::BindGroupLayout,
    pub layout: wgpu::PipelineLayout,
    pub pipes: HashMap<PipeKey, wgpu::RenderPipeline>,
    pub view_buf: wgpu::Buffer,
    pub world_buf: wgpu::Buffer,
    pub repeat: wgpu::Sampler,
    pub clamp: wgpu::Sampler,
    pub white: wgpu::TextureView,
    pub black: wgpu::TextureView,
    pub zero_f: wgpu::TextureView,
    pub zero_3d: wgpu::TextureView,
    pub zero_3d8: wgpu::TextureView,
}

pub(crate) fn tex_entry(binding: u32, dim: wgpu::TextureViewDimension) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: dim,
            multisampled: false,
        },
        count: None,
    }
}

pub(crate) fn uniform_entry(binding: u32, dynamic: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        },
        count: None,
    }
}

pub fn texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    size: (u32, u32, u32),
    dim: wgpu::TextureDimension,
    format: wgpu::TextureFormat,
    levels: &[&[u8]],
) -> wgpu::Texture {
    let t = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: size.2 },
        mip_level_count: levels.len().max(1) as u32,
        sample_count: 1,
        dimension: dim,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let (bw, bh) = format.block_dimensions();
    let block_bytes = format.block_copy_size(None).unwrap_or(4);
    for (i, data) in levels.iter().enumerate() {
        let w = (size.0 >> i).max(1);
        let h = (size.1 >> i).max(1);
        let d = if dim == wgpu::TextureDimension::D3 { (size.2 >> i).max(1) } else { size.2 };
        let (pw, ph) = (w.div_ceil(bw) * bw, h.div_ceil(bh) * bh);
        let row = w.div_ceil(bw) * block_bytes;
        let rows = h.div_ceil(bh);
        let need = (row * rows * d) as usize;
        if data.len() < need {
            continue;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &t, mip_level: i as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &data[..need],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(rows) },
            wgpu::Extent3d { width: pw, height: ph, depth_or_array_layers: d },
        );
    }
    t
}

fn one_pixel(device: &wgpu::Device, queue: &wgpu::Queue, rgba: [u8; 4], dim: wgpu::TextureDimension, format: wgpu::TextureFormat) -> wgpu::TextureView {
    let data: Vec<u8> = if format == wgpu::TextureFormat::Rgba16Float { vec![0; 8] } else { rgba.to_vec() };
    texture(device, queue, "env 1px", (1, 1, 1), dim, format, &[&data]).create_view(&Default::default())
}

impl Shared {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Shared {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("env"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/env/env.wgsl").into()),
        });
        use wgpu::TextureViewDimension::{D2, D3};
        let sampler_entry = |b| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("env 0"),
            entries: &[
                uniform_entry(0, true),
                uniform_entry(1, false),
                sampler_entry(2),
                sampler_entry(3),
                tex_entry(4, D2),
                tex_entry(5, D2),
                tex_entry(6, D2),
                tex_entry(7, D3),
                tex_entry(8, D3),
                tex_entry(9, D2),
                tex_entry(10, D2),
            ],
        });
        let bgl1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("env material"),
            entries: &[uniform_entry(0, false), tex_entry(1, D2), tex_entry(2, D2), tex_entry(3, D2)],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("env"),
            bind_group_layouts: &[Some(&bgl0), Some(&bgl1)],
            immediate_size: 0,
        });
        let view_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("env views"),
            size: VIEW_STRIDE * VIEW_SLOTS,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let world_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("env world"),
            size: std::mem::size_of::<WorldU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = |mode: wgpu::AddressMode, aniso: u16| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("env"),
                address_mode_u: mode,
                address_mode_v: mode,
                address_mode_w: mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: aniso,
                ..Default::default()
            })
        };
        use wgpu::TextureDimension as Td;
        use wgpu::TextureFormat as Tf;
        Shared {
            module,
            layout,
            pipes: HashMap::new(),
            view_buf,
            world_buf,
            repeat: sampler(wgpu::AddressMode::Repeat, 4),
            clamp: sampler(wgpu::AddressMode::ClampToEdge, 1),
            white: one_pixel(device, queue, [255; 4], Td::D2, Tf::Rgba8Unorm),
            black: one_pixel(device, queue, [0, 0, 0, 255], Td::D2, Tf::Rgba8Unorm),
            zero_f: one_pixel(device, queue, [0; 4], Td::D2, Tf::Rgba16Float),
            zero_3d: one_pixel(device, queue, [0; 4], Td::D3, Tf::Rgba16Float),
            zero_3d8: one_pixel(device, queue, [0; 4], Td::D3, Tf::Rgba8Unorm),
            bgl0,
            bgl1,
        }
    }

    pub fn pipeline(&mut self, device: &wgpu::Device, key: PipeKey) -> &wgpu::RenderPipeline {
        if !self.pipes.contains_key(&key) {
            let p = self.make(device, key);
            self.pipes.insert(key, p);
        }
        &self.pipes[&key]
    }

    fn make(&self, device: &wgpu::Device, key: PipeKey) -> wgpu::RenderPipeline {
        let attr = |loc: u32, format: wgpu::VertexFormat| [wgpu::VertexAttribute { format, offset: 0, shader_location: loc }];
        let (a0, a1, a2, a3, a4) = (
            attr(0, wgpu::VertexFormat::Float32x3),
            attr(1, wgpu::VertexFormat::Float32x3),
            attr(2, wgpu::VertexFormat::Float32x2),
            attr(3, wgpu::VertexFormat::Float32x2),
            attr(4, wgpu::VertexFormat::Unorm8x4),
        );
        let uv1 = attr(1, wgpu::VertexFormat::Float32x2);
        let vb = |stride: u64, attributes| Some(wgpu::VertexBufferLayout { array_stride: stride, step_mode: wgpu::VertexStepMode::Vertex, attributes });
        let plain = [vb(12, &a0[..]), vb(8, &uv1[..])];
        let lit = [vb(12, &a0[..]), vb(12, &a1[..]), vb(8, &a2[..]), vb(8, &a3[..]), vb(4, &a4[..])];
        let (vs, buffers): (&str, &[Option<wgpu::VertexBufferLayout>]) = if key.prog.full_screen() {
            ("vs_sky", &[])
        } else if key.prog.plain() {
            ("vs_plain", &plain)
        } else {
            ("vs_lit", &lit)
        };
        let blend = if key.prog == Prog::Crystal {
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)
        } else if key.blend {
            Some(wgpu::BlendState::ALPHA_BLENDING)
        } else {
            None
        };
        let depth = if key.prog.full_screen() {
            wgpu::DepthStencilState {
                format: crate::scene::DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }
        } else {
            wgpu::DepthStencilState {
                format: crate::scene::DEPTH,
                depth_write_enabled: Some(!key.blend),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                // decals sit on walls (polygonOffset -1, -4)
                bias: if key.blend && key.prog != Prog::Crystal {
                    wgpu::DepthBiasState { constant: -4, slope_scale: -1.0, clamp: 0.0 }
                } else {
                    Default::default()
                },
            }
        };
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(key.prog.entry()),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState { module: &self.module, entry_point: Some(vs), buffers, compilation_options: Default::default() },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: if key.cull { Some(wgpu::Face::Back) } else { None },
                ..Default::default()
            },
            depth_stencil: Some(depth),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &self.module,
                entry_point: Some(key.prog.entry()),
                targets: &[Some(wgpu::ColorTargetState { format: key.format, blend, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        })
    }
}

/// Box-filtered mip chain of an RGBA8 image (WebGL's generateMipmap on raw values).
pub fn rgba_mips(w: u32, h: u32, data: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![data.to_vec()];
    let (mut cw, mut ch) = (w, h);
    while cw > 1 || ch > 1 {
        let (nw, nh) = ((cw / 2).max(1), (ch / 2).max(1));
        let src = out.last().unwrap();
        let mut dst = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut s = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(cw - 1);
                        let sy = (y * 2 + dy).min(ch - 1);
                        s += src[((sy * cw + sx) * 4 + c) as usize] as u32;
                    }
                    dst[((y * nw + x) * 4 + c) as usize] = ((s + 2) / 4) as u8;
                }
            }
        }
        out.push(dst);
        cw = nw;
        ch = nh;
    }
    out
}

/// A map texture on the GPU: BC blocks as they are (with their mips) or RGBA8 with box mips.
pub fn upload_scene_texture(device: &wgpu::Device, queue: &wgpu::Queue, t: &SceneTexture, bc_ok: bool) -> Option<wgpu::Texture> {
    let first = t.levels.first()?;
    if t.format.is_bc() {
        if !bc_ok {
            return None;
        }
        let format = match t.format {
            TexFormat::Bc1 => wgpu::TextureFormat::Bc1RgbaUnorm,
            TexFormat::Bc2 => wgpu::TextureFormat::Bc2RgbaUnorm,
            _ => wgpu::TextureFormat::Bc3RgbaUnorm,
        };
        if first.width % 4 != 0 || first.height % 4 != 0 {
            return None;
        }
        // a chain that stops early is cut to its first level (the GPU wants whole chains or one level)
        let full = (first.width.max(first.height) as f32).log2().floor() as usize + 1;
        let take = if t.levels.len() >= full { full } else { 1 };
        let levels: Vec<&[u8]> = t.levels.iter().take(take).map(|l| l.data.as_slice()).collect();
        return Some(texture(device, queue, "map", (first.width, first.height, 1), wgpu::TextureDimension::D2, format, &levels));
    }
    let mips = rgba_mips(first.width, first.height, &first.data);
    let levels: Vec<&[u8]> = mips.iter().map(|m| m.as_slice()).collect();
    Some(texture(device, queue, "map", (first.width, first.height, 1), wgpu::TextureDimension::D2, wgpu::TextureFormat::Rgba8Unorm, &levels))
}

pub(crate) fn buffer(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, usage: wgpu::BufferUsages, data: &[u8]) -> wgpu::Buffer {
    let size = (data.len() as u64).div_ceil(4) * 4;
    let b = device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: size.max(4), usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    if !data.is_empty() {
        if data.len() % 4 == 0 {
            queue.write_buffer(&b, 0, data);
        } else {
            let mut d = data.to_vec();
            d.resize(size as usize, 0);
            queue.write_buffer(&b, 0, &d);
        }
    }
    b
}

/// Most bytes of vertex data per chunk.
const CHUNK_BYTES: usize = 96 << 20;

impl GpuScene {
    /// Uploads a scene. `lit`: the Deadlock vertex layout (normals, lightmap UVs, colours); else positions + UVs.
    /// `surf_layout`: group 2 of the layered surfaces (lit scenes), else they are drawn by their first layer.
    pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, shared: &Shared, s: &Scene, lit: bool, bc_ok: bool, surf_layout: Option<&wgpu::BindGroupLayout>) -> GpuScene {
        let mut bytes = 0u64;
        let textures: Vec<Option<wgpu::TextureView>> = s
            .textures
            .iter()
            .map(|t| {
                let tex = upload_scene_texture(device, queue, t, bc_ok);
                if tex.is_some() {
                    bytes += t.levels.iter().map(|l| l.data.len() as u64).sum::<u64>();
                }
                tex.map(|t| t.create_view(&Default::default()))
            })
            .collect();
        let view_of = |i: Option<u32>, fallback: &wgpu::TextureView| -> wgpu::TextureView {
            i.and_then(|i| textures.get(i as usize).cloned().flatten()).unwrap_or_else(|| fallback.clone())
        };
        let materials: Vec<GpuMaterial> = s
            .materials
            .iter()
            .map(|m| {
                let has_tex = m.texture.and_then(|i| textures.get(i as usize)).is_some_and(|t| t.is_some());
                let cutoff = match m.alpha {
                    Alpha::Cutout => m.cutoff,
                    _ => -1.0,
                };
                // League: the cut applies to textures with alpha only (game.rs sets Cutout for those)
                let glow = m.glow.filter(|g| g.scale > 0.0);
                let u = MatU {
                    color: m.color,
                    p: [cutoff, m.vertex_colors as u32 as f32, glow.is_some() as u32 as f32, (m.orm.is_some() && has_tex) as u32 as f32],
                    glow: glow.map_or([0.0; 4], |g| [g.tint[0], g.tint[1], g.tint[2], g.scale]),
                    p2: [glow.map_or(1.0, |g| g.albedo), m.roughness, m.metalness, 0.0],
                };
                let ub = buffer(device, queue, "env material", wgpu::BufferUsages::UNIFORM, bytemuck::bytes_of(&u));
                let albedo = view_of(m.texture, &shared.white);
                let glow_v = view_of(glow.and_then(|g| g.texture), &shared.white);
                let orm = view_of(m.orm, &shared.white);
                let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("env material"),
                    layout: &shared.bgl1,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&albedo) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&glow_v) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&orm) },
                    ],
                });
                let surf = m.surface.as_ref().zip(surf_layout).map(|(sf, layout)| {
                    let mut p = [[0f32; 4]; huss_core::scene::SURFACE_PARAMS];
                    for (d, v) in p.iter_mut().zip(&sf.params) {
                        *d = *v;
                    }
                    // the engine's own: alpha test and opacity (MeshBasicMaterial opacity, no map)
                    p[62] = [cutoff, m.color[3], 0.0, 0.0];
                    let ub = buffer(device, queue, "env surface", wgpu::BufferUsages::UNIFORM, bytemuck::cast_slice(&p));
                    let views: Vec<wgpu::TextureView> = sf
                        .textures
                        .iter()
                        .map(|&t| match t {
                            huss_core::scene::SURFACE_BLACK => shared.black.clone(),
                            t if t >= 0 => view_of(Some(t as u32), &shared.white),
                            _ => shared.white.clone(),
                        })
                        .collect();
                    let mut entries = vec![wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() }];
                    for (i, v) in views.iter().enumerate() {
                        entries.push(wgpu::BindGroupEntry { binding: 1 + i as u32, resource: wgpu::BindingResource::TextureView(v) });
                    }
                    SurfMat { bind: device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("env surface"), layout, entries: &entries }), surface: sf.clone() }
                });
                GpuMaterial { bind, surf, alpha: m.alpha, double_sided: m.double_sided, shading: m.shading, ground: m.ground }
            })
            .collect();

        // vertex data in chunks
        let mut chunks = Vec::new();
        let mut draws = Vec::new();
        let streams = lit && materials.iter().any(|m| m.surf.is_some());
        let per_vertex = if streams { 84 } else if lit { 44 } else { 20 };
        let mut i = 0;
        while i < s.meshes.len() {
            let mut pos: Vec<u8> = Vec::new();
            let mut nrm: Vec<u8> = Vec::new();
            let mut uv: Vec<u8> = Vec::new();
            let mut lm: Vec<u8> = Vec::new();
            let mut col: Vec<u8> = Vec::new();
            let mut uv1: Vec<u8> = Vec::new();
            let mut gb: Vec<u8> = Vec::new();
            let mut tan: Vec<u8> = Vec::new();
            let mut idx: Vec<u8> = Vec::new();
            let mut verts = 0usize;
            let chunk = chunks.len() as u32;
            while i < s.meshes.len() {
                let m = &s.meshes[i];
                let n = m.positions.len();
                if verts > 0 && (verts + n) * per_vertex > CHUNK_BYTES {
                    break;
                }
                let first = (idx.len() / 4) as u32;
                pos.extend_from_slice(bytemuck::cast_slice(&m.positions));
                if m.uvs.len() == n {
                    uv.extend_from_slice(bytemuck::cast_slice(&m.uvs));
                } else {
                    uv.resize(uv.len() + n * 8, 0);
                }
                if lit {
                    if m.normals.len() == n {
                        nrm.extend_from_slice(bytemuck::cast_slice(&m.normals));
                    } else {
                        for _ in 0..n {
                            nrm.extend_from_slice(bytemuck::bytes_of(&[0f32, 1.0, 0.0]));
                        }
                    }
                    if m.uvs2.len() == n {
                        lm.extend_from_slice(bytemuck::cast_slice(&m.uvs2));
                    } else {
                        lm.resize(lm.len() + n * 8, 0);
                    }
                    if m.colors.len() == n {
                        col.extend_from_slice(bytemuck::cast_slice(&m.colors));
                    } else {
                        col.resize(col.len() + n * 4, 255);
                    }
                }
                if streams {
                    if m.uv1.len() == n {
                        uv1.extend_from_slice(bytemuck::cast_slice(&m.uv1));
                    } else if m.uvs.len() == n {
                        uv1.extend_from_slice(bytemuck::cast_slice(&m.uvs));
                    } else {
                        uv1.resize(uv1.len() + n * 8, 0);
                    }
                    if m.blend.len() == n {
                        gb.extend_from_slice(bytemuck::cast_slice(&m.blend));
                    } else {
                        gb.resize(gb.len() + n * 16, 0);
                    }
                    if m.tangents.len() == n {
                        tan.extend_from_slice(bytemuck::cast_slice(&m.tangents));
                    } else {
                        for _ in 0..n {
                            tan.extend_from_slice(bytemuck::bytes_of(&[1f32, 0.0, 0.0, 1.0]));
                        }
                    }
                }
                idx.extend_from_slice(bytemuck::cast_slice(&m.indices));
                for sm in &m.submeshes {
                    if (sm.material as usize) < materials.len() && sm.count > 0 {
                        draws.push(Draw {
                            chunk,
                            base_vertex: verts as i32,
                            first: first + sm.start,
                            count: sm.count,
                            material: sm.material,
                            lightmapped: m.uvs2.len() == n && n > 0,
                        });
                    }
                }
                verts += n;
                i += 1;
            }
            let usage = wgpu::BufferUsages::VERTEX;
            let mut vbs = vec![buffer(device, queue, "env pos", usage, &pos)];
            if lit {
                vbs.push(buffer(device, queue, "env normal", usage, &nrm));
                vbs.push(buffer(device, queue, "env uv", usage, &uv));
                vbs.push(buffer(device, queue, "env lm uv", usage, &lm));
                vbs.push(buffer(device, queue, "env colour", usage, &col));
                if streams {
                    vbs.push(buffer(device, queue, "env uv1", usage, &uv1));
                    vbs.push(buffer(device, queue, "env blend", usage, &gb));
                    vbs.push(buffer(device, queue, "env tangent", usage, &tan));
                }
            } else {
                vbs.push(buffer(device, queue, "env uv", usage, &uv));
            }
            bytes += (pos.len() + nrm.len() + uv.len() + lm.len() + col.len() + uv1.len() + gb.len() + tan.len() + idx.len()) as u64;
            let ib = buffer(device, queue, "env index", wgpu::BufferUsages::INDEX, &idx);
            chunks.push(Chunk { vbs, ib });
        }
        // opaque first, see-through after (three.js draws transparent objects last)
        draws.sort_by_key(|d| (materials[d.material as usize].alpha == Alpha::Blend || materials[d.material as usize].shading == Shading::Veil) as u8);
        GpuScene { lit, chunks, draws, materials, textures, bytes }
    }
}
