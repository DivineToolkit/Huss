//! A pose for the replay's skin pass: the bone palette each renderer's skinning shader reads from vs-t0 and the
//! blendshape weights of the face pass, from Huss's own game rig and clips (research S3-poses, S4 gaps 2 and 5).
//!
//! Palette (Unity's skinning matrices, 3 float4 rows a bone, in the mesh copy's own bone order):
//! `palette[slot] = R^-1 * W_pose(bone(slot)) * BindPose[slot]`, with `bone(slot)` the copy's `m_BoneNameHashes[slot]`,
//! `W_pose` the bone's Unity-space world matrix in the pose and `R` the renderer world most slots agree on in the bind
//! pose (`W_bind * BindPose`, voted), so every body slot is exactly identity in the bind pose and parts drawn at
//! another scale land in the same space. Huss holds the rig mirrored in X and scaled by ZZZ_SCALE: Unity's frame is
//! `S K^-1 W K S`.
//!
//! The default is the bind pose: identity palettes and no blendshape dispatches (as the game when nothing drives a
//! shape). A capture of a posed replay holds posed vertices; Huss poses captured models itself, so the loader replays
//! the bind pose unless asked otherwise (`HUSS_REPLAY_POSE`, for checks).

use super::table::{Comp, ShapeChannel, Table};
use huss_core::anim::Clip;
use std::collections::HashMap;
use std::path::Path;

type M = [f64; 16]; // column-major

fn ident() -> M {
    let mut m = [0.0; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 1.0;
    m
}

fn mul(a: &M, b: &M) -> M {
    let mut o = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            o[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    o
}

/// The inverse of an affine matrix.
fn inv_affine(m: &M) -> M {
    let a = |r: usize, c: usize| m[c * 4 + r];
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0)) + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    if det.abs() < 1e-12 {
        return ident();
    }
    let mut i = ident();
    let set = |i: &mut M, r: usize, c: usize, v: f64| i[c * 4 + r] = v;
    set(&mut i, 0, 0, (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) / det);
    set(&mut i, 0, 1, (a(0, 2) * a(2, 1) - a(0, 1) * a(2, 2)) / det);
    set(&mut i, 0, 2, (a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1)) / det);
    set(&mut i, 1, 0, (a(1, 2) * a(2, 0) - a(1, 0) * a(2, 2)) / det);
    set(&mut i, 1, 1, (a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0)) / det);
    set(&mut i, 1, 2, (a(0, 2) * a(1, 0) - a(0, 0) * a(1, 2)) / det);
    set(&mut i, 2, 0, (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0)) / det);
    set(&mut i, 2, 1, (a(0, 1) * a(2, 0) - a(0, 0) * a(2, 1)) / det);
    set(&mut i, 2, 2, (a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0)) / det);
    for r in 0..3 {
        let t: f64 = (0..3).map(|k| i[k * 4 + r] * m[12 + k]).sum();
        i[12 + r] = -t;
    }
    i
}

fn trs(t: [f32; 3], q: [f32; 4], s: [f32; 3]) -> M {
    let [x, y, z, w] = q.map(f64::from);
    let r = [
        1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w),
        2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w),
        2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y),
    ];
    let mut m = ident();
    for c in 0..3 {
        for rr in 0..3 {
            m[c * 4 + rr] = r[c * 3 + rr] * s[c] as f64;
        }
    }
    m[12] = t[0] as f64;
    m[13] = t[1] as f64;
    m[14] = t[2] as f64;
    m
}

/// Huss space -> Unity space (mirror X, undo ZZZ_SCALE).
fn to_unity(m: &M) -> M {
    let k = crate::mesh::ZZZ_SCALE as f64;
    let mir = [-1.0, 1.0, 1.0];
    let mut o = ident();
    for r in 0..3 {
        for c in 0..3 {
            o[c * 4 + r] = m[c * 4 + r] * mir[r] * mir[c];
        }
        o[12 + r] = m[12 + r] * mir[r] / k;
    }
    o
}

/// A 3x4 row-major matrix (a bind pose as the table keeps it) as a 4x4.
fn from_rows(r: &[f32; 12]) -> M {
    let mut m = ident();
    for row in 0..3 {
        for col in 0..4 {
            m[col * 4 + row] = r[row * 4 + col] as f64;
        }
    }
    m
}

#[derive(Debug, Clone, Default)]
pub struct Pose {
    pub name: String,
    /// Unity path hash -> world matrix (Unity space), in the pose and in the bind pose. Empty: the bind pose.
    posed: HashMap<u32, M>,
    bind: HashMap<u32, M>,
    /// Blendshape channel name hash -> weight (0..100).
    pub shapes: HashMap<u32, f32>,
}

impl Pose {
    /// The bind pose: identity palettes, no blendshapes.
    pub fn bind() -> Pose {
        Pose { name: "bind".into(), ..Default::default() }
    }

    pub fn is_bind(&self) -> bool {
        self.posed.is_empty() && self.shapes.values().all(|w| *w == 0.0)
    }

    /// The pose `label` (a Huss pose label such as "Idle" or "Agent details", or a clip name) at `time` seconds of
    /// `agent`'s game rig (extracted by Huss).
    pub fn from_rig(rig_dir: &Path, label: &str, time: f32) -> Result<Pose, String> {
        let rig = crate::gamerig::load_dir(rig_dir)?;
        let (all, _) = crate::gamerig::load_clips(rig_dir, &rig);
        let set = crate::gamerig::main_set(all.clone());
        let l = label.to_lowercase();
        let clip: Clip = set
            .iter()
            .find(|c| c.name.to_lowercase() == l)
            .or_else(|| all.iter().find(|c| c.name.to_lowercase() == l || crate::gamerig::clip_label(&c.name).to_lowercase() == l))
            .cloned()
            .ok_or_else(|| format!("no pose {label} in {}", rig_dir.display()))?;
        let t = time.clamp(0.0, clip.duration.max(0.0));
        let world = |posed: bool| -> Vec<M> {
            let mut w: Vec<M> = Vec::with_capacity(rig.bones.len());
            for b in &rig.bones {
                let s = if posed { clip.track_of(b.hash).map(|k| clip.sample(k, t)).unwrap_or_default() } else { Default::default() };
                let local = trs(s.t.unwrap_or(b.t), s.r.unwrap_or(b.r), s.s.unwrap_or(b.s));
                let m = match usize::try_from(b.parent).ok().and_then(|p| w.get(p)) {
                    Some(pw) => mul(pw, &local),
                    None => local,
                };
                w.push(m);
            }
            w
        };
        let (wb, wp) = (world(false), world(true));
        let mut posed = HashMap::new();
        let mut bind = HashMap::new();
        for (h, &i) in &rig.paths {
            posed.insert(*h, to_unity(&wp[i]));
            bind.insert(*h, to_unity(&wb[i]));
        }
        let shapes = clip.morphs.iter().enumerate().map(|(i, m)| (m.hash, clip.sample_morph(i, t) * 100.0)).collect();
        Ok(Pose { name: clip.name.clone(), posed, bind, shapes })
    }
}

/// A comp's bones from its table file: (path hash, bind pose).
pub fn comp_bones(dir: &Path, comp: &Comp) -> Vec<(u32, [f32; 12])> {
    let b = std::fs::read(Table::bin(dir, &comp.name, "bones")).unwrap_or_default();
    b.chunks_exact(52)
        .map(|c| {
            let mut m = [0f32; 12];
            for (k, x) in m.iter_mut().enumerate() {
                *x = f32::from_le_bytes(c[4 + 4 * k..8 + 4 * k].try_into().unwrap());
            }
            (u32::from_le_bytes(c[..4].try_into().unwrap()), m)
        })
        .collect()
}

/// The renderer world most slots of these comps agree on in the bind pose.
pub fn common_world(pose: &Pose, comps: &[Vec<(u32, [f32; 12])>]) -> M {
    let mut votes: Vec<(Vec<i64>, u32, M)> = Vec::new();
    for bones in comps {
        for (h, b) in bones {
            let Some(w) = pose.bind.get(h) else { continue };
            let m = mul(w, &from_rows(b));
            let key: Vec<i64> = (0..12).map(|i| (m[(i % 4) * 4 + i / 4] * 100.0).round() as i64).collect();
            match votes.iter_mut().find(|v| v.0 == key) {
                Some(v) => v.1 += 1,
                None => votes.push((key, 1, m)),
            }
        }
    }
    votes.into_iter().max_by_key(|v| v.1).map(|v| v.2).unwrap_or_else(ident)
}

/// A comp's palette in `pose` (bones x 3 float4 rows), `r` the common renderer world. A bone the rig lacks stays
/// identity. The bind pose (or no rig bones at all): identity rows.
pub fn palette(pose: &Pose, bones: &[(u32, [f32; 12])], r: &M) -> Vec<u8> {
    let ri = inv_affine(r);
    let mut out = Vec::with_capacity(bones.len().max(1) * 48);
    let n = bones.len().max(1);
    for i in 0..n {
        let m = match bones.get(i).and_then(|(h, b)| pose.posed.get(h).map(|w| mul(&mul(&ri, w), &from_rows(b)))) {
            Some(m) => m,
            None => ident(),
        };
        for row in 0..3 {
            for col in 0..4 {
                out.extend_from_slice(&(m[col * 4 + row] as f32).to_le_bytes());
            }
        }
    }
    out
}

/// The blendshape dispatches for a comp at these channel weights (0..100): (first delta, delta count, weight), one
/// per non-zero shape frame, as Unity's pass issues them. A channel with several frames blends the two around its
/// weight by their full weights.
pub fn dispatches(frames: &[[u32; 2]], channels: &[ShapeChannel], full: &[f32], weights: &HashMap<u32, f32>) -> Vec<(u32, u32, f32)> {
    let mut out = Vec::new();
    for ch in channels {
        let w = weights.get(&ch.hash).copied().unwrap_or(0.0);
        if w == 0.0 || ch.frames == 0 {
            continue;
        }
        let f0 = ch.frame as usize;
        let n = ch.frames as usize;
        let fw = |k: usize| full.get(f0 + k).copied().unwrap_or(100.0).max(1e-6);
        let mut push = |k: usize, weight: f32| {
            if let Some(f) = frames.get(f0 + k)
                && weight != 0.0
                && f[1] > 0
            {
                out.push((f[0], f[1], weight));
            }
        };
        if n == 1 || w <= fw(0) {
            push(0, w / fw(0));
            continue;
        }
        let k = (1..n).find(|&k| w <= fw(k)).unwrap_or(n - 1);
        let (a, b) = (fw(k - 1), fw(k));
        let t = ((w - a) / (b - a).max(1e-6)).clamp(0.0, if k == n - 1 { f32::MAX } else { 1.0 });
        push(k - 1, 1.0 - t);
        push(k, t);
    }
    out
}

/// DXGI format of a vertex channel as stored (Unity format name, components).
fn dxgi_of_channel(fmt: &str, dim: u32) -> Option<u32> {
    let i = match dim {
        1 => 0,
        2 => 1,
        3 => 2,
        4 => 3,
        _ => return None,
    };
    let t: [u32; 4] = match fmt {
        "f32" => [41, 16, 6, 2],
        "f16" => [54, 34, 0, 10],
        "unorm8" => [61, 49, 0, 28],
        "unorm16" => [56, 35, 0, 11],
        "uint32" => [42, 17, 7, 3],
        "uint16" => [57, 36, 0, 12],
        "uint8" => [62, 50, 0, 30],
        "sint32" => [43, 18, 8, 4],
        "sint16" => [59, 38, 0, 14],
        "sint8" => [64, 52, 0, 32],
        _ => return None,
    };
    Some(t[i]).filter(|f| *f != 0)
}

/// The pose the loader replays: the bind pose, unless `HUSS_REPLAY_POSE` (`<pose label>[@seconds]`) names one of the
/// agent's rig (a check of the posed skin pass).
pub fn chosen(agent: &str) -> Pose {
    let Ok(v) = std::env::var("HUSS_REPLAY_POSE") else { return Pose::bind() };
    if v.is_empty() || v.eq_ignore_ascii_case("bind") {
        return Pose::bind();
    }
    let (label, time) = v.rsplit_once('@').map_or((v.as_str(), 0.0), |(l, t)| (l, t.parse().unwrap_or(0.0)));
    // an outfit: its own rig, else its base agent's
    let base = crate::extract::entry(agent).and_then(|e| e.base.clone());
    let rig = crate::gamerig::find(agent).or_else(|| base.and_then(|b| crate::extract::entries().find(|(_, e)| e.avatar == b && e.base.is_none()).and_then(|(a, _)| crate::gamerig::find(a))));
    match rig.ok_or_else(|| format!("no rig of {agent} extracted")).and_then(|d| Pose::from_rig(&d, label, time)) {
        Ok(p) => p,
        Err(e) => {
            super::note(&format!("{agent}: pose {v} not used: {e}"));
            Pose::bind()
        }
    }
}

/// What the helper's skin pass needs per scene comp (`comps`: table comp indices, in scene order), in `pose`: the
/// game's skinning VS for its blend layout, its bone count and blend channels, its palette (a file; none: identity),
/// and for a renderer that drives blendshapes the blendshape pass (the compute shader, the deltas and the
/// dispatches). Palettes are written next to the scenes. Without Unity's shaders from the game: nothing (the helper
/// skins with its own, in the bind pose).
pub fn scene_skin(table: &Table, dir: &Path, comps: &[usize], pose: &Pose) -> Vec<serde_json::Value> {
    let have = super::builtin::ensure();
    let skins_ok = ![super::builtin::SKIN4, super::builtin::SKIN2, super::builtin::SKIN1].iter().any(|h| have.contains(h));
    let cs_ok = !have.contains(&super::builtin::BLENDSHAPE);
    let bones: Vec<Vec<(u32, [f32; 12])>> = if pose.is_bind() { Vec::new() } else { comps.iter().map(|&i| comp_bones(dir, &table.comps[i])).collect() };
    let r = if pose.posed.is_empty() { ident() } else { common_world(pose, &bones) };
    let pal_dir = super::table::replay_dir().join("palettes");
    comps
        .iter()
        .enumerate()
        .map(|(n, &i)| {
            let c = &table.comps[i];
            let mut v = serde_json::json!({});
            if skins_ok {
                let ch = |name: &str| c.blend_layout.iter().find(|l| l.0 == name);
                let weights = ch("BLENDWEIGHT").and_then(|l| Some((l.1, dxgi_of_channel(&l.2, l.3)?, l.3)));
                let indices = ch("BLENDINDICES").and_then(|l| Some((l.1, dxgi_of_channel(&l.2, l.3)?, l.3)));
                // a weight count the game's shaders do not take, or indices missing while weights are there: the
                // helper's own skinning
                let wdim = weights.map_or(0, |w| w.2);
                if (wdim == 0 || wdim == 2 || wdim == 4) && (indices.is_some() || weights.is_none()) {
                    let vs = super::builtin::skin_vs(wdim);
                    // no blend stream at all: the zero blend buffer read as one index (bone 0)
                    let idx = indices.map_or((0, 42), |x| (x.0, x.1));
                    v["skin"] = serde_json::json!({ "vs": super::builtin::file(vs), "bones": c.bones.max(1),
                        "weights": weights.map(|w| (w.0, w.1)), "indices": idx });
                    if !pose.posed.is_empty() {
                        let p = palette(pose, &bones[n], &r);
                        let name = format!("{:016x}.bin", super::gamefiles::fnv1_64(&p));
                        let path = pal_dir.join(name);
                        if !path.is_file() {
                            let _ = std::fs::create_dir_all(&pal_dir);
                            let _ = std::fs::write(&path, &p);
                        }
                        v["skin"]["palette"] = serde_json::json!(path);
                    }
                }
            }
            if cs_ok && c.dynamic && !c.shape_frames.is_empty() {
                let d = dispatches(&c.shape_frames, &c.shape_channels, &c.shape_full, &pose.shapes);
                let deltas = Table::bin(dir, &c.name, "shapes");
                if deltas.is_file() {
                    v["shapes"] = serde_json::json!({ "cs": super::builtin::file(super::builtin::BLENDSHAPE), "deltas": deltas, "dispatch": d });
                }
            }
            v
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bind_palette_is_identity_and_sized_per_bone() {
        let bones = vec![(1u32, [1.0, 0.0, 0.0, 0.2, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]); 3];
        let p = palette(&Pose::bind(), &bones, &ident());
        assert_eq!(p.len(), 3 * 48);
        let f: Vec<f32> = p.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        assert_eq!(&f[..12], &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        // no bones at all: one identity bone (the game's 1-bone buffer is 48 bytes)
        assert_eq!(palette(&Pose::bind(), &[], &ident()).len(), 48);
    }

    #[test]
    fn affine_inverse() {
        let m = trs([1.0, 2.0, 3.0], [0.0, 0.38268343, 0.0, 0.9238795], [2.0, 2.0, 2.0]);
        let p = mul(&m, &inv_affine(&m));
        for (i, x) in p.iter().enumerate() {
            assert!((x - ident()[i]).abs() < 1e-6);
        }
    }

    #[test]
    fn shape_dispatches_follow_unity() {
        // Belle's face, capture draws 15-20: shapes 1, 2 at full weight give (830, 456) and (1286, 455) at 1.0
        let frames = vec![[0, 830], [830, 456], [1286, 455]];
        let ch = vec![ShapeChannel { hash: 10, frame: 0, frames: 1 }, ShapeChannel { hash: 11, frame: 1, frames: 1 }, ShapeChannel { hash: 12, frame: 2, frames: 1 }];
        let full = vec![100.0; 3];
        let w: HashMap<u32, f32> = [(11, 100.0), (12, 50.0)].into();
        assert_eq!(dispatches(&frames, &ch, &full, &w), vec![(830, 456, 1.0), (1286, 455, 0.5)]);
        // two frames (50, 100): 75 is half of each
        let ch2 = vec![ShapeChannel { hash: 1, frame: 0, frames: 2 }];
        let d = dispatches(&frames, &ch2, &[50.0, 100.0], &[(1, 75.0)].into());
        assert_eq!(d, vec![(0, 830, 0.5), (830, 456, 0.5)]);
        assert!(dispatches(&frames, &ch, &full, &HashMap::new()).is_empty());
    }
}
