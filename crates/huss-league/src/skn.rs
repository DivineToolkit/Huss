//! League "simple skin" meshes (.skn, formats/skn.js). Data stays in League's left-handed space.

use crate::reader::{err, f32_at, Reader, Result};

#[derive(Debug, Clone)]
pub struct Submesh {
    pub name: String,
    pub start_vertex: u32,
    pub vertex_count: u32,
    pub start_index: u32,
    pub index_count: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Skn {
    pub major: u16,
    pub submeshes: Vec<Submesh>,
    pub indices: Vec<u16>,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub bone_indices: Vec<[u8; 4]>,
    pub weights: Vec<[f32; 4]>,
    /// RGBA (stored BGRA in the file), when the vertex size has room for it.
    pub colors: Vec<[u8; 4]>,
}

pub fn parse(data: &[u8]) -> Result<Skn> {
    let mut r = Reader::new(data);
    if r.u32()? != 0x0011_2233 {
        return err("Not a .skn file (bad magic)");
    }
    let major = r.u16()?;
    let _minor = r.u16()?;
    let mut submeshes = Vec::new();
    let (index_count, vertex_count);
    let mut vertex_size = 0usize;
    if major == 0 {
        index_count = r.u32()? as usize;
        vertex_count = r.u32()? as usize;
    } else {
        for _ in 0..r.u32()? {
            submeshes.push(Submesh {
                name: r.fixed_str(64)?,
                start_vertex: r.u32()?,
                vertex_count: r.u32()?,
                start_index: r.u32()?,
                index_count: r.u32()?,
            });
        }
        if major == 4 {
            r.u32()?; // flags
        }
        index_count = r.u32()? as usize;
        vertex_count = r.u32()? as usize;
        if major == 4 {
            vertex_size = r.u32()? as usize;
            r.u32()?; // vertex type
            r.skip(4 * 6 + 4 * 4); // bounding box + sphere
        }
    }
    let mut indices = Vec::with_capacity(index_count);
    for _ in 0..index_count {
        indices.push(r.u16()?);
    }
    if vertex_size == 0 {
        // v0-v2 do not store the vertex size: infer it from what is left in the file.
        let guess = if vertex_count > 0 { r.left() / vertex_count } else { 52 };
        vertex_size = if guess >= 72 {
            72
        } else if guess >= 56 {
            56
        } else {
            52
        };
    }
    if r.pos + vertex_count * vertex_size > data.len() {
        return err(".skn file is cut short");
    }
    let has_color = vertex_size >= 56;
    let mut m = Skn {
        major,
        indices,
        positions: Vec::with_capacity(vertex_count),
        normals: Vec::with_capacity(vertex_count),
        uvs: Vec::with_capacity(vertex_count),
        bone_indices: Vec::with_capacity(vertex_count),
        weights: Vec::with_capacity(vertex_count),
        colors: Vec::new(),
        submeshes,
    };
    let f = |p: usize| f32_at(data, p);
    let mut p = r.pos;
    for _ in 0..vertex_count {
        m.positions.push([f(p), f(p + 4), f(p + 8)]);
        m.bone_indices.push([data[p + 12], data[p + 13], data[p + 14], data[p + 15]]);
        m.weights.push([f(p + 16), f(p + 20), f(p + 24), f(p + 28)]);
        m.normals.push([f(p + 32), f(p + 36), f(p + 40)]);
        m.uvs.push([f(p + 44), f(p + 48)]);
        if has_color {
            m.colors.push([data[p + 54], data[p + 53], data[p + 52], data[p + 55]]);
        }
        p += vertex_size;
    }
    if m.submeshes.is_empty() {
        m.submeshes.push(Submesh {
            name: "Base".into(),
            start_vertex: 0,
            vertex_count: vertex_count as u32,
            start_index: 0,
            index_count: index_count as u32,
        });
    }
    Ok(m)
}
