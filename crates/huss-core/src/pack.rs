//! Compact binary form of a [`Model`], sent from the backend to the renderer in one buffer.
//! Little-endian; arrays are a u32 count then raw element bytes.

use crate::model::{Alpha, Bone, Image, Model, Part};

const MAGIC: &[u8; 4] = b"HUSM";
const VERSION: u32 = 1;

struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
    }
    fn pod<T: bytemuck::Pod>(&mut self, v: &[T]) {
        self.u32(v.len() as u32);
        self.0.extend_from_slice(bytemuck::cast_slice(v));
    }
}

pub fn pack(m: &Model) -> Vec<u8> {
    let pixels: usize = m.images.iter().map(|i| i.rgba.len()).sum();
    let mut w = W(Vec::with_capacity(pixels + m.positions.len() * 64 + 4096));
    w.0.extend_from_slice(MAGIC);
    w.u32(VERSION);
    w.str(&m.name);
    w.pod(&m.positions);
    w.pod(&m.normals);
    w.pod(&m.uvs);
    w.pod(&m.colors);
    w.pod(&m.joints);
    w.pod(&m.weights);
    w.pod(&m.indices);
    w.u32(m.parts.len() as u32);
    for p in &m.parts {
        w.str(&p.name);
        w.u32(p.start_index);
        w.u32(p.index_count);
        w.u32(p.start_vertex);
        w.u32(p.vertex_count);
        w.i32(p.texture.map_or(-1, |t| t as i32));
        w.u8(p.visible as u8);
        w.u8(p.is_effect as u8);
        w.u8(p.alpha as u8);
        w.u8(p.double_sided as u8);
        w.f32(p.cutoff);
    }
    w.u32(m.bones.len() as u32);
    for b in &m.bones {
        w.str(&b.name);
        w.u32(b.hash);
        w.i32(b.parent);
        for v in b.t.iter().chain(&b.r).chain(&b.s) {
            w.f32(*v);
        }
    }
    w.u32(m.images.len() as u32);
    for i in &m.images {
        w.u32(i.width);
        w.u32(i.height);
        w.u8(i.has_alpha as u8);
        w.pod(&i.rgba);
    }
    w.0
}

struct R<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self.b.get(self.p..self.p + n).ok_or("model data is cut short")?;
        self.p += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn str(&mut self) -> Result<String, String> {
        let n = self.u32()? as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    fn pod<T: bytemuck::Pod>(&mut self) -> Result<Vec<T>, String> {
        let n = self.u32()? as usize;
        let bytes = self.take(n * std::mem::size_of::<T>())?;
        Ok(bytemuck::pod_collect_to_vec(bytes))
    }
}

pub fn unpack(b: &[u8]) -> Result<Model, String> {
    let mut r = R { b, p: 0 };
    if r.take(4)? != MAGIC {
        return Err("not Huss model data".into());
    }
    let v = r.u32()?;
    if v != VERSION {
        return Err(format!("model data version {v}, expected {VERSION}"));
    }
    let mut m = Model {
        name: r.str()?,
        positions: r.pod()?,
        normals: r.pod()?,
        uvs: r.pod()?,
        colors: r.pod()?,
        joints: r.pod()?,
        weights: r.pod()?,
        indices: r.pod()?,
        ..Default::default()
    };
    for _ in 0..r.u32()? {
        let name = r.str()?;
        let (start_index, index_count, start_vertex, vertex_count) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
        let tex = r.i32()?;
        let (visible, is_effect, alpha, double_sided) = (r.u8()? != 0, r.u8()? != 0, r.u8()?, r.u8()? != 0);
        m.parts.push(Part {
            name,
            start_index,
            index_count,
            start_vertex,
            vertex_count,
            texture: (tex >= 0).then_some(tex as u32),
            visible,
            is_effect,
            alpha: match alpha {
                1 => Alpha::Cutout,
                2 => Alpha::Blend,
                _ => Alpha::Opaque,
            },
            double_sided,
            cutoff: r.f32()?,
        });
    }
    for _ in 0..r.u32()? {
        let name = r.str()?;
        let (hash, parent) = (r.u32()?, r.i32()?);
        let mut f = [0f32; 10];
        for v in &mut f {
            *v = r.f32()?;
        }
        m.bones.push(Bone { name, hash, parent, t: [f[0], f[1], f[2]], r: [f[3], f[4], f[5], f[6]], s: [f[7], f[8], f[9]] });
    }
    for _ in 0..r.u32()? {
        let (width, height, has_alpha) = (r.u32()?, r.u32()?, r.u8()? != 0);
        m.images.push(Image { width, height, has_alpha, rgba: r.pod()? });
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let m = Model {
            name: "Ezreal".into(),
            positions: vec![[1.0, 2.0, 3.0]; 3],
            normals: vec![[0.0, 1.0, 0.0]; 3],
            uvs: vec![[0.5, 0.5]; 3],
            joints: vec![[0, 1, 0, 0]; 3],
            weights: vec![[1.0, 0.0, 0.0, 0.0]; 3],
            indices: vec![0, 1, 2],
            parts: vec![Part { name: "Body".into(), index_count: 3, vertex_count: 3, texture: Some(0), visible: true, alpha: Alpha::Cutout, cutoff: 0.3, ..Default::default() }],
            bones: vec![Bone { name: "Root".into(), hash: 7, parent: -1, r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3], ..Default::default() }],
            images: vec![Image { width: 1, height: 1, has_alpha: false, rgba: vec![1, 2, 3, 4] }],
            ..Default::default()
        };
        let back = unpack(&pack(&m)).unwrap();
        assert_eq!(back.name, "Ezreal");
        assert_eq!(back.indices, m.indices);
        assert_eq!(back.parts[0].texture, Some(0));
        assert_eq!(back.parts[0].alpha, Alpha::Cutout);
        assert_eq!(back.bones[0].r, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(back.images[0].rgba, vec![1, 2, 3, 4]);
    }
}
