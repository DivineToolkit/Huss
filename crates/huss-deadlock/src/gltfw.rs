//! A small glTF binary (.glb) writer: one buffer, tightly packed views, JSON built by the caller.

use serde_json::{json, Value};

#[derive(Default)]
pub struct Writer {
    pub bin: Vec<u8>,
    pub views: Vec<Value>,
    pub accessors: Vec<Value>,
}

impl Writer {
    fn view(&mut self, bytes: &[u8], target: Option<u32>, stride: Option<usize>) -> usize {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
        let mut v = json!({ "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len() });
        if let Some(t) = target {
            v["target"] = json!(t);
        }
        if let Some(s) = stride {
            v["byteStride"] = json!(s);
        }
        self.bin.extend_from_slice(bytes);
        self.views.push(v);
        self.views.len() - 1
    }

    fn accessor(&mut self, a: Value) -> usize {
        self.accessors.push(a);
        self.accessors.len() - 1
    }

    pub fn floats<const N: usize>(&mut self, data: &[[f32; N]], minmax: bool) -> usize {
        let mut bytes = Vec::with_capacity(data.len() * N * 4);
        for v in data {
            for &c in v {
                let c = if c.is_finite() { c } else { 0.0 };
                bytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        let view = self.view(&bytes, Some(34962), None);
        let ty = match N {
            1 => "SCALAR",
            2 => "VEC2",
            3 => "VEC3",
            _ => "VEC4",
        };
        let mut a = json!({ "bufferView": view, "componentType": 5126, "count": data.len(), "type": ty });
        if minmax && !data.is_empty() {
            let mut lo = [f32::MAX; N];
            let mut hi = [f32::MIN; N];
            for v in data {
                for k in 0..N {
                    lo[k] = lo[k].min(v[k]);
                    hi[k] = hi[k].max(v[k]);
                }
            }
            a["min"] = json!(lo.to_vec());
            a["max"] = json!(hi.to_vec());
        }
        self.accessor(a)
    }

    /// Animation data (no buffer target).
    pub fn anim_floats(&mut self, data: &[f32], comps: usize, minmax: bool) -> usize {
        let bytes: Vec<u8> = data.iter().flat_map(|c| c.to_le_bytes()).collect();
        let view = self.view(&bytes, None, None);
        let ty = match comps {
            1 => "SCALAR",
            3 => "VEC3",
            _ => "VEC4",
        };
        let mut a = json!({ "bufferView": view, "componentType": 5126, "count": data.len() / comps, "type": ty });
        if minmax && comps == 1 && !data.is_empty() {
            let lo = data.iter().cloned().fold(f32::MAX, f32::min);
            let hi = data.iter().cloned().fold(f32::MIN, f32::max);
            a["min"] = json!([lo]);
            a["max"] = json!([hi]);
        }
        self.accessor(a)
    }

    /// VEC4 of normalized unsigned bytes.
    pub fn unorm8(&mut self, data: &[[f32; 4]]) -> usize {
        let bytes: Vec<u8> = data.iter().flat_map(|v| v.map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8)).collect();
        let view = self.view(&bytes, Some(34962), Some(4));
        self.accessor(json!({ "bufferView": view, "componentType": 5121, "normalized": true, "count": data.len(), "type": "VEC4" }))
    }

    /// VEC4 joints, bytes when they fit.
    pub fn joints(&mut self, data: &[[u16; 4]]) -> usize {
        let max = data.iter().flat_map(|v| v.iter()).copied().max().unwrap_or(0);
        if max <= 255 {
            let bytes: Vec<u8> = data.iter().flat_map(|v| v.map(|c| c as u8)).collect();
            let view = self.view(&bytes, Some(34962), Some(4));
            self.accessor(json!({ "bufferView": view, "componentType": 5121, "count": data.len(), "type": "VEC4" }))
        } else {
            let bytes: Vec<u8> = data.iter().flat_map(|v| v.iter().flat_map(|c| c.to_le_bytes())).collect();
            let view = self.view(&bytes, Some(34962), Some(8));
            self.accessor(json!({ "bufferView": view, "componentType": 5123, "count": data.len(), "type": "VEC4" }))
        }
    }

    pub fn indices(&mut self, data: &[u32]) -> usize {
        let max = data.iter().copied().max().unwrap_or(0);
        let (bytes, ct): (Vec<u8>, u32) = if max > 65534 {
            (data.iter().flat_map(|i| i.to_le_bytes()).collect(), 5125)
        } else {
            (data.iter().flat_map(|&i| (i as u16).to_le_bytes()).collect(), 5123)
        };
        let view = self.view(&bytes, Some(34963), None);
        self.accessor(json!({ "bufferView": view, "componentType": ct, "count": data.len(), "type": "SCALAR" }))
    }

    /// The finished .glb with `json` (its buffers, bufferViews and accessors are filled in here).
    pub fn finish(mut self, mut json: Value) -> Vec<u8> {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
        json["buffers"] = json!([{ "byteLength": self.bin.len() }]);
        json["bufferViews"] = Value::Array(std::mem::take(&mut self.views));
        json["accessors"] = Value::Array(std::mem::take(&mut self.accessors));
        let mut text = serde_json::to_vec(&json).unwrap();
        while text.len() % 4 != 0 {
            text.push(b' ');
        }
        let total = 12 + 8 + text.len() + 8 + self.bin.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(text.len() as u32).to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&text);
        out.extend_from_slice(&(self.bin.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&self.bin);
        out
    }
}
