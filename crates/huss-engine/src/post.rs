//! Render targets and the full-screen passes of cine.js (accumulate, resolve, bloom / soft /
//! mist pyramids, the final grade, whole-frame finishes, and the background's lens blur).

use std::collections::HashMap;

pub const HALF: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const UNIFORM_STRIDE: u64 = 512;
const UNIFORM_SLOTS: u64 = 128;

/// A colour target that passes can also read.
pub struct Rt {
    pub tex: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub w: u32,
    pub h: u32,
    pub format: wgpu::TextureFormat,
}

impl Rt {
    pub fn new(
        device: &wgpu::Device,
        w: u32,
        h: u32,
        format: wgpu::TextureFormat,
        samples: u32,
        extra: wgpu::TextureUsages,
        label: &str,
    ) -> Rt {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | if samples > 1 {
                wgpu::TextureUsages::empty()
            } else {
                wgpu::TextureUsages::TEXTURE_BINDING
            }
            | extra;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w.max(1),
                height: h.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&Default::default());
        Rt {
            tex,
            view,
            w: w.max(1),
            h: h.max(1),
            format,
        }
    }
}

/// cine.js makeTargets: one set per picture size.
pub struct Targets {
    pub width: u32,
    pub height: u32,
    pub msaa: u32,
    /// MSAA colour the scene is drawn into (preview); export draws straight into `scene`.
    pub scene_msaa: Option<Rt>,
    pub scene: Rt,
    pub depth: wgpu::TextureView,
    pub accum: Rt,
    pub comp: Rt,
    pub bloom: Vec<Rt>,
    pub soft: Vec<Rt>,
    pub mist: Vec<Rt>,
    /// RGBA8 straight-alpha result for read-back (stills, thumbnails, video frames).
    pub out: Option<Rt>,
    /// Whole-frame finishes (only with a background): frame, halation pyramid, streak pair.
    pub frame: Option<(Rt, Vec<Rt>, Vec<Rt>)>,
    /// The background layer (wave 2): colour + depth drawn by the environment, blurred copies.
    pub env: Option<EnvTargets>,
}

pub struct EnvTargets {
    pub color: Rt,
    pub depth: wgpu::Texture,
    pub depth_view: wgpu::TextureView,
    pub a: Rt,
    pub b: Rt,
    pub soft: Vec<Rt>,
    pub bloom: Vec<Rt>,
    /// Which one holds the finished (blurred) background.
    pub out_is_b: Option<bool>,
}

impl Targets {
    pub fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        msaa: u32,
        accum_format: wgpu::TextureFormat,
    ) -> Targets {
        let scene_msaa = (msaa > 1).then(|| {
            Rt::new(
                device,
                width,
                height,
                crate::scene::SCENE_FORMAT,
                msaa,
                wgpu::TextureUsages::empty(),
                "scene msaa",
            )
        });
        let depth = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("scene depth"),
                size: wgpu::Extent3d {
                    width: width.max(1),
                    height: height.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: msaa.max(1),
                dimension: wgpu::TextureDimension::D2,
                format: crate::scene::DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let mut bloom = Vec::new();
        let mut soft = Vec::new();
        let (mut w, mut h) = (width >> 1, height >> 1);
        let mut i = 0;
        while i < 10 && w >= 8 && h >= 8 {
            bloom.push(Rt::new(
                device,
                w,
                h,
                HALF,
                1,
                wgpu::TextureUsages::empty(),
                "bloom",
            ));
            soft.push(Rt::new(
                device,
                w,
                h,
                HALF,
                1,
                wgpu::TextureUsages::empty(),
                "soft",
            ));
            i += 1;
            w >>= 1;
            h >>= 1;
        }
        let mist = [1, 2, 3]
            .iter()
            .map(|k| {
                Rt::new(
                    device,
                    (width >> k).max(4),
                    (height >> k).max(4),
                    HALF,
                    1,
                    wgpu::TextureUsages::empty(),
                    "mist",
                )
            })
            .collect();
        Targets {
            width,
            height,
            msaa,
            scene_msaa,
            scene: Rt::new(
                device,
                width,
                height,
                crate::scene::SCENE_FORMAT,
                1,
                wgpu::TextureUsages::empty(),
                "scene",
            ),
            depth,
            accum: Rt::new(
                device,
                width,
                height,
                accum_format,
                1,
                wgpu::TextureUsages::empty(),
                "accum",
            ),
            comp: Rt::new(
                device,
                width,
                height,
                HALF,
                1,
                wgpu::TextureUsages::empty(),
                "comp",
            ),
            bloom,
            soft,
            mist,
            out: None,
            frame: None,
            env: None,
        }
    }

    pub fn ensure_out(&mut self, device: &wgpu::Device) {
        if self.out.is_none() {
            self.out = Some(Rt::new(
                device,
                self.width,
                self.height,
                wgpu::TextureFormat::Rgba8Unorm,
                1,
                wgpu::TextureUsages::COPY_SRC,
                "out",
            ));
        }
    }

    pub fn ensure_frame(&mut self, device: &wgpu::Device) {
        if self.frame.is_none() {
            let (w, h) = (self.width, self.height);
            let frame = Rt::new(device, w, h, HALF, 1, wgpu::TextureUsages::empty(), "frame");
            let hal = (1..=6)
                .map(|k| {
                    Rt::new(
                        device,
                        (w >> k).max(4),
                        (h >> k).max(4),
                        HALF,
                        1,
                        wgpu::TextureUsages::empty(),
                        "halation",
                    )
                })
                .collect();
            let streak = (0..2)
                .map(|_| {
                    Rt::new(
                        device,
                        (w >> 2).max(4),
                        (h >> 3).max(4),
                        HALF,
                        1,
                        wgpu::TextureUsages::empty(),
                        "streak",
                    )
                })
                .collect();
            self.frame = Some((frame, hal, streak));
        }
    }

    /// The background layer's targets, made on first use (cine.js renderEnv).
    pub fn ensure_env(&mut self, device: &wgpu::Device) -> &mut EnvTargets {
        if self.env.is_none() {
            let (w, h) = (self.width, self.height);
            let depth = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("env depth"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::scene::DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let depth_view = depth.create_view(&Default::default());
            let e = wgpu::TextureUsages::empty();
            self.env = Some(EnvTargets {
                color: Rt::new(device, w, h, HALF, 1, e, "env"),
                depth,
                depth_view,
                a: Rt::new(device, w, h, HALF, 1, e, "env a"),
                b: Rt::new(device, w, h, HALF, 1, e, "env b"),
                soft: [2, 3, 4]
                    .iter()
                    .map(|k| {
                        Rt::new(
                            device,
                            (w >> k).max(4),
                            (h >> k).max(4),
                            HALF,
                            1,
                            e,
                            "env soft",
                        )
                    })
                    .collect(),
                bloom: [1, 2, 3, 4, 5]
                    .iter()
                    .map(|k| {
                        Rt::new(
                            device,
                            (w >> k).max(4),
                            (h >> k).max(4),
                            HALF,
                            1,
                            e,
                            "env bloom",
                        )
                    })
                    .collect(),
                out_is_b: None,
            });
        }
        self.env.as_mut().unwrap()
    }
}

/// Pass sources: (name, needs a sampler, WGSL).
const PASSES: [(&str, bool, &str); 12] = [
    ("accum", false, include_str!("shaders/post/accum.wgsl")),
    ("resolve", false, include_str!("shaders/post/resolve.wgsl")),
    (
        "bloom_pre",
        true,
        include_str!("shaders/post/bloom_pre.wgsl"),
    ),
    (
        "game_bloom_pre",
        true,
        include_str!("shaders/post/game_bloom_pre.wgsl"),
    ),
    ("down", true, include_str!("shaders/post/down.wgsl")),
    ("up", true, include_str!("shaders/post/up.wgsl")),
    ("final", true, include_str!("shaders/post/final.wgsl")),
    (
        "frame_bright",
        true,
        include_str!("shaders/post/frame_bright.wgsl"),
    ),
    ("streak", true, include_str!("shaders/post/streak.wgsl")),
    ("frame", true, include_str!("shaders/post/frame.wgsl")),
    ("env_blur", true, include_str!("shaders/post/env_blur.wgsl")),
    (
        "env_smooth",
        true,
        include_str!("shaders/post/env_smooth.wgsl"),
    ),
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Blend {
    None,
    Additive,
}

pub struct Post {
    modules: HashMap<&'static str, wgpu::ShaderModule>,
    pipelines: HashMap<(&'static str, wgpu::TextureFormat, Blend), wgpu::RenderPipeline>,
    pub linear: wgpu::Sampler,
    pub black: wgpu::TextureView,
    uniforms: wgpu::Buffer,
    slot: u64,
}

impl Post {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Post {
        let black_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("black"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HALF,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &black_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[0u8; 8],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        Post {
            modules: HashMap::new(),
            pipelines: HashMap::new(),
            linear: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("post"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            black: black_tex.create_view(&Default::default()),
            uniforms: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("post uniforms"),
                size: UNIFORM_STRIDE * UNIFORM_SLOTS,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            slot: 0,
        }
    }

    /// Call at the start of every command encoder: the uniform slots are reused per submit.
    pub fn begin(&mut self) {
        self.slot = 0;
    }

    fn pipeline(
        &mut self,
        device: &wgpu::Device,
        name: &'static str,
        format: wgpu::TextureFormat,
        blend: Blend,
    ) -> &wgpu::RenderPipeline {
        let key = (name, format, blend);
        if !self.pipelines.contains_key(&key) {
            let module = self.modules.entry(name).or_insert_with(|| {
                let src = PASSES.iter().find(|p| p.0 == name).unwrap().2;
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(name),
                    source: wgpu::ShaderSource::Wgsl(
                        format!("{}\n{}", include_str!("shaders/post/common.wgsl"), src).into(),
                    ),
                })
            });
            let add = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            };
            let p = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: None,
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: (blend == Blend::Additive).then_some(wgpu::BlendState {
                            color: add,
                            alpha: add,
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
            self.pipelines.insert(key, p);
        }
        &self.pipelines[&key]
    }

    /// One full-screen pass into `target`. `load` keeps what the target holds (additive passes onto it).
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        name: &'static str,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        blend: Blend,
        clear: bool,
        textures: &[&wgpu::TextureView],
        uniform: &[[f32; 4]],
    ) {
        let sampler = PASSES.iter().find(|p| p.0 == name).unwrap().1;
        let slot = self.slot % UNIFORM_SLOTS;
        self.slot += 1;
        let offset = slot * UNIFORM_STRIDE;
        let bytes: &[u8] = bytemuck::cast_slice(uniform);
        queue.write_buffer(&self.uniforms, offset, bytes);
        let size = (bytes.len() as u64).max(16);
        let linear = self.linear.clone();
        let uniforms = self.uniforms.clone();
        let pipeline = self.pipeline(device, name, format, blend);
        let mut entries: Vec<wgpu::BindGroupEntry> = textures
            .iter()
            .enumerate()
            .map(|(i, t)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: wgpu::BindingResource::TextureView(t),
            })
            .collect();
        let mut b = textures.len() as u32;
        if sampler {
            entries.push(wgpu::BindGroupEntry {
                binding: b,
                resource: wgpu::BindingResource::Sampler(&linear),
            });
            b += 1;
        }
        entries.push(wgpu::BindGroupEntry {
            binding: b,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &uniforms,
                offset,
                size: wgpu::BufferSize::new(size),
            }),
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(name),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(name),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: if clear {
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }

    /// DOWN_FRAG from `src` into `dst`.
    pub fn down(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        src: &Rt,
        dst: &Rt,
    ) {
        let texel = [1.0 / src.w as f32, 1.0 / src.h as f32, 0.0, 0.0];
        self.run(
            device,
            queue,
            enc,
            "down",
            &dst.view,
            dst.format,
            Blend::None,
            true,
            &[&src.view],
            &[texel],
        );
    }

    /// cine.js blurChain: list[0] holds the source; every level ends up summed into list[0].
    pub fn blur_chain(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        list: &[Rt],
    ) {
        for i in 1..list.len() {
            self.down(device, queue, enc, &list[i - 1], &list[i]);
        }
        for i in (0..list.len().saturating_sub(1)).rev() {
            let src = &list[i + 1];
            let texel = [1.0 / src.w as f32, 1.0 / src.h as f32, 0.0, 0.0];
            self.run(
                device,
                queue,
                enc,
                "up",
                &list[i].view,
                list[i].format,
                Blend::Additive,
                false,
                &[&src.view],
                &[texel],
            );
        }
    }
}
