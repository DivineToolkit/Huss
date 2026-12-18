//! A static environment (a game map) in the shared model space (right-handed, +Y up).
//!
//! Adapters bake each mesh's transform into its vertices and convert to model space (League mirrors X
//! and flips the winding, like characters). Textures can stay GPU-compressed (BC1-3 blocks with their
//! mip chain) when the renderer supports it, or arrive as RGBA8.

use crate::model::Alpha;

/// Pixel format of a [`SceneTexture`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum TexFormat {
    /// RGBA8 (sRGB colour); a single level, the renderer makes mips.
    #[default]
    Rgba8 = 0,
    /// BC1 / DXT1, 8 bytes per 4x4 block.
    Bc1 = 1,
    /// BC2 / DXT3, 16 bytes per block.
    Bc2 = 2,
    /// BC3 / DXT5, 16 bytes per block.
    Bc3 = 3,
}

impl TexFormat {
    pub fn is_bc(self) -> bool {
        self != TexFormat::Rgba8
    }
}

#[derive(Debug, Clone, Default)]
pub struct TexLevel {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct SceneTexture {
    pub format: TexFormat,
    pub has_alpha: bool,
    /// Largest first. BC textures carry their whole chain down to 1x1 (or just one level);
    /// level 0 of a BC texture always has a width and height that are multiples of 4.
    pub levels: Vec<TexLevel>,
}

#[derive(Debug, Clone, Default)]
pub struct SceneMaterial {
    /// The game's material name ("Maps/KitPieces/SRX/Materials/Grass_Mat").
    pub name: String,
    pub texture: Option<u32>,
    pub alpha: Alpha,
    /// Alpha test threshold when `alpha` is Cutout.
    pub cutoff: f32,
    pub double_sided: bool,
    /// Walkable-looking surface (ground, terrain, floor, lane, road, path, river, bridge, platform):
    /// where the character can stand.
    pub ground: bool,
    /// How the surface is drawn (format version 2; League maps are all `Painted`).
    pub shading: Shading,
    /// Base colour factor (linear RGBA), multiplied with the texture (Deadlock glTF baseColorFactor).
    pub color: [f32; 4],
    /// The mesh's vertex colours (sRGB) tint the surface.
    pub vertex_colors: bool,
    /// Roughness / metalness factors and an ORM texture (G roughness, B metalness) for reflections.
    pub roughness: f32,
    pub metalness: f32,
    pub orm: Option<u32>,
    /// Self illumination: mask texture (R), tint, scale and how much the albedo colours it (bakedlight.js glowOf).
    pub glow: Option<Glow>,
    /// One of Valve's layered world surfaces, drawn in full (gamesurfaces.js; format version 3).
    pub surface: Option<Surface>,
}

/// Texture slot value of a [`Surface`] without a picture: plain white.
pub const SURFACE_WHITE: i32 = -1;
/// Texture slot value of a [`Surface`] without a picture: black (masks).
pub const SURFACE_BLACK: i32 = -2;
/// How many vec4 parameters a [`Surface`] carries (the engine's `Surf` uniform block).
pub const SURFACE_PARAMS: usize = 64;

/// A layered surface (environment_blend / _layer / _simple / _parallax_layered): which program, its texture slots and
/// its parameters. The slot and parameter layouts are shared with the engine (env/surface.rs).
#[derive(Debug, Clone, PartialEq)]
pub struct Surface {
    /// 0 blend or layer, 1 simple, 2 parallax.
    pub kind: u8,
    /// bit 0 layer 2, bit 1 layer 3, bit 2 UV overlay, bit 3 world overlay.
    pub flags: u32,
    /// Scene texture per slot, or SURFACE_WHITE / SURFACE_BLACK.
    pub textures: [i32; 12],
    pub params: Vec<[f32; 4]>,
}

/// How a [`SceneMaterial`] is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Shading {
    /// As painted, graded by the mood (League MAP_FRAG).
    #[default]
    Painted = 0,
    /// A Deadlock surface: the game's baked light where the map has it, else the mood's sun and sky.
    Game = 1,
    /// See-through refracting glass (cosmic_veil): clear, a little darkened.
    Veil = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Glow {
    pub texture: Option<u32>,
    pub tint: [f32; 3],
    pub scale: f32,
    pub albedo: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SceneSubmesh {
    pub material: u32,
    /// Range in the mesh's `indices`.
    pub start: u32,
    pub count: u32,
}

#[derive(Debug, Clone, Default)]
pub struct SceneMesh {
    pub positions: Vec<[f32; 3]>,
    /// May be empty.
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// RGBA8 vertex colours; may be empty.
    pub colors: Vec<[u8; 4]>,
    /// The whole index buffer of the mesh; only the submesh ranges are drawn.
    pub indices: Vec<u32>,
    pub submeshes: Vec<SceneSubmesh>,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    /// Lightmap coordinates (Deadlock: the last extra UV set inside the atlas); empty when the mesh has none.
    pub uvs2: Vec<[f32; 2]>,
    /// The layered surfaces' streams (format version 3; empty when the mesh has none): the second UV set
    /// (TEXCOORD_1), the blend paint (_TEXCOORD_4) and tangents (xyz, w handedness).
    pub uv1: Vec<[f32; 2]>,
    pub blend: Vec<[f32; 4]>,
    pub tangents: Vec<[f32; 4]>,
}

#[derive(Debug, Clone, Default)]
pub struct Scene {
    /// "map11/base_srx".
    pub id: String,
    pub name: String,
    pub game: String,
    pub meshes: Vec<SceneMesh>,
    pub materials: Vec<SceneMaterial>,
    pub textures: Vec<SceneTexture>,
    /// Bounds of every mesh.
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    /// Top view of the busy middle of the map: centre x, centre z, half size (env.js mapView).
    pub view: [f32; 3],
    /// The height most of the map sits at (weighted by triangles; env.js typicalY).
    pub typical_y: f32,
    /// Which visibility layer of the map file was loaded (League: bit 0-7).
    pub layer: u8,
    /// What the game spawns on the map (pickups) and the effects it plays, as JSON (format version 3):
    /// `{ effects: { <vpcf path>: def }, sprites: { <vtex ref or ref#seq>: texture }, models: { <ref>: prop mesh },
    /// spawners: [{ origin, angles }], mapEffects: [{ effect, origin, angles }], base: prop mesh }`. Empty when none.
    pub props: String,
    /// The models those use, in the map file's axes (metres), not part of the map's ground.
    pub prop_meshes: Vec<SceneMesh>,
}

const MAGIC: &[u8; 4] = b"HUSC";
/// 2 adds a trailer with the game material fields and lightmap UVs, 3 the layered surfaces and the props
/// (older data still reads).
pub const VERSION: u32 = 3;

fn put_u32(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn put_f32(b: &mut Vec<u8>, v: f32) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn put_str(b: &mut Vec<u8>, s: &str) {
    put_u32(b, s.len() as u32);
    b.extend_from_slice(s.as_bytes());
}
fn put_pod<T: bytemuck::Pod>(b: &mut Vec<u8>, v: &[T]) {
    put_u32(b, v.len() as u32);
    b.extend_from_slice(bytemuck::cast_slice(v));
}

/// Packs a scene into one buffer (little-endian; arrays are a u32 count then raw elements).
///
/// Layout: "HUSC", u32 version, str id, str name, str game, f32x3 bounds_min, f32x3 bounds_max,
/// f32x3 view, f32 typical_y, u8 layer,
/// u32 textures × { u8 format, u8 has_alpha, u32 levels × { u32 w, u32 h, u32 n, n bytes } },
/// u32 materials × { str name, i32 texture (-1 none), u8 alpha, f32 cutoff, u8 double_sided, u8 ground },
/// u32 meshes × { [f32;3] positions, [f32;3] normals, [f32;2] uvs, [u8;4] colors, u32 indices,
///                u32 submeshes × { u32 material, u32 start, u32 count }, f32x3 min, f32x3 max }.
pub fn pack_scene(s: &Scene) -> Vec<u8> {
    let bytes: usize = s.textures.iter().flat_map(|t| t.levels.iter().map(|l| l.data.len())).sum::<usize>()
        + s.meshes.iter().map(|m| m.positions.len() * 40 + m.indices.len() * 4).sum::<usize>();
    let mut b = Vec::with_capacity(bytes + 4096);
    b.extend_from_slice(MAGIC);
    put_u32(&mut b, VERSION);
    put_str(&mut b, &s.id);
    put_str(&mut b, &s.name);
    put_str(&mut b, &s.game);
    for v in s.bounds_min.iter().chain(&s.bounds_max).chain(&s.view) {
        put_f32(&mut b, *v);
    }
    put_f32(&mut b, s.typical_y);
    b.push(s.layer);
    put_u32(&mut b, s.textures.len() as u32);
    for t in &s.textures {
        b.push(t.format as u8);
        b.push(t.has_alpha as u8);
        put_u32(&mut b, t.levels.len() as u32);
        for l in &t.levels {
            put_u32(&mut b, l.width);
            put_u32(&mut b, l.height);
            put_pod(&mut b, &l.data);
        }
    }
    put_u32(&mut b, s.materials.len() as u32);
    for m in &s.materials {
        put_str(&mut b, &m.name);
        b.extend_from_slice(&m.texture.map_or(-1i32, |t| t as i32).to_le_bytes());
        b.push(m.alpha as u8);
        put_f32(&mut b, m.cutoff);
        b.push(m.double_sided as u8);
        b.push(m.ground as u8);
    }
    put_u32(&mut b, s.meshes.len() as u32);
    for m in &s.meshes {
        put_mesh(&mut b, m);
    }
    // version 2 trailer: per material { u8 shading, f32x4 color, u8 vertex_colors, f32 roughness, f32 metalness,
    // i32 orm, u8 has_glow, [i32 texture, f32x3 tint, f32 scale, f32 albedo] }, per mesh { [f32;2] uvs2 }
    for m in &s.materials {
        b.push(m.shading as u8);
        for v in m.color {
            put_f32(&mut b, v);
        }
        b.push(m.vertex_colors as u8);
        put_f32(&mut b, m.roughness);
        put_f32(&mut b, m.metalness);
        b.extend_from_slice(&m.orm.map_or(-1i32, |t| t as i32).to_le_bytes());
        match &m.glow {
            Some(g) => {
                b.push(1);
                b.extend_from_slice(&g.texture.map_or(-1i32, |t| t as i32).to_le_bytes());
                for v in g.tint {
                    put_f32(&mut b, v);
                }
                put_f32(&mut b, g.scale);
                put_f32(&mut b, g.albedo);
            }
            None => b.push(0),
        }
    }
    for m in &s.meshes {
        put_pod(&mut b, &m.uvs2);
    }
    // version 3 trailer: per material { u8 has_surface, [u8 kind, u32 flags, i32 x12 textures, [f32;4] params] },
    // per mesh { uv1, blend, tangents }, str props, u32 prop meshes x mesh
    for m in &s.materials {
        match &m.surface {
            None => b.push(0),
            Some(sf) => {
                b.push(1);
                b.push(sf.kind);
                put_u32(&mut b, sf.flags);
                for t in sf.textures {
                    b.extend_from_slice(&t.to_le_bytes());
                }
                put_pod(&mut b, &sf.params);
            }
        }
    }
    for m in &s.meshes {
        put_pod(&mut b, &m.uv1);
        put_pod(&mut b, &m.blend);
        put_pod(&mut b, &m.tangents);
    }
    put_str(&mut b, &s.props);
    put_u32(&mut b, s.prop_meshes.len() as u32);
    for m in &s.prop_meshes {
        put_mesh(&mut b, m);
        put_pod(&mut b, &m.uvs2);
    }
    b
}

fn put_mesh(b: &mut Vec<u8>, m: &SceneMesh) {
    put_pod(b, &m.positions);
    put_pod(b, &m.normals);
    put_pod(b, &m.uvs);
    put_pod(b, &m.colors);
    put_pod(b, &m.indices);
    put_u32(b, m.submeshes.len() as u32);
    for sm in &m.submeshes {
        put_u32(b, sm.material);
        put_u32(b, sm.start);
        put_u32(b, sm.count);
    }
    for v in m.bounds_min.iter().chain(&m.bounds_max) {
        put_f32(b, *v);
    }
}

struct R<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self.b.get(self.p..self.p.checked_add(n).ok_or("bad length")?).ok_or("scene data is cut short")?;
        self.p += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f3(&mut self) -> Result<[f32; 3], String> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    fn str(&mut self) -> Result<String, String> {
        let n = self.u32()? as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    fn mesh(&mut self) -> Result<SceneMesh, String> {
        let mut m = SceneMesh { positions: self.pod()?, normals: self.pod()?, uvs: self.pod()?, colors: self.pod()?, indices: self.pod()?, ..Default::default() };
        for _ in 0..self.u32()? {
            m.submeshes.push(SceneSubmesh { material: self.u32()?, start: self.u32()?, count: self.u32()? });
        }
        m.bounds_min = self.f3()?;
        m.bounds_max = self.f3()?;
        Ok(m)
    }
    fn pod<T: bytemuck::Pod>(&mut self) -> Result<Vec<T>, String> {
        let n = self.u32()? as usize;
        let bytes = self.take(n.checked_mul(std::mem::size_of::<T>()).ok_or("bad length")?)?;
        Ok(bytemuck::pod_collect_to_vec(bytes))
    }
}

pub fn unpack_scene(b: &[u8]) -> Result<Scene, String> {
    let mut r = R { b, p: 0 };
    if r.take(4)? != MAGIC {
        return Err("not Huss scene data".into());
    }
    let v = r.u32()?;
    if !(1..=VERSION).contains(&v) {
        return Err(format!("scene data version {v}, expected {VERSION}"));
    }
    let mut s = Scene { id: r.str()?, name: r.str()?, game: r.str()?, ..Default::default() };
    s.bounds_min = r.f3()?;
    s.bounds_max = r.f3()?;
    s.view = r.f3()?;
    s.typical_y = r.f32()?;
    s.layer = r.u8()?;
    for _ in 0..r.u32()? {
        let format = match r.u8()? {
            1 => TexFormat::Bc1,
            2 => TexFormat::Bc2,
            3 => TexFormat::Bc3,
            _ => TexFormat::Rgba8,
        };
        let has_alpha = r.u8()? != 0;
        let mut levels = Vec::new();
        for _ in 0..r.u32()? {
            levels.push(TexLevel { width: r.u32()?, height: r.u32()?, data: r.pod()? });
        }
        s.textures.push(SceneTexture { format, has_alpha, levels });
    }
    for _ in 0..r.u32()? {
        let name = r.str()?;
        let tex = i32::from_le_bytes(r.take(4)?.try_into().unwrap());
        let alpha = match r.u8()? {
            1 => Alpha::Cutout,
            2 => Alpha::Blend,
            _ => Alpha::Opaque,
        };
        s.materials.push(SceneMaterial {
            name,
            texture: u32::try_from(tex).ok(),
            alpha,
            cutoff: r.f32()?,
            double_sided: r.u8()? != 0,
            ground: r.u8()? != 0,
            color: [1.0; 4],
            roughness: 1.0,
            metalness: 0.0,
            ..Default::default()
        });
    }
    for _ in 0..r.u32()? {
        s.meshes.push(r.mesh()?);
    }
    if v >= 2 {
        for m in &mut s.materials {
            m.shading = match r.u8()? {
                1 => Shading::Game,
                2 => Shading::Veil,
                _ => Shading::Painted,
            };
            m.color = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
            m.vertex_colors = r.u8()? != 0;
            m.roughness = r.f32()?;
            m.metalness = r.f32()?;
            m.orm = u32::try_from(i32::from_le_bytes(r.take(4)?.try_into().unwrap())).ok();
            if r.u8()? != 0 {
                let texture = u32::try_from(i32::from_le_bytes(r.take(4)?.try_into().unwrap())).ok();
                m.glow = Some(Glow { texture, tint: r.f3()?, scale: r.f32()?, albedo: r.f32()? });
            }
        }
        for m in &mut s.meshes {
            m.uvs2 = r.pod()?;
        }
    }
    if v >= 3 {
        for m in &mut s.materials {
            if r.u8()? != 0 {
                let kind = r.u8()?;
                let flags = r.u32()?;
                let mut textures = [0i32; 12];
                for t in &mut textures {
                    *t = i32::from_le_bytes(r.take(4)?.try_into().unwrap());
                }
                m.surface = Some(Surface { kind, flags, textures, params: r.pod()? });
            }
        }
        for m in &mut s.meshes {
            m.uv1 = r.pod()?;
            m.blend = r.pod()?;
            m.tangents = r.pod()?;
        }
        s.props = r.str()?;
        for _ in 0..r.u32()? {
            let mut m = r.mesh()?;
            m.uvs2 = r.pod()?;
            s.prop_meshes.push(m);
        }
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let s = Scene {
            id: "map11/base_srx".into(),
            name: "Summoner's Rift".into(),
            game: "league".into(),
            meshes: vec![SceneMesh {
                positions: vec![[1.0, 2.0, 3.0]; 3],
                uvs: vec![[0.5, 0.5]; 3],
                indices: vec![0, 2, 1],
                submeshes: vec![SceneSubmesh { material: 0, start: 0, count: 3 }],
                bounds_min: [1.0, 2.0, 3.0],
                bounds_max: [1.0, 2.0, 3.0],
                ..Default::default()
            }],
            materials: vec![SceneMaterial { name: "Grass".into(), texture: Some(0), alpha: Alpha::Cutout, cutoff: 0.35, double_sided: true, ground: true, ..Default::default() }],
            textures: vec![SceneTexture { format: TexFormat::Bc1, has_alpha: false, levels: vec![TexLevel { width: 4, height: 4, data: vec![7; 8] }] }],
            view: [1.0, 2.0, 3.0],
            typical_y: 5.0,
            layer: 2,
            ..Default::default()
        };
        let back = unpack_scene(&pack_scene(&s)).unwrap();
        assert_eq!(back.name, s.name);
        assert_eq!(back.meshes[0].indices, vec![0, 2, 1]);
        assert_eq!(back.materials[0].texture, Some(0));
        assert!(back.materials[0].ground && back.materials[0].double_sided);
        assert_eq!(back.textures[0].format, TexFormat::Bc1);
        assert_eq!(back.textures[0].levels[0].data, vec![7; 8]);
        assert_eq!(back.layer, 2);
        assert_eq!(back.view, [1.0, 2.0, 3.0]);
    }

    #[test]
    fn surfaces_and_props_round_trip() {
        let mesh = SceneMesh {
            positions: vec![[0.0; 3]; 3],
            indices: vec![0, 1, 2],
            submeshes: vec![SceneSubmesh { material: 0, start: 0, count: 3 }],
            uv1: vec![[0.5; 2]; 3],
            blend: vec![[0.25; 4]; 3],
            tangents: vec![[1.0, 0.0, 0.0, -1.0]; 3],
            ..Default::default()
        };
        let sf = Surface { kind: 2, flags: 5, textures: [3; 12], params: vec![[1.0, 2.0, 3.0, 4.0]; SURFACE_PARAMS] };
        let s = Scene {
            meshes: vec![mesh.clone()],
            materials: vec![SceneMaterial { surface: Some(sf.clone()), ..Default::default() }],
            props: "{\"a\":1}".into(),
            prop_meshes: vec![mesh],
            ..Default::default()
        };
        let back = unpack_scene(&pack_scene(&s)).unwrap();
        assert_eq!(back.materials[0].surface.as_ref(), Some(&sf));
        assert_eq!(back.meshes[0].tangents[0], [1.0, 0.0, 0.0, -1.0]);
        assert_eq!(back.meshes[0].blend.len(), 3);
        assert_eq!(back.props, s.props);
        assert_eq!(back.prop_meshes[0].uv1.len(), 0);
        assert_eq!(back.prop_meshes[0].indices, vec![0, 1, 2]);
    }
}
