//! The studio reflections Deadlock heroes get in 1.2.7:
//! `new PMREMGenerator(renderer).fromScene(new RoomEnvironment(), 0.04)`.
//!
//! three.js renders the RoomEnvironment scene into a cube and filters it on the GPU. Here the
//! same room (same boxes, same point light, same emissive panels, r187 values) is ray-traced on
//! the CPU into a cube, blurred with the same two-pass spherical Gaussian (sigma 0.04), then
//! GGX-prefiltered per mip exactly as r187's PMREMGenerator does (VNDF samples for the sharp
//! levels, a 16 px integration for the last three). Mip `lod` holds roughness
//! `1 - sqrt(1 - lod / maxLod)`; the shader samples `maxLod * r * (2 - r)`.

use glam::{Mat3, Vec3};

/// Face size of the cube (three uses 256; 128 keeps the CPU build quick and is plenty after the 0.04 blur).
pub const SIZE: usize = 128;
pub const LEVELS: usize = 8; // 128 .. 1
pub const MAX_LOD: f32 = (LEVELS - 1) as f32;

struct BoxObj {
    center: Vec3,
    rot_y: f32,
    scale: Vec3,
    /// None: white MeshStandardMaterial; Some(i): emissive panel of intensity i.
    emissive: Option<f32>,
    inside: bool,
}

/// A cube map as 6 faces of RGB floats, face order +X -X +Y -Y +Z -Z, rows top first.
#[derive(Clone)]
pub struct Cube {
    pub size: usize,
    pub data: Vec<[f32; 3]>,
}

impl Cube {
    fn new(size: usize) -> Self {
        Self {
            size,
            data: vec![[0.0; 3]; 6 * size * size],
        }
    }
}

/// Direction of a texel (u, v in -1..1, v down), WebGPU's cube layout.
pub fn face_dir(face: usize, u: f32, v: f32) -> Vec3 {
    match face {
        0 => Vec3::new(1.0, -v, -u),
        1 => Vec3::new(-1.0, -v, u),
        2 => Vec3::new(u, 1.0, v),
        3 => Vec3::new(u, -1.0, -v),
        4 => Vec3::new(u, -v, 1.0),
        _ => Vec3::new(-u, -v, -1.0),
    }
    .normalize()
}

/// Face and (u, v) in -1..1 for a direction.
fn dir_face(d: Vec3) -> (usize, f32, f32) {
    let a = d.abs();
    if a.x >= a.y && a.x >= a.z {
        if d.x > 0.0 {
            (0, -d.z / a.x, -d.y / a.x)
        } else {
            (1, d.z / a.x, -d.y / a.x)
        }
    } else if a.y >= a.z {
        if d.y > 0.0 {
            (2, d.x / a.y, d.z / a.y)
        } else {
            (3, d.x / a.y, -d.z / a.y)
        }
    } else if d.z > 0.0 {
        (4, d.x / a.z, -d.y / a.z)
    } else {
        (5, -d.x / a.z, -d.y / a.z)
    }
}

fn sample(c: &Cube, d: Vec3) -> Vec3 {
    let (face, u, v) = dir_face(d);
    let n = c.size;
    let x = ((u + 1.0) * 0.5 * n as f32 - 0.5).clamp(0.0, n as f32 - 1.0);
    let y = ((v + 1.0) * 0.5 * n as f32 - 0.5).clamp(0.0, n as f32 - 1.0);
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(n - 1), (y0 + 1).min(n - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let t = |xx: usize, yy: usize| Vec3::from(c.data[face * n * n + yy * n + xx]);
    t(x0, y0)
        .lerp(t(x1, y0), fx)
        .lerp(t(x0, y1).lerp(t(x1, y1), fx), fy)
}

/// Trilinear lookup into a mip chain.
fn sample_lod(mips: &[Cube], d: Vec3, lod: f32) -> Vec3 {
    let lod = lod.clamp(0.0, (mips.len() - 1) as f32);
    let l0 = lod.floor() as usize;
    let l1 = (l0 + 1).min(mips.len() - 1);
    sample(&mips[l0], d).lerp(sample(&mips[l1], d), lod - l0 as f32)
}

fn for_each_texel(size: usize, mut f: impl FnMut(usize, Vec3)) {
    for face in 0..6 {
        for y in 0..size {
            for x in 0..size {
                let u = 2.0 * (x as f32 + 0.5) / size as f32 - 1.0;
                let v = 2.0 * (y as f32 + 0.5) / size as f32 - 1.0;
                f(face * size * size + y * size + x, face_dir(face, u, v));
            }
        }
    }
}

fn room() -> (Vec<BoxObj>, Vec3) {
    // RoomEnvironment: the whole scene sits 3.5 lower (this.position.y = -3.5)
    let y = -3.5;
    let b = |c: [f32; 3], r: f32, s: [f32; 3], e: Option<f32>| BoxObj {
        center: Vec3::new(c[0], c[1] + y, c[2]),
        rot_y: r,
        scale: Vec3::from(s),
        emissive: e,
        inside: false,
    };
    let mut v = vec![
        BoxObj {
            inside: true,
            ..b([-0.757, 13.219, 0.717], 0.0, [31.713, 28.305, 28.591], None)
        },
        b([-10.906, 2.009, 1.846], -0.195, [2.328, 7.905, 4.651], None),
        b([-5.607, -0.754, -0.758], 0.994, [1.970, 1.534, 3.955], None),
        b([6.167, 0.857, 7.803], 0.561, [3.927, 6.285, 3.687], None),
        b([-2.017, 0.018, 6.124], 0.333, [2.002, 4.566, 2.064], None),
        b([2.291, -0.756, -2.621], -0.286, [1.546, 1.552, 1.496], None),
        b([-2.193, -0.369, -5.547], 0.516, [3.875, 3.487, 2.986], None),
        b(
            [-16.116, 14.37, 8.208],
            0.0,
            [0.1, 2.428, 2.739],
            Some(50.0),
        ),
        b(
            [-16.109, 18.021, -8.207],
            0.0,
            [0.1, 2.425, 2.751],
            Some(50.0),
        ),
        b(
            [14.904, 12.198, -1.832],
            0.0,
            [0.15, 4.265, 6.331],
            Some(17.0),
        ),
        b(
            [-0.462, 8.89, 14.520],
            0.0,
            [4.38, 5.441, 0.088],
            Some(43.0),
        ),
        b([3.235, 11.486, -12.541], 0.0, [2.5, 2.0, 0.1], Some(20.0)),
        b([0.0, 20.0, 0.0], 0.0, [1.0, 0.1, 1.0], Some(100.0)),
    ];
    v.shrink_to_fit();
    (v, Vec3::new(0.418, 16.199 + y, 0.300))
}

/// Nearest hit of a ray from the origin: (t, world normal facing the ray, box index).
fn trace(boxes: &[BoxObj], d: Vec3) -> Option<(f32, Vec3, usize)> {
    let mut best: Option<(f32, Vec3, usize)> = None;
    for (k, b) in boxes.iter().enumerate() {
        let rot = Mat3::from_rotation_y(b.rot_y);
        let inv = rot.transpose();
        // ray in the unit box's space
        let o = inv * (-b.center) / b.scale;
        let dir = inv * d / b.scale;
        let (mut tn, mut tf) = (f32::NEG_INFINITY, f32::INFINITY);
        let (mut an, mut af) = (0usize, 0usize);
        for ax in 0..3 {
            if dir[ax].abs() < 1e-12 {
                if o[ax].abs() > 0.5 {
                    tn = f32::INFINITY;
                }
                continue;
            }
            let t1 = (-0.5 - o[ax]) / dir[ax];
            let t2 = (0.5 - o[ax]) / dir[ax];
            let (lo, hi) = if t1 < t2 { (t1, t2) } else { (t2, t1) };
            if lo > tn {
                tn = lo;
                an = ax;
            }
            if hi < tf {
                tf = hi;
                af = ax;
            }
        }
        if tn > tf {
            continue;
        }
        let (t, ax) = if b.inside { (tf, af) } else { (tn, an) };
        if t <= 1e-4 || best.is_some_and(|(bt, _, _)| t >= bt) {
            continue;
        }
        let p = o + dir * t;
        let mut nl = Vec3::ZERO;
        nl[ax] = p[ax].signum();
        // normals go back through the inverse-transpose of the scale
        let mut n = (rot * (nl / b.scale)).normalize();
        if b.inside {
            n = -n; // BackSide: the normal faces into the room
        }
        best = Some((t, n, k));
    }
    best
}

fn f_schlick(f0: f32, dot_vh: f32) -> f32 {
    let fresnel = (2f32).powf((-5.55473 * dot_vh - 6.98316) * dot_vh);
    f0 * (1.0 - fresnel) + fresnel
}

/// Radiance seen from the origin in direction d.
fn shade(boxes: &[BoxObj], light: Vec3, d: Vec3) -> Vec3 {
    let Some((t, n, k)) = trace(boxes, d) else {
        return Vec3::ZERO;
    };
    if let Some(e) = boxes[k].emissive {
        return Vec3::splat(e);
    }
    // white MeshStandardMaterial (roughness 1, metalness 0) lit by PointLight(white, 900, 28, 2)
    let p = d * t;
    let lv = light - p;
    let dist = lv.length();
    let l = lv / dist;
    let mut att = 1.0 / dist.powi(2).max(0.01);
    att *= (1.0 - (dist / 28.0).powi(4)).clamp(0.0, 1.0).powi(2);
    let v = -d;
    let dot_nl = n.dot(l).clamp(0.0, 1.0);
    let irr = dot_nl * 900.0 * att;
    let h = (l + v).normalize();
    let dot_vh = v.dot(h).clamp(0.0, 1.0);
    let diffuse = irr * std::f32::consts::FRAC_1_PI * (1.0 - f_schlick(0.04, dot_vh));
    let alpha = 1.0f32;
    let dot_nv = n.dot(v).clamp(0.0, 1.0);
    let dot_nh = n.dot(h).clamp(0.0, 1.0);
    let a2 = alpha * alpha;
    let gv = dot_nl * (a2 + (1.0 - a2) * dot_nv * dot_nv).sqrt();
    let gl = dot_nv * (a2 + (1.0 - a2) * dot_nl * dot_nl).sqrt();
    let vis = 0.5 / (gv + gl).max(1e-6);
    let dd = std::f32::consts::FRAC_1_PI * a2 / (dot_nh * dot_nh * (a2 - 1.0) + 1.0).powi(2);
    let spec = irr * f_schlick(0.04, dot_vh) * vis * dd;
    Vec3::splat(diffuse + spec)
}

/// The room, rendered from the origin (2x2 samples per texel).
fn render_room(size: usize) -> Cube {
    let (boxes, light) = room();
    let mut c = Cube::new(size);
    for face in 0..6 {
        for y in 0..size {
            for x in 0..size {
                let mut acc = Vec3::ZERO;
                for (sx, sy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let u = 2.0 * (x as f32 + sx) / size as f32 - 1.0;
                    let v = 2.0 * (y as f32 + sy) / size as f32 - 1.0;
                    acc += shade(&boxes, light, face_dir(face, u, v));
                }
                c.data[face * size * size + y * size + x] = (acc * 0.25).to_array();
            }
        }
    }
    c
}

fn tangents(n: Vec3) -> (Vec3, Vec3) {
    let up = if n.z.abs() < 0.999 { Vec3::Z } else { Vec3::X };
    let t = up.cross(n).normalize();
    (t, n.cross(t))
}

/// PMREMSphericalGaussianBlur (20 samples on a golden-angle spiral).
fn blur(src: &Cube, sigma: f32) -> Cube {
    const SAMPLES: usize = 20;
    let mut out = Cube::new(src.size);
    let theta_max = (3.0 * sigma).min(std::f32::consts::PI);
    let truncation = 1.0 - (-0.5 * theta_max * theta_max / (sigma * sigma)).exp();
    for_each_texel(src.size, |i, n| {
        let (t, b) = tangents(n);
        let mut acc = Vec3::ZERO;
        let mut wsum = 0.0;
        for s in 0..SAMPLES {
            let stratum = (s as f32 + 0.5) / SAMPLES as f32;
            let theta = sigma * (-2.0 * (1.0 - stratum * truncation).ln()).sqrt();
            let phi = s as f32 * 2.399_963_2;
            let off = phi.cos() * t + phi.sin() * b;
            let d = theta.cos() * n + theta.sin() * off;
            let w = theta.sin() / theta;
            acc += w * sample(src, d);
            wsum += w;
        }
        out.data[i] = (acc / wsum).to_array();
    });
    out
}

fn downsample(c: &Cube) -> Cube {
    let n = c.size / 2;
    let mut o = Cube::new(n);
    for face in 0..6 {
        for y in 0..n {
            for x in 0..n {
                let mut acc = Vec3::ZERO;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    acc += Vec3::from(
                        c.data[face * c.size * c.size + (2 * y + dy) * c.size + 2 * x + dx],
                    );
                }
                o.data[face * n * n + y * n + x] = (acc * 0.25).to_array();
            }
        }
    }
    o
}

fn radical_inverse(mut bits: u32) -> f32 {
    bits = bits.rotate_left(16);
    bits = ((bits & 0x55555555) << 1) | ((bits & 0xAAAAAAAA) >> 1);
    bits = ((bits & 0x33333333) << 2) | ((bits & 0xCCCCCCCC) >> 2);
    bits = ((bits & 0x0F0F0F0F) << 4) | ((bits & 0xF0F0F0F0) >> 4);
    bits = ((bits & 0x00FF00FF) << 8) | ((bits & 0xFF00FF00) >> 8);
    bits as f32 * 2.328_306_4e-10
}

/// The prefiltered mip chain, largest first.
pub fn build() -> Vec<Cube> {
    let src = render_room(SIZE);
    // fromScene(scene, 0.04): the blur variance split over two passes
    let s = 0.04f32.min(std::f32::consts::PI) / std::f32::consts::SQRT_2;
    let blurred = blur(&blur(&src, s), s);
    // the source's own mips, for the GGX passes to read from
    let mut src_mips = vec![blurred];
    while src_mips.last().unwrap().size > 1 {
        let d = downsample(src_mips.last().unwrap());
        src_mips.push(d);
    }
    const GGX_SAMPLES: u32 = 256;
    const INTEGRATION_SIZE: usize = 16;
    const INTEGRATION_LEVELS: usize = 3;
    let max_lod = LEVELS - 1;
    let mut out = Vec::with_capacity(LEVELS);
    for lod in 0..=max_lod {
        let roughness = 1.0 - (1.0 - lod as f32 / max_lod as f32).sqrt();
        let size = (SIZE >> lod).max(1);
        let mut c = Cube::new(size);
        let alpha = roughness * roughness;
        let alpha2 = alpha * alpha;
        if lod > max_lod - INTEGRATION_LEVELS {
            let source = src_mips
                .iter()
                .find(|m| m.size == INTEGRATION_SIZE)
                .unwrap();
            let texel = 2.0 / INTEGRATION_SIZE as f32;
            for_each_texel(size, |i, n| {
                let mut acc = Vec3::ZERO;
                let mut wsum = 0.0;
                for face in 0..3 {
                    for y in 0..INTEGRATION_SIZE {
                        for x in 0..INTEGRATION_SIZE {
                            let uv = (glam::Vec2::new(x as f32, y as f32) + 0.5) * texel - 1.0;
                            let mut td = match face {
                                0 => Vec3::new(1.0, uv.x, uv.y),
                                1 => Vec3::new(uv.x, 1.0, uv.y),
                                _ => Vec3::new(uv.x, uv.y, 1.0),
                            };
                            let inv_dist = 1.0 / (1.0 + uv.dot(uv)).sqrt();
                            let mut ndl = n.dot(td);
                            if ndl < 0.0 {
                                td = -td;
                            }
                            ndl = ndl.abs() * inv_dist;
                            let d = 1.0 + alpha2 + (alpha2 - 1.0) * ndl;
                            let w = ndl * inv_dist * inv_dist * inv_dist / (d * d);
                            acc += sample(source, td.normalize()) * w;
                            wsum += w;
                        }
                    }
                }
                c.data[i] = (acc / wsum).to_array();
            });
        } else if roughness < 0.001 {
            for_each_texel(size, |i, n| c.data[i] = sample(&src_mips[0], n).to_array());
        } else {
            let lod_bias = (SIZE as f32).log2()
                + 0.5 * (6.0 / (GGX_SAMPLES as f32 * roughness.powi(4))).log2()
                + 0.5;
            for_each_texel(size, |i, n| {
                let (t, b) = tangents(n);
                let mut acc = Vec3::ZERO;
                let mut wsum = 0.0;
                for s in 0..GGX_SAMPLES {
                    let xi = (s as f32 / GGX_SAMPLES as f32, radical_inverse(s));
                    let inv_q = 1.0 / (1.0 - xi.0 + alpha2 * xi.0);
                    let ndl = (1.0 - xi.0 - alpha2 * xi.0) * inv_q;
                    if ndl > 0.0 {
                        let phi = 2.0 * std::f32::consts::PI * xi.1;
                        let sin_t = 2.0 * alpha * (xi.0 * (1.0 - xi.0)).sqrt() * inv_q;
                        let l = n * ndl + (t * phi.cos() + b * phi.sin()) * sin_t;
                        let lod_s = ((alpha2 * inv_q).log2() + lod_bias).max(0.0);
                        acc += sample_lod(&src_mips, l.normalize(), lod_s) * ndl;
                        wsum += ndl;
                    }
                }
                c.data[i] = (acc / wsum).to_array();
            });
        }
        out.push(c);
    }
    out
}

/// f32 -> IEEE half (round to nearest), for Rgba16Float uploads.
pub fn f16(v: f32) -> u16 {
    let x = v.to_bits();
    let sign = ((x >> 16) & 0x8000) as u16;
    let e = ((x >> 23) & 0xff) as i32;
    let m = x & 0x7f_ffff;
    if e == 255 {
        return sign | 0x7c00 | if m != 0 { 0x200 } else { 0 };
    }
    let e2 = e - 127 + 15;
    if e2 >= 31 {
        return sign | 0x7c00;
    }
    if e2 <= 0 {
        if e2 < -10 {
            return sign;
        }
        let m = m | 0x80_0000;
        let shift = (14 - e2) as u32;
        let half = (m >> shift) as u16;
        let round = ((m >> (shift - 1)) & 1) as u16;
        return sign | (half + round);
    }
    let half = sign | ((e2 as u16) << 10) | (m >> 13) as u16;
    // round half up on the dropped bits
    if m & 0x1000 != 0 { half + 1 } else { half }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_round_trip() {
        for face in 0..6 {
            for (u, v) in [(-0.5f32, 0.25f32), (0.7, -0.3)] {
                let d = face_dir(face, u, v);
                let (f2, u2, v2) = dir_face(d);
                assert_eq!(face, f2);
                assert!((u - u2).abs() < 1e-5 && (v - v2).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn halves() {
        assert_eq!(f16(1.0), 0x3c00);
        assert_eq!(f16(0.5), 0x3800);
        assert_eq!(f16(-2.0), 0xc000);
        assert_eq!(f16(0.0), 0);
    }

    #[test]
    fn room_is_lit() {
        let (boxes, light) = room();
        // straight up: the +y panel (intensity 100) sits above the camera
        assert_eq!(shade(&boxes, light, Vec3::Y), Vec3::splat(100.0));
        let wall = shade(&boxes, light, Vec3::new(0.3, 0.1, 1.0).normalize());
        assert!(wall.x > 0.0 && wall.x < 20.0, "{wall}");
    }
}
