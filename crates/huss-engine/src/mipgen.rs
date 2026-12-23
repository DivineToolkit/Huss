//! Mip chains built on the GPU, byte for byte what the CPU box filter (`scene::mips`) made: building them in the
//! page took most of a model's upload (a ZZZ mod's 4K maps: 0.6 s of a 1 s upload).
//!
//! Each level is a render pass that reads the level above it. Data maps average their four bytes as integers;
//! sRGB colour averages in linear light with the same table and the same float sums as the CPU, but the float
//! additions are done in integers (round to nearest even, as an IEEE f32 add rounds), so no GPU compiler or driver
//! can change a result by reordering or fusing them.

/// The texture format mips are written in; an sRGB map is sampled through an `Rgba8UnormSrgb` view of it.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub struct Mipper {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    tables: wgpu::Buffer,
    /// x = 1 for sRGB colour, 0 for data
    modes: [wgpu::Buffer; 2],
}

/// The level count of a full chain for a `w` x `h` image (down to 1 x 1).
pub fn level_count(w: u32, h: u32) -> u32 {
    32 - w.max(h).max(1).leading_zeros()
}

const SHADER: &str = r#"
struct Tables { lut: array<u32, 256>, steps: array<u32, 256> }
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<storage, read> tab: Tables;
@group(0) @binding(2) var<uniform> mode: vec4<u32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

// a + b for non-negative finite normal floats (or zero) as bit patterns, rounded to nearest even
fn fadd(x: u32, y: u32) -> u32 {
    if (x == 0u) { return y; }
    if (y == 0u) { return x; }
    let a = max(x, y);
    let b = min(x, y);
    var ea = a >> 23u;
    let eb = b >> 23u;
    let ma = ((a & 0x7fffffu) | 0x800000u) << 7u;
    let mb = ((b & 0x7fffffu) | 0x800000u) << 7u;
    let d = ea - eb;
    var mbs = 0u;
    if (d >= 31u) {
        mbs = 1u;
    } else {
        mbs = mb >> d;
        if ((mbs << d) != mb) { mbs = mbs | 1u; }
    }
    var s = ma + mbs;
    if ((s & 0x80000000u) != 0u) {
        s = (s >> 1u) | (s & 1u);
        ea = ea + 1u;
    }
    var m = s >> 7u;
    let r = s & 0x7fu;
    if (r > 0x40u || (r == 0x40u && (m & 1u) == 1u)) { m = m + 1u; }
    if (m == 0x1000000u) {
        m = m >> 1u;
        ea = ea + 1u;
    }
    return (ea << 23u) | (m & 0x7fffffu);
}

// the sRGB byte of a linear value: how many of the steps are at or below it
fn srgb8(c: u32) -> u32 {
    var lo = 0u;
    var hi = 255u;
    loop {
        if (lo >= hi) { break; }
        let mid = (lo + hi) / 2u;
        if (tab.steps[mid] <= c) { lo = mid + 1u; } else { hi = mid; }
    }
    return lo;
}

fn texel(p: vec2<i32>) -> vec4<u32> {
    return vec4<u32>(round(textureLoad(src, p, 0) * 255.0));
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let s = vec2<i32>(textureDimensions(src)) - 1;
    let x = i32(pos.x) * 2;
    let y = i32(pos.y) * 2;
    let t0 = texel(vec2<i32>(min(x, s.x), min(y, s.y)));
    let t1 = texel(vec2<i32>(min(x + 1, s.x), min(y, s.y)));
    let t2 = texel(vec2<i32>(min(x, s.x), min(y + 1, s.y)));
    let t3 = texel(vec2<i32>(min(x + 1, s.x), min(y + 1, s.y)));
    var out = (t0 + t1 + t2 + t3 + 2u) / 4u;
    if (mode.x == 1u) {
        for (var c = 0; c < 3; c++) {
            let sum = fadd(fadd(fadd(tab.lut[t0[c]], tab.lut[t1[c]]), tab.lut[t2[c]]), tab.lut[t3[c]]);
            // times 0.25: two off the exponent (every non-zero sum is a normal float well above 2^-120)
            var q = 0u;
            if (sum != 0u) { q = sum - (2u << 23u); }
            out[c] = srgb8(q);
        }
    }
    return vec4<f32>(out) / 255.0;
}
"#;

impl Mipper {
    /// `lut`: each sRGB byte in linear light; `steps`: for each byte k (1..=255) the smallest linear value that
    /// becomes k or more (scene.rs `srgb_lut`, `srgb8_steps`). Both are non-negative, so their bit patterns order
    /// like the floats.
    pub fn new(device: &wgpu::Device, lut: &[f32; 256], steps: &[f32; 255]) -> Self {
        use wgpu::util::DeviceExt;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("mips"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mips"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("mips"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mips"),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let mut words: Vec<u32> = lut.iter().map(|v| v.to_bits()).collect();
        words.extend(steps.iter().map(|v| v.to_bits()));
        words.push(u32::MAX);
        let tables = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("mip tables"), contents: bytemuck::cast_slice(&words), usage: wgpu::BufferUsages::STORAGE });
        let mode = |v: u32| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("mip mode"), contents: bytemuck::cast_slice(&[v, 0, 0, 0]), usage: wgpu::BufferUsages::UNIFORM });
        Mipper { layout, pipeline, tables, modes: [mode(0), mode(1)] }
    }

    /// Writes levels 1.. of `tex` (FORMAT, RENDER_ATTACHMENT and TEXTURE_BINDING, level 0 already written) from
    /// level 0, each from the one above it.
    pub fn generate(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, tex: &wgpu::Texture, srgb: bool) {
        let level = |l: u32| tex.create_view(&wgpu::TextureViewDescriptor { label: Some("mip level"), format: Some(FORMAT), base_mip_level: l, mip_level_count: Some(1), ..Default::default() });
        for l in 1..tex.mip_level_count() {
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mips"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&level(l - 1)) },
                    wgpu::BindGroupEntry { binding: 1, resource: self.tables.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: self.modes[srgb as usize].as_entire_binding() },
                ],
            });
            let target = level(l);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mips"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
