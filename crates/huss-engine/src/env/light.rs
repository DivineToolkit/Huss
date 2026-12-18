//! Light from the scene for the character (cine.js lightFromScene, env.js lightProbe, video.js gameHeroLight).

use glam::{Mat3, Vec3};

/// What the surroundings look like from the character's spot: colours per direction, evened out to an average
/// brightness of 1 (env.js lightProbe), or the game's ambient cube (Deadlock baked light).
#[derive(Debug, Clone)]
pub enum Probe {
    Scene { dirs: Vec<Vec3>, cols: Vec<Vec3> },
    /// The light arriving from +x, +y, +z, -x, -y, -z (game axes); `to_game` turns a world direction into game axes.
    Cube { faces: [Vec3; 6], to_game: Mat3 },
}

impl Probe {
    /// The light arriving from a world direction.
    pub fn sample(&self, d: Vec3) -> Vec3 {
        match self {
            Probe::Scene { dirs, cols } => {
                // a soft blend of the directions nearby (cos^4)
                let (mut sum, mut ws) = (Vec3::ZERO, 0.0f32);
                for (dir, col) in dirs.iter().zip(cols) {
                    let dot = d.dot(*dir);
                    if dot <= 0.0 {
                        continue;
                    }
                    let w = dot * dot * dot * dot;
                    sum += *col * w;
                    ws += w;
                }
                if ws > 0.0 { sum / ws } else { Vec3::ZERO }
            }
            Probe::Cube { faces, to_game } => {
                let n = (*to_game * d).normalize_or_zero();
                let mut c = Vec3::ZERO;
                for (i, w) in [n.x, n.y, n.z].into_iter().enumerate() {
                    c += faces[if w >= 0.0 { i } else { i + 3 }] * (w * w);
                }
                c
            }
        }
    }
}

/// A second light of the scene without a shadow (on a Deadlock map: the moon when a pickup's glow is the key).
#[derive(Debug, Clone, Copy)]
pub struct Fill {
    pub dir: Vec3,
    pub color: Vec3,
    pub power: f32,
}

/// cine.js envLight: { sunDir, sunColor, sun, fill, ambient, relight, skyTint, probe }.
#[derive(Debug, Clone)]
pub struct EnvLight {
    pub sun_dir: Vec3,
    /// Linear colour.
    pub sun_color: Vec3,
    pub sun: f32,
    pub fill: Option<Fill>,
    pub ambient: f32,
    pub relight: f32,
    pub sky_tint: Vec3,
    pub probe: Probe,
}

pub const PROBE_N: u32 = 16;
const PROBE_B: u32 = 4;

/// The six probe cameras: (forward, up), as env.js lightProbe.
pub const PROBE_FACES: [([f32; 3], [f32; 3]); 6] = [
    ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
    ([0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
    ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
    ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
];

/// The camera basis (right, up, back) that three.js lookAt gives for a face.
pub fn face_basis(forward: Vec3, up: Vec3) -> (Vec3, Vec3, Vec3) {
    let z = -forward.normalize();
    let mut x = up.cross(z);
    if x.length_squared() < 1e-12 {
        x = Vec3::X;
    }
    let x = x.normalize();
    let y = z.cross(x);
    (x, y, z)
}

/// Turns the six read-back faces (RGBA8, 16x16 each, top row first) into a probe and its sky colour.
pub fn probe_from_faces(faces: &[Vec<u8>]) -> (Probe, Vec3) {
    let (n, b) = (PROBE_N, PROBE_B);
    let mut dirs = Vec::new();
    let mut cols = Vec::new();
    for (f, px) in faces.iter().enumerate() {
        let (fw, up) = PROBE_FACES[f];
        let (r, u, back) = face_basis(Vec3::from(fw), Vec3::from(up));
        // three.js reads rows bottom-up: block `by` counts from the bottom
        for by in (0..n).step_by(b as usize) {
            for bx in (0..n).step_by(b as usize) {
                let mut c = Vec3::ZERO;
                for y in by..by + b {
                    let row = n - 1 - y; // our read-back is top row first
                    for x in bx..bx + b {
                        let i = ((row * n + x) * 4) as usize;
                        c += Vec3::new(px[i] as f32, px[i + 1] as f32, px[i + 2] as f32);
                    }
                }
                let uu = ((bx + b / 2) as f32 / n as f32) * 2.0 - 1.0;
                let vv = ((by + b / 2) as f32 / n as f32) * 2.0 - 1.0;
                dirs.push((-back + r * uu + u * vv).normalize());
                cols.push(c / (b * b) as f32 / 255.0);
            }
        }
    }
    // even out the brightness, and keep the colours gentle so the skin's own colours stay true
    let lum = |c: Vec3| 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z;
    let mean = (cols.iter().map(|c| lum(*c)).sum::<f32>() / cols.len() as f32).max(1e-4);
    let mut sky = Vec3::ZERO;
    let mut sky_n = 0;
    for (c, d) in cols.iter_mut().zip(&dirs) {
        let l = lum(*c) / mean;
        *c = Vec3::splat(l) + (*c / mean - Vec3::splat(l)) * 0.6;
        if d.y > 0.3 {
            sky += *c;
            sky_n += 1;
        }
    }
    (Probe::Scene { dirs, cols }, sky / sky_n.max(1) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn even_probe_is_flat() {
        let faces: Vec<Vec<u8>> = (0..6).map(|_| vec![128u8; 16 * 16 * 4]).collect();
        let (p, sky) = probe_from_faces(&faces);
        let s = p.sample(Vec3::new(0.3, 0.8, 0.1).normalize());
        assert!((s - Vec3::ONE).abs().max_element() < 1e-4, "{s}");
        assert!((sky - Vec3::ONE).abs().max_element() < 1e-4);
    }

    #[test]
    fn basis_matches_three() {
        // three.js lookAt from the origin toward +x with up +y: back = -x, right = -z... (x = up × z)
        let (r, u, b) = face_basis(Vec3::X, Vec3::Y);
        assert!((b - Vec3::NEG_X).length() < 1e-6);
        assert!((u - Vec3::Y).length() < 1e-6);
        assert!((r - Vec3::NEG_Z).length() < 1e-6);
    }
}
