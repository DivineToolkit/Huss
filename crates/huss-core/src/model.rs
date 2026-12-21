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

/// Where a part sits among an anime face's layers (ZZZ), as the game draws them; Normal for the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Role {
    #[default]
    Normal = 0,
    /// The eye whites: the irises show only where these do (so a blink hides them).
    EyeWhite = 1,
    /// Irises, drawn only over visible eye white.
    Eye = 2,
    /// Multiplied over what is under it (the eyelid's shadow on the eye).
    Multiply = 3,
    /// Added over the iris (eye highlights): colour + under * under.
    Highlight = 4,
    /// Brows and lashes again over the fringe, partly see-through (the game's see-through hair).
    SeeThrough = 5,
    /// The shadow the upper lid throws on the eye: multiplied in a cool shade, through its alpha.
    EyeShadow = 6,
    /// The game eye material's layers over the iris and eye white (lid shadows, highlights): their colour comes
    /// in the vertex colours (from the game's eye colour table), blended over by its alpha, unlit, no depth write.
    EyeLayer = 7,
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
    /// Drawn as if this many units nearer the camera (an anime face's eyes and brows show through the fringe).
    pub front: f32,
    /// Lit flat (toon models: an anime face keeps its painted shading whatever the light does).
    pub flat: bool,
    pub role: Role,
    /// ZZZ: the game's own material for this part (its character shader's textures and values), when known.
    pub game_material: Option<Box<GameMaterial>>,
}

/// Which of ZZZ's character shaders draws a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum GameShader {
    /// NapAvatarStandard: body, clothes, hair.
    #[default]
    Standard = 1,
    /// NapAvatarStandardFace: the face, shaded by its face shadow map.
    Face = 2,
}

/// The values ZZZ's character shaders read (miHoYo/Character/NapAvatarStandard and ...Face), as the game's
/// material holds them. Each material has up to five sub-materials; a pixel's sub-material comes from its light
/// map's red channel (body) or its vertex colour's blue bits (face).
#[derive(Debug, Clone, Default)]
pub struct GameMaterial {
    pub shader: GameShader,
    /// Body: the light map (_OtherDataTex, mods' LightMap): R sub-material, G metalness, B specular mask.
    /// Face: the face shadow map (_LightTex): R threshold, A where it applies.
    pub light_tex: Option<u32>,
    /// Body: the material map (_OtherDataTex2, mods' MaterialMap): G smoothness, B emission/matcap mask.
    pub material_tex: Option<u32>,
    /// `GAME_PARAMS` vec4s, laid out as `GameMaterial::param` documents.
    pub params: Vec<[f32; 4]>,
}

/// Number of vec4s in `GameMaterial::params`.
pub const GAME_PARAMS: usize = 60;

impl GameMaterial {
    /// Index of a value in `params`:
    /// 0 `_Color`; 1 `_SpecIntensity, _Metallic, _Glossiness, _BumpScale`; 2 `_SkinMatId, _HairMatId,
    /// _NoseLineHoriDisp, _NoseLineLkDnDisp`; 3 reserved; then per sub-material s (0..5) at 4 + 6 s:
    /// `_ShallowColor{s} + _AlbedoSmoothness{s}`, `_ShadowColor{s} + _ToonSpecular{s}`,
    /// `_SpecularColor{s} + _SpecularRange{s}`, `_RimGlowLightColor{s} + _HighlightShape{s}`, `_OutlineColor{s}`,
    /// `_ShapeSoftness{s}, _ModelSize{s}, 0, 0`.
    pub const fn slot(s: usize, k: usize) -> usize {
        4 + 6 * s + k
    }

    /// Index of sub-material s's emission: `_EmissionColor{s}` rgb and `_Emission` (0 or 1) in w.
    pub const fn emission(s: usize) -> usize {
        34 + s
    }

    /// Index of the skowt-style extras: 39 `_LerpPosition, _UseMatCapMask, _MatCap on, 0`; per sub-material s:
    /// 40 + s matcap `_MatCapBlendMode, _MatCapColorBurst, _MatCapAlphaBurst, 0`; 45 + s `_MatCapColorTint` rgb;
    /// 50 + s `_RimGlowShadowColor` rgb + `_ShapeFresnelScale`; 55 + s `_ShapeFresnelOffset, _PerObjectShadowIntensity`.
    pub const LERP: usize = 39;
    pub const fn matcap(s: usize) -> usize {
        40 + s
    }
    pub const fn matcap_tint(s: usize) -> usize {
        45 + s
    }
    pub const fn rim_shadow(s: usize) -> usize {
        50 + s
    }
    pub const fn shape_extra(s: usize) -> usize {
        55 + s
    }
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

/// A blend shape: offsets added to some vertices, scaled by a weight (0..1) a clip sets.
#[derive(Debug, Clone, Default)]
pub struct Morph {
    pub name: String,
    /// What clips' morph tracks bind to (ZZZ: crc32 of the name, as Unity hashes it).
    pub hash: u32,
    /// Model vertex indices, ascending.
    pub vertices: Vec<u32>,
    /// Offset per listed vertex at full weight, in model space.
    pub deltas: Vec<[f32; 3]>,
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
    /// Blend shapes (ZZZ face expressions), driven by clips' morph tracks.
    pub morphs: Vec<Morph>,
    /// Lit for real (PBR, Deadlock) instead of League's painted-lighting blend.
    pub lit: bool,
    /// Cel shaded like an anime game (ZZZ): a sharp light/shadow edge with tinted shadows, and outlines.
    pub toon: bool,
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
