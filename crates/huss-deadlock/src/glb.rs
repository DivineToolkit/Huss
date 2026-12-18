//! Binary glTF (.glb) as Source 2 Viewer writes it: the JSON chunk and accessors.

use serde_json::Value;

pub struct Glb {
    pub json: Value,
    pub bin: Vec<u8>,
}

fn comps(t: &str) -> usize {
    match t {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        "MAT3" => 9,
        "MAT2" => 4,
        _ => 1,
    }
}

fn comp_size(ct: u64) -> usize {
    match ct {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        _ => 4,
    }
}

fn norm(ct: u64) -> Option<f64> {
    match ct {
        5120 => Some(127.0),
        5121 => Some(255.0),
        5122 => Some(32767.0),
        5123 => Some(65535.0),
        _ => None,
    }
}

pub fn parse(buf: &[u8]) -> Result<Glb, String> {
    if buf.len() < 12 || u32::from_le_bytes(buf[0..4].try_into().unwrap()) != 0x4654_6c67 {
        return Err("Not a .glb file".into());
    }
    let mut o = 12usize;
    let (mut json, mut bin) = (None, Vec::new());
    while o + 8 <= buf.len() {
        let len = u32::from_le_bytes(buf[o..o + 4].try_into().unwrap()) as usize;
        let ty = u32::from_le_bytes(buf[o + 4..o + 8].try_into().unwrap());
        let body = buf.get(o + 8..o + 8 + len).ok_or("The .glb is cut short")?;
        if ty == 0x4e4f_534a {
            json = Some(serde_json::from_slice::<Value>(body).map_err(|e| format!("The .glb's JSON is damaged: {e}"))?);
        } else if ty == 0x004e_4942 {
            bin = body.to_vec();
        }
        o += 8 + len;
    }
    Ok(Glb { json: json.ok_or("The .glb has no JSON")?, bin })
}

/// Only the JSON chunk of a .glb file (maps read their materials from it without loading the geometry).
pub fn json_of_file(path: &std::path::Path) -> Result<Value, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut head = [0u8; 20];
    f.read_exact(&mut head).map_err(|e| e.to_string())?;
    let len = u32::from_le_bytes(head[12..16].try_into().unwrap()) as usize;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    serde_json::from_slice(&buf).map_err(|e| e.to_string())
}

impl Glb {
    /// The accessor's element count and component count.
    pub fn shape(&self, index: usize) -> (usize, usize) {
        let a = &self.json["accessors"][index];
        (a["count"].as_u64().unwrap_or(0) as usize, comps(a["type"].as_str().unwrap_or("SCALAR")))
    }

    fn walk(&self, index: usize, mut f: impl FnMut(usize, f64)) -> Result<(), String> {
        let a = &self.json["accessors"][index];
        let ct = a["componentType"].as_u64().ok_or("accessor without a component type")?;
        let (count, n) = self.shape(index);
        if count == 0 {
            return Ok(());
        }
        let view = &self.json["bufferViews"][a["bufferView"].as_u64().ok_or("sparse accessors are not read")? as usize];
        let size = comp_size(ct);
        let stride = view["byteStride"].as_u64().map(|s| s as usize).filter(|&s| s > 0).unwrap_or(n * size);
        let start = view["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let normalized = a["normalized"].as_bool().unwrap_or(false);
        let scale = if normalized { norm(ct).map(|n| 1.0 / n).unwrap_or(1.0) } else { 1.0 };
        let b = &self.bin;
        let last = start + (count - 1) * stride + n * size;
        if last > b.len() {
            return Err("an accessor reaches past the .glb's data".into());
        }
        for i in 0..count {
            let base = start + i * stride;
            for c in 0..n {
                let o = base + c * size;
                let v = match ct {
                    5120 => b[o] as i8 as f64,
                    5121 => b[o] as f64,
                    5122 => i16::from_le_bytes([b[o], b[o + 1]]) as f64,
                    5123 => u16::from_le_bytes([b[o], b[o + 1]]) as f64,
                    5125 => u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as f64,
                    _ => f32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as f64,
                };
                f(i * n + c, v * scale);
            }
        }
        Ok(())
    }

    /// An accessor as floats (normalised integers to 0..1), like glbhero.js read(i, true).
    pub fn floats(&self, index: usize) -> Result<Vec<f32>, String> {
        let (count, n) = self.shape(index);
        let mut out = vec![0f32; count * n];
        self.walk(index, |i, v| out[i] = v as f32)?;
        Ok(out)
    }

    /// An accessor as integers (indices, joints).
    pub fn ints(&self, index: usize) -> Result<Vec<u32>, String> {
        let (count, n) = self.shape(index);
        let mut out = vec![0u32; count * n];
        self.walk(index, |i, v| out[i] = v as u32)?;
        Ok(out)
    }
}
