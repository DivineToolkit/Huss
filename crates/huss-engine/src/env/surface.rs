//! Valve's layered world surfaces on the GPU (1.2.7 gamesurfaces.js with bakedlight.js gameMaterial): their
//! programs (shaders/env/surface.wgsl cut per variant, like three.js's defines), bind group layouts and pipelines.
//!
//! A surface pipeline uses group 0 with only the baked textures its light needs (lightmaps or probes, plus the
//! reflections), an empty group 1 and its own textures in group 2: 12 layer textures stay within WebGPU's 16
//! sampled textures per stage.

use super::gpu::{PipeKey, tex_entry, uniform_entry};
use huss_core::scene::Surface;
use std::collections::HashMap;

/// Which program a surface draw uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SurfKey {
    /// Lightmapped (else the probe grid).
    pub lm: bool,
    pub kind: u8,
    pub flags: u32,
    pub blend: bool,
    pub cull: bool,
    pub format: wgpu::TextureFormat,
}

impl SurfKey {
    pub fn new(lm: bool, s: &Surface, base: PipeKey) -> SurfKey {
        SurfKey { lm, kind: s.kind, flags: if s.kind == 0 { s.flags & 15 } else { 0 }, blend: base.blend, cull: base.cull, format: base.format }
    }
    fn defines(&self) -> Vec<&'static str> {
        let mut d = vec![if self.lm { "LM" } else { "PROBES" }];
        d.push(match self.kind {
            1 => "SIMPLE",
            2 => "PARALLAX",
            _ => "BLEND",
        });
        for (bit, name) in [(1, "LAYER2"), (2, "LAYER3"), (4, "UVO"), (8, "WO")] {
            if self.flags & bit != 0 {
                d.push(name);
            }
        }
        d
    }
}

/// Keeps the lines between `//#if NAME` and `//#endif` (with `//#else`) when NAME is defined; nests.
pub fn preprocess(src: &str, defines: &[&str]) -> String {
    let mut out = String::with_capacity(src.len());
    // per open block: (this block's branch is taken, the enclosing blocks are all taken)
    let mut stack: Vec<(bool, bool)> = Vec::new();
    let live = |stack: &Vec<(bool, bool)>| stack.last().is_none_or(|&(t, p)| t && p);
    for line in src.lines() {
        let l = line.trim();
        if let Some(name) = l.strip_prefix("//#if ") {
            let parent = live(&stack);
            stack.push((defines.contains(&name.trim()), parent));
        } else if l == "//#else" {
            if let Some(top) = stack.last_mut() {
                top.0 = !top.0;
            }
        } else if l == "//#endif" {
            stack.pop();
        } else if live(&stack) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

pub struct SurfShared {
    pub bgl0_lm: wgpu::BindGroupLayout,
    pub bgl0_probe: wgpu::BindGroupLayout,
    pub bgl_empty: wgpu::BindGroupLayout,
    pub bgl2: wgpu::BindGroupLayout,
    pub empty: wgpu::BindGroup,
    layouts: [wgpu::PipelineLayout; 2],
    modules: HashMap<(bool, u8, u32), wgpu::ShaderModule>,
    pub pipes: HashMap<SurfKey, wgpu::RenderPipeline>,
}

impl SurfShared {
    pub fn new(device: &wgpu::Device) -> SurfShared {
        use wgpu::TextureViewDimension::{D2, D3};
        let sampler_entry = |b| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let base = [uniform_entry(0, true), uniform_entry(1, false), sampler_entry(2), sampler_entry(3)];
        let mk = |label: &str, extra: &[wgpu::BindGroupLayoutEntry]| {
            let entries: Vec<_> = base.iter().cloned().chain(extra.iter().cloned()).collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries: &entries })
        };
        let bgl0_lm = mk("env 0 lightmap", &[tex_entry(4, D2), tex_entry(5, D2), tex_entry(6, D2), tex_entry(10, D2)]);
        let bgl0_probe = mk("env 0 probes", &[tex_entry(7, D3), tex_entry(8, D3), tex_entry(10, D2)]);
        let bgl_empty = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("env empty"), entries: &[] });
        let mut e2 = vec![uniform_entry(0, false)];
        for b in 1..=12 {
            e2.push(tex_entry(b, D2));
        }
        let bgl2 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("env surface"), entries: &e2 });
        let empty = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("env empty"), layout: &bgl_empty, entries: &[] });
        let layout = |g0: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("env surface"),
                bind_group_layouts: &[Some(g0), Some(&bgl_empty), Some(&bgl2)],
                immediate_size: 0,
            })
        };
        let layouts = [layout(&bgl0_lm), layout(&bgl0_probe)];
        SurfShared { bgl0_lm, bgl0_probe, bgl_empty, bgl2, empty, layouts, modules: HashMap::new(), pipes: HashMap::new() }
    }

    pub fn pipeline(&mut self, device: &wgpu::Device, key: SurfKey) {
        if self.pipes.contains_key(&key) {
            return;
        }
        let mk = (key.lm, key.kind, key.flags);
        if !self.modules.contains_key(&mk) {
            let src = String::from(include_str!("../shaders/env/env.wgsl")) + "\n" + include_str!("../shaders/env/surface.wgsl");
            let src = preprocess(&src, &key.defines());
            let m = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("env surface"), source: wgpu::ShaderSource::Wgsl(src.into()) });
            self.modules.insert(mk, m);
        }
        let module = &self.modules[&mk];
        let attr = |loc: u32, format: wgpu::VertexFormat| [wgpu::VertexAttribute { format, offset: 0, shader_location: loc }];
        use wgpu::VertexFormat as F;
        let a = [attr(0, F::Float32x3), attr(1, F::Float32x3), attr(2, F::Float32x2), attr(3, F::Float32x2), attr(4, F::Unorm8x4), attr(5, F::Float32x2), attr(6, F::Float32x4), attr(7, F::Float32x4)];
        let strides = [12, 12, 8, 8, 4, 8, 16, 16];
        let buffers: Vec<Option<wgpu::VertexBufferLayout>> = a
            .iter()
            .zip(strides)
            .map(|(at, s)| Some(wgpu::VertexBufferLayout { array_stride: s, step_mode: wgpu::VertexStepMode::Vertex, attributes: &at[..] }))
            .collect();
        let p = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("env surface"),
            layout: Some(&self.layouts[if key.lm { 0 } else { 1 }]),
            vertex: wgpu::VertexState { module, entry_point: Some("vs_surface"), buffers: &buffers, compilation_options: Default::default() },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: if key.cull { Some(wgpu::Face::Back) } else { None },
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::scene::DEPTH,
                depth_write_enabled: Some(!key.blend),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: if key.blend { wgpu::DepthBiasState { constant: -4, slope_scale: -1.0, clamp: 0.0 } } else { Default::default() },
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some("fs_surface"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: key.format,
                    blend: key.blend.then_some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        self.pipes.insert(key, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preprocess_nests() {
        let src = "a\n//#if X\nb\n//#if Y\nc\n//#else\nd\n//#endif\n//#else\ne\n//#endif\nf\n";
        assert_eq!(preprocess(src, &["X"]), "a\nb\nd\nf\n");
        assert_eq!(preprocess(src, &["X", "Y"]), "a\nb\nc\nf\n");
        assert_eq!(preprocess(src, &["Y"]), "a\ne\nf\n");
    }

    #[test]
    fn every_variant_parses() {
        for lm in [true, false] {
            for (kind, flags) in [(0u8, 0u32), (0, 1), (0, 3), (0, 15), (0, 13), (1, 0), (2, 0)] {
                let key = SurfKey { lm, kind, flags, blend: false, cull: true, format: wgpu::TextureFormat::Rgba16Float };
                let src = String::from(include_str!("../shaders/env/env.wgsl")) + "\n" + include_str!("../shaders/env/surface.wgsl");
                let src = preprocess(&src, &key.defines());
                if let Err(e) = naga_check(&src) {
                    panic!("{:?}: {e}", key.defines());
                }
            }
        }
    }

    fn naga_check(src: &str) -> Result<(), String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = crate::readback::block_on(instance.request_adapter(&Default::default())) else { return Ok(()) };
        let (device, _q) = crate::readback::block_on(adapter.request_device(&Default::default())).map_err(|e| e.to_string())?;
        let err = std::sync::Arc::new(std::sync::Mutex::new(None));
        let e2 = err.clone();
        device.on_uncaptured_error(std::sync::Arc::new(move |e| *e2.lock().unwrap() = Some(e.to_string())));
        let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(src.into()) });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        match err.lock().unwrap().take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}
