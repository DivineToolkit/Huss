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
}

const MAGIC: &[u8; 4] = b"HUSC";
const VERSION: u32 = 1;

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
        put_pod(&mut b, &m.positions);
        put_pod(&mut b, &m.normals);
        put_pod(&mut b, &m.uvs);
        put_pod(&mut b, &m.colors);
        put_pod(&mut b, &m.indices);
        put_u32(&mut b, m.submeshes.len() as u32);
        for sm in &m.submeshes {
            put_u32(&mut b, sm.material);
            put_u32(&mut b, sm.start);
            put_u32(&mut b, sm.count);
        }
        for v in m.bounds_min.iter().chain(&m.bounds_max) {
            put_f32(&mut b, *v);
        }
    }
    b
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
    if v != VERSION {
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
        });
    }
    for _ in 0..r.u32()? {
        let mut m = SceneMesh { positions: r.pod()?, normals: r.pod()?, uvs: r.pod()?, colors: r.pod()?, indices: r.pod()?, ..Default::default() };
        for _ in 0..r.u32()? {
            m.submeshes.push(SceneSubmesh { material: r.u32()?, start: r.u32()?, count: r.u32()? });
        }
        m.bounds_min = r.f3()?;
        m.bounds_max = r.f3()?;
        s.meshes.push(m);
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
            materials: vec![SceneMaterial { name: "Grass".into(), texture: Some(0), alpha: Alpha::Cutout, cutoff: 0.35, double_sided: true, ground: true }],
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
}
