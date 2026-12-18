//! The binary vertex / index buffer block (VBIB, or MBUF in newer files) that map models and world nodes still use,
//! read like VRF's VBIB.Read (ValveResourceFormat, MIT) into vmesh.rs's buffers.

use crate::meshopt;
use crate::vmesh::{Field, IndexBuffer, VertexBuffer};

fn u32_at(d: &[u8], o: usize) -> Result<u32, String> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| "mesh buffer block is cut short".to_string())
}

/// (count, element size, fields, data) of one buffer whose header starts at `o`.
fn buffer(d: &[u8], o: usize, vertex: bool) -> Result<(usize, usize, Vec<Field>, Vec<u8>), String> {
    let count = u32_at(d, o)? as usize;
    let size_flags = u32_at(d, o + 4)?;
    let size = (size_flags & 0x3FF_FFFF) as usize;
    let meshopt_compressed = size_flags & 0x400_0000 == 0;
    let zstd_compressed = size_flags & 0x800_0000 != 0;
    let ref_a = o + 8;
    let attr_off = u32_at(d, ref_a)? as usize;
    let attr_count = u32_at(d, ref_a + 4)? as usize;
    let ref_b = o + 16;
    let data_off = u32_at(d, ref_b)? as usize;
    let total = u32_at(d, ref_b + 4)? as usize;
    let mut fields = Vec::with_capacity(attr_count);
    let mut a = ref_a + attr_off;
    for _ in 0..attr_count {
        let raw = d.get(a..a + 32).ok_or("mesh buffer attribute is cut short")?;
        let end = raw.iter().position(|&c| c == 0).unwrap_or(32);
        let name = String::from_utf8_lossy(&raw[..end]).to_uppercase();
        let index = u32_at(d, a + 32)? as i32;
        let format = u32_at(d, a + 36)?;
        let offset = u32_at(d, a + 40)? as usize;
        fields.push(Field { name, index, format, offset });
        a += 56;
    }
    let start = ref_b + data_off;
    let src = d.get(start..start + total).ok_or("mesh buffer data is cut short")?;
    let full = count * size;
    let data = if full > total {
        let mut owned;
        let mut s = src;
        if zstd_compressed {
            owned = Vec::with_capacity(full);
            zstd::stream::copy_decode(s, &mut owned).map_err(|e| format!("mesh buffer zstd: {e}"))?;
            s = &owned;
            if !meshopt_compressed {
                if s.len() != full {
                    return Err("mesh buffer has the wrong size".into());
                }
                return Ok((count, size, fields, std::mem::take(&mut owned)));
            }
        }
        if !meshopt_compressed {
            return Err("mesh buffer has the wrong size".into());
        }
        if vertex {
            meshopt::decode_vertex_buffer(count, size, s)?
        } else {
            let ix = meshopt::decode_index_buffer(count, s)?;
            if size == 2 {
                ix.iter().flat_map(|&i| (i as u16).to_le_bytes()).collect()
            } else {
                ix.iter().flat_map(|&i| i.to_le_bytes()).collect()
            }
        }
    } else {
        src.to_vec()
    };
    Ok((count, size, fields, data))
}

/// The vertex and index buffers of a VBIB / MBUF block.
pub fn read(d: &[u8]) -> Result<(Vec<VertexBuffer>, Vec<IndexBuffer>), String> {
    let vb_off = u32_at(d, 0)? as usize;
    let vb_count = u32_at(d, 4)? as usize;
    let ib_off = u32_at(d, 8)? as usize;
    let ib_count = u32_at(d, 12)? as usize;
    let mut vbs = Vec::with_capacity(vb_count);
    for i in 0..vb_count {
        let (count, stride, fields, data) = buffer(d, vb_off + i * 24, true)?;
        if data.len() < count * stride {
            return Err("vertex buffer is cut short".into());
        }
        vbs.push(VertexBuffer { count, stride, fields, data });
    }
    let mut ibs = Vec::with_capacity(ib_count);
    for i in 0..ib_count {
        let (count, size, _, data) = buffer(d, 8 + ib_off + i * 24, false)?;
        let indices = match size {
            2 => data.chunks_exact(2).take(count).map(|c| u16::from_le_bytes([c[0], c[1]]) as u32).collect(),
            4 => data.chunks_exact(4).take(count).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect(),
            _ => return Err(format!("index size {size} is not supported")),
        };
        ibs.push(IndexBuffer { indices });
    }
    Ok((vbs, ibs))
}
