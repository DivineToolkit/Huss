//! Compact binary form of a [`Model`], sent from the backend to the renderer in one buffer.
//! Little-endian; arrays are a u32 count then raw element bytes.

use crate::anim::{Clip, Interp, Keys, MorphTrack, Track};
use crate::model::{Alpha, Bone, Constraint, ConstraintKind, ConstraintTarget, GameMaterial, GameShader, Image, Model, Morph, Part, Role};

const MAGIC: &[u8; 4] = b"HUSM";
const VERSION: u32 = 6;
/// Clips did not change with the model's game materials: their files stay at 3.
const CLIP_VERSION: u32 = 3;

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
    w.str(&m.game);
    w.u8(m.lit as u8);
    w.u8(m.toon as u8);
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
        w.i32(p.normal_tex.map_or(-1, |t| t as i32));
        w.i32(p.orm_tex.map_or(-1, |t| t as i32));
        w.u8(p.vertex_color as u8);
        w.f32(p.front);
        w.u8(p.flat as u8);
        w.u8(p.role as u8);
        match &p.game_material {
            None => w.u8(0),
            Some(g) => {
                w.u8(g.shader as u8);
                w.i32(g.light_tex.map_or(-1, |t| t as i32));
                w.i32(g.material_tex.map_or(-1, |t| t as i32));
                w.pod(&g.params);
            }
        }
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
        w.u8(i.linear as u8);
        w.pod(&i.rgba);
    }
    w.u32(m.constraints.len() as u32);
    for c in &m.constraints {
        w.u8(c.kind as u8);
        w.u32(c.bone as u32);
        w.u32(c.targets.len() as u32);
        for t in &c.targets {
            w.u32(t.bone as u32);
            w.f32(t.weight);
            for v in t.q.iter().chain(&t.v) {
                w.f32(*v);
            }
        }
    }
    w.u32(m.morphs.len() as u32);
    for x in &m.morphs {
        w.str(&x.name);
        w.u32(x.hash);
        w.pod(&x.vertices);
        w.pod(&x.deltas);
    }
    w.0
}

const CLIP_MAGIC: &[u8; 4] = b"HUSA";

/// Packs animation clips (sent separately from the model: `load_animations`).
pub fn pack_clips(clips: &[Clip]) -> Vec<u8> {
    let mut w = W(Vec::new());
    w.0.extend_from_slice(CLIP_MAGIC);
    w.u32(CLIP_VERSION);
    w.u32(clips.len() as u32);
    for c in clips {
        w.str(&c.name);
        w.str(&c.path);
        w.f32(c.duration);
        w.f32(c.fps);
        w.u8(c.interp as u8);
        w.u32(c.tracks.len() as u32);
        for t in &c.tracks {
            w.u32(t.bone_hash);
            w.pod(&t.t.times);
            w.pod(&t.t.values);
            w.pod(&t.r.times);
            w.pod(&t.r.values);
            w.pod(&t.s.times);
            w.pod(&t.s.values);
        }
        w.u32(c.morphs.len() as u32);
        for m in &c.morphs {
            w.u32(m.hash);
            w.pod(&m.keys.times);
            w.pod(&m.keys.values);
        }
    }
    w.0
}

pub fn unpack_clips(b: &[u8]) -> Result<Vec<Clip>, String> {
    let mut r = R { b, p: 0 };
    if r.take(4)? != CLIP_MAGIC {
        return Err("not Huss animation data".into());
    }
    let v = r.u32()?;
    if v != CLIP_VERSION {
        return Err(format!("animation data version {v}, expected {CLIP_VERSION}"));
    }
    let mut out = Vec::new();
    for _ in 0..r.u32()? {
        let (name, path, duration, fps) = (r.str()?, r.str()?, r.f32()?, r.f32()?);
        let interp = match r.u8()? {
            1 => Interp::LeagueCurve,
            2 => Interp::LeagueCurveParam,
            _ => Interp::Linear,
        };
        let mut tracks = Vec::new();
        for _ in 0..r.u32()? {
            let bone_hash = r.u32()?;
            let t = Keys { times: r.pod()?, values: r.pod()? };
            let rr = Keys { times: r.pod()?, values: r.pod()? };
            let s = Keys { times: r.pod()?, values: r.pod()? };
            tracks.push(Track { bone_hash, t, r: rr, s });
        }
        let mut morphs = Vec::new();
        for _ in 0..r.u32()? {
            let hash = r.u32()?;
            morphs.push(MorphTrack { hash, keys: Keys { times: r.pod()?, values: r.pod()? } });
        }
        out.push(Clip { name, path, duration, fps, interp, tracks, morphs });
    }
    Ok(out)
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
        game: r.str()?,
        lit: r.u8()? != 0,
        toon: r.u8()? != 0,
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
            normal_tex: u32::try_from(r.i32()?).ok(),
            orm_tex: u32::try_from(r.i32()?).ok(),
            vertex_color: r.u8()? != 0,
            front: r.f32()?,
            flat: r.u8()? != 0,
            role: match r.u8()? {
                1 => Role::EyeWhite,
                2 => Role::Eye,
                3 => Role::Multiply,
                4 => Role::Highlight,
                5 => Role::SeeThrough,
                6 => Role::EyeShadow,
                7 => Role::EyeLayer,
                _ => Role::Normal,
            },
            game_material: match r.u8()? {
                0 => None,
                k => Some(Box::new(GameMaterial {
                    shader: if k == 2 { GameShader::Face } else { GameShader::Standard },
                    light_tex: u32::try_from(r.i32()?).ok(),
                    material_tex: u32::try_from(r.i32()?).ok(),
                    params: r.pod()?,
                })),
            },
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
        let (width, height, has_alpha, linear) = (r.u32()?, r.u32()?, r.u8()? != 0, r.u8()? != 0);
        m.images.push(Image { width, height, has_alpha, linear, rgba: r.pod()? });
    }
    for _ in 0..r.u32()? {
        let kind = if r.u8()? == 1 { ConstraintKind::Point } else { ConstraintKind::Orient };
        let bone = r.u32()? as u16;
        let mut targets = Vec::new();
        for _ in 0..r.u32()? {
            let (tb, weight) = (r.u32()? as u16, r.f32()?);
            let mut f = [0f32; 7];
            for v in &mut f {
                *v = r.f32()?;
            }
            targets.push(ConstraintTarget { bone: tb, weight, q: [f[0], f[1], f[2], f[3]], v: [f[4], f[5], f[6]] });
        }
        m.constraints.push(Constraint { kind, bone, targets });
    }
    for _ in 0..r.u32()? {
        let (name, hash) = (r.str()?, r.u32()?);
        m.morphs.push(Morph { name, hash, vertices: r.pod()?, deltas: r.pod()? });
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_material_round_trip() {
        let params: Vec<[f32; 4]> = (0..crate::model::GAME_PARAMS).map(|i| [i as f32, 0.5, -1.0, 2.0]).collect();
        let m = Model {
            positions: vec![[0.0; 3]; 3],
            normals: vec![[0.0, 1.0, 0.0]; 3],
            uvs: vec![[0.0; 2]; 3],
            indices: vec![0, 1, 2],
            parts: vec![
                Part { name: "Face".into(), index_count: 3, game_material: Some(Box::new(GameMaterial { shader: GameShader::Face, light_tex: Some(2), material_tex: None, params: params.clone() })), ..Default::default() },
                Part { name: "Plain".into(), index_count: 3, ..Default::default() },
            ],
            ..Default::default()
        };
        let back = unpack(&pack(&m)).unwrap();
        let g = back.parts[0].game_material.as_deref().unwrap();
        assert_eq!((g.shader, g.light_tex, g.material_tex), (GameShader::Face, Some(2), None));
        assert_eq!(g.params, params);
        assert!(back.parts[1].game_material.is_none());
    }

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
            images: vec![Image { width: 1, height: 1, has_alpha: false, linear: false, rgba: vec![1, 2, 3, 4] }],
            morphs: vec![Morph { name: "Fac_Eye_Close".into(), hash: 929843489, vertices: vec![1, 2], deltas: vec![[0.0, -1.0, 0.0]; 2] }],
            ..Default::default()
        };
        let mut m = m;
        m.parts[0].role = Role::EyeShadow;
        let back = unpack(&pack(&m)).unwrap();
        assert_eq!(back.parts[0].role, Role::EyeShadow);
        assert_eq!(back.morphs[0].name, "Fac_Eye_Close");
        assert_eq!(back.morphs[0].vertices, vec![1, 2]);
        assert_eq!(back.morphs[0].deltas[1], [0.0, -1.0, 0.0]);
        assert_eq!(back.name, "Ezreal");
        assert_eq!(back.indices, m.indices);
        assert_eq!(back.parts[0].texture, Some(0));
        assert_eq!(back.parts[0].alpha, Alpha::Cutout);
        assert_eq!(back.bones[0].r, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(back.images[0].rgba, vec![1, 2, 3, 4]);
    }

    #[test]
    fn clips_round_trip() {
        let c = Clip {
            name: "Idle1".into(),
            duration: 1.0,
            fps: 30.0,
            interp: Interp::LeagueCurve,
            tracks: vec![Track { bone_hash: 9, r: Keys { times: vec![0.0, 1.0], values: vec![[0.0, 0.0, 0.0, 1.0]; 2] }, ..Default::default() }],
            morphs: vec![MorphTrack { hash: 929843489, keys: Keys { times: vec![0.0, 1.0], values: vec![0.0, 1.0] } }],
            ..Default::default()
        };
        let back = unpack_clips(&pack_clips(&[c])).unwrap();
        assert_eq!(back[0].sample_morph(0, 0.25), 0.25);
        assert_eq!(back[0].interp, Interp::LeagueCurve);
        assert_eq!(back[0].tracks[0].r.times, vec![0.0, 1.0]);
        assert_eq!(back[0].sample(0, 0.5).r, Some([0.0, 0.0, 0.0, 1.0]));
    }
}
