//! League environment geometry, .mapgeo "OEGM" v13+ (formats/mapgeo.js). Values stay in League space;
//! [`crate::game`] converts to model space.

use crate::reader::{err, f32_at, Reader, Result};

const POSITION: u32 = 0;
const NORMAL: u32 = 2;
const COLOR: u32 = 4;
const UV0: u32 = 7;
const UV7: u32 = 14;
/// Bytes per element format. 7 and 8 are two and four half floats (the newer maps pack UVs and normals that way).
const FORMAT_SIZE: [usize; 13] = [4, 8, 12, 16, 4, 4, 4, 4, 8, 8, 4, 8, 8];
const HALF2: u32 = 7;
const HALF4: u32 = 8;

fn half_at(data: &[u8], p: usize) -> f32 {
    let h = u16::from_le_bytes([data[p], data[p + 1]]) as u32;
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let (e, m) = ((h >> 10) & 31, (h & 1023) as f32);
    sign * match e {
        0 => m * 2f32.powi(-24),
        31 => 0.0,
        _ => (1.0 + m / 1024.0) * 2f32.powi(e as i32 - 15),
    }
}

fn sized_string(r: &mut Reader) -> Result<String> {
    let n = r.u32()? as usize;
    if n > 4096 {
        return err(format!("unreasonable string length {n} at {}", r.pos - 4));
    }
    Ok(crate::reader::latin1(r.bytes(n)?))
}

#[derive(Debug, Clone, Default)]
pub struct Submesh {
    pub material: String,
    pub start: u32,
    pub count: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Mesh {
    pub id: usize,
    pub vertex_count: usize,
    pub index_count: u32,
    /// Which map layers (seasonal variants) show this mesh, one bit each.
    pub visibility: u8,
    pub submeshes: Vec<Submesh>,
    pub double_sided: bool,
    pub bbox: [f32; 6],
    /// 16 floats as stored (three.js Matrix4.fromArray order: column-major).
    pub transform: [f32; 16],
    pub quality: u8,
    /// Sampler index → texture path.
    pub textures: Vec<(u32, String)>,
    pub baked_scale: [f32; 2],
    pub baked_bias: [f32; 2],
    // decoded only for meshes the filter accepts
    pub positions: Option<Vec<[f32; 3]>>,
    pub normals: Option<Vec<[f32; 3]>>,
    pub uvs: Option<Vec<[f32; 2]>>,
    pub uvs_baked: Option<Vec<[f32; 2]>>,
    /// RGBA (stored BGRA).
    pub colors: Option<Vec<[u8; 4]>>,
    /// The mesh's whole index buffer.
    pub indices: Option<Vec<u16>>,
}

#[derive(Debug, Clone, Default)]
pub struct MapGeo {
    pub version: u32,
    pub samplers: Vec<(u32, String)>,
    pub meshes: Vec<Mesh>,
}

struct Element {
    name: u32,
    format: u32,
    offset: usize,
}

struct Decl {
    elements: Vec<Element>,
    stride: usize,
}

/// Parses a map geometry file. Vertex data is only decoded for meshes `filter` accepts
/// (everything before the vertex data, bbox and visibility included, is known when it is asked).
pub fn parse(data: &[u8], filter: &dyn Fn(&Mesh) -> bool) -> Result<MapGeo> {
    let mut r = Reader::new(data);
    if r.fixed_str(4)? != "OEGM" {
        return err("Not a .mapgeo file");
    }
    let version = r.u32()?;
    if version < 13 {
        return err(format!("Map geometry version {version} is too old for this reader"));
    }
    let mut samplers = Vec::new();
    if version >= 17 {
        for _ in 0..r.u32()? {
            let index = r.u32()?;
            samplers.push((index, sized_string(&mut r)?));
        }
    } else {
        samplers.push((0, sized_string(&mut r)?));
        samplers.push((1, sized_string(&mut r)?));
    }

    let decl_count = r.u32()? as usize;
    let mut decls = Vec::new();
    for _ in 0..decl_count {
        r.u32()?; // usage
        let n = r.u32()? as usize;
        let mut elements = Vec::new();
        let mut stride = 0;
        for k in 0..15 {
            let (name, format) = (r.u32()?, r.u32()?);
            if k < n {
                elements.push(Element { name, format, offset: stride });
                stride += FORMAT_SIZE.get(format as usize).copied().unwrap_or(4);
            }
        }
        decls.push(Decl { elements, stride });
    }

    let buffers = |r: &mut Reader| -> Result<Vec<(usize, usize)>> {
        let mut out = Vec::new();
        for _ in 0..r.u32()? {
            r.u8()?; // visibility
            let size = r.u32()? as usize;
            out.push((r.pos, size));
            r.bytes(size)?;
        }
        Ok(out)
    };
    let vbs = buffers(&mut r)?;
    let ibs = buffers(&mut r)?;

    let mesh_count = r.u32()? as usize;
    let mut meshes = Vec::with_capacity(mesh_count.min(1 << 16));
    for m in 0..mesh_count {
        let mut mesh = Mesh { id: m, vertex_count: r.u32()? as usize, ..Default::default() };
        let used_decls = r.u32()? as usize;
        let decl_base = r.u32()? as usize;
        let mut mesh_vbs = Vec::with_capacity(used_decls.min(16));
        for _ in 0..used_decls {
            mesh_vbs.push(r.u32()? as usize);
        }
        mesh.index_count = r.u32()?;
        let ib_id = r.u32()? as usize;
        mesh.visibility = r.u8()?;
        if version >= 18 {
            r.u32()?;
        }
        if version >= 15 {
            r.u32()?; // visibility controller
        }
        for _ in 0..r.u32()? {
            r.u32()?; // hash
            let material = sized_string(&mut r)?;
            let (start, count) = (r.u32()?, r.u32()?);
            r.u32()?;
            r.u32()?; // min / max vertex
            mesh.submeshes.push(Submesh { material, start, count });
        }
        mesh.double_sided = r.u8()? != 0;
        mesh.bbox = r.floats::<6>()?;
        mesh.transform = r.floats::<16>()?;
        mesh.quality = r.u8()?;
        if version >= 14 {
            r.u8()?; // layer transition behaviour
        }
        if version >= 16 {
            r.u16()?;
        } else {
            r.u8()?; // render flags
        }
        // light channels (baked, stationary): texture + scale + bias
        for _ in 0..2 {
            sized_string(&mut r)?;
            r.floats::<4>()?;
        }
        if version >= 17 {
            for _ in 0..r.u32()? {
                let index = r.u32()?;
                mesh.textures.push((index, sized_string(&mut r)?));
            }
        } else {
            mesh.textures.push((0, sized_string(&mut r)?));
        }
        mesh.baked_scale = r.floats::<2>()?;
        mesh.baked_bias = r.floats::<2>()?;

        if filter(&mesh) {
            let n = mesh.vertex_count;
            for k in 0..used_decls {
                let (Some(decl), Some(&(vb_off, _))) = (decls.get(decl_base + k), mesh_vbs.get(k).and_then(|&i| vbs.get(i))) else {
                    return err(format!("mesh {m} refers to a missing vertex stream"));
                };
                let st = decl.stride;
                for el in &decl.elements {
                    let base = vb_off + el.offset;
                    let need = |size: usize| -> Result<()> {
                        // mapgeo.js reads through a DataView of the whole file
                        if n == 0 || base + (n - 1) * st + size <= data.len() {
                            Ok(())
                        } else {
                            err(format!("mesh {m} vertex data runs past the file"))
                        }
                    };
                    match el.name {
                        POSITION | NORMAL => {
                            let half = el.format == HALF4;
                            need(if half { 8 } else { 12 })?;
                            let v: Vec<[f32; 3]> = (0..n).map(|i| {
                                let p = base + i * st;
                                if half {
                                    [half_at(data, p), half_at(data, p + 2), half_at(data, p + 4)]
                                } else {
                                    [f32_at(data, p), f32_at(data, p + 4), f32_at(data, p + 8)]
                                }
                            }).collect();
                            if el.name == POSITION {
                                mesh.positions = Some(v);
                            } else {
                                mesh.normals = Some(v);
                            }
                        }
                        UV0 | UV7 => {
                            let half = el.format == HALF2;
                            need(if half { 4 } else { 8 })?;
                            let v: Vec<[f32; 2]> = (0..n).map(|i| {
                                let p = base + i * st;
                                if half {
                                    [half_at(data, p), half_at(data, p + 2)]
                                } else {
                                    [f32_at(data, p), f32_at(data, p + 4)]
                                }
                            }).collect();
                            if el.name == UV0 {
                                mesh.uvs = Some(v);
                            } else {
                                mesh.uvs_baked = Some(v);
                            }
                        }
                        COLOR => {
                            need(4)?;
                            mesh.colors = Some((0..n).map(|i| {
                                let p = base + i * st;
                                [data[p + 2], data[p + 1], data[p], data[p + 3]]
                            }).collect());
                        }
                        _ => {}
                    }
                }
            }
            let Some(&(ib_off, ib_size)) = ibs.get(ib_id) else { return err(format!("mesh {m} refers to a missing index buffer")) };
            mesh.indices = Some(data[ib_off..ib_off + ib_size].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect());
        }
        meshes.push(mesh);
    }
    Ok(MapGeo { version, samplers, meshes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(b: &mut Vec<u8>, v: &str) {
        b.extend_from_slice(&(v.len() as u32).to_le_bytes());
        b.extend_from_slice(v.as_bytes());
    }
    fn u(b: &mut Vec<u8>, v: u32) {
        b.extend_from_slice(&v.to_le_bytes());
    }
    fn f(b: &mut Vec<u8>, v: f32) {
        b.extend_from_slice(&v.to_le_bytes());
    }

    /// A v17 file: one triangle, position + uv in one stream.
    pub(crate) fn sample() -> Vec<u8> {
        let mut b = b"OEGM".to_vec();
        u(&mut b, 17);
        u(&mut b, 1);
        u(&mut b, 0);
        s(&mut b, "DiffuseTexture");
        u(&mut b, 1); // decls
        u(&mut b, 0);
        u(&mut b, 2);
        for k in 0..15 {
            let (name, fmt) = match k {
                0 => (POSITION, 2),
                1 => (UV0, 1),
                _ => (0, 0),
            };
            u(&mut b, name);
            u(&mut b, fmt);
        }
        u(&mut b, 1); // vbs
        b.push(0);
        u(&mut b, 3 * 20);
        for (p, t) in [([0.0, 0.0, 0.0], [0.0, 0.0]), ([1.0, 0.0, 0.0], [1.0, 0.0]), ([0.0, 0.0, 1.0], [0.0, 1.0])] {
            for v in p {
                f(&mut b, v);
            }
            for v in t {
                f(&mut b, v);
            }
        }
        u(&mut b, 1); // ibs
        b.push(0);
        u(&mut b, 6);
        for i in [0u16, 1, 2] {
            b.extend_from_slice(&i.to_le_bytes());
        }
        u(&mut b, 1); // meshes
        u(&mut b, 3);
        u(&mut b, 1);
        u(&mut b, 0);
        u(&mut b, 0);
        u(&mut b, 3);
        u(&mut b, 0);
        b.push(0b10); // visibility: layer 1
        u(&mut b, 0); // controller
        u(&mut b, 1);
        u(&mut b, 0);
        s(&mut b, "Maps/Ground_Mat");
        for v in [0, 3, 0, 2] {
            u(&mut b, v);
        }
        b.push(0);
        for v in [0.0, 0.0, 0.0, 1.0, 0.0, 1.0] {
            f(&mut b, v);
        }
        for k in 0..16 {
            f(&mut b, if k % 5 == 0 { 1.0 } else { 0.0 });
        }
        b.extend_from_slice(&[0, 0, 0, 0]); // quality, layer transition, render flags u16
        for _ in 0..2 {
            s(&mut b, "");
            for _ in 0..4 {
                f(&mut b, 0.0);
            }
        }
        u(&mut b, 0);
        for _ in 0..4 {
            f(&mut b, 0.0);
        }
        b
    }

    #[test]
    fn half_floats() {
        let h = |v: u16| half_at(&v.to_le_bytes(), 0);
        assert_eq!([h(0x3c00), h(0xc000), h(0x3800), h(0x0000), h(0x3555)], [1.0, -2.0, 0.5, 0.0, 0.33325195]);
    }

    #[test]
    fn parses_a_triangle() {
        let data = sample();
        let outline = parse(&data, &|_| false).unwrap();
        assert_eq!(outline.meshes.len(), 1);
        assert!(outline.meshes[0].positions.is_none());
        assert_eq!(outline.meshes[0].visibility, 2);
        let g = parse(&data, &|m| m.visibility & 2 != 0).unwrap();
        let m = &g.meshes[0];
        assert_eq!(m.positions.as_ref().unwrap()[1], [1.0, 0.0, 0.0]);
        assert_eq!(m.uvs.as_ref().unwrap()[2], [0.0, 1.0]);
        assert_eq!(m.indices.as_ref().unwrap(), &vec![0, 1, 2]);
        assert_eq!(m.submeshes[0].material, "Maps/Ground_Mat");
        assert_eq!(g.samplers, vec![(0, "DiffuseTexture".to_string())]);
    }
}
