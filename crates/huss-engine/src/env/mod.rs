//! The background behind the character (1.2.7 env.js MapEnvironment + the environment parts of cine.js and
//! video.js): League maps, Deadlock maps with their baked light, studio backdrops and the mood sky. The background
//! is drawn once per change into the env targets (`post::EnvTargets`), lens-blurred there by
//! `Cine::blur_env`, and composited by FINAL_FRAG with the same tone and grade as the character.
//!
//! The character always stands at the origin; the map is moved and turned around them (`place`).

pub mod baked;
pub mod surface;
pub mod pickups;
pub mod ground;
mod gpu;
pub mod jobs;
pub mod light;
pub mod moods;
pub mod particles;

use self::baked::{Frames, GpuBaked, LIVE_LIGHT_SCALE};
use self::gpu::{GpuScene, PipeKey, Prog, Shared, VIEW_STRIDE, ViewU, WorldU};
use self::ground::{Ground, GroundMesh, GroundSub, MapView};
use self::light::{EnvLight, Fill, PROBE_FACES, PROBE_N, Probe};
use self::moods::{Mood, Studio, lean, linear};
use crate::camera::{look_at, orthographic, perspective};
use glam::{Mat4, Vec3};
use huss_core::baked::Baked;
use huss_core::model::Alpha;
use huss_core::scene::{Scene, Shading};

const DEG: f32 = std::f32::consts::PI / 180.0;

/// What is loaded.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    None,
    /// A League map ("map11/base_srx").
    League(String),
    /// A Deadlock map ("deadlock/new_player_basics").
    Deadlock(String),
    /// A studio backdrop ("studio/amber").
    Studio(String),
}

/// Where the character stands on the map and how the map is turned around them (env.js spot).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub turn: f32,
}

/// The background as 1.2.7's video settings describe it (settings.video).
#[derive(Debug, Clone)]
pub struct BackgroundSettings {
    pub mood: String,
    /// Where the sun stands, degrees, measured from the camera's side (0 shines from the camera).
    pub sun: f32,
    /// Where the camera stands around the character (degrees), for the sun and the moon.
    pub side: f32,
    /// How far the character is turned in place (the clouds keep still): settings.video.face.
    pub face: f32,
    pub spot_x: f32,
    pub spot_z: f32,
    pub turn: f32,
    pub bg_blur: f32,
    pub vignette: f32,
    pub blend: f32,
    pub scene_light: bool,
    /// Off: the background is hidden (settings.video.background "none" or transparent export).
    pub on: bool,
}

impl Default for BackgroundSettings {
    fn default() -> Self {
        Self {
            mood: "Cinematic".into(),
            sun: 45.0,
            side: 0.0,
            face: 0.0,
            spot_x: 0.0,
            spot_z: 0.0,
            turn: 0.0,
            bg_blur: 1.0,
            vignette: 0.3,
            blend: 0.35,
            scene_light: true,
            on: true,
        }
    }
}

pub struct Env {
    device: wgpu::Device,
    queue: wgpu::Queue,
    bc: bool,
    shared: Option<Shared>,
    bind0: Option<wgpu::BindGroup>,
    /// Layered surfaces' programs and their group 0 (lightmap, probes).
    surf: Option<surface::SurfShared>,
    bind0_surf: Option<[wgpu::BindGroup; 2]>,
    /// The map's pickups and effects (pickups.js): what the scene carries, what plays near the spot, its GPU side.
    props: Option<pickups::Props>,
    pickups: Option<pickups::Pickups>,
    pickup_gpu: Option<pickups::PickupGpu>,
    /// The scene's clock (seconds): the effects play to it (env.js setTime).
    time: f64,
    scene: Option<GpuScene>,
    pub baked: Option<GpuBaked>,
    pub kind: Kind,
    pub ground: Ground,
    pub mood: &'static Mood,
    studio: Option<&'static Studio>,
    pub spot: Spot,
    pub sun_dir: Vec3,
    sky_yaw: f32,
    view_yaw: f32,
    /// Map live lights (light_omni and small barns near the spot), game units: drawn as point lights.
    live_lights: Vec<huss_core::baked::PointLight>,
    world: WorldU,
    world_dirty: bool,
    /// The last light probe and what it was taken for (video.js probeKey).
    pub probe_key: String,
    pub probe_cache: Option<(Probe, Vec3)>,
}

/// The scene units of Deadlock (DEADLOCK_SCALE): 75 per metre.
pub const DEADLOCK_SCALE: f32 = 75.0;

impl Env {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, bc: bool) -> Env {
        let mut e = Env {
            device,
            queue,
            bc,
            shared: None,
            bind0: None,
            surf: None,
            bind0_surf: None,
            props: None,
            pickups: None,
            pickup_gpu: None,
            time: 0.0,
            scene: None,
            baked: None,
            kind: Kind::None,
            ground: Ground::default(),
            mood: moods::mood("Cinematic"),
            studio: None,
            spot: Spot::default(),
            sun_dir: Vec3::new(0.5, 0.6, -0.6).normalize(),
            sky_yaw: 0.0,
            view_yaw: 0.0,
            live_lights: Vec::new(),
            world: WorldU::default(),
            world_dirty: true,
            probe_key: String::new(),
            probe_cache: None,
        };
        e.set_mood("Cinematic");
        e
    }

    fn shared(&mut self) -> &mut Shared {
        if self.shared.is_none() {
            self.shared = Some(Shared::new(&self.device, &self.queue));
        }
        self.shared.as_mut().unwrap()
    }

    /// Something is loaded and can be drawn.
    pub fn loaded(&self) -> bool {
        self.kind != Kind::None && self.scene.is_some()
    }

    /// The id of what is loaded ("map11/base_srx", "deadlock/hero_testing", "studio/amber"), or "".
    pub fn id(&self) -> String {
        match &self.kind {
            Kind::None => String::new(),
            Kind::League(id) => id.clone(),
            Kind::Deadlock(n) => format!("deadlock/{n}"),
            Kind::Studio(k) => format!("studio/{k}"),
        }
    }

    /// GPU bytes of the loaded background (meshes, textures, baked light).
    pub fn gpu_bytes(&self) -> u64 {
        self.scene.as_ref().map_or(0, |s| s.bytes) + self.baked.as_ref().map_or(0, |b| b.bytes)
    }

    pub fn unload(&mut self) {
        self.scene = None;
        self.baked = None;
        self.bind0 = None;
        self.bind0_surf = None;
        self.props = None;
        self.pickups = None;
        if let Some(g) = &mut self.pickup_gpu {
            g.models = None;
            g.labels.clear();
            g.sprites.clear();
        }
        self.kind = Kind::None;
        self.ground = Ground::default();
        self.studio = None;
        self.live_lights.clear();
        self.probe_key.clear();
        self.probe_cache = None;
        self.world_dirty = true;
    }

    // ------------------------------------------------------------ loading

    fn ground_from(s: &Scene) -> Vec<GroundMesh> {
        s.meshes
            .iter()
            .map(|m| GroundMesh {
                pos: m.positions.clone(),
                idx: m.indices.clone(),
                min: m.bounds_min,
                max: m.bounds_max,
                subs: m
                    .submeshes
                    .iter()
                    .map(|sm| GroundSub {
                        start: sm.start,
                        end: sm.start + sm.count,
                        walkable: s.materials.get(sm.material as usize).is_some_and(|mt| mt.ground),
                    })
                    .collect(),
            })
            .collect()
    }

    /// A League map from the backend's `load_map` (env.js load). Its typical height and top view come with it.
    pub fn set_league(&mut self, s: &Scene) -> Result<(), String> {
        if s.meshes.is_empty() {
            return Err("this map has no geometry this app can show".into());
        }
        self.unload();
        self.shared();
        let gs = GpuScene::upload(&self.device, &self.queue, self.shared.as_ref().unwrap(), s, false, self.bc, None);
        self.scene = Some(gs);
        self.ground = Ground {
            meshes: Self::ground_from(s),
            typical_y: s.typical_y,
            view: Some(MapView { cx: s.view[0], cz: s.view[1], span: s.view[2] }),
            bounds: None,
        };
        self.ground.bounds = Ground::bounds_of(&self.ground.meshes);
        self.kind = Kind::League(s.id.clone());
        self.place(self.spot.x, self.spot.z, self.spot.turn);
        self.set_mood(self.mood.name);
        Ok(())
    }

    /// A Deadlock map (scene from `deadlock_map_scene`, its baked light from `deadlock_map_light` or None).
    /// The floor height and the top view come from rays through the middle (env.js loadDeadlock).
    pub fn set_deadlock(&mut self, name: &str, s: &Scene, baked: Option<Baked>) -> Result<(), String> {
        if s.meshes.is_empty() {
            return Err("this map has no geometry this app can show".into());
        }
        self.unload();
        self.shared();
        if self.surf.is_none() {
            self.surf = Some(surface::SurfShared::new(&self.device));
        }
        let gs = GpuScene::upload(&self.device, &self.queue, self.shared.as_ref().unwrap(), s, true, self.bc, self.surf.as_ref().map(|f| &f.bgl2));
        self.scene = Some(gs);
        self.ground = Ground { meshes: Self::ground_from(s), ..Default::default() };
        // the floor height: the height most spots in the middle stand at; ground probing sees every surface
        for m in &mut self.ground.meshes {
            for sub in &mut m.subs {
                sub.walkable = false;
            }
        }
        self.ground.layout_by_rays();
        self.baked = baked.map(|k| GpuBaked::new(&self.device, &self.queue, k));
        self.live_lights = self.baked.as_ref().map(|b| b.cpu.lights.clone()).unwrap_or_default();
        self.props = pickups::Props::from_scene(s);
        self.build_pickups();
        self.kind = Kind::Deadlock(name.to_string());
        self.place(self.spot.x, self.spot.z, self.spot.turn);
        self.set_mood(self.mood.name);
        Ok(())
    }

    /// Replaces the baked light of the Deadlock map that is up (another spot picks other reflections and lamps;
    /// None goes back to the mood's sun and sky).
    pub fn set_baked(&mut self, baked: Option<Baked>) {
        if !matches!(self.kind, Kind::Deadlock(_)) {
            return;
        }
        self.baked = baked.map(|k| GpuBaked::new(&self.device, &self.queue, k));
        self.live_lights = self.baked.as_ref().map(|b| b.cpu.lights.clone()).unwrap_or_default();
        self.bind0 = None;
        self.bind0_surf = None;
        self.build_pickups();
        self.probe_key.clear();
        self.place(self.spot.x, self.spot.z, self.spot.turn);
        self.set_mood(self.mood.name);
    }

    /// The pickups and effects around the baked light's spot (pickups.js buildPickups; only with baked light).
    fn build_pickups(&mut self) {
        self.pickups = match (&self.props, &self.baked) {
            (Some(p), Some(b)) => {
                let mut k = pickups::Pickups::build(p, &b.cpu, &["gun", "movement"]);
                k.set_time(p, self.time);
                (!k.is_empty()).then_some(k)
            }
            _ => None,
        };
        self.world_dirty = true;
    }

    /// The scene's clock in seconds (env.js setTime): the map's effects and pickups play to it.
    pub fn set_time(&mut self, time: f64) {
        self.time = time;
        if let (Some(k), Some(p)) = (&mut self.pickups, &self.props) {
            let v = k.version;
            k.set_time(p, time);
            if k.version != v {
                self.world_dirty = true;
            }
        }
    }

    /// The point lights drawn on the map and the character: the pickups' own, then the map's lamps (at most 8,
    /// env.js setPointLights(pickups.lights + mapLiveLights)).
    fn point_lights(&self) -> Vec<huss_core::baked::PointLight> {
        self.pickups.iter().flat_map(|k| k.lights.iter().copied()).chain(self.live_lights.iter().copied()).take(8).collect()
    }

    /// The map's own live lamps near a spot (game units): env.js mapLiveLights; drawn after the pickups' lights.
    pub fn set_live_lights(&mut self, lights: Vec<huss_core::baked::PointLight>) {
        self.live_lights = lights;
        self.world_dirty = true;
    }

    /// A studio backdrop ("amber", ...): floor, wall and ceiling built here, floor at height 0 (env.js loadStudio).
    pub fn set_studio(&mut self, key: &str) {
        self.unload();
        self.shared();
        let st = moods::studio(key);
        let s = studio_scene();
        let gs = GpuScene::upload(&self.device, &self.queue, self.shared.as_ref().unwrap(), &s, false, self.bc, None);
        self.scene = Some(gs);
        let r = moods::STUDIO_RADIUS;
        self.ground = Ground {
            meshes: Self::ground_from(&s),
            typical_y: 0.0,
            view: Some(MapView { cx: 0.0, cz: 0.0, span: r }),
            bounds: Some([-r, r, -r, r]),
        };
        self.studio = Some(st);
        self.kind = Kind::Studio(st.key.to_string());
        self.place(0.0, 0.0, self.spot.turn);
        self.set_mood(self.mood.name);
    }

    // ------------------------------------------------------------ placing the character

    /// Stand the character at (x, z) of the map, with the map turned around them by `turn` degrees (env.js place).
    /// Returns the ground height there.
    pub fn place(&mut self, x: f32, z: f32, turn: f32) -> f32 {
        let y = if self.loaded() { self.ground.ground_at(x, z).unwrap_or(0.0) } else { 0.0 };
        self.spot = Spot { x, y, z, turn };
        self.world_dirty = true;
        y
    }

    /// The map's placement: RotY(turn)·T(-spot).
    pub fn place_matrix(&self) -> Mat4 {
        let s = self.spot;
        Mat4::from_rotation_y(s.turn * DEG) * Mat4::from_translation(Vec3::new(-s.x, -s.y, -s.z))
    }

    pub fn frames(&self) -> Frames {
        Frames::new(self.place_matrix(), DEADLOCK_SCALE)
    }

    // ------------------------------------------------------------ look

    /// env.js setMood.
    pub fn set_mood(&mut self, name: &str) {
        self.mood = moods::mood(name);
        self.world_dirty = true;
    }

    /// The clouds turn with the character's own turn (degrees), so turning them leaves the sky in place.
    pub fn set_sky_yaw(&mut self, deg: f32) {
        self.sky_yaw = deg * DEG;
        self.world_dirty = true;
    }

    /// The moon hangs behind the character as seen from where the camera stands (degrees).
    pub fn aim_moon(&mut self, view_yaw: f32) {
        self.view_yaw = view_yaw;
        self.world_dirty = true;
    }

    /// A direction from the character toward the sun.
    pub fn set_sun(&mut self, dir: Vec3) {
        self.sun_dir = dir.normalize();
        self.world_dirty = true;
    }

    /// video.js updateSceneLight's sun: `(side + sun)` degrees around, the mood's elevation.
    pub fn sun_from(&self, side: f32, sun: f32) -> Vec3 {
        let a = (side + sun) * DEG;
        let el = self.mood.sun.up * DEG;
        Vec3::new(a.sin() * el.cos(), el.sin(), a.cos() * el.cos())
    }

    /// The mood's film grade over character and background: (contrast, sat, shadow lean, high lean).
    pub fn scene_grade(&self) -> crate::cine::SceneGrade {
        let g = &self.mood.grade;
        crate::cine::SceneGrade { contrast: g.contrast, sat: g.sat, shadow: lean(g.shadow, g.split), high: lean(g.high, g.split) }
    }

    fn game_sky_on(&self) -> bool {
        self.baked.as_ref().is_some_and(|b| b.sky.is_some())
    }

    fn update_world(&mut self) {
        let m = self.mood;
        let v4 = |v: Vec3, w: f32| [v.x, v.y, v.z, w];
        let mut u = WorldU::default();
        let tint = linear(m.tint) * m.bright;
        u.tint = v4(tint, m.sat);
        u.fog = v4(linear(m.fog_color), m.fog);
        u.sun_dir = v4(self.sun_dir, 0.0);
        u.sun_haze = v4(linear(m.sun.color) * (m.sun.haze * 0.55), 0.0);
        u.sky_top = v4(linear(m.sky_top), self.sky_yaw);
        u.sky_low = v4(linear(m.sky_low), m.clouds);
        u.sun_color = v4(linear(m.sun.color), m.sun.glow);
        u.cloud = v4(linear(m.cloud_color), m.cloud_shade);
        if let Some(moon) = m.moon {
            let az = (self.view_yaw + 180.0 - moon.side) * DEG;
            let el = moon.up * DEG;
            u.moon_dir = [az.sin() * el.cos(), el.sin(), az.cos() * el.cos(), moon.size * DEG];
            u.moon_color = v4(linear(moon.color), moon.glow);
        }
        u.sun_disc = [m.sun.disc, 0.0, 0.0, 0.0];
        if let Some(st) = self.studio {
            u.wall_top = v4(linear(st.wall_top), 0.0);
            u.wall_low = v4(linear(st.wall_low), 0.0);
            u.haze = v4(linear(st.haze), st.smoke);
            u.floor = v4(linear(st.floor), 0.0);
            u.pool = v4(linear(st.pool) * st.pool_power, st.pool_size);
            u.ring = v4(linear(st.ring) * st.ring_power, st.ring_r);
        }
        if matches!(self.kind, Kind::Deadlock(_)) {
            // a Deadlock map is lit for real: sun and sky take the mood's colours (and its tint and brightness)
            u.lit_sun = v4(linear(m.sun.color) * tint * (m.sun.power * 1.25), 0.0);
            let sky = linear(m.sky_low).lerp(linear(m.sky_top), 0.35) * tint;
            u.lit_sky = v4(sky * (m.ambient * 1.5), 0.0);
            u.lit_ground = v4(linear("#5a5048") * tint * (m.ambient * 1.5), 0.0);
            if m.fog > 0.0 {
                u.fog2 = v4(linear(m.fog_color), m.fog * 0.9);
            }
            let f = self.frames();
            u.file_from_world = f.file_from_world.to_cols_array_2d();
            u.file_rot = Mat4::from_mat3(f.file_rot).to_cols_array_2d();
            if let Some(b) = &self.baked {
                let k = &b.cpu;
                u.lm = [k.gain, k.flip_dc as u32 as f32, b.probe_shadows.is_some() as u32 as f32, if b.probes.is_some() { k.volumes.len().min(16) as f32 } else { 0.0 }];
                if let Some(moon) = k.moon {
                    u.lm_moon_dir = [moon.to_light[0], moon.to_light[1], moon.to_light[2], 0.0];
                    u.lm_moon_color = [moon.color[0], moon.color[1], moon.color[2], 0.0];
                    u.lm_moon_channel = moon.channel;
                }
                for (i, v) in k.volumes.iter().take(16).enumerate() {
                    u.vol_to_local[i] = Mat4::from_cols_array(&v.to_local).to_cols_array_2d();
                    u.vol_scale[i] = v.scale;
                    u.vol_offset[i] = v.offset;
                    u.vol_bmin[i] = v.border_min;
                    u.vol_bmax[i] = v.border_max;
                    u.vol_inv_edge[i] = v.inv_edge;
                    u.vol_extend[i] = v.extend;
                }
                let lights = self.point_lights();
                u.pt = [lights.len() as f32, 0.0, 0.0, 0.0];
                for (i, l) in lights.iter().enumerate() {
                    u.pt_pos[i] = [l.pos[0], l.pos[1], l.pos[2], l.range];
                    u.pt_color[i] = [l.color[0], l.color[1], l.color[2], 0.0];
                }
                if let (Some(r), Some(_)) = (k.reflection, &b.env) {
                    u.env_to_local = Mat4::from_cols_array(&r.to_local).to_cols_array_2d();
                    u.env_to_world = Mat4::from_cols_array(&r.to_world).to_cols_array_2d();
                    u.env_box_min = [r.box_min[0], r.box_min[1], r.box_min[2], 1.0];
                    u.env_box_max = [r.box_max[0], r.box_max[1], r.box_max[2], r.last_mip];
                    u.env_sh = r.sh;
                }
                if b.sky.is_some() {
                    u.game_sky = [k.sky_scale[0], k.sky_scale[1], k.sky_scale[2], 1.0];
                }
            }
        }
        self.world = u;
        self.world_dirty = false;
        let buf = self.shared().world_buf.clone();
        self.queue.write_buffer(&buf, 0, bytemuck::bytes_of(&self.world));
    }

    fn bind0(&mut self) -> wgpu::BindGroup {
        if let Some(b) = &self.bind0 {
            return b.clone();
        }
        let device = self.device.clone();
        self.shared();
        let pick = |v: Option<&wgpu::TextureView>, d: &wgpu::TextureView| v.cloned().unwrap_or_else(|| d.clone());
        let b = self.baked.as_ref();
        let sh = self.shared.as_ref().unwrap();
        let views = [
            pick(b.and_then(|b| b.dc.as_ref()), &sh.zero_f),
            pick(b.and_then(|b| b.lum.as_ref()), &sh.white),
            pick(b.and_then(|b| b.shadows.as_ref()), &sh.black),
            pick(b.and_then(|b| b.probes.as_ref()), &sh.zero_3d),
            pick(b.and_then(|b| b.probe_shadows.as_ref()), &sh.zero_3d8),
            pick(b.and_then(|b| b.sky.as_ref()), &sh.zero_f),
            pick(b.and_then(|b| b.env.as_ref()), &sh.zero_f),
        ];
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &sh.view_buf, offset: 0, size: wgpu::BufferSize::new(std::mem::size_of::<ViewU>() as u64) }),
            },
            wgpu::BindGroupEntry { binding: 1, resource: sh.world_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sh.repeat) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&sh.clamp) },
        ];
        for (i, v) in views.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry { binding: 4 + i as u32, resource: wgpu::BindingResource::TextureView(v) });
        }
        let g = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("env"), layout: &sh.bgl0, entries: &entries });
        self.bind0 = Some(g.clone());
        if let Some(sf) = &self.surf {
            // the same resources, cut to what the layered surfaces' light reads (lightmaps or probes, reflections)
            let pick = |bindings: &[u32]| -> Vec<wgpu::BindGroupEntry> {
                entries.iter().filter(|e| e.binding < 4 || bindings.contains(&e.binding)).cloned().collect()
            };
            let lm = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("env lightmap"), layout: &sf.bgl0_lm, entries: &pick(&[4, 5, 6, 10]) });
            let pr = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("env probes"), layout: &sf.bgl0_probe, entries: &pick(&[7, 8, 10]) });
            self.bind0_surf = Some([lm, pr]);
        }
        g
    }

    // ------------------------------------------------------------ drawing

    /// Draws the background for a camera into `color` (+ `depth`), cleared first (cine.js renderEnv's draw).
    /// `slot` picks one of the view uniform slots (several draws can share one submit). `neutral`: no mood tint (Deadlock fog stays, as in 1.2.7),
    /// fog or haze and no sky (the minimap); `sun_disc`: false for the light probe.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        depth: &wgpu::TextureView,
        view: Mat4,
        proj: Mat4,
        slot: u64,
        neutral: bool,
        sun_disc: bool,
        clear_alpha: f64,
    ) {
        if self.world_dirty {
            self.update_world();
        }
        let cam = view.inverse().w_axis.truncate();
        let rot_only = Mat4::from_mat3(glam::Mat3::from_mat4(view));
        let u = ViewU {
            view: view.to_cols_array_2d(),
            proj: proj.to_cols_array_2d(),
            inv_vp: (proj * rot_only).inverse().to_cols_array_2d(),
            model: self.place_matrix().to_cols_array_2d(),
            cam: [cam.x, cam.y, cam.z, neutral as u32 as f32],
            opts: [sun_disc as u32 as f32, 0.0, 0.0, 0.0],
        };
        let vb = self.shared().view_buf.clone();
        self.queue.write_buffer(&vb, slot * VIEW_STRIDE, bytemuck::bytes_of(&u));
        let bind0 = self.bind0();
        let device = self.device.clone();
        // which sky: the map's own (Deadlock baked), the mood's, or none (studio, minimap)
        let sky = if neutral || matches!(self.kind, Kind::Studio(_)) {
            None
        } else if self.game_sky_on() {
            Some(Prog::GameSky)
        } else {
            Some(Prog::Sky)
        };
        // make every pipeline first (they are borrowed while the pass records)
        let mut keys = Vec::new();
        if let Some(p) = sky {
            keys.push(PipeKey { prog: p, blend: false, cull: false, format });
        }
        // a layered surface under baked light takes its own program (gamesurfaces.js), else its first layer's
        let draw_keys: Vec<(PipeKey, Option<surface::SurfKey>)> = match &self.scene {
            Some(s) => s
                .draws
                .iter()
                .map(|d| {
                    let m = &s.materials[d.material as usize];
                    let prog = self.prog_for(s.lit, m.shading, d.lightmapped);
                    let blend = m.alpha == Alpha::Blend || m.shading == Shading::Veil;
                    let key = PipeKey { prog, blend, cull: !m.double_sided && s.lit, format };
                    let sk = match (&m.surf, prog) {
                        (Some(sm), Prog::Lightmap | Prog::Probes) => Some(surface::SurfKey::new(prog == Prog::Lightmap, &sm.surface, key)),
                        _ => None,
                    };
                    (key, sk)
                })
                .collect(),
            None => Vec::new(),
        };
        keys.extend(draw_keys.iter().filter(|k| k.1.is_none()).map(|k| k.0));
        let shared = self.shared.as_mut().unwrap();
        for k in &keys {
            shared.pipeline(&device, *k);
        }
        if let Some(sf) = self.surf.as_mut() {
            for k in draw_keys.iter().filter_map(|k| k.1) {
                sf.pipeline(&device, k);
            }
        }
        // the pickups' frame, and the pipelines they draw with
        let mut pickup_keys: Vec<PipeKey> = Vec::new();
        let model_prog = |sh: Shading| if sh == Shading::Veil { Prog::Veil } else { Prog::Probes };
        if self.baked.as_ref().is_some_and(|b| b.probes.is_some()) && let (Some(k), Some(props), Some(sc), Some(sf)) = (&self.pickups, &self.props, &self.scene, &self.surf) {
            let shared = self.shared.as_ref().unwrap();
            let g = self.pickup_gpu.get_or_insert_with(|| pickups::PickupGpu::new(&device, &shared.bgl0, &sf.bgl_empty));
            g.update(&device, &self.queue, shared, sc, props, k);
            g.pipeline(&device, format);
            if let Some(mg) = &g.models {
                for &(_, _, mat) in &mg.draws {
                    let m = &sc.materials[mat as usize];
                    let blend = m.alpha == Alpha::Blend;
                    pickup_keys.push(PipeKey { prog: model_prog(m.shading), blend, cull: !m.double_sided, format });
                }
                if !mg.crystals.is_empty() {
                    pickup_keys.push(PipeKey { prog: Prog::Crystal, blend: true, cull: true, format });
                }
            }
        }
        let shared = self.shared.as_mut().unwrap();
        for k in &pickup_keys {
            shared.pipeline(&device, *k);
        }
        let shared = self.shared.as_ref().unwrap();
        let surf = self.surf.as_ref();
        let bind0_surf = self.bind0_surf.as_ref();
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("env"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.0, g: 0.0, b: 0.0, a: clear_alpha }), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &bind0, &[(slot * VIEW_STRIDE) as u32]);
        if let Some(p) = sky {
            pass.set_pipeline(&shared.pipes[&PipeKey { prog: p, blend: false, cull: false, format }]);
            // the sky needs a material group too: any will do
            if let Some(m) = self.scene.as_ref().and_then(|s| s.materials.first()) {
                pass.set_bind_group(1, &m.bind, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        let Some(s) = &self.scene else { return };
        let mut last_chunk = u32::MAX;
        let mut last_mat = u32::MAX;
        let mut last_key = None;
        // which group 0 is bound: 0 the full one, 1 lightmap surfaces, 2 probe surfaces
        let mut layout = 0u8;
        for (d, key) in s.draws.iter().zip(&draw_keys) {
            if last_key != Some(*key) {
                let want = match key.1 {
                    Some(k) if k.lm => 1,
                    Some(_) => 2,
                    None => 0,
                };
                if want != layout {
                    match (want, bind0_surf, surf) {
                        (0, _, _) => pass.set_bind_group(0, &bind0, &[(slot * VIEW_STRIDE) as u32]),
                        (n, Some(b), Some(sf)) => {
                            pass.set_bind_group(0, &b[n as usize - 1], &[(slot * VIEW_STRIDE) as u32]);
                            pass.set_bind_group(1, &sf.empty, &[]);
                        }
                        _ => {}
                    }
                    layout = want;
                    last_mat = u32::MAX;
                }
                match (key.1, surf) {
                    (Some(k), Some(sf)) => pass.set_pipeline(&sf.pipes[&k]),
                    _ => pass.set_pipeline(&shared.pipes[&key.0]),
                }
                last_key = Some(*key);
            }
            if d.chunk != last_chunk {
                let c = &s.chunks[d.chunk as usize];
                for (i, vb) in c.vbs.iter().enumerate() {
                    pass.set_vertex_buffer(i as u32, vb.slice(..));
                }
                pass.set_index_buffer(c.ib.slice(..), wgpu::IndexFormat::Uint32);
                last_chunk = d.chunk;
            }
            if d.material != last_mat {
                let m = &s.materials[d.material as usize];
                match (&m.surf, layout) {
                    (Some(sm), 1 | 2) => pass.set_bind_group(2, &sm.bind, &[]),
                    _ => pass.set_bind_group(1, &m.bind, &[]),
                }
                last_mat = d.material;
            }
            pass.draw_indexed(d.first..d.first + d.count, d.base_vertex, 0..1);
        }
        // the pickups and effects: their models, the crystals, then the sprites (renderOrder 5, then 10)
        let (Some(g), true) = (&self.pickup_gpu, self.pickups.is_some()) else { return };
        if layout != 0 {
            pass.set_bind_group(0, &bind0, &[(slot * VIEW_STRIDE) as u32]);
        }
        if let Some(mg) = &g.models {
            for (i, vb) in mg.vbs.iter().enumerate() {
                pass.set_vertex_buffer(i as u32, vb.slice(..));
            }
            pass.set_index_buffer(mg.ib.slice(..), wgpu::IndexFormat::Uint32);
            let mut keys = pickup_keys.iter();
            for &(first, count, mat) in &mg.draws {
                let Some(k) = keys.next() else { break };
                pass.set_pipeline(&shared.pipes[k]);
                pass.set_bind_group(1, &s.materials[mat as usize].bind, &[]);
                pass.draw_indexed(first..first + count, 0, 0..1);
            }
            if let Some(k) = keys.next() {
                pass.set_pipeline(&shared.pipes[k]);
                for (first, count, bind) in &mg.crystals {
                    pass.set_bind_group(1, bind, &[]);
                    pass.draw_indexed(*first..*first + *count, 0, 0..1);
                }
            }
        }
        if let Some(sf) = surf {
            pass.set_bind_group(1, &sf.empty, &[]);
            g.draw_sprites(&mut pass, format);
        }
    }

    fn prog_for(&self, lit: bool, shading: Shading, lightmapped: bool) -> Prog {
        if !lit {
            return if matches!(self.kind, Kind::Studio(_)) { Prog::Studio } else { Prog::Map };
        }
        if shading == Shading::Veil {
            return Prog::Veil;
        }
        match &self.baked {
            Some(b) if lightmapped && b.lightmapped() => Prog::Lightmap,
            Some(b) if b.probes.is_some() => Prog::Probes,
            // 1.2.7 leaves a surface without lightmap or probes on its glTF material, lit by the mood's lights
            _ => Prog::Lit,
        }
    }

    /// The six probe faces' view matrices (env.js lightProbe), camera at `height` above the spot.
    pub fn probe_views(height: f32) -> Vec<Mat4> {
        PROBE_FACES
            .iter()
            .map(|(f, u)| {
                let eye = Vec3::new(0.0, height, 0.0);
                look_at(eye, eye + Vec3::from(*f), Vec3::from(*u))
            })
            .collect()
    }

    pub fn probe_proj() -> Mat4 {
        perspective(90.0 * DEG, 1.0, 5.0, 200000.0)
    }

    /// The minimap camera: straight down over the top view, x right-to-left and z bottom-to-top.
    pub fn minimap_camera(&self) -> Option<(Mat4, Mat4)> {
        let m = self.ground.view?;
        let eye = Vec3::new(m.cx, 50000.0, m.cz);
        let view = look_at(eye, Vec3::new(m.cx, 0.0, m.cz), Vec3::Z);
        Some((view, orthographic(-m.span, m.span, -m.span, m.span, 1.0, 200000.0)))
    }

    // ------------------------------------------------------------ the character's light

    /// video.js gameHeroLight: on a Deadlock map with baked light, the probe grid's ambient cube where the character
    /// stands and the map's sky light (or the strongest live light there) as the key light. `at`: world point
    /// ~55% up the character.
    pub fn game_hero_light(&self, at: Vec3) -> Option<EnvLight> {
        let b = self.baked.as_ref()?;
        let f = self.frames();
        let (faces, moon_visible) = baked::game_light_at(&b.cpu, f.game_position(at))?;
        let mean = faces.iter().fold(Vec3::ZERO, |s, c| s + *c) / 6.0;
        let top = mean.max_element().max(1e-4);
        let moon = b.cpu.moon.map(|m| Fill { dir: f.world_direction(Vec3::from(m.to_light)), color: Vec3::from(m.color), power: moon_visible });
        let lum = |c: Vec3| 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z;
        let hero = f.game_position(at);
        let mut best: Option<(Fill, f32)> = None;
        for l in self.point_lights().iter() {
            let pos = Vec3::from(l.pos);
            let fall = (1.0 - pos.distance(hero) / l.range).clamp(0.0, 1.0);
            let c = Vec3::from(l.color);
            let lu = fall * lum(c);
            if best.as_ref().is_none_or(|b| lu > b.1) {
                best = Some((Fill { dir: (f.world_position(pos) - at).normalize(), color: c, power: fall }, lu));
            }
        }
        let moon_lum = moon.map_or(0.0, |m| m.power * lum(m.color));
        let (key, fill) = match best {
            Some((k, lu)) if lu > 0.05 * moon_lum.max(1e-3) => (Some(k), moon),
            _ => (moon, None),
        };
        Some(EnvLight {
            sun_dir: key.map_or(Vec3::Y, |k| k.dir),
            sun_color: key.map_or(Vec3::ZERO, |k| k.color),
            sun: key.map_or(0.0, |k| k.power),
            fill,
            ambient: 1.0,
            relight: 1.0,
            sky_tint: mean / top,
            probe: Probe::Cube { faces, to_game: f.to_game() },
        })
    }

    /// The light from a rendered probe (video.js updateSceneLight): the mood's sun plus the surroundings.
    pub fn scene_light_from(&self, probe: Probe, sky: Vec3) -> EnvLight {
        let m = self.mood;
        let top = sky.max_element().max(1e-3);
        EnvLight {
            sun_dir: self.sun_dir,
            sun_color: linear(m.sun.color),
            sun: m.sun.power,
            fill: None,
            ambient: m.ambient,
            relight: 0.72,
            sky_tint: sky / top,
            probe,
        }
    }

    pub fn live_light_scale() -> f32 {
        LIVE_LIGHT_SCALE
    }

    /// Bounds-check helper for the UI: the ground height at a spot, or None when there is nothing there.
    pub fn ground_at(&self, x: f32, z: f32) -> Option<f32> {
        self.ground.ground_at(x, z)
    }

    pub fn probe_size() -> u32 {
        PROBE_N
    }
}

/// The studio set (env.js loadStudio): floor disc, open cylinder wall, ceiling disc. uv.x marks the floor.
pub fn studio_scene() -> Scene {
    use huss_core::scene::{SceneMaterial, SceneMesh, SceneSubmesh};
    let (r, h) = (moods::STUDIO_RADIUS, moods::STUDIO_HEIGHT);
    let disc = |segs: u32, y: f32, floor: bool| {
        let mut pos = vec![[0.0, y, 0.0]];
        for i in 0..=segs {
            let a = i as f32 / segs as f32 * std::f32::consts::TAU;
            // CircleGeometry in the xy plane, turned flat: rotateX(-90°) gives (x, 0, -y), rotateX(90°) (x, 0, y)
            let (x, yy) = (r * a.cos(), r * a.sin());
            pos.push(if floor { [x, y, -yy] } else { [x, y, yy] });
        }
        let mut idx = Vec::new();
        for i in 1..=segs {
            idx.extend_from_slice(&[0, i, i + 1]);
        }
        (pos, idx)
    };
    let mut meshes = Vec::new();
    let mut push = |pos: Vec<[f32; 3]>, idx: Vec<u32>, floor: bool, material: u32| {
        let n = pos.len();
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for p in &pos {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let count = idx.len() as u32;
        meshes.push(SceneMesh {
            positions: pos,
            uvs: vec![[if floor { 1.0 } else { 0.0 }, 0.0]; n],
            indices: idx,
            submeshes: vec![SceneSubmesh { material, start: 0, count }],
            bounds_min: lo,
            bounds_max: hi,
            ..Default::default()
        });
    };
    let (p, i) = disc(128, 0.0, true);
    push(p, i, true, 0);
    // the wall: CylinderGeometry(R, R, H, 160, 1, open) moved up to stand from -40 to H-40
    let segs = 160u32;
    let mut pos = Vec::new();
    for row in 0..2 {
        let y = if row == 0 { h - 40.0 } else { -40.0 };
        for i in 0..=segs {
            let a = i as f32 / segs as f32 * std::f32::consts::TAU;
            pos.push([r * a.sin(), y, r * a.cos()]);
        }
    }
    let mut idx = Vec::new();
    for i in 0..segs {
        let (a, b, c, d) = (i, i + segs + 1, i + segs + 2, i + 1);
        idx.extend_from_slice(&[a, b, d, b, c, d]);
    }
    push(pos, idx, false, 1);
    let (p, i) = disc(64, h - 40.0, false);
    push(p, i, false, 1);
    let mat = |name: &str, ground: bool| SceneMaterial { name: name.into(), double_sided: true, ground, color: [1.0; 4], roughness: 1.0, cutoff: -1.0, ..Default::default() };
    Scene {
        id: "studio".into(),
        name: "Studio".into(),
        game: "studio".into(),
        meshes,
        materials: vec![mat("floor", true), mat("wall", false)],
        ..Default::default()
    }
}
