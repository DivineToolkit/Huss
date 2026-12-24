//! The game-agnostic character model every adapter produces and the renderer draws.
//!
//! Space: right-handed, +Y up, the character faces +Z, in the game's own units.
//! Each adapter converts into this space itself (League mirrors X, Deadlock scales metres).

/// How a part treats texture alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Alpha {
    #[default]
    Opaque = 0,
    /// Alpha test (cutoff stored on the part).
    Cutout = 1,
    /// Alpha blended.
    Blend = 2,
}

#[derive(Debug, Clone, Default)]
pub struct Part {
    pub name: String,
    pub start_index: u32,
    pub index_count: u32,
    pub start_vertex: u32,
    pub vertex_count: u32,
    /// Index into `Model::images`.
    pub texture: Option<u32>,
    pub visible: bool,
    /// A spell/recall effect mesh that the game only shows during some animations.
    pub is_effect: bool,
    pub alpha: Alpha,
    pub cutoff: f32,
    pub double_sided: bool,
    /// Tangent-space normal map (index into `images`, data not colour). Deadlock.
    pub normal_tex: Option<u32>,
    /// Occlusion/roughness/metalness map as in glTF (R AO, G rough, B metal). Deadlock.
    pub orm_tex: Option<u32>,
    /// Multiply the colour by the vertex colours.
    pub vertex_color: bool,
}

/// One joint, with its local bind transform.
#[derive(Debug, Clone, Default)]
pub struct Bone {
    pub name: String,
    pub hash: u32,
    pub parent: i32,
    pub t: [f32; 3],
    /// Quaternion x, y, z, w.
    pub r: [f32; 4],
    pub s: [f32; 3],
}

/// RGBA8 pixels.
#[derive(Debug, Clone, Default)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub has_alpha: bool,
    /// Data (normal/ORM) rather than sRGB colour.
    pub linear: bool,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum ConstraintKind {
    #[default]
    Orient = 0,
    Point = 1,
}

#[derive(Debug, Clone, Default)]
pub struct ConstraintTarget {
    pub bone: u16,
    pub weight: f32,
    /// Rotation offset (xyzw) and position offset in model units.
    pub q: [f32; 4],
    pub v: [f32; 3],
}

/// A bone the game drives from other bones (Deadlock), applied after the animation, parents first.
#[derive(Debug, Clone, Default)]
pub struct Constraint {
    pub kind: ConstraintKind,
    pub bone: u16,
    pub targets: Vec<ConstraintTarget>,
}

#[derive(Debug, Clone, Default)]
pub struct Model {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Vertex colours (RGBA8), if the mesh has them.
    pub colors: Vec<[u8; 4]>,
    /// Bone indices into `bones`.
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
    pub parts: Vec<Part>,
    pub bones: Vec<Bone>,
    pub images: Vec<Image>,
    pub constraints: Vec<Constraint>,
    /// Lit for real (PBR, Deadlock) instead of League's painted-lighting blend.
    pub lit: bool,
    /// Game id of the adapter that made it ("league", "deadlock").
    pub game: String,
}

impl Model {
    /// Box around the visible parts (falls back to every vertex): (min, max).
    pub fn body_bounds(&self) -> ([f32; 3], [f32; 3]) {
        fn grow(b: &mut ([f32; 3], [f32; 3]), p: [f32; 3]) {
            for k in 0..3 {
                b.0[k] = b.0[k].min(p[k]);
                b.1[k] = b.1[k].max(p[k]);
            }
        }
        let mut b = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for part in self.parts.iter().filter(|p| p.visible) {
            let s = part.start_index as usize;
            for &i in &self.indices[s.min(self.indices.len())..(s + part.index_count as usize).min(self.indices.len())] {
                grow(&mut b, self.positions[i as usize]);
            }
        }
        if !b.0[0].is_finite() {
            for p in &self.positions {
                grow(&mut b, *p);
            }
        }
        if !b.0[0].is_finite() {
            return ([0.0; 3], [0.0; 3]);
        }
        b
    }

    /// Fixes parts whose normals face inward or are broken, the same way 1.2.7 did
    /// (character.js repairNormals). Returns "part: rebuilt" / "part: turned around" notes.
    pub fn repair_normals(&mut self) -> Vec<String> {
        let mut notes = Vec::new();
        let pos = &self.positions;
        let nor = &mut self.normals;
        let idx = &self.indices;
        let face = |a: usize, b: usize, c: usize| {
            let (pa, pb, pc) = (pos[a], pos[b], pos[c]);
            let u = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
            let v = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
            [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
        };
        for part in &self.parts {
            let s = part.start_index as usize;
            let e = idx.len().min(s + part.index_count as usize);
            let mut verts = std::collections::BTreeSet::new();
            let (mut agree, mut against) = (0usize, 0usize);
            let mut k = s;
            while k + 2 < e {
                let tri = [idx[k] as usize, idx[k + 1] as usize, idx[k + 2] as usize];
                let f = face(tri[0], tri[1], tri[2]);
                for v in tri {
                    verts.insert(v);
                    let n = nor[v];
                    let d = n[0] * f[0] + n[1] * f[1] + n[2] * f[2];
                    if d > 0.0 {
                        agree += 1;
                    } else if d < 0.0 {
                        against += 1;
                    }
                }
                k += 3;
            }
            if verts.is_empty() {
                continue;
            }
            let broken = verts
                .iter()
                .filter(|&&v| {
                    let n = nor[v];
                    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                    !(l > 0.01) || !l.is_finite()
                })
                .count();
            if broken as f32 > verts.len() as f32 * 0.2 {
                for &v in &verts {
                    nor[v] = [0.0; 3];
                }
                let mut k = s;
                while k + 2 < e {
                    let tri = [idx[k] as usize, idx[k + 1] as usize, idx[k + 2] as usize];
                    let f = face(tri[0], tri[1], tri[2]);
                    for v in tri {
                        for c in 0..3 {
                            nor[v][c] += f[c];
                        }
                    }
                    k += 3;
                }
                for &v in &verts {
                    let n = nor[v];
                    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                    let l = if l > 0.0 { l } else { 1.0 };
                    nor[v] = [n[0] / l, n[1] / l, n[2] / l];
                }
                notes.push(format!("{}: rebuilt", part.name));
            } else if against as f32 > agree as f32 * 1.5 {
                for &v in &verts {
                    nor[v] = [-nor[v][0], -nor[v][1], -nor[v][2]];
                }
                notes.push(format!("{}: turned around", part.name));
            }
        }
        notes
    }
}

impl Image {
    /// True when a meaningful share of the image is transparent (tex.js scanAlpha: ~16k samples, >0.2% below 250).
    pub fn scan_alpha(rgba: &[u8]) -> bool {
        let step = ((rgba.len() >> 16) & !3).max(4);
        let (mut n, mut below) = (0usize, 0usize);
        let mut i = 3;
        while i < rgba.len() {
            n += 1;
            if rgba[i] < 250 {
                below += 1;
            }
            i += step;
        }
        n > 0 && below as f64 / n as f64 > 0.002
    }
}
