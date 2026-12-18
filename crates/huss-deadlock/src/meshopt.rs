//! meshoptimizer vertex and index buffer decoding (codec versions 0 and 1), as compiled Source 2 meshes store
//! them. Ported from VRF's MeshOptimizerVertexDecoder / MeshOptimizerIndexDecoder (ValveResourceFormat, MIT),
//! themselves ports of zeux/meshoptimizer's vertexcodec.cpp and indexcodec.cpp (MIT).

const VERTEX_BLOCK_SIZE_BYTES: usize = 8192;
const VERTEX_BLOCK_MAX: usize = 256;
const GROUP: usize = 16;
const BITS_V0: [u32; 4] = [0, 2, 4, 8];
const BITS_V1: [u32; 5] = [0, 1, 2, 4, 8];

fn err() -> String {
    "damaged meshoptimizer vertex data".into()
}

/// One group of 16 bytes at `bits` bits each (with escapes to full bytes).
fn decode_group(data: &[u8], out: &mut [u8], bits: u32) -> Result<usize, String> {
    match bits {
        0 => {
            out[..GROUP].fill(0);
            Ok(0)
        }
        8 => {
            out[..GROUP].copy_from_slice(data.get(..GROUP).ok_or_else(err)?);
            Ok(GROUP)
        }
        1 | 2 | 4 => {
            let per_byte = 8 / bits as usize;
            let header = GROUP / per_byte;
            let mut dv = header;
            let mask = ((1u32 << bits) - 1) as u8;
            for (hb, chunk) in out[..GROUP].chunks_mut(per_byte).enumerate() {
                let mut b = *data.get(hb).ok_or_else(err)?;
                if bits == 1 {
                    b = b.reverse_bits();
                }
                for o in chunk.iter_mut() {
                    let enc = b >> (8 - bits);
                    b = b.wrapping_shl(bits);
                    if enc == mask {
                        *o = *data.get(dv).ok_or_else(err)?;
                        dv += 1;
                    } else {
                        *o = enc;
                    }
                }
            }
            Ok(dv)
        }
        _ => Err(err()),
    }
}

fn decode_bytes(data: &[u8], out: &mut [u8], bits: &[u32]) -> Result<usize, String> {
    let groups = out.len() / GROUP;
    let header_size = groups.div_ceil(4);
    let header = data.get(..header_size).ok_or_else(err)?;
    let mut pos = header_size;
    for g in 0..groups {
        let k = ((header[g / 4] >> ((g % 4) * 2)) & 3) as usize;
        let b = *bits.get(k).ok_or_else(err)?;
        pos += decode_group(data.get(pos..).ok_or_else(err)?, &mut out[g * GROUP..], b)?;
    }
    Ok(pos)
}

#[inline]
fn unzigzag8(v: u8) -> u8 {
    (0u8.wrapping_sub(v & 1)) ^ (v >> 1)
}
#[inline]
fn unzigzag16(v: u16) -> u16 {
    (0u16.wrapping_sub(v & 1)) ^ (v >> 1)
}

#[allow(clippy::too_many_arguments)]
fn decode_deltas(size: usize, buffer: &[u8], transposed: &mut [u8], base: usize, count: usize, vsize: usize, last: &[u8], rot: u32) {
    let mut lane = 0;
    let mut k = 0;
    while k < 4 {
        let mut p: u32 = 0;
        for j in 0..size {
            p |= (last[base + k + j] as u32) << (8 * j);
        }
        let src = &buffer[lane..];
        let mut off = base + k;
        for i in 0..count {
            let mut v: u32 = 0;
            for j in 0..size {
                v |= (src[i + count * j] as u32) << (8 * j);
            }
            v = match size {
                1 => unzigzag8(v as u8).wrapping_add(p as u8) as u32,
                2 => unzigzag16(v as u16).wrapping_add(p as u16) as u32,
                _ => v.rotate_left(rot) ^ p,
            };
            for j in 0..size {
                transposed[off + j] = (v >> (j * 8)) as u8;
            }
            p = v;
            off += vsize;
        }
        lane += count * size;
        k += size;
    }
}

pub fn decode_vertex_buffer(count: usize, vsize: usize, src: &[u8]) -> Result<Vec<u8>, String> {
    if vsize == 0 || vsize > 256 || vsize % 4 != 0 {
        return Err(format!("bad meshoptimizer vertex size {vsize}"));
    }
    if src.is_empty() || src[0] & 0xF0 != 0xA0 {
        return Err("not a meshoptimizer vertex buffer".into());
    }
    let version = (src[0] & 0x0F) as usize;
    if version > 1 {
        return Err(format!("meshoptimizer vertex codec version {version} is not supported"));
    }
    let data = &src[1..];
    let tail = vsize + if version == 0 { 0 } else { vsize / 4 };
    let tail_pad = tail.max(if version == 0 { 32 } else { 24 });
    if data.len() < tail_pad {
        return Err(err());
    }
    let mut last = data[data.len() - tail..data.len() - tail + vsize].to_vec();
    let channels: Vec<u8> = if version == 0 { Vec::new() } else { data[data.len() - tail + vsize..data.len() - tail + vsize + vsize / 4].to_vec() };
    let block = ((VERTEX_BLOCK_SIZE_BYTES / vsize) & !(GROUP - 1)).min(VERTEX_BLOCK_MAX);
    let mut out = vec![0u8; count * vsize];
    let mut pos = 0usize;
    let mut buffer = vec![0u8; VERTEX_BLOCK_MAX * 4 + GROUP];
    let mut transposed = vec![0u8; VERTEX_BLOCK_SIZE_BYTES];
    let mut vo = 0;
    while vo < count {
        let n = block.min(count - vo);
        let aligned = n.div_ceil(GROUP) * GROUP;
        let control_size = if version == 0 { 0 } else { vsize / 4 };
        let control = data.get(pos..pos + control_size).ok_or_else(err)?.to_vec();
        pos += control_size;
        let mut k = 0;
        while k < vsize {
            let cb = if version == 0 { 0 } else { control[k / 4] };
            for j in 0..4 {
                let ctrl = (cb >> (j * 2)) & 3;
                let lane = &mut buffer[j * n..j * n + aligned];
                if ctrl == 3 {
                    lane[..n].copy_from_slice(data.get(pos..pos + n).ok_or_else(err)?);
                    pos += n;
                } else if ctrl == 2 {
                    lane[..n].fill(0);
                } else {
                    let bits: &[u32] = if version == 0 { &BITS_V0 } else { &BITS_V1[ctrl as usize..] };
                    pos += decode_bytes(data.get(pos..).ok_or_else(err)?, lane, bits)?;
                }
            }
            let ch = if version == 0 { 0 } else { channels[k / 4] };
            match ch & 3 {
                0 => decode_deltas(1, &buffer, &mut transposed, k, n, vsize, &last, 0),
                1 => decode_deltas(2, &buffer, &mut transposed, k, n, vsize, &last, 0),
                2 => decode_deltas(4, &buffer, &mut transposed, k, n, vsize, &last, (32 - (ch as u32 >> 4)) & 31),
                _ => return Err(err()),
            }
            k += 4;
        }
        out[vo * vsize..(vo + n) * vsize].copy_from_slice(&transposed[..n * vsize]);
        last.copy_from_slice(&transposed[vsize * (n - 1)..vsize * n]);
        vo += n;
    }
    if data.len() - pos != tail_pad {
        return Err("meshoptimizer vertex buffer has the wrong tail size".into());
    }
    Ok(out)
}

fn vbyte(data: &[u8], pos: &mut usize) -> Result<u32, String> {
    let ierr = || "damaged meshoptimizer index data".to_string();
    let lead = *data.get(*pos).ok_or_else(ierr)? as u32;
    *pos += 1;
    if lead < 128 {
        return Ok(lead);
    }
    let mut r = lead & 127;
    let mut shift = 7;
    for _ in 0..4 {
        let g = *data.get(*pos).ok_or_else(ierr)? as u32;
        *pos += 1;
        r |= (g & 127) << shift;
        shift += 7;
        if g < 128 {
            break;
        }
    }
    Ok(r)
}

fn decode_index(data: &[u8], last: u32, pos: &mut usize) -> Result<u32, String> {
    let v = vbyte(data, pos)?;
    let d = (v >> 1) ^ (0u32.wrapping_sub(v & 1));
    Ok(last.wrapping_add(d))
}

/// Decodes a meshoptimizer index buffer into u32 indices.
pub fn decode_index_buffer(count: usize, src: &[u8]) -> Result<Vec<u32>, String> {
    let ierr = || "damaged meshoptimizer index data".to_string();
    if count % 3 != 0 {
        return Err(ierr());
    }
    let data_offset = 1 + count / 3;
    if src.len() < data_offset + 16 || src[0] & 0xF0 != 0xE0 {
        return Err("not a meshoptimizer index buffer".into());
    }
    let version = src[0] & 0x0F;
    if version > 1 {
        return Err(format!("meshoptimizer index codec version {version} is not supported"));
    }
    let mut edge = [(0u32, 0u32); 16];
    let mut vfifo = [0u32; 16];
    let (mut eo, mut vo) = (0usize, 0usize);
    let (mut next, mut last) = (0u32, 0u32);
    let fecmax = if version >= 1 { 13 } else { 15 };
    let code = &src[1..data_offset];
    let data = &src[data_offset..];
    let safe_end = data.len() - 16;
    let table = &data[safe_end..];
    let mut pos = 0usize;
    let mut out = Vec::with_capacity(count);
    macro_rules! pushv {
        ($v:expr, $c:expr) => {
            vfifo[vo] = $v;
            vo = (vo + if $c { 1 } else { 0 }) & 15;
        };
    }
    macro_rules! pushe {
        ($a:expr, $b:expr) => {
            edge[eo] = ($a, $b);
            eo = (eo + 1) & 15;
        };
    }
    for &ct in code {
        if ct < 0xF0 {
            let fe = (ct >> 4) as usize;
            let (a, b) = edge[(eo + 16 - 1 - fe) & 15];
            let fec = (ct & 15) as u32;
            let c;
            if fec < fecmax {
                let cf = vfifo[(vo + 16 - 1 - fec as usize) & 15];
                c = if fec == 0 { next } else { cf };
                if fec == 0 {
                    next += 1;
                }
                pushv!(c, fec == 0);
            } else {
                if pos > safe_end {
                    return Err(ierr());
                }
                c = if fec != 15 { last.wrapping_add((fec * 2).wrapping_sub(27)) } else { decode_index(data, last, &mut pos)? };
                last = c;
                pushv!(c, true);
            }
            pushe!(c, b);
            pushe!(a, c);
            out.extend_from_slice(&[a, b, c]);
        } else if ct < 0xFE {
            let aux = table[(ct & 15) as usize];
            let feb = (aux >> 4) as usize;
            let fec = (aux & 15) as usize;
            let a = next;
            next += 1;
            let b = if feb == 0 { next } else { vfifo[(vo + 16 - feb) & 15] };
            if feb == 0 {
                next += 1;
            }
            let c = if fec == 0 { next } else { vfifo[(vo + 16 - fec) & 15] };
            if fec == 0 {
                next += 1;
            }
            out.extend_from_slice(&[a, b, c]);
            pushv!(a, true);
            pushv!(b, feb == 0);
            pushv!(c, fec == 0);
            pushe!(b, a);
            pushe!(c, b);
            pushe!(a, c);
        } else {
            if pos > safe_end {
                return Err(ierr());
            }
            let aux = *data.get(pos).ok_or_else(ierr)?;
            pos += 1;
            let fea = if ct == 0xFE { 0 } else { 15 };
            let feb = (aux >> 4) as usize;
            let fec = (aux & 15) as usize;
            if aux == 0 {
                next = 0;
            }
            let mut a = if fea == 0 {
                next += 1;
                next - 1
            } else {
                0
            };
            let mut b = if feb == 0 {
                next += 1;
                next - 1
            } else {
                vfifo[(vo + 16 - feb) & 15]
            };
            let mut c = if fec == 0 {
                next += 1;
                next - 1
            } else {
                vfifo[(vo + 16 - fec) & 15]
            };
            if fea == 15 {
                a = decode_index(data, last, &mut pos)?;
                last = a;
            }
            if feb == 15 {
                b = decode_index(data, last, &mut pos)?;
                last = b;
            }
            if fec == 15 {
                c = decode_index(data, last, &mut pos)?;
                last = c;
            }
            out.extend_from_slice(&[a, b, c]);
            pushv!(a, true);
            pushv!(b, feb == 0 || feb == 15);
            pushv!(c, fec == 0 || fec == 15);
            pushe!(b, a);
            pushe!(c, b);
            pushe!(a, c);
        }
    }
    if pos != safe_end {
        return Err("meshoptimizer index buffer is malformed".into());
    }
    Ok(out)
}
