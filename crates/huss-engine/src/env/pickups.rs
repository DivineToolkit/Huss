//! The powerup pickups a Deadlock map spawns while the game runs (citadel_item_powerup_spawner) and the map's own
//! particle effects (info_particle_system: street steam): 1.2.7 `public/src/pickups.js`, drawn with the effects
//! simulated by particles.rs.
//!
//! A pickup is the spawner's base model (the sewer beast's lid at scale 1.5) under
//! particles/environment/powerup_spawner_ambient.vpcf, driven by control points 0 (the spawner), 1 (scale 2, the
//! icon's sequence, 0) and 60 (the kind's colour): the crystal (a model particle with its own material), the icon,
//! the beam, the ring, the sparkles, the spill and the light it throws, plus its name above it. The map's own
//! effects within 2500 units of the spot play too, unless they use parts the player does not have. Everything is
//! built from the scene's props (the backend's `Scene::props`) around the baked light's spot (`Baked::near`) and
//! only with baked light, as 1.2.7 did.

use super::particles::{ControlPoint, Effect, EffectOptions, EffectSource, Sprite};
use glam::{EulerRot, Mat3, Mat4, Vec3};
use huss_core::baked::{Baked, PointLight};
use huss_core::scene::Scene;
use serde_json::Value;
use std::collections::HashMap;

const UNIT: f32 = 0.0254;
const SCALE: f32 = super::DEADLOCK_SCALE;
const PICKUP_EFFECT: &str = "particles/environment/powerup_spawner_ambient.vpcf";
/// How bright a pickup's light is drawn per unit of the particle light's colour (matched to the footage).
const PICKUP_LIGHT_SCALE: f32 = 5.0;
/// Control point 1's x: the size of the whole pickup effect.
const PICKUP_SCALE: f64 = 2.0;
/// The crystal's brightness and the beam's width, matched to the game clip (Storage street).
const CRYSTAL_GAIN: f32 = 1.5;
const BEAM_WIDTH: f64 = 1.7;
/// The crystal's height (a share of the model's) and how far it is moved, in the model's own units.
const CRYSTAL_HEIGHT: f32 = 0.82;
const CRYSTAL_LIFT: f32 = -4.0;
/// The icon's glow: the game's overbright blooms more here than in the clip.
const ICON_GLOW: f64 = 0.4;
/// Spawners within this many units of the spot get a pickup; the map's effects within EFFECTS_RADIUS play.
const RADIUS: f32 = 1600.0;
const EFFECTS_RADIUS: f32 = 2500.0;

/// (label, colour 0-255, icon sequence) of pickups.js PICKUP_KINDS.
pub fn kind(name: &str) -> (&'static str, [f64; 3], f64) {
    match name {
        "movement" => ("Movement", [50.0, 50.0, 255.0], 8.0),
        "casting" => ("Spirit", [185.0, 103.0, 253.0], 7.0),
        "survival" => ("Vitality", [122.0, 184.0, 29.0], 6.0),
        _ => ("Gun", [218.0, 148.0, 65.0], 9.0),
    }
}

/// GAME_TO_FILE: game units (z up) to the map file's axes in metres.
pub fn game_to_file() -> Mat4 {
    Mat4::from_cols_array(&[0.0, 0.0, UNIT, 0.0, UNIT, 0.0, 0.0, 0.0, 0.0, UNIT, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0])
}

/// Game units to the map's scene units (the map's vertices are file metres times DEADLOCK_SCALE).
pub fn game_to_scene() -> Mat4 {
    Mat4::from_scale(Vec3::splat(SCALE)) * game_to_file()
}

fn srgb(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// A model of the props: file axes, metres.
pub struct PropMesh {
    pub pos: Vec<Vec3>,
    pub nrm: Vec<Vec3>,
    pub uv: Vec<[f32; 2]>,
    pub idx: Vec<u32>,
    pub material: u32,
}

#[derive(Clone)]
struct Thing {
    origin: [f64; 3],
    angles: [f64; 3],
    effect: String,
}

/// The scene's props: effect definitions, their pictures and models, the spawners and the map's effects.
pub struct Props {
    effects: HashMap<String, Value>,
    textures: HashMap<String, u32>,
    models: HashMap<String, Vec<u32>>,
    base: Vec<u32>,
    /// label -> (texture, width / height)
    labels: HashMap<String, (u32, f32)>,
    spawners: Vec<Thing>,
    map_effects: Vec<Thing>,
    pub meshes: Vec<PropMesh>,
}

impl EffectSource for Props {
    fn def(&self, path: &str) -> Option<Value> {
        self.effects.get(path).cloned()
    }
}

impl Props {
    pub fn from_scene(s: &Scene) -> Option<Props> {
        if s.props.is_empty() {
            return None;
        }
        let j: Value = serde_json::from_str(&s.props).ok()?;
        let idx_map = |v: &Value| -> HashMap<String, u32> { v.as_object().map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_u64()? as u32))).collect()).unwrap_or_default() };
        let list = |v: &Value| -> Vec<u32> { v.as_array().map(|a| a.iter().filter_map(|x| x.as_u64().map(|x| x as u32)).collect()).unwrap_or_default() };
        let v3 = |v: &Value| -> [f64; 3] { std::array::from_fn(|i| v.get(i).and_then(Value::as_f64).unwrap_or(0.0)) };
        let things = |v: &Value| -> Vec<Thing> {
            v.as_array()
                .map(|a| a.iter().map(|t| Thing { origin: v3(&t["origin"]), angles: v3(&t["angles"]), effect: t["effect"].as_str().unwrap_or("").to_string() }).collect())
                .unwrap_or_default()
        };
        Some(Props {
            effects: j["effects"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default(),
            textures: idx_map(&j["textures"]),
            models: j["models"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), list(v))).collect()).unwrap_or_default(),
            base: list(&j["base"]),
            labels: idx_map(&j["labels"])
                .into_iter()
                .map(|(k, t)| {
                    let a = s.textures.get(t as usize).and_then(|t| t.levels.first()).map_or(1.0, |l| l.width as f32 / l.height.max(1) as f32);
                    (k, (t, a))
                })
                .collect(),
            spawners: things(&j["spawners"]),
            map_effects: things(&j["mapEffects"]),
            meshes: s
                .prop_meshes
                .iter()
                .map(|m| PropMesh {
                    pos: m.positions.iter().map(|p| Vec3::from(*p)).collect(),
                    nrm: if m.normals.len() == m.positions.len() { m.normals.iter().map(|p| Vec3::from(*p)).collect() } else { vec![Vec3::Y; m.positions.len()] },
                    uv: if m.uvs.len() == m.positions.len() { m.uvs.clone() } else { vec![[0.0; 2]; m.positions.len()] },
                    idx: m.indices.clone(),
                    material: m.submeshes.first().map_or(0, |s| s.material),
                })
                .collect(),
        })
    }

    /// The scene texture of a sprite layer's picture (particles.js effectAssets texture / sequence): a sheet comes
    /// out as one PNG per sequence.
    pub fn texture(&self, vtex: &str, seq: u32) -> Option<u32> {
        let stem = vtex.strip_suffix(".vtex").unwrap_or(vtex);
        let (first, second) = if seq == 0 { (stem.to_string(), format!("{stem}_seq0")) } else { (format!("{stem}_seq{seq}"), stem.to_string()) };
        self.textures.get(&first).or_else(|| self.textures.get(&second)).copied()
    }
}

/// One effect playing on the map.
struct Fx {
    e: Effect,
    /// a pickup's (its icon glows less, its crystal is lit by `ambient` and its own light)
    pickup: bool,
    /// the light where it stands (its lit parts, the crystal)
    light: Vec3,
}

/// What a frame draws: model instances (scene units), crystals, sprites and labels.
pub struct Frame {
    /// (prop mesh, scene-space transform of its file-metre vertices)
    pub models: Vec<(u32, Mat4)>,
    /// (prop mesh, transform, ambient, alpha, key light colour, key light position in game units)
    pub crystals: Vec<(u32, Mat4, Vec3, f32, Vec3, Vec3)>,
    /// sprites in draw order with the light where their effect stands and whether they are a pickup's
    pub sprites: Vec<(Sprite, Vec3, bool)>,
}

pub struct Pickups {
    effects: Vec<Fx>,
    /// the bases: (prop mesh, transform)
    bases: Vec<(u32, Mat4)>,
    /// (label texture, game position, aspect)
    pub labels: Vec<(u32, Vec3, f32)>,
    /// The pickups' lights (game units), for the map and the character.
    pub lights: Vec<PointLight>,
    pub time: f64,
    /// bumped whenever what is drawn changes
    pub version: u64,
    pub frame: Frame,
}

fn light_at(baked: &Baked, p: Vec3) -> Vec3 {
    match super::baked::game_light_at(baked, p) {
        Some((faces, _)) => faces.iter().fold(Vec3::ZERO, |s, f| s + *f) / 6.0,
        None => Vec3::splat(0.3),
    }
}

impl Pickups {
    /// pickups.js buildPickups around `baked.near`; `kinds`: the kind of each spawner by distance (nearest first).
    pub fn build(props: &Props, baked: &Baked, kinds: &[&str]) -> Pickups {
        let near = baked.near;
        let d = |t: &Thing| ((t.origin[0] as f32 - near[0]).powi(2) + (t.origin[1] as f32 - near[1]).powi(2)).sqrt();
        let mut spawners: Vec<(&Thing, f32)> = props.spawners.iter().map(|t| (t, d(t))).filter(|(_, d)| *d <= RADIUS).collect();
        spawners.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut p = Pickups { effects: Vec::new(), bases: Vec::new(), labels: Vec::new(), lights: Vec::new(), time: f64::NAN, version: 0, frame: Frame { models: Vec::new(), crystals: Vec::new(), sprites: Vec::new() } };
        let has_def = props.effects.contains_key(PICKUP_EFFECT);
        for (i, (sp, _)) in spawners.iter().enumerate() {
            let k = kinds.get(i).copied().unwrap_or("gun");
            let (label, color, icon) = kind(k);
            let [gx, gy, gz] = sp.origin.map(|x| x as f32);
            // the base: at the spawner, turned by its yaw about the file's up, 1.5 times its size
            let at = Vec3::new(gy, gz, gx) * UNIT;
            let m = Mat4::from_scale(Vec3::splat(SCALE)) * Mat4::from_translation(at) * Mat4::from_rotation_y(sp.angles[1].to_radians() as f32) * Mat4::from_scale(Vec3::splat(1.5));
            for &b in &props.base {
                p.bases.push((b, m));
            }
            if has_def {
                let light = light_at(baked, Vec3::new(gx, gy, gz + 70.0));
                let cps = [
                    (0, ControlPoint { pos: sp.origin, angles: sp.angles }),
                    (1, ControlPoint { pos: [PICKUP_SCALE, icon, 0.0], angles: [0.0; 3] }),
                    (60, ControlPoint { pos: color, angles: [0.0; 3] }),
                ];
                // 22 s in: the crystal and icon bob on a 4 s loop, and the clip catches them at the top of it
                let opts = EffectOptions { seed: 101 + i as u32 * 31, prewarm: 22.0, trail_width: BEAM_WIDTH };
                if let Some(e) = Effect::new(props, PICKUP_EFFECT, &cps, opts) {
                    p.effects.push(Fx { e, pickup: true, light });
                }
            }
            if let Some(&(t, aspect)) = props.labels.get(label) {
                // just above the crystal, as the game writes it
                p.labels.push((t, Vec3::new(gx, gy, gz + 140.0), aspect));
            }
        }
        // the map's own effects near the spot
        let mut n = 0u32;
        for t in props.map_effects.iter().filter(|t| d(t) <= EFFECTS_RADIUS) {
            let i = n;
            n += 1;
            if !props.effects.contains_key(&t.effect) {
                continue;
            }
            let [x, y, z] = t.origin.map(|v| v as f32);
            let cps = [(0, ControlPoint { pos: t.origin, angles: t.angles })];
            let Some(e) = Effect::new(props, &t.effect, &cps, EffectOptions { seed: 7 + i * 13, prewarm: 30.0, trail_width: 1.0 }) else { continue };
            // an effect using parts this player does not have would be drawn wrong: it is left out instead
            if !e.unsupported().is_empty() {
                eprintln!("effect {} left out, it uses {}", t.effect, e.unsupported().join(", "));
                continue;
            }
            p.effects.push(Fx { e, pickup: false, light: light_at(baked, Vec3::new(x, y, z + 60.0)) });
        }
        p.set_time(props, 0.0);
        p
    }

    pub fn is_empty(&self) -> bool {
        self.effects.is_empty() && self.bases.is_empty() && self.labels.is_empty()
    }

    /// Plays every effect to `time` seconds and gathers what the frame draws and the pickups' lights.
    pub fn set_time(&mut self, props: &Props, time: f64) {
        if self.time == time {
            return;
        }
        self.time = time;
        self.version += 1;
        self.lights.clear();
        let mut f = Frame { models: self.bases.clone(), crystals: Vec::new(), sprites: Vec::new() };
        let g2s = game_to_scene();
        let file_to_game = game_to_file().inverse();
        let crystal_fit = Mat4::from_translation(Vec3::new(0.0, 0.0, CRYSTAL_LIFT)) * Mat4::from_scale(Vec3::new(1.0, 1.0, CRYSTAL_HEIGHT));
        for fx in &mut self.effects {
            fx.e.set_time(time);
            let first_light = self.lights.len();
            for l in fx.e.lights() {
                let c = Vec3::new(srgb(l.color[0].min(1.0) as f32), srgb(l.color[1].min(1.0) as f32), srgb(l.color[2].min(1.0) as f32)) * (l.alpha * l.intensity) as f32 * PICKUP_LIGHT_SCALE;
                self.lights.push(PointLight { pos: l.pos.map(|x| x as f32), range: l.radius as f32, color: c.to_array() });
            }
            // the crystal: lit by the light around it and its own pickup light (the effect's last, at its first)
            let key = (self.lights.len() > first_light).then(|| (Vec3::from(self.lights[self.lights.len() - 1].color), Vec3::from(self.lights[first_light].pos)));
            for r in fx.e.draw_order() {
                match r {
                    Ok(si) => {
                        let mut s = fx.e.sprites()[si].clone();
                        if s.instances.is_empty() {
                            continue;
                        }
                        if fx.pickup && s.layers.first().and_then(|l| l.texture.as_deref()).is_some_and(|t| t.to_lowercase().contains("generic_powerup_icons")) {
                            s.overbright *= ICON_GLOW;
                        }
                        f.sprites.push((s, fx.light, fx.pickup));
                    }
                    Err(mi) => {
                        let md = &fx.e.models()[mi];
                        let Some(meshes) = md.model.as_ref().and_then(|m| props.models.get(m)) else { continue };
                        let crystal = md.override_material.as_deref().is_some_and(|o| o.to_lowercase().contains("rejuv_pyramid_crystal"));
                        for inst in &md.instances {
                            let rot = Mat4::from_euler(EulerRot::ZYX, inst.rotation[2] as f32, inst.rotation[1] as f32, inst.rotation[0] as f32);
                            let at = Mat4::from_translation(Vec3::from(inst.pos.map(|x| x as f32))) * rot * Mat4::from_scale(Vec3::splat(inst.scale as f32));
                            for &m in meshes {
                                if crystal {
                                    let (kc, kp) = key.unwrap_or((Vec3::ZERO, Vec3::ZERO));
                                    f.crystals.push((m, g2s * at * crystal_fit * file_to_game, fx.light, inst.alpha.clamp(0.0, 1.0) as f32, kc, kp));
                                } else {
                                    f.models.push((m, g2s * at * file_to_game));
                                }
                            }
                        }
                    }
                }
            }
        }
        self.frame = f;
    }
}

/// A transform's normal matrix.
pub fn normal_matrix(m: &Mat4) -> Mat3 {
    Mat3::from_mat4(*m).inverse().transpose()
}

pub const CRYSTAL_GAIN_VALUE: f32 = CRYSTAL_GAIN;

// ------------------------------------------------------------------ on the GPU

use super::gpu::{GpuScene, MatU, Shared, buffer, tex_entry, uniform_entry};

/// The sprite renderer's uniforms (sprite.wgsl `Spr`).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SprU {
    m_game: [[f32; 4]; 4],
    uv: [[f32; 4]; 4],
    lp: [[f32; 4]; 4],
    li: [[f32; 4]; 4],
    a: [f32; 4],
    b: [f32; 4],
    size: [f32; 4],
    c: [f32; 4],
    d: [f32; 4],
    color_scale: [f32; 4],
    light: [f32; 4],
}

/// One instance of a sprite (sprite.wgsl vs_sprite inputs).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SprI {
    pos: [f32; 3],
    color: [f32; 4],
    shape: [f32; 4],
    dir: [f32; 3],
}

pub struct SpriteDraw {
    inst: wgpu::Buffer,
    count: u32,
    bind: wgpu::BindGroup,
}

pub struct ModelGpu {
    pub vbs: Vec<wgpu::Buffer>,
    pub ib: wgpu::Buffer,
    /// (first index, count, prop mesh's material)
    pub draws: Vec<(u32, u32, u32)>,
    /// (first index, count, its own material group)
    pub crystals: Vec<(u32, u32, wgpu::BindGroup)>,
}

/// The pickups' GPU state for the frame they were last made for.
pub struct PickupGpu {
    version: u64,
    module: wgpu::ShaderModule,
    bgl: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    pub pipes: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    gradients: HashMap<Vec<u8>, wgpu::TextureView>,
    pub models: Option<ModelGpu>,
    pub labels: Vec<SpriteDraw>,
    pub sprites: Vec<SpriteDraw>,
}

impl PickupGpu {
    pub fn new(device: &wgpu::Device, bgl0: &wgpu::BindGroupLayout, empty: &wgpu::BindGroupLayout) -> PickupGpu {
        let src = String::from(include_str!("../shaders/env/env.wgsl")) + "\n" + include_str!("../shaders/env/sprite.wgsl");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("env sprites"), source: wgpu::ShaderSource::Wgsl(src.into()) });
        use wgpu::TextureViewDimension::D2;
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("env sprite"),
            entries: &[uniform_entry(0, false), tex_entry(1, D2), tex_entry(2, D2), tex_entry(3, D2), tex_entry(4, D2)],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("env sprites"), bind_group_layouts: &[Some(bgl0), Some(empty), Some(&bgl)], immediate_size: 0 });
        PickupGpu { version: u64::MAX, module, bgl, layout, pipes: HashMap::new(), gradients: HashMap::new(), models: None, labels: Vec::new(), sprites: Vec::new() }
    }

    pub fn pipeline(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) {
        if self.pipes.contains_key(&format) {
            return;
        }
        use wgpu::VertexFormat as F;
        let attrs = [
            wgpu::VertexAttribute { format: F::Float32x3, offset: 0, shader_location: 0 },
            wgpu::VertexAttribute { format: F::Float32x4, offset: 12, shader_location: 1 },
            wgpu::VertexAttribute { format: F::Float32x4, offset: 28, shader_location: 2 },
            wgpu::VertexAttribute { format: F::Float32x3, offset: 44, shader_location: 3 },
        ];
        let p = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("env sprites"),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module: &self.module,
                entry_point: Some("vs_sprite"),
                buffers: &[Some(wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<SprI>() as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &attrs })],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::scene::DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &self.module,
                entry_point: Some("fs_sprite"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    // ONE, ONE_MINUS_SRC_ALPHA; the destination's alpha kept (ZERO, ONE)
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
                        alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        self.pipes.insert(format, p);
    }

    fn gradient(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, g: &[u8]) -> wgpu::TextureView {
        if let Some(v) = self.gradients.get(g) {
            return v.clone();
        }
        let t = super::gpu::texture(device, queue, "env gradient", (256, 1, 1), wgpu::TextureDimension::D2, wgpu::TextureFormat::Rgba8Unorm, &[g]);
        let v = t.create_view(&Default::default());
        self.gradients.insert(g.to_vec(), v.clone());
        v
    }

    #[allow(clippy::too_many_arguments)]
    fn sprite(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, shared: &Shared, scene: &GpuScene, props: &Props, s: &Sprite, light: Vec3) -> Option<SpriteDraw> {
        let mut u: SprU = bytemuck::Zeroable::zeroed();
        u.m_game = game_to_scene().to_cols_array_2d();
        let mut views = Vec::new();
        for i in 0..4 {
            let l = s.layers.get(i);
            u.uv[i] = l.map_or([1.0, 1.0, 0.0, 0.0], |l| l.uv.map(|x| x as f32));
            u.lp[i] = l.map_or([0.0, 0.0, 0.5, 1.0], |l| [l.rotation as f32, l.random as u32 as f32, l.distortion as f32, l.amount as f32]);
            u.li[i] = l.map_or([1.0, 0.0, 0.0, 0.0], |l| [l.channels as f32, l.blend as f32, l.effect as f32, l.clamp as u32 as f32]);
            let view = match l {
                Some(l) if l.gradient.is_some() => Some(self.gradient(device, queue, l.gradient.as_ref().unwrap())),
                Some(l) => l
                    .texture
                    .as_deref()
                    .and_then(|t| props.texture(t, if i == 0 { s.seq } else { 0 }))
                    .and_then(|t| scene.textures.get(t as usize).cloned().flatten()),
                None => None,
            };
            views.push(view.unwrap_or_else(|| shared.white.clone()));
        }
        u.a = [s.orient as f32, s.depth_bias as f32, s.radius_scale as f32, s.layers.len() as f32];
        u.b = [s.center_offset[0] as f32, s.center_offset[1] as f32, 1.0, 0.0];
        u.size = s.size_bounds.map(|x| x as f32);
        u.c = [s.overbright as f32, s.add_self as f32, s.self_illum as f32, s.diffuse as f32];
        u.d = [s.saturate as u32 as f32, s.desat as f32, s.blend_alpha_factor as f32, 0.0];
        u.color_scale = [s.color_scale[0] as f32, s.color_scale[1] as f32, s.color_scale[2] as f32, 0.0];
        u.light = [light.x, light.y, light.z, 0.0];
        let inst: Vec<SprI> = s.instances.iter().map(|i| SprI { pos: i.pos, color: i.color, shape: i.shape, dir: i.dir }).collect();
        Some(self.bind(device, queue, &u, &views, &inst))
    }

    fn bind(&self, device: &wgpu::Device, queue: &wgpu::Queue, u: &SprU, views: &[wgpu::TextureView], inst: &[SprI]) -> SpriteDraw {
        let ub = buffer(device, queue, "env sprite", wgpu::BufferUsages::UNIFORM, bytemuck::bytes_of(u));
        let mut entries = vec![wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() }];
        for (i, v) in views.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry { binding: 1 + i as u32, resource: wgpu::BindingResource::TextureView(v) });
        }
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("env sprite"), layout: &self.bgl, entries: &entries });
        SpriteDraw { inst: buffer(device, queue, "env sprite instances", wgpu::BufferUsages::VERTEX, bytemuck::cast_slice(inst)), count: inst.len() as u32, bind }
    }

    /// Makes the buffers of the pickups' current frame (when it changed).
    pub fn update(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, shared: &Shared, scene: &GpuScene, props: &Props, p: &Pickups) {
        if self.version == p.version {
            return;
        }
        self.version = p.version;
        // the models: bases and effect models (their own materials), crystals (theirs), as one vertex run
        let (mut pos, mut nrm, mut uv, mut idx): (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<u32>) = Default::default();
        let mut put = |mesh: u32, m: &Mat4| -> Option<(u32, u32, u32)> {
            let pm = props.meshes.get(mesh as usize)?;
            let base = pos.len() as u32;
            let nm = normal_matrix(m);
            pos.extend(pm.pos.iter().map(|p| m.transform_point3(*p).to_array()));
            nrm.extend(pm.nrm.iter().map(|n| (nm * *n).normalize_or_zero().to_array()));
            uv.extend_from_slice(&pm.uv);
            let first = idx.len() as u32;
            // a mirrored transform turns the triangles around
            if Mat3::from_mat4(*m).determinant() < 0.0 {
                for t in pm.idx.chunks_exact(3) {
                    idx.extend_from_slice(&[t[0] + base, t[2] + base, t[1] + base]);
                }
            } else {
                idx.extend(pm.idx.iter().map(|i| i + base));
            }
            Some((first, idx.len() as u32 - first, pm.material))
        };
        let draws: Vec<(u32, u32, u32)> = p.frame.models.iter().filter_map(|(m, t)| put(*m, t)).collect();
        let crystal_runs: Vec<_> = p.frame.crystals.iter().filter_map(|c| put(c.0, &c.1).map(|r| (r, c))).collect();
        self.models = (!idx.is_empty()).then(|| {
            let n = pos.len();
            let usage = wgpu::BufferUsages::VERTEX;
            let vbs = vec![
                buffer(device, queue, "pickup pos", usage, bytemuck::cast_slice(&pos)),
                buffer(device, queue, "pickup normal", usage, bytemuck::cast_slice(&nrm)),
                buffer(device, queue, "pickup uv", usage, bytemuck::cast_slice(&uv)),
                buffer(device, queue, "pickup lm uv", usage, &vec![0u8; n * 8]),
                buffer(device, queue, "pickup colour", usage, &vec![255u8; n * 4]),
            ];
            let crystals = crystal_runs
                .iter()
                .map(|((first, count, _), c)| {
                    let (_, _, ambient, alpha, key, key_pos) = **c;
                    let u = MatU { color: [ambient.x, ambient.y, ambient.z, alpha], p: [key.x, key.y, key.z, CRYSTAL_GAIN], glow: [key_pos.x, key_pos.y, key_pos.z, 0.0], p2: [0.0; 4] };
                    let ub = buffer(device, queue, "pickup crystal", wgpu::BufferUsages::UNIFORM, bytemuck::bytes_of(&u));
                    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("pickup crystal"),
                        layout: &shared.bgl1,
                        entries: &[
                            wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&shared.white) },
                            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&shared.white) },
                            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&shared.white) },
                        ],
                    });
                    (*first, *count, bind)
                })
                .collect();
            ModelGpu { vbs, ib: buffer(device, queue, "pickup index", wgpu::BufferUsages::INDEX, bytemuck::cast_slice(&idx)), draws, crystals }
        });
        // the names: white, lit by nothing, always their size (a three.js Sprite)
        let white = shared.white.clone();
        self.labels = p
            .labels
            .iter()
            .filter_map(|&(t, at, aspect)| {
                let view = scene.textures.get(t as usize).cloned().flatten()?;
                let mut u: SprU = bytemuck::Zeroable::zeroed();
                u.m_game = game_to_scene().to_cols_array_2d();
                u.uv = [[1.0, 1.0, 0.0, 0.0]; 4];
                u.lp = [[0.0, 0.0, 0.5, 1.0]; 4];
                u.li = [[1.0, 0.0, 0.0, 1.0]; 4];
                u.a = [0.0, 0.0, 1.0, 1.0];
                u.b = [0.0, 0.0, aspect, 0.0];
                u.size = [0.0, 1e9, 2e9, 1e9];
                u.c = [1.0, 1.0, 1.0, 0.0];
                u.d = [0.0, 0.0, 1.0, 0.0];
                // the picture is sRGB: white stays white
                u.color_scale = [1.0, 1.0, 1.0, 0.0];
                // 14 game units tall
                let inst = [SprI { pos: at.to_array(), color: [1.0; 4], shape: [7.0, 0.0, 0.0, 0.0], dir: [0.0; 3] }];
                Some(self.bind(device, queue, &u, &[view, white.clone(), white.clone(), white.clone()], &inst))
            })
            .collect();
        let sprites: Vec<(Sprite, Vec3)> = p.frame.sprites.iter().map(|(s, l, _)| (s.clone(), *l)).collect();
        self.sprites = sprites.iter().filter_map(|(s, l)| self.sprite(device, queue, shared, scene, props, s, *l)).collect();
    }

    /// Draws the labels and the sprites (after the map, its see-through things and the crystals).
    pub fn draw_sprites<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, format: wgpu::TextureFormat) {
        let Some(pipe) = self.pipes.get(&format) else { return };
        pass.set_pipeline(pipe);
        for d in self.labels.iter().chain(&self.sprites) {
            if d.count == 0 {
                continue;
            }
            pass.set_bind_group(2, &d.bind, &[]);
            pass.set_vertex_buffer(0, d.inst.slice(..));
            pass.draw(0..6, 0..d.count);
        }
    }
}
