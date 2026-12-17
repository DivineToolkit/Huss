//! The interactive view: the character drawn with MSAA into the window surface.

use crate::camera::Orbit;
use crate::gpu::Gpu;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use huss_core::model::{Alpha, Image, Model};
use wgpu::util::DeviceExt;

const SAMPLES: u32 = 4;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    pos: [f32; 3],
    nor: [f32; 3],
    uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    view: [[f32; 4]; 4],
    eye: [f32; 4],
    key: [f32; 4],
    fill: [f32; 4],
    look: [f32; 4],
}

struct GpuPart {
    start: u32,
    count: u32,
    visible: bool,
    two_sided: bool,
    bind: wgpu::BindGroup,
}

struct GpuModel {
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    parts: Vec<GpuPart>,
    min: Vec3,
    max: Vec3,
}

pub struct Viewport {
    pipeline: wgpu::RenderPipeline,
    pipeline_two_sided: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    part_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    blank: wgpu::TextureView,
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
    size: (u32, u32),
    model: Option<GpuModel>,
    pub camera: Orbit,
}

fn target(device: &wgpu::Device, w: u32, h: u32, format: wgpu::TextureFormat, label: &str) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: SAMPLES,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default())
}

/// Box-filtered mip chain (RGBA8), largest first.
fn mips(img: &Image) -> Vec<(u32, u32, Vec<u8>)> {
    let mut out = vec![(img.width, img.height, img.rgba.clone())];
    loop {
        let (w, h, src) = out.last().unwrap();
        let (w, h) = (*w, *h);
        if w == 1 && h == 1 {
            break;
        }
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut dst = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(w - 1);
                        let sy = (y * 2 + dy).min(h - 1);
                        sum += src[((sy * w + sx) * 4 + c) as usize] as u32;
                    }
                    dst[((y * nw + x) * 4 + c) as usize] = ((sum + 2) / 4) as u8;
                }
            }
        }
        out.push((nw, nh, dst));
    }
    out
}

fn upload_image(gpu: &Gpu, img: &Image) -> wgpu::TextureView {
    let levels = mips(img);
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("texture"),
        size: wgpu::Extent3d { width: img.width.max(1), height: img.height.max(1), depth_or_array_layers: 1 },
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    for (level, (w, h, data)) in levels.iter().enumerate() {
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: level as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(*h) },
            wgpu::Extent3d { width: *w, height: *h, depth_or_array_layers: 1 },
        );
    }
    tex.create_view(&Default::default())
}

impl Viewport {
    pub fn new(gpu: &Gpu) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("model"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/model.wgsl").into()),
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let part_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("part"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("model"),
            bind_group_layouts: &[Some(&globals_layout), Some(&part_layout)],
            immediate_size: 0,
        });
        let make = |cull: Option<wgpu::Face>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("model"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2],
                    })],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    targets: &[Some(gpu.config.format.into())],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState { cull_mode: cull, front_face: wgpu::FrontFace::Ccw, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
                multiview_mask: None,
                cache: None,
            })
        };
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("texture"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        // Untextured parts are #8a8794, like 1.2.7.
        let blank = upload_image(gpu, &Image { width: 1, height: 1, has_alpha: false, linear: false, rgba: vec![0x8a, 0x87, 0x94, 255] });
        let (w, h) = (gpu.config.width, gpu.config.height);
        Self {
            pipeline: make(Some(wgpu::Face::Back)),
            pipeline_two_sided: make(None),
            globals,
            globals_bind,
            part_layout,
            sampler,
            blank,
            msaa: target(device, w, h, gpu.config.format, "msaa"),
            depth: target(device, w, h, DEPTH, "depth"),
            size: (w, h),
            model: None,
            camera: Orbit::default(),
        }
    }

    fn aspect(&self) -> f32 {
        self.size.0 as f32 / self.size.1.max(1) as f32
    }

    pub fn resize(&mut self, gpu: &Gpu) {
        let (w, h) = (gpu.config.width, gpu.config.height);
        if (w, h) != self.size {
            self.msaa = target(&gpu.device, w, h, gpu.config.format, "msaa");
            self.depth = target(&gpu.device, w, h, DEPTH, "depth");
            self.size = (w, h);
        }
    }

    pub fn set_model(&mut self, gpu: &Gpu, m: &Model) {
        let device = &gpu.device;
        let verts: Vec<Vertex> = (0..m.positions.len())
            .map(|i| Vertex { pos: m.positions[i], nor: m.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]), uv: m.uvs.get(i).copied().unwrap_or([0.0; 2]) })
            .collect();
        let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("vertices"), contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("indices"), contents: bytemuck::cast_slice(&m.indices), usage: wgpu::BufferUsages::INDEX });
        let views: Vec<wgpu::TextureView> = m.images.iter().map(|img| upload_image(gpu, img)).collect();
        let parts = m
            .parts
            .iter()
            .map(|p| {
                let view = p.texture.and_then(|t| views.get(t as usize)).unwrap_or(&self.blank);
                let cutoff = if p.alpha == Alpha::Cutout { p.cutoff } else { 0.0 };
                let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("part"),
                    contents: bytemuck::cast_slice(&[cutoff, p.texture.is_some() as u32 as f32, 0.0, 0.0]),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("part"),
                    layout: &self.part_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                        wgpu::BindGroupEntry { binding: 2, resource: params.as_entire_binding() },
                    ],
                });
                let start = p.start_index.min(m.indices.len() as u32);
                let count = p.index_count.min(m.indices.len() as u32 - start);
                GpuPart { start, count, visible: p.visible, two_sided: p.double_sided, bind }
            })
            .collect();
        let (lo, hi) = m.body_bounds();
        let (min, max) = (Vec3::from(lo), Vec3::from(hi));
        self.camera = Orbit::default();
        self.camera.frame(min, max, self.aspect());
        self.model = Some(GpuModel { vbuf, ibuf, parts, min, max });
    }

    pub fn reset_camera(&mut self) {
        if let Some(m) = &self.model {
            let (min, max) = (m.min, m.max);
            self.camera = Orbit::default();
            self.camera.frame(min, max, self.aspect());
        }
    }

    /// Draw every part from both sides (1.2.7 Model > Double sided).
    pub fn set_double_sided(&mut self, on: bool, m: &Model) {
        if let Some(g) = self.model.as_mut() {
            for (gp, p) in g.parts.iter_mut().zip(&m.parts) {
                gp.two_sided = on || p.double_sided;
            }
        }
    }

    pub fn set_part_visible(&mut self, part: usize, visible: bool) {
        if let Some(p) = self.model.as_mut().and_then(|m| m.parts.get_mut(part)) {
            p.visible = visible;
        }
    }

    pub fn render(&mut self, gpu: &mut Gpu) -> Result<(), String> {
        let Some(frame) = gpu.frame()? else { return Ok(()) };
        self.resize(gpu);
        let cam = &self.camera;
        let view = cam.view();
        let view_proj = cam.proj(self.aspect()) * view;
        // Key light: 1.2.7 default azimuth -35°, elevation 35°, following the camera.
        let dir = |az: f32, el: f32| {
            let (a, e) = (az.to_radians() + cam.yaw, el.to_radians());
            Vec3::new(a.sin() * e.cos(), e.sin(), a.cos() * e.cos()).normalize()
        };
        let g = Globals {
            view_proj: view_proj.to_cols_array_2d(),
            view: view.to_cols_array_2d(),
            eye: cam.eye().extend(1.0).to_array(),
            key: dir(-35.0, 35.0).extend(1.0).to_array(),
            fill: dir(120.0, 10.0).extend(0.2).to_array(),
            look: [0.6, 0.5, 0.25, 3.0],
        };
        gpu.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));

        let out = frame.texture.create_view(&Default::default());
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewport"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.msaa,
                    resolve_target: Some(&out),
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.043, g: 0.035, b: 0.071, a: 1.0 }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            if let Some(m) = &self.model {
                pass.set_bind_group(0, &self.globals_bind, &[]);
                pass.set_vertex_buffer(0, m.vbuf.slice(..));
                pass.set_index_buffer(m.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                for p in m.parts.iter().filter(|p| p.visible && p.count > 0) {
                    pass.set_pipeline(if p.two_sided { &self.pipeline_two_sided } else { &self.pipeline });
                    pass.set_bind_group(1, &p.bind, &[]);
                    pass.draw_indexed(p.start..p.start + p.count, 0, 0..1);
                }
            }
        }
        gpu.queue.submit([enc.finish()]);
        gpu.queue.present(frame);
        Ok(())
    }
}
