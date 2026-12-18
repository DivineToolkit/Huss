//! A Deadlock map's baked light on the GPU, and the same light read on the CPU for the character
//! (bakedlight.js gameLightAt, worldDirectionOf, gameDirectionOf, gamePositionOf).

use super::gpu::texture;
use glam::{Mat3, Mat4, Vec3, Vec4};
use huss_core::baked::{Baked, BakedFormat, BakedTex};

pub const SOURCE_UNIT: f32 = 0.0254;
/// How bright the map's live lamps are drawn, per unit of their colour times 2^brightness (env.js LIVE_LIGHT_SCALE).
pub const LIVE_LIGHT_SCALE: f32 = 12.0;

pub struct GpuBaked {
    pub dc: Option<wgpu::TextureView>,
    pub lum: Option<wgpu::TextureView>,
    pub shadows: Option<wgpu::TextureView>,
    pub probes: Option<wgpu::TextureView>,
    pub probe_shadows: Option<wgpu::TextureView>,
    pub sky: Option<wgpu::TextureView>,
    pub env: Option<wgpu::TextureView>,
    /// CPU copies for the character's light (the GPU textures are what the map draws with).
    pub cpu: Baked,
    pub bytes: u64,
}

fn format_of(f: BakedFormat) -> wgpu::TextureFormat {
    match f {
        BakedFormat::Rgba16F => wgpu::TextureFormat::Rgba16Float,
        BakedFormat::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
        BakedFormat::Rgb9e5 => wgpu::TextureFormat::Rgb9e5Ufloat,
    }
}

fn upload(device: &wgpu::Device, queue: &wgpu::Queue, t: &BakedTex, label: &str) -> wgpu::TextureView {
    let bpp = t.format.bytes();
    let dim = if t.depth > 1 { wgpu::TextureDimension::D3 } else { wgpu::TextureDimension::D2 };
    let mut levels: Vec<&[u8]> = Vec::new();
    let mut off = 0usize;
    for i in 0..t.levels.max(1) {
        let (w, h) = ((t.width >> i).max(1) as usize, (t.height >> i).max(1) as usize);
        let n = w * h * t.depth.max(1) as usize * bpp;
        if off + n > t.data.len() {
            break;
        }
        levels.push(&t.data[off..off + n]);
        off += n;
    }
    texture(device, queue, label, (t.width, t.height, t.depth.max(1)), dim, format_of(t.format), &levels).create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(if t.depth > 1 { wgpu::TextureViewDimension::D3 } else { wgpu::TextureViewDimension::D2 }),
        ..Default::default()
    })
}

impl GpuBaked {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, mut k: Baked) -> GpuBaked {
        let mut bytes = 0u64;
        let mut up = |t: &Option<BakedTex>, label: &str| {
            t.as_ref().map(|t| {
                bytes += t.data.len() as u64;
                upload(device, queue, t, label)
            })
        };
        let g = GpuBaked {
            dc: up(&k.dc, "lightmap dc"),
            lum: up(&k.lum, "lightmap lum"),
            shadows: up(&k.shadows, "lightmap shadows"),
            probes: up(&k.probes, "probes"),
            probe_shadows: up(&k.probe_shadows, "probe shadows"),
            sky: up(&k.sky, "game sky"),
            env: up(&k.env, "reflections"),
            bytes,
            cpu: Baked::default(),
        };
        // the GPU has the big pictures; only the probe grid stays in RAM (the character's light reads it)
        for t in [&mut k.dc, &mut k.lum, &mut k.shadows, &mut k.sky, &mut k.env] {
            *t = None;
        }
        GpuBaked { cpu: k, ..g }
    }

    pub fn lightmapped(&self) -> bool {
        self.dc.is_some() && self.lum.is_some()
    }
}

/// The map's frames once it is placed: `place` is the map group's matrix (RotY(turn)·T(-spot)); the scene's
/// vertices are the map file's metres times `scale`.
#[derive(Debug, Clone, Copy)]
pub struct Frames {
    /// world -> map file (metres)
    pub file_from_world: Mat4,
    /// its rotation (world direction -> file direction)
    pub file_rot: Mat3,
}

impl Frames {
    pub fn new(place: Mat4, scale: f32) -> Frames {
        let root = place * Mat4::from_scale(Vec3::splat(scale));
        let file_from_world = root.inverse();
        // remove the scale, then invert the rotation (its transpose)
        let m = Mat3::from_mat4(root);
        let m = Mat3::from_cols(m.x_axis.normalize(), m.y_axis.normalize(), m.z_axis.normalize());
        Frames { file_from_world, file_rot: m.transpose() }
    }
    /// gamePositionOf: a world point in game units.
    pub fn game_position(&self, world: Vec3) -> Vec3 {
        let f = self.file_from_world.transform_point3(world);
        Vec3::new(f.z, f.x, f.y) / SOURCE_UNIT
    }
    /// worldPositionOf
    pub fn world_position(&self, game: Vec3) -> Vec3 {
        let file = Vec3::new(game.y, game.z, game.x) * SOURCE_UNIT;
        self.file_from_world.inverse().transform_point3(file)
    }
    /// worldDirectionOf
    pub fn world_direction(&self, game: Vec3) -> Vec3 {
        (self.file_rot.transpose() * Vec3::new(game.y, game.z, game.x)).normalize()
    }
    /// gameDirectionOf
    pub fn game_direction(&self, world: Vec3) -> Vec3 {
        let f = self.file_rot * world;
        Vec3::new(f.z, f.x, f.y).normalize()
    }
    /// world direction -> game axes, as a matrix
    pub fn to_game(&self) -> Mat3 {
        // f = R w; g = (f.z, f.x, f.y)
        let pick = Mat3::from_cols_array(&[0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
        pick * self.file_rot
    }
}

pub fn half_to_f32(h: u16) -> f32 {
    let s = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = ((h >> 10) & 31) as i32;
    let f = (h & 1023) as f32;
    if e == 0 {
        s * 2f32.powi(-14) * (f / 1024.0)
    } else if e == 31 {
        0.0
    } else {
        s * 2f32.powi(e - 15) * (1.0 + f / 1024.0)
    }
}

fn trilinear(get: &dyn Fn(usize, usize, usize, usize) -> f32, dims: (usize, usize, usize), c: Vec3, channels: usize) -> [f32; 4] {
    let (w, h, d) = dims;
    let fx = (c.x * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
    let fy = (c.y * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
    let fz = (c.z * d as f32 - 0.5).clamp(0.0, (d - 1) as f32);
    let (x0, y0, z0) = (fx.floor() as usize, fy.floor() as usize, fz.floor() as usize);
    let (x1, y1, z1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1), (z0 + 1).min(d - 1));
    let (tx, ty, tz) = (fx - x0 as f32, fy - y0 as f32, fz - z0 as f32);
    let mut out = [0.0; 4];
    for (x, wx) in [(x0, 1.0 - tx), (x1, tx)] {
        for (y, wy) in [(y0, 1.0 - ty), (y1, ty)] {
            for (z, wz) in [(z0, 1.0 - tz), (z1, tz)] {
                let wt = wx * wy * wz;
                if wt != 0.0 {
                    for (k, o) in out.iter_mut().enumerate().take(channels) {
                        *o += get(x, y, z, k) * wt;
                    }
                }
            }
        }
    }
    out
}

fn v4(a: [f32; 4]) -> Vec4 {
    Vec4::from(a)
}

/// How much of a volume counts at a point (0..1 local coordinates): it fades toward the box's edges.
fn volume_weight(v: &huss_core::baked::ProbeVolume, l: Vec3) -> f32 {
    let mut f = f32::INFINITY;
    for i in 0..3 {
        let (c, e, k) = (l[i], v.extend[i], v.inv_edge[i]);
        f = f.min(((c + e) * k).clamp(0.0, 1.0)).min(((1.0 - c + e) * k).clamp(0.0, 1.0));
    }
    f * f * (3.0 - 2.0 * f)
}

/// The game's light at a point (game units): the ambient cube (+x +y +z -x -y -z, game axes, scaled like the
/// map's light) and how much of the sky light reaches it. None where no probe volume covers the point.
pub fn game_light_at(k: &Baked, p: Vec3) -> Option<([Vec3; 6], f32)> {
    let probes = k.probes.as_ref()?;
    if k.volumes.is_empty() || probes.format != BakedFormat::Rgba16F {
        return None;
    }
    let (w, h, d) = (probes.width as usize, probes.height as usize, probes.depth as usize);
    let half: &[u16] = bytemuck::cast_slice(&probes.data);
    let get = |x: usize, y: usize, z: usize, c: usize| half_to_f32(half[((z * h + y) * w + x) * 4 + c]);
    let shadows = k.probe_shadows.as_ref();
    let mut faces = [Vec3::ZERO; 6];
    let mut shadow = [0.0f32; 4];
    let mut coverage = 0.0f32;
    for v in &k.volumes {
        if coverage > 0.99 {
            break;
        }
        let local = Mat4::from_cols_array(&v.to_local).transform_point3(p);
        let wt = volume_weight(v, local) * (1.0 - coverage);
        if wt <= 0.0 {
            continue;
        }
        let mut c = local;
        c.z /= 6.0;
        c = c.clamp(v4(v.border_min).truncate(), v4(v.border_max).truncate());
        c.z *= 6.0;
        c = c * v4(v.scale).truncate() + v4(v.offset).truncate();
        c.z /= 6.0;
        for (f, face) in faces.iter_mut().enumerate() {
            let rgb = trilinear(&get, (w, h, d), Vec3::new(c.x, c.y, c.z + f as f32 / 6.0), 3);
            *face += Vec3::new(rgb[0], rgb[1], rgb[2]) * wt;
        }
        if let Some(s) = shadows {
            let sd = (s.width as usize, s.height as usize, s.depth as usize);
            let bytes = &s.data;
            let getb = |x: usize, y: usize, z: usize, ch: usize| bytes[((z * sd.1 + y) * sd.0 + x) * 4 + ch] as f32 / 255.0;
            let sc = local.clamp(Vec3::ZERO, Vec3::ONE) * v4(v.scale).truncate() + v4(v.offset).truncate();
            let sh = trilinear(&getb, sd, sc, 4);
            for i in 0..4 {
                shadow[i] += sh[i] * wt;
            }
        }
        coverage += wt;
    }
    if coverage <= 0.0 {
        return None;
    }
    for f in &mut faces {
        *f *= k.gain / coverage;
    }
    let mut moon_visible = 1.0;
    if let (Some(_), Some(moon)) = (shadows, k.moon.as_ref()) {
        let ch = moon.channel;
        let s: f32 = (0..4).map(|i| shadow[i] / coverage * ch[i]).sum();
        moon_visible = (1.0 - s).clamp(0.0, 1.0).powi(2);
    }
    Some((faces, moon_visible))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves() {
        assert_eq!(half_to_f32(0x3c00), 1.0);
        assert_eq!(half_to_f32(0xc000), -2.0);
        assert!((half_to_f32(0x3555) - 0.33325).abs() < 1e-4);
    }

    #[test]
    fn frames_round_trip() {
        let place = Mat4::from_rotation_y(0.7) * Mat4::from_translation(Vec3::new(-100.0, -20.0, 300.0));
        let f = Frames::new(place, 75.0);
        let g = Vec3::new(1000.0, -200.0, 64.0);
        let back = f.game_position(f.world_position(g));
        assert!((back - g).length() < 1e-2, "{back}");
        let d = Vec3::new(0.3, -0.2, 0.9).normalize();
        assert!((f.game_direction(f.world_direction(d)) - d).length() < 1e-5);
        let w = Vec3::new(0.1, 0.7, -0.4).normalize();
        assert!((f.to_game() * w - f.game_direction(w)).length() < 1e-5);
    }
}
