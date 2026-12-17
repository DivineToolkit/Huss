//! League skeletons (.skl, formats/skl.js).

use crate::reader::{err, Reader, Result};
use huss_core::hash::elf;

#[derive(Debug, Clone)]
pub struct Joint {
    pub name: String,
    pub id: i16,
    pub parent: i16,
    pub hash: u32,
    /// Modern: local bind translation, rotation (xyzw), scale.
    pub t: [f32; 3],
    pub r: [f32; 4],
    pub s: [f32; 3],
    /// Legacy: model-space 3x4 row-major matrix.
    pub global: Option<[f32; 12]>,
}

#[derive(Debug, Clone, Default)]
pub struct Skl {
    pub joints: Vec<Joint>,
    pub influences: Vec<u16>,
    pub legacy: bool,
}

pub fn parse(data: &[u8]) -> Result<Skl> {
    let mut r = Reader::new(data);
    r.seek(4);
    if r.u32()? == 0x22fd_4fc3 {
        return modern(&mut r);
    }
    r.seek(0);
    if r.fixed_str(8)? == "r3d2sklt" {
        return legacy(&mut r);
    }
    err("Not a .skl file (unknown format)")
}

fn modern(r: &mut Reader) -> Result<Skl> {
    r.seek(8);
    r.u32()?; // version
    r.u16()?; // flags
    let joint_count = r.u16()? as usize;
    let influence_count = r.u32()? as usize;
    let joints_offset = r.i32()?;
    r.i32()?; // hash -> id table
    let influences_offset = r.i32()?;
    let mut joints = Vec::with_capacity(joint_count);
    r.seek(joints_offset.max(0) as usize);
    for _ in 0..joint_count {
        r.u16()?;
        let id = r.i16()?;
        let parent = r.i16()?;
        r.u16()?;
        let hash = r.u32()?;
        let _radius = r.f32()?;
        let t = r.floats::<3>()?;
        let s = r.floats::<3>()?;
        let q = r.floats::<4>()?;
        r.skip(12 + 12 + 16); // inverse bind (recomputed on our side)
        let name_pos = r.pos;
        let name_offset = r.i32()?;
        let next = r.pos;
        r.seek((name_pos as i64 + name_offset as i64).max(0) as usize);
        let name = r.cstr()?;
        r.seek(next);
        joints.push(Joint { hash: if hash != 0 { hash } else { elf(&name) }, name, id, parent, t, r: q, s, global: None });
    }
    joints.sort_by_key(|j| j.id);
    let mut influences = Vec::with_capacity(influence_count);
    if influences_offset > 0 {
        r.seek(influences_offset as usize);
        for _ in 0..influence_count {
            influences.push(r.u16()?);
        }
    } else {
        influences.resize(influence_count, 0);
    }
    Ok(Skl { joints, influences, legacy: false })
}

fn legacy(r: &mut Reader) -> Result<Skl> {
    let version = r.u32()?;
    r.u32()?; // skeleton id
    let count = r.u32()? as usize;
    let mut joints = Vec::with_capacity(count);
    for i in 0..count {
        let name = r.fixed_str(32)?;
        let parent = r.i32()? as i16;
        r.f32()?;
        let m = r.floats::<12>()?;
        joints.push(Joint { hash: elf(&name), name, id: i as i16, parent, t: [0.0; 3], r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3], global: Some(m) });
    }
    let influences = if version == 2 && r.left() >= 4 {
        let n = r.u32()? as usize;
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(r.u32()? as u16);
        }
        v
    } else {
        (0..count as u16).collect()
    };
    Ok(Skl { joints, influences, legacy: true })
}
