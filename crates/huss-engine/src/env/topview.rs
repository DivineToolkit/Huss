//! The minimap: the map from straight above, painted flat with its own programs (shaders/env/topview.wgsl), so
//! neither fog, mood nor baked light gets in the way and nothing here can touch the picture's background.
//!
//! A small first look over the whole map finds the floor, frames the part you play on and measures its brightness;
//! the picture is then painted at that frame (a few samples per pixel), toned and shaded by height. On Deadlock maps
//! everything more than a few metres above the floor is a quiet block that never covers a floor: roofs, ceilings and
//! tree tops cannot hide streets or rooms.

use super::gpu::{buffer, uniform_entry};
use super::ground::MapView;
use super::{Env, Kind};
use crate::cine::Cine;
use crate::readback::read_buffer;
use bytemuck::{Pod, Zeroable};
use huss_core::model::Alpha;
use huss_core::scene::Shading;
use std::cell::RefCell;
use std::collections::HashMap;

const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const HEIGHT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// Cleared height: nothing there.
const NOTHING: f32 = -1e9;
/// The first look's size.
const LOOK: usize = 256;
/// Floors lie within this of the map's floor height.
const STEP: f32 = 260.0;
/// Deadlock: what stands higher than this above the floor is a block (4 m), what lies deeper than this below it is
/// the sky's shell or a backdrop.
const CUT: f32 = 300.0;
const DEEP: f32 = 700.0;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
struct TopU {
    view: [f32; 4],
    range: [f32; 4],
    tone: [f32; 4],
    opts: [f32; 4],
}

/// The surface a pipeline paints (topview.wgsl `surface`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Paint {
    Solid,
    Floor,
    /// Decals and glass: over what is there, their height unseen.
    Over,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct TopKey {
    lit: bool,
    cull: bool,
    paint: Paint,
}

/// The minimap's programs, made at its first drawing and kept.
pub struct TopShared {
    module: wgpu::ShaderModule,
    bgl0: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    pipes: HashMap<TopKey, wgpu::RenderPipeline>,
    compose_bgl0: wgpu::BindGroupLayout,
    compose_bgl1: wgpu::BindGroupLayout,
    compose: wgpu::RenderPipeline,
}

impl TopShared {
    fn new(device: &wgpu::Device, material: &wgpu::BindGroupLayout) -> TopShared {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("minimap"), source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/env/topview.wgsl").into()) });
        let bgl = |entries: &[wgpu::BindGroupLayoutEntry]| device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("minimap"), entries });
        let layout = |groups: &[Option<&wgpu::BindGroupLayout>]| device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("minimap"), bind_group_layouts: groups, immediate_size: 0 });
        let frag = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let picture = |binding: u32| {
            frag(binding, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false })
        };
        let bgl0 = bgl(&[uniform_entry(0, false), frag(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering))]);
        let compose_bgl0 = bgl(&[uniform_entry(0, false)]);
        let compose_bgl1 = bgl(&[picture(0), picture(1)]);
        let compose_layout = layout(&[Some(&compose_bgl0), Some(&compose_bgl1)]);
        let compose = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("minimap picture"),
            layout: Some(&compose_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_full"), buffers: &[], compilation_options: Default::default() },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_compose"), targets: &[Some(COLOR.into())], compilation_options: Default::default() }),
            multiview_mask: None,
            cache: None,
        });
        TopShared { layout: layout(&[Some(&bgl0), Some(material)]), module, bgl0, pipes: HashMap::new(), compose_bgl0, compose_bgl1, compose }
    }

    fn pipeline(&mut self, device: &wgpu::Device, key: TopKey) {
        if self.pipes.contains_key(&key) {
            return;
        }
        use wgpu::VertexFormat as F;
        let attr = |loc: u32, format: F| [wgpu::VertexAttribute { format, offset: 0, shader_location: loc }];
        let vb = |stride: u64, attributes| Some(wgpu::VertexBufferLayout { array_stride: stride, step_mode: wgpu::VertexStepMode::Vertex, attributes });
        let (pos, plain_uv, uv, color) = (attr(0, F::Float32x3), attr(1, F::Float32x2), attr(2, F::Float32x2), attr(4, F::Unorm8x4));
        let plain = [vb(12, &pos[..]), vb(8, &plain_uv[..])];
        let lit = [vb(12, &pos[..]), vb(8, &uv[..]), vb(4, &color[..])];
        let over = key.paint == Paint::Over;
        let surface = match key.paint {
            Paint::Solid => 0.0,
            Paint::Floor => 1.0,
            Paint::Over => -1.0,
        };
        let module = &self.module;
        let p = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("minimap paint"),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some(if key.lit { "vs_lit" } else { "vs_plain" }),
                buffers: if key.lit { &lit } else { &plain },
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState { cull_mode: key.cull.then_some(wgpu::Face::Back), ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::scene::DEPTH,
                depth_write_enabled: Some(!over),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some("fs_paint"),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: COLOR,
                        blend: over.then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: if over { wgpu::ColorWrites::COLOR } else { wgpu::ColorWrites::ALL },
                    }),
                    Some(wgpu::ColorTargetState { format: HEIGHT, blend: None, write_mask: if over { wgpu::ColorWrites::empty() } else { wgpu::ColorWrites::ALL } }),
                ],
                compilation_options: wgpu::PipelineCompilationOptions { constants: &[("surface", surface)], ..Default::default() },
            }),
            multiview_mask: None,
            cache: None,
        });
        self.pipes.insert(key, p);
    }
}

struct Target {
    tex: wgpu::Texture,
    view: wgpu::TextureView,
}

fn target(device: &wgpu::Device, size: u32, format: wgpu::TextureFormat) -> Target {
    let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
    if format != crate::scene::DEPTH {
        usage |= wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING;
    }
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("minimap"),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&Default::default());
    Target { tex, view }
}

/// Copies square 4-byte pictures one after another into a mappable buffer: (buffer, bytes per row).
fn copy_out(device: &wgpu::Device, enc: &mut wgpu::CommandEncoder, pictures: &[&wgpu::Texture], size: u32) -> (wgpu::Buffer, u32) {
    let row = (size * 4).div_ceil(256) * 256;
    let each = (row * size) as u64;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("minimap read-back"),
        size: each * pictures.len() as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    for (i, t) in pictures.iter().enumerate() {
        enc.copy_texture_to_buffer(
            t.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: i as u64 * each, bytes_per_row: Some(row), rows_per_image: Some(size) } },
            wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        );
    }
    (buf, row)
}

/// The rows of picture `i` of [`copy_out`]'s bytes without their padding.
fn rows(data: &[u8], i: usize, size: u32, row: u32) -> impl Iterator<Item = &[u8]> {
    let (n, row) = (size as usize, row as usize);
    (0..n).map(move |y| &data[(i * n + y) * row..][..n * 4])
}

impl Env {
    fn top_uniform(&self, u: &TopU) -> wgpu::Buffer {
        buffer(&self.device, &self.queue, "minimap", wgpu::BufferUsages::UNIFORM, bytemuck::bytes_of(u))
    }

    /// Paints the map from above: colours (alpha: a floor by its name) and heights.
    fn paint_top(&mut self, enc: &mut wgpu::CommandEncoder, u: &TopU, size: u32) -> Option<(Target, Target)> {
        self.scene.as_ref()?;
        let device = self.device.clone();
        let material = self.shared().bgl1.clone();
        let mut top = self.top.take().unwrap_or_else(|| TopShared::new(&device, &material));
        let s = self.scene.as_ref()?;
        let key = |d: &super::gpu::Draw| {
            let m = &s.materials[d.material as usize];
            let paint = match (m.alpha, m.ground) {
                (Alpha::Blend, _) => Paint::Over,
                (_, true) => Paint::Floor,
                _ => Paint::Solid,
            };
            (m.shading != Shading::Veil).then_some(TopKey { lit: s.lit, cull: s.lit && !m.double_sided, paint })
        };
        for k in s.draws.iter().filter_map(key) {
            top.pipeline(&device, k);
        }
        let ub = self.top_uniform(u);
        let bind0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("minimap"),
            layout: &top.bgl0,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.shared.as_ref()?.repeat) },
            ],
        });
        let (color, height, depth) = (target(&device, size, COLOR), target(&device, size, HEIGHT), target(&device, size, crate::scene::DEPTH));
        {
            let clear = |c: wgpu::Color| wgpu::Operations { load: wgpu::LoadOp::Clear(c), store: wgpu::StoreOp::Store };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("minimap"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment { view: &color.view, resolve_target: None, depth_slice: None, ops: clear(wgpu::Color::TRANSPARENT) }),
                    Some(wgpu::RenderPassColorAttachment { view: &height.view, resolve_target: None, depth_slice: None, ops: clear(wgpu::Color { r: NOTHING as f64, g: 0.0, b: 0.0, a: 0.0 }) }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth.view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &bind0, &[]);
            // the streams the programs read: position + uv, or position + uv + colour of the lit layout
            let streams: &[usize] = if s.lit { &[0, 2, 4] } else { &[0, 1] };
            let (mut chunk, mut material, mut last) = (u32::MAX, u32::MAX, None);
            for d in &s.draws {
                let Some(k) = key(d) else { continue };
                if last != Some(k) {
                    pass.set_pipeline(&top.pipes[&k]);
                    last = Some(k);
                }
                if d.chunk != chunk {
                    let c = &s.chunks[d.chunk as usize];
                    for (slot, &i) in streams.iter().enumerate() {
                        pass.set_vertex_buffer(slot as u32, c.vbs[i].slice(..));
                    }
                    pass.set_index_buffer(c.ib.slice(..), wgpu::IndexFormat::Uint32);
                    chunk = d.chunk;
                }
                if d.material != material {
                    pass.set_bind_group(1, &s.materials[d.material as usize].bind, &[]);
                    material = d.material;
                }
                pass.draw_indexed(d.first..d.first + d.count, d.base_vertex, 0..1);
            }
        }
        self.top = Some(top);
        Some((color, height))
    }

    /// The finished picture from the painted one.
    fn compose_top(&self, enc: &mut wgpu::CommandEncoder, u: &TopU, color: &Target, height: &Target, size: u32) -> Option<Target> {
        let top = self.top.as_ref()?;
        let ub = self.top_uniform(u);
        let bind = |layout: &wgpu::BindGroupLayout, entries: &[wgpu::BindGroupEntry]| self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("minimap"), layout, entries });
        let b0 = bind(&top.compose_bgl0, &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() }]);
        let b1 = bind(
            &top.compose_bgl1,
            &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&color.view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&height.view) },
            ],
        );
        let out = target(&self.device, size, COLOR);
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("minimap picture"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &out.view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&top.compose);
        pass.set_bind_group(0, &b0, &[]);
        pass.set_bind_group(1, &b1, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        Some(out)
    }

    /// The first look: the whole map, or three times its busy middle when far scenery reaches further.
    fn look_view(&self) -> Option<MapView> {
        let v = self.ground.view?;
        let reach = self.ground.bounds.map_or(v.span, |b| (b[1] - b[0]).max(b[3] - b[2]) / 2.0);
        Some(MapView { span: reach.min(v.span * 3.0).max(1.0), ..v })
    }
}

/// What the first look found: the part to show, the floor's height and the tone (black, white, gamma).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Found {
    view: MapView,
    floor: f32,
    tone: [f32; 3],
}

/// A 3x3 cross over a LOOK x LOOK mask: grown (`any`) or worn down.
fn cross(m: &[bool], any: bool) -> Vec<bool> {
    let n = LOOK as i32;
    let at = |x: i32, y: i32| if x < 0 || y < 0 || x >= n || y >= n { !any } else { m[(y * n + x) as usize] };
    (0..n * n)
        .map(|i| {
            let (x, y) = (i % n, i / n);
            let mut around = [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)].iter().map(|(a, b)| at(x + a, y + b));
            if any { around.any(|v| v) } else { around.all(|v| v) }
        })
        .collect()
}

/// The largest connected patch of a mask.
fn largest(m: &[bool]) -> Vec<usize> {
    let mut seen = vec![false; m.len()];
    let mut best = Vec::new();
    for start in 0..m.len() {
        if !m[start] || seen[start] {
            continue;
        }
        let (mut patch, mut next) = (Vec::new(), vec![start]);
        seen[start] = true;
        while let Some(i) = next.pop() {
            patch.push(i);
            let (x, y) = (i % LOOK, i / LOOK);
            let around = [(x > 0).then(|| i - 1), (x + 1 < LOOK).then(|| i + 1), (y > 0).then(|| i - LOOK), (y + 1 < LOOK).then(|| i + LOOK)];
            for j in around.into_iter().flatten() {
                if m[j] && !seen[j] {
                    seen[j] = true;
                    next.push(j);
                }
            }
        }
        if patch.len() > best.len() {
            best = patch;
        }
    }
    best
}

/// Finds the floor of the first look and frames it. `usual`: the map's usual height; `known`: the part you play on
/// where it is the same on every variant. `bright`: how light the floor should come out (0..1).
fn find(color: &[[u8; 4]], height: &[f32], look: MapView, usual: f32, known: Option<MapView>, bright: f32) -> Option<Found> {
    let there = |i: usize| height[i] > NOTHING * 0.5;
    // the floor's height: the one most of the floors near the map's usual height lie at
    let near = |i: &usize| there(*i) && (height[*i] - usual).abs() < 1000.0;
    let mut at: Vec<usize> = (0..height.len()).filter(near).filter(|&i| color[i][3] > 200).collect();
    if at.len() < 200 {
        at = (0..height.len()).filter(near).collect();
    }
    let mut counts: HashMap<i32, usize> = HashMap::new();
    for &i in &at {
        *counts.entry((height[i] / 20.0).round() as i32).or_default() += 1;
    }
    let votes = |k: i32| (-1..=1).map(|d| counts.get(&(k + d)).copied().unwrap_or(0)).sum::<usize>();
    let floor = counts.keys().copied().max_by_key(|&k| (votes(k), -k.abs(), k))? as f32 * 20.0;

    let mask: Vec<bool> = height.iter().map(|h| (h - floor).abs() < STEP).collect();
    let mask = cross(&cross(&cross(&cross(&mask, true), false), false), true);
    let cell = 2.0 * look.span / LOOK as f32;
    let patch = match known {
        Some(k) => {
            let (x, z) = (|i: usize| look.cx + look.span - (i as f32 + 0.5) * cell, |i: usize| look.cz + look.span - (i as f32 + 0.5) * cell);
            (0..mask.len()).filter(|&i| mask[i] && (x(i % LOOK) - k.cx).hypot(z(i / LOOK) - k.cz) < k.span * 0.9).collect()
        }
        None => largest(&mask),
    };
    let view = known.or_else(|| {
        // (a patch too small to be the floor of a map: keep the usual view)
        if (patch.len() as f32) < 0.004 * (LOOK * LOOK) as f32 {
            return None;
        }
        // its extent, without the last few stray cells
        let extent = |mut v: Vec<usize>| {
            v.sort_unstable();
            let q = |p: f32| v[(p * (v.len() - 1) as f32) as usize] as f32;
            (q(0.002), q(0.998) + 1.0)
        };
        let (x0, x1) = extent(patch.iter().map(|i| i % LOOK).collect());
        let (y0, y1) = extent(patch.iter().map(|i| i / LOOK).collect());
        // (u runs against x and v against z)
        Some(MapView {
            cx: look.cx + look.span - (x0 + x1) / 2.0 * cell,
            cz: look.cz + look.span - (y0 + y1) / 2.0 * cell,
            span: (x1 - x0).max(y1 - y0) / 2.0 * cell * 1.08,
        })
    })?;

    // how bright the floors are painted
    let mut light: Vec<f32> = patch.iter().filter(|&&i| there(i)).map(|&i| (0.2126 * color[i][0] as f32 + 0.7152 * color[i][1] as f32 + 0.0722 * color[i][2] as f32) / 255.0).collect();
    light.sort_unstable_by(f32::total_cmp);
    let q = |p: f32| light.get((p * light.len().saturating_sub(1) as f32) as usize).copied().unwrap_or(0.5);
    let black = q(0.02) * 0.3;
    let white = q(0.98).max(black + 0.25);
    let middle = ((q(0.5) - black) / (white - black)).clamp(0.02, 0.98);
    Some(Found { view, floor, tone: [black, white, (bright.ln() / middle.ln()).clamp(0.5, 1.1)] })
}

/// The minimap picture: sRGB RGBA8 (straight alpha, row 0 at the top, x runs right to left like the in-game one),
/// `size` pixels square. Also frames the minimap: ground.rs `spot_from_minimap` / `minimap_from_spot` follow it.
pub async fn minimap(cine: &RefCell<Cine>, size: u32) -> Option<Vec<u8>> {
    let size = size.clamp(64, 1024);
    let (device, buf, row, look, deadlock, usual, known, loaded, high) = {
        let mut c = cine.borrow_mut();
        let e = &mut c.backdrop;
        let deadlock = matches!(e.kind, Kind::Deadlock(_));
        let look = e.look_view()?;
        // the arenas all lie at the same place, surrounded by scenery at the floor's height
        let arena = matches!(&e.kind, Kind::League(id) if id.starts_with("map30/"));
        let known = arena.then_some(MapView { cx: -2500.0, cz: 2500.0, span: 2080.0 });
        let usual = if arena { 0.0 } else { e.ground.typical_y };
        let high = e.ground.meshes.iter().map(|m| m.max[1]).fold(usual, f32::max) + 10.0;
        let mut u = TopU { view: [look.cx, look.cz, look.span, 0.0], ..Default::default() };
        u.range = if deadlock { [usual - DEEP, high.max(usual + CUT + 10.0), usual + CUT, 0.0] } else { [usual - 5000.0, high, high, 0.0] };
        let device = e.device.clone();
        let mut enc = device.create_command_encoder(&Default::default());
        let (color, height) = e.paint_top(&mut enc, &u, LOOK as u32)?;
        let (buf, row) = copy_out(&device, &mut enc, &[&color.tex, &height.tex], LOOK as u32);
        e.queue.submit([enc.finish()]);
        (device, buf, row, look, deadlock, usual, known, e.loads, high)
    };
    let data = read_buffer(&device, &buf).await.ok()?;
    let color: Vec<[u8; 4]> = rows(&data, 0, LOOK as u32, row).flat_map(|r| r.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]])).collect();
    let height: Vec<f32> = rows(&data, 1, LOOK as u32, row).flat_map(|r| r.chunks_exact(4).map(|p| f32::from_le_bytes([p[0], p[1], p[2], p[3]]))).collect();
    let found = find(&color, &height, look, usual, known, if deadlock { 0.66 } else { 0.52 });

    let (buf, row) = {
        let mut c = cine.borrow_mut();
        let e = &mut c.backdrop;
        // another map went up meanwhile: this picture is not asked for any more
        if e.loads != loaded {
            return None;
        }
        let found = found.unwrap_or(Found { view: e.ground.view?, floor: usual, tone: [0.0, 1.0, 1.0] });
        e.ground.top = Some(found.view);
        let samples = if size <= 450 { 3 } else { 2 };
        let v = found.view;
        let mut u = TopU { view: [v.cx, v.cz, v.span, 0.0], ..Default::default() };
        u.range = if deadlock { [found.floor - DEEP, high.max(found.floor + CUT + 10.0), found.floor + CUT, 0.0] } else { [found.floor - 5000.0, high, high, 0.0] };
        u.tone = [found.tone[0], found.tone[1], found.tone[2], if deadlock { 0.6 } else { 0.4 }];
        u.opts = [samples as f32, (samples * size) as f32 / 612.0, deadlock as u32 as f32, 0.0];
        let mut enc = device.create_command_encoder(&Default::default());
        let (color, height) = e.paint_top(&mut enc, &u, size * samples)?;
        let out = e.compose_top(&mut enc, &u, &color, &height, size)?;
        let r = copy_out(&device, &mut enc, &[&out.tex], size);
        e.queue.submit([enc.finish()]);
        r
    };
    let data = read_buffer(&device, &buf).await.ok()?;
    Some(rows(&data, 0, size, row).flatten().copied().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A floor of 120 x 60 cells inside the look, a wall around it, a roof over part of it left out by the cut, and
    /// scenery at the floor's height further off that is smaller.
    #[test]
    fn frames_the_largest_floor() {
        let look = MapView { cx: 1000.0, cz: -500.0, span: 12800.0 };
        let cell = 100.0;
        let mut h = vec![NOTHING; LOOK * LOOK];
        let mut put = |x: std::ops::Range<usize>, y: std::ops::Range<usize>, v: f32| {
            for j in y {
                for i in x.clone() {
                    h[j * LOOK + i] = v;
                }
            }
        };
        put(0..256, 200..240, -6000.0);
        put(58..182, 38..102, 900.0);
        put(60..180, 40..100, 12.0);
        put(220..250, 10..40, 12.0);
        let c = vec![[100, 100, 100, 128]; LOOK * LOOK];
        let f = find(&c, &h, look, 0.0, None, 0.5).unwrap();
        assert_eq!(f.floor, 20.0);
        assert!((f.view.span - 60.0 * cell * 1.08).abs() < 0.1 * cell, "{f:?}");
        assert!((f.view.cx - (look.cx + look.span - 120.0 * cell)).abs() < 1.0 && (f.view.cz - (look.cz + look.span - 70.0 * cell)).abs() < 1.0, "{f:?}");
        assert_eq!(find(&c, &vec![NOTHING; LOOK * LOOK], look, 0.0, None, 0.5), None);
    }
}
