//! GPU round trips of the background: the light probe around the character and the top-view minimap.
//! They read pixels back, so they are futures (the page keeps running meanwhile).

use super::Env;
use super::light::{PROBE_N, Probe, probe_from_faces};
use crate::cine::Cine;
use crate::readback::read_buffer;
use glam::{Mat4, Vec3};
use std::cell::RefCell;

const ROW: u32 = 256;

fn target(device: &wgpu::Device, size: u32, depth: bool) -> (wgpu::Texture, wgpu::TextureView) {
    let t = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("env read-back"),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: if depth { crate::scene::DEPTH } else { wgpu::TextureFormat::Rgba8Unorm },
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let v = t.create_view(&Default::default());
    (t, v)
}

fn copy(enc: &mut wgpu::CommandEncoder, tex: &wgpu::Texture, buf: &wgpu::Buffer, offset: u64, size: u32, row: u32) {
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: buf, layout: wgpu::TexelCopyBufferLayout { offset, bytes_per_row: Some(row), rows_per_image: Some(size) } },
        wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
    );
}

impl Env {
    /// Encodes the six probe faces (16x16 RGBA8 each, sun disc off) and their copy into a mappable buffer.
    pub fn encode_probe(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, height: f32) -> Option<wgpu::Buffer> {
        if !self.loaded() {
            return None;
        }
        let n = PROBE_N;
        let face_bytes = (ROW * n) as u64;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("probe read-back"),
            size: face_bytes * 6,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        let (_, depth) = target(device, n, true);
        let proj = Env::probe_proj();
        for (f, view) in Env::probe_views(height).into_iter().enumerate() {
            let (tex, color) = target(device, n, false);
            self.draw(&mut enc, &color, wgpu::TextureFormat::Rgba8Unorm, &depth, view, proj, 1 + f as u64, false, false, 1.0);
            copy(&mut enc, &tex, &buf, face_bytes * f as u64, n, ROW);
        }
        queue.submit([enc.finish()]);
        Some(buf)
    }

    /// Encodes the top view (env.js minimap): no mood grade, no sky, transparent where there is nothing.
    pub fn encode_minimap(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, size: u32) -> Option<(wgpu::Buffer, u32)> {
        let (view, proj) = self.minimap_camera()?;
        if !self.loaded() {
            return None;
        }
        // drawn with the map at its own place (env.js: group matrix identity)
        let saved = self.spot;
        self.spot = super::Spot::default();
        let row = (size * 4).div_ceil(256) * 256;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("minimap read-back"),
            size: (row * size) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        let (tex, color) = target(device, size, false);
        let (_, depth) = target(device, size, true);
        self.draw(&mut enc, &color, wgpu::TextureFormat::Rgba8Unorm, &depth, view, proj, 7, true, false, 0.0);
        copy(&mut enc, &tex, &buf, 0, size, row);
        queue.submit([enc.finish()]);
        self.spot = saved;
        // the next draw puts the placement back into the uniforms
        self.place(saved.x, saved.z, saved.turn);
        Some((buf, row))
    }
}

/// env.js lightProbe at `height` above the spot: (probe, sky colour). None when nothing is loaded.
pub async fn light_probe(cine: &RefCell<Cine>, height: f32) -> Option<(Probe, Vec3)> {
    let (device, buf) = {
        let mut c = cine.borrow_mut();
        let (device, queue) = (c.device.clone(), c.queue.clone());
        let buf = c.backdrop.encode_probe(&device, &queue, height)?;
        (device, buf)
    };
    let data = read_buffer(&device, &buf).await.ok()?;
    let n = PROBE_N as usize;
    let faces: Vec<Vec<u8>> = (0..6)
        .map(|f| {
            let mut px = Vec::with_capacity(n * n * 4);
            for y in 0..n {
                let o = f * ROW as usize * n + y * ROW as usize;
                px.extend_from_slice(&data[o..o + n * 4]);
            }
            px
        })
        .collect();
    Some(probe_from_faces(&faces))
}

/// The top view as display RGBA8 (row 0 at the top; x runs right-to-left like the in-game minimap).
pub async fn minimap(cine: &RefCell<Cine>, size: u32) -> Option<Vec<u8>> {
    let (device, buf, row) = {
        let mut c = cine.borrow_mut();
        let (device, queue) = (c.device.clone(), c.queue.clone());
        let (buf, row) = c.backdrop.encode_minimap(&device, &queue, size)?;
        (device, buf, row)
    };
    let data = read_buffer(&device, &buf).await.ok()?;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    let lut: Vec<u8> = (0..256).map(|i| (255.0 * (i as f32 / 255.0).powf(1.0 / 2.2)).round() as u8).collect();
    for y in 0..size as usize {
        let r = &data[y * row as usize..y * row as usize + size as usize * 4];
        for px in r.chunks_exact(4) {
            out.extend_from_slice(&[lut[px[0] as usize], lut[px[1] as usize], lut[px[2] as usize], px[3]]);
        }
    }
    Some(out)
}

/// The view used by stills of the background alone (tests): draws the env for a camera into an RGBA8 picture.
pub fn view_matrix(eye: Vec3, target: Vec3) -> Mat4 {
    crate::camera::look_at(eye, target, Vec3::Y)
}

/// Puts the background settings up (video.js showBackground + updateSceneLight): mood, sun, place, the layer's
/// blur / vignette / edge blending / glow / grade, and the character's light from the scene (a light probe
/// rendered around the spot, or the Deadlock probe grid). Returns the ground height at the spot.
pub async fn apply_background(cine: &RefCell<Cine>, bg: &super::BackgroundSettings) -> f32 {
    let (y, height, key) = {
        let mut c = cine.borrow_mut();
        let c = &mut *c;
        let b = &mut c.backdrop;
        b.set_mood(&bg.mood);
        b.aim_moon(bg.side);
        b.set_sky_yaw(bg.face);
        let loaded = b.loaded();
        let y = if loaded { b.place(bg.spot_x, bg.spot_z, bg.turn) } else { 0.0 };
        let sun = b.sun_from(bg.side, bg.sun);
        b.set_sun(sun);
        let ready = bg.on && loaded;
        let mood = b.mood;
        c.env.on = ready;
        c.env.blur = bg.bg_blur * 5.0;
        c.env.vignette = bg.vignette;
        c.env.light_wrap = if ready { bg.blend } else { 0.0 };
        c.env.glow = mood.glow;
        c.env.grade = Some(c.backdrop.scene_grade());
        c.env.game_bloom_strength = 0.5;
        c.invalidate();
        if !ready || !bg.scene_light {
            c.env_light = None;
            return y;
        }
        let sub = c.subject;
        if c.backdrop.baked.is_some() {
            let at = sub.anchor + Vec3::new(0.0, sub.height * 0.55, 0.0);
            if let Some(l) = c.backdrop.game_hero_light(at) {
                c.env_light = Some(l);
                return y;
            }
        }
        let key = format!("{}|{}|{}|{}|{}|{:.3}|{}", c.backdrop.id(), mood.name, bg.spot_x, bg.spot_z, bg.turn, (bg.side + bg.sun).to_radians(), sub.height);
        if c.backdrop.probe_key == key {
            if let Some((p, sky)) = c.backdrop.probe_cache.clone() {
                c.env_light = Some(c.backdrop.scene_light_from(p, sky));
                return y;
            }
        }
        (y, sub.height * 0.6, key)
    };
    let probe = light_probe(cine, height).await;
    let mut c = cine.borrow_mut();
    match probe {
        Some((p, sky)) => {
            c.backdrop.probe_key = key;
            c.backdrop.probe_cache = Some((p.clone(), sky));
            c.env_light = Some(c.backdrop.scene_light_from(p, sky));
        }
        None => c.env_light = None,
    }
    c.invalidate();
    y
}
