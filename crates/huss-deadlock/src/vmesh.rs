//! Compiled mesh buffers (the MVTX/MIDX blocks a model's CTRL block describes, or buffers held inline) and their
//! vertex attributes, read the way VRF's VBIB does (ValveResourceFormat, MIT): positions, packed normals,
//! UVs, colours, blend indices and weights.

use crate::bkv3::KV;
use crate::meshopt;
use crate::resource::Resource;

pub struct Field {
    /// Upper case, as VRF compares them.
    pub name: String,
    pub index: i32,
    pub format: u32,
    pub offset: usize,
}

pub struct VertexBuffer {
    pub count: usize,
    pub stride: usize,
    pub fields: Vec<Field>,
    pub data: Vec<u8>,
}

pub struct IndexBuffer {
    pub indices: Vec<u32>,
}

// DXGI formats seen in mesh buffers
pub const R32G32B32A32_FLOAT: u32 = 2;
pub const R32G32B32A32_SINT: u32 = 4;
pub const R32G32B32_FLOAT: u32 = 6;
pub const R16G16B16A16_FLOAT: u32 = 10;
pub const R16G16B16A16_UNORM: u32 = 11;
pub const R16G16B16A16_UINT: u32 = 12;
pub const R16G16B16A16_SINT: u32 = 14;
pub const R32G32_FLOAT: u32 = 16;
pub const R8G8B8A8_UNORM: u32 = 28;
pub const R8G8B8A8_UINT: u32 = 30;
pub const R16G16_FLOAT: u32 = 34;
pub const R16G16_UNORM: u32 = 35;
pub const R16G16_SNORM: u32 = 37;
pub const R16G16_SINT: u32 = 38;
#[allow(dead_code)]
pub const R32_FLOAT: u32 = 41;
pub const R32_UINT: u32 = 42;

/// Components of a format (VRF's GetFormatInfo element count), 0 for unknown.
pub fn components(format: u32) -> usize {
    match format {
        1..=4 => 4,
        5..=8 => 3,
        9..=14 => 4,
        15..=18 => 2,
        27..=32 => 4,
        33..=38 => 2,
        39..=43 => 1,
        _ => 0,
    }
}

fn buffer_data(res: &Resource, b: &KV, vertex: bool) -> Result<(usize, usize, Vec<u8>), String> {
    let count = b.at("m_nElementCount").int() as usize;
    let size = b.at("m_nElementSizeInBytes").int() as usize;
    let total = count * size;
    let decode = |src: &[u8]| -> Result<Vec<u8>, String> {
        if vertex {
            meshopt::decode_vertex_buffer(count, size, src)
        } else {
            let ix = meshopt::decode_index_buffer(count, src)?;
            Ok(if size == 2 { ix.iter().flat_map(|&i| (i as u16).to_le_bytes()).collect() } else { ix.iter().flat_map(|&i| i.to_le_bytes()).collect() })
        }
    };
    if let Some(inline) = b.get("m_pData").and_then(|d| d.bytes()) {
        let data = if inline.len() == total { inline.into_owned() } else { decode(&inline)? };
        return Ok((count, size, data));
    }
    if b.at("m_bCompressedZ3").bool() {
        return Err("mesh buffers compressed with z3 are not supported".into());
    }
    let bi = b.at("m_nBlockIndex").int();
    let block = res.blocks.get(bi as usize).ok_or("mesh buffer block index out of range")?;
    let mut src: std::borrow::Cow<[u8]> = std::borrow::Cow::Borrowed(res.bytes_of(block));
    if b.at("m_bCompressedZSTD").bool() {
        let mut out = Vec::with_capacity(total);
        zstd::stream::copy_decode(&src[..], &mut out).map_err(|e| format!("mesh buffer zstd: {e}"))?;
        src = std::borrow::Cow::Owned(out);
    }
    let data = if b.at("m_bMeshoptCompressed").bool() {
        decode(&src)?
    } else {
        if src.len() < total {
            return Err("mesh buffer is cut short".into());
        }
        src[..total].to_vec()
    };
    Ok((count, size, data))
}

/// The vertex and index buffers of one embedded mesh entry of a CTRL block (the MVTX/MIDX layout, or the older
/// binary VBIB block an entry's `vbib_block` names).
pub fn embedded_buffers(res: &Resource, entry: &KV) -> Result<(Vec<VertexBuffer>, Vec<IndexBuffer>), String> {
    if let Some(b) = entry.get("vbib_block").map(|b| b.int()) {
        let block = res.blocks.get(usize::try_from(b).map_err(|_| "bad VBIB block index")?).ok_or("VBIB block index out of range")?;
        return vbib(res.bytes_of(block));
    }
    let mut vbs = Vec::new();
    for b in entry.at("m_vertexBuffers").arr() {
        let (count, stride, data) = buffer_data(res, b, true)?;
        let fields = b
            .at("m_inputLayoutFields")
            .arr()
            .iter()
            .map(|f| {
                let name = match f.at("m_pSemanticName") {
                    KV::Blob(bl) | KV::Bytes(bl) => String::from_utf8_lossy(bl).trim_end_matches('\0').to_string(),
                    v => v.str().to_string(),
                };
                Field { name: name.to_uppercase(), index: f.at("m_nSemanticIndex").int() as i32, format: f.at("m_Format").int() as u32, offset: f.at("m_nOffset").int() as usize }
            })
            .collect();
        vbs.push(VertexBuffer { count, stride, fields, data });
    }
    let mut ibs = Vec::new();
    for b in entry.at("m_indexBuffers").arr() {
        let (count, size, data) = buffer_data(res, b, false)?;
        let indices = match size {
            2 => data.chunks_exact(2).take(count).map(|c| u16::from_le_bytes([c[0], c[1]]) as u32).collect(),
            4 => data.chunks_exact(4).take(count).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect(),
            _ => return Err(format!("index size {size} is not supported")),
        };
        ibs.push(IndexBuffer { indices });
    }
    Ok((vbs, ibs))
}

fn u32_at(d: &[u8], o: usize) -> Result<u32, String> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| "the VBIB block is cut short".to_string())
}

/// A binary VBIB block (VRF's VBIB.Read): vertex and index buffer headers, each `count, size, attribute offset,
/// attribute count, data offset, data size` with offsets relative to the field, then 56-byte attribute records
/// (a 32-byte semantic name, index, format, offset, slot, slot type, step rate). A buffer whose data is shorter
/// than count x size is meshopt-compressed.
pub fn vbib(d: &[u8]) -> Result<(Vec<VertexBuffer>, Vec<IndexBuffer>), String> {
    let headers = |at: usize| -> Result<Vec<(usize, usize, Vec<Field>, Vec<u8>)>, String> {
        let off = at + u32_at(d, at)? as usize;
        let n = u32_at(d, at + 4)? as usize;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let h = off + i * 24;
            let count = u32_at(d, h)? as usize;
            let size = u32_at(d, h + 4)? as usize;
            let attr_at = h + 8 + u32_at(d, h + 8)? as usize;
            let attr_n = u32_at(d, h + 12)? as usize;
            let data_at = h + 16 + u32_at(d, h + 16)? as usize;
            let total = u32_at(d, h + 20)? as usize;
            let mut fields = Vec::with_capacity(attr_n);
            for k in 0..attr_n {
                let a = attr_at + k * 56;
                let name = d.get(a..a + 32).ok_or("the VBIB block is cut short")?;
                let name = String::from_utf8_lossy(&name[..name.iter().position(|&c| c == 0).unwrap_or(32)]).to_uppercase();
                fields.push(Field { name, index: u32_at(d, a + 32)? as i32, format: u32_at(d, a + 36)?, offset: u32_at(d, a + 40)? as usize });
            }
            let data = d.get(data_at..data_at + total).ok_or("the VBIB block is cut short")?.to_vec();
            out.push((count, size, fields, data));
        }
        Ok(out)
    };
    let mut vbs = Vec::new();
    for (count, stride, fields, data) in headers(0)? {
        let data = if data.len() == count * stride { data } else { meshopt::decode_vertex_buffer(count, stride, &data)? };
        vbs.push(VertexBuffer { count, stride, fields, data });
    }
    let mut ibs = Vec::new();
    for (count, size, _, data) in headers(8)? {
        let indices = if data.len() == count * size {
            match size {
                2 => data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as u32).collect(),
                4 => data.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect(),
                _ => return Err(format!("index size {size} is not supported")),
            }
        } else {
            meshopt::decode_index_buffer(count, &data)?
        };
        ibs.push(IndexBuffer { indices });
    }
    Ok((vbs, ibs))
}

fn f32_at(d: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}
fn u16_at(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}
fn half_at(d: &[u8], o: usize) -> f32 {
    half::f16::from_bits(u16_at(d, o)).to_f32()
}

impl VertexBuffer {
    fn each<T>(&self, f: &Field, mut g: impl FnMut(&[u8], usize) -> T) -> Vec<T> {
        (0..self.count).map(|i| g(&self.data, i * self.stride + f.offset)).collect()
    }

    pub fn vec2(&self, f: &Field) -> Result<Vec<[f32; 2]>, String> {
        Ok(match f.format {
            R32G32_FLOAT => self.each(f, |d, o| [f32_at(d, o), f32_at(d, o + 4)]),
            R16G16_FLOAT => self.each(f, |d, o| [half_at(d, o), half_at(d, o + 2)]),
            R16G16_UNORM => self.each(f, |d, o| [u16_at(d, o) as f32 / 65535.0, u16_at(d, o + 2) as f32 / 65535.0]),
            R16G16_SNORM => self.each(f, |d, o| [u16_at(d, o) as i16 as f32 / 32767.0, u16_at(d, o + 2) as i16 as f32 / 32767.0]),
            x => return Err(format!("{} format {x} is not supported", f.name)),
        })
    }

    pub fn vec3(&self, f: &Field) -> Result<Vec<[f32; 3]>, String> {
        match f.format {
            R32G32B32_FLOAT => Ok(self.each(f, |d, o| [f32_at(d, o), f32_at(d, o + 4), f32_at(d, o + 8)])),
            x => Err(format!("{} format {x} is not supported", f.name)),
        }
    }

    pub fn vec4(&self, f: &Field) -> Result<Vec<[f32; 4]>, String> {
        Ok(match f.format {
            R32G32B32A32_FLOAT => self.each(f, |d, o| [f32_at(d, o), f32_at(d, o + 4), f32_at(d, o + 8), f32_at(d, o + 12)]),
            R16G16B16A16_FLOAT => self.each(f, |d, o| [half_at(d, o), half_at(d, o + 2), half_at(d, o + 4), half_at(d, o + 6)]),
            R8G8B8A8_UNORM => self.each(f, |d, o| [d[o] as f32 / 255.0, d[o + 1] as f32 / 255.0, d[o + 2] as f32 / 255.0, d[o + 3] as f32 / 255.0]),
            x => return Err(format!("{} format {x} is not supported", f.name)),
        })
    }

    pub fn normals(&self, f: &Field) -> Result<Vec<[f32; 3]>, String> {
        Ok(match f.format {
            R32G32B32_FLOAT => self.vec3(f)?,
            R32_UINT => self.each(f, |d, o| normal_v2(u32::from_le_bytes(d[o..o + 4].try_into().unwrap()))),
            R8G8B8A8_UNORM => self.each(f, |d, o| normal_v1(d[o] as f32, d[o + 1] as f32)),
            x => return Err(format!("normal format {x} is not supported")),
        })
    }

    /// Blend indices, 4 or 8 per vertex, remapped to model bones (out of range: 0).
    pub fn joints(&self, f: &Field, remap: &[i32]) -> Result<(Vec<u16>, usize), String> {
        let n = if matches!(f.format, R32G32B32A32_SINT | R16G16B16A16_UINT) { 8 } else { 4 };
        let mut out = Vec::with_capacity(self.count * n);
        for i in 0..self.count {
            let o = i * self.stride + f.offset;
            let d = &self.data;
            match f.format {
                R16G16_SINT => {
                    let (a, b) = (u16_at(d, o), u16_at(d, o + 2));
                    out.extend_from_slice(&[a, b, b, b]);
                }
                R16G16B16A16_SINT | R32G32B32A32_SINT => {
                    for j in 0..n {
                        out.push(u16_at(d, o + j * 2));
                    }
                }
                R8G8B8A8_UINT | R16G16B16A16_UINT => {
                    for j in 0..n {
                        out.push(d[o + j] as u16);
                    }
                }
                x => return Err(format!("blend index format {x} is not supported")),
            }
        }
        for j in out.iter_mut() {
            *j = remap.get(*j as usize).map(|&b| b as u16).unwrap_or(0);
        }
        Ok((out, n))
    }

    /// Blend weights, 4 or 8 per vertex.
    pub fn weights(&self, f: &Field) -> Result<Vec<f32>, String> {
        let mut out = Vec::with_capacity(self.count * 4);
        for i in 0..self.count {
            let o = i * self.stride + f.offset;
            let d = &self.data;
            match f.format {
                R8G8B8A8_UNORM => out.extend((0..4).map(|j| d[o + j] as f32 / 255.0)),
                R16G16B16A16_UNORM => out.extend((0..8).map(|j| d[o + j] as f32 / 255.0)),
                R16G16_UNORM => {
                    let p = u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
                    out.extend_from_slice(&[(p & 0xFFFF) as f32 / 65535.0, (p >> 16) as f32 / 65535.0, 0.0, 0.0]);
                }
                x => return Err(format!("blend weight format {x} is not supported")),
            }
        }
        Ok(out)
    }
}

fn normal_v1(x: f32, y: f32) -> [f32; 3] {
    let (mut x, mut y) = (x - 128.0, y - 128.0);
    let zsb = if x < 0.0 { 1.0 } else { 0.0 };
    let tsb = if y < 0.0 { 1.0 } else { 0.0 };
    let zs = -((2.0 * zsb) - 1.0);
    let ts = -((2.0 * tsb) - 1.0);
    x = (x * zs) - zsb;
    y = (y * ts) - tsb;
    x -= 64.0;
    y -= 64.0;
    let xsb = if x < 0.0 { 1.0 } else { 0.0 };
    let ysb = if y < 0.0 { 1.0 } else { 0.0 };
    let xs = -((2.0 * xsb) - 1.0);
    let ys = -((2.0 * ysb) - 1.0);
    x = ((x * xs) - xsb) / 63.0;
    y = ((y * ys) - ysb) / 63.0;
    let z = 1.0 - x - y;
    let ool = 1.0 / (x * x + y * y + z * z).sqrt();
    [x * ool * xs, y * ool * ys, z * ool * zs]
}

fn normal_v2(p: u32) -> [f32; 3] {
    let xb = ((p >> 12) & 0x3ff) as f32;
    let yb = ((p >> 22) & 0x3ff) as f32;
    let x = (xb / 1023.0) * 2.0 - 1.0;
    let y = (yb / 1023.0) * 2.0 - 1.0;
    let z = 1.0 - x.abs() - y.abs();
    let neg = (-z).clamp(0.0, 1.0);
    let xp = if x >= 0.0 { 1.0 } else { 0.0 };
    let yp = if y >= 0.0 { 1.0 } else { 0.0 };
    let x = x + neg * (1.0 - xp) + -neg * xp;
    let y = y + neg * (1.0 - yp) + -neg * yp;
    let l = (x * x + y * y + z * z).sqrt();
    [x / l, y / l, z / l]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(d: &mut Vec<u8>, at: usize, v: u32) {
        d[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    #[test]
    fn reads_a_binary_vbib_block() {
        // header (16) | vertex buffer header (24) | index buffer header (24) | one attribute (56) | data
        let mut d = vec![0u8; 16 + 24 + 24 + 56];
        let (vb, ib, attr) = (16usize, 40usize, 64usize);
        let vdata = d.len();
        let pos: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0, 0.0];
        d.extend(pos.iter().flat_map(|f| f.to_le_bytes()));
        let idata = d.len();
        d.extend([0u16, 1, 2].iter().flat_map(|i| i.to_le_bytes()));
        put(&mut d, 0, vb as u32);
        put(&mut d, 4, 1);
        put(&mut d, 8, (ib - 8) as u32);
        put(&mut d, 12, 1);
        for (h, count, size, attr_at, attr_n, data_at, total) in [(vb, 3, 12, attr, 1, vdata, 36), (ib, 3, 2, 0, 0, idata, 6)] {
            put(&mut d, h, count);
            put(&mut d, h + 4, size);
            put(&mut d, h + 8, if attr_n > 0 { (attr_at - (h + 8)) as u32 } else { 0 });
            put(&mut d, h + 12, attr_n);
            put(&mut d, h + 16, (data_at - (h + 16)) as u32);
            put(&mut d, h + 20, total);
        }
        d[attr..attr + 8].copy_from_slice(b"position");
        put(&mut d, attr + 36, R32G32B32_FLOAT);
        let (vbs, ibs) = vbib(&d).unwrap();
        assert_eq!((vbs.len(), ibs.len()), (1, 1));
        let f = &vbs[0].fields[0];
        assert_eq!((f.name.as_str(), f.index, f.offset), ("POSITION", 0, 0));
        assert_eq!(vbs[0].vec3(f).unwrap(), vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]]);
        assert_eq!(ibs[0].indices, vec![0, 1, 2]);
        assert!(vbib(&d[..30]).is_err());
    }
}
