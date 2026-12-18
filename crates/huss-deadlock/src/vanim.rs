//! Hero animations as glTF animation channels, matching what Source 2 Viewer exports: the model's embedded
//! sequences (ANIM/ASEQ/AGRP blocks, segment-compressed) and every AnimGraph 2 clip (.vnmclip) its graphs
//! reference, retargeted by world pose from the clip skeleton (.vnmskel) onto the model skeleton, with root
//! motion baked into the roots, additive clips written as deltas, and keys reduced within the same tolerances.
//!
//! A port of the relevant parts of ValveResourceFormat (MIT, https://github.com/ValveResourceFormat/ValveResourceFormat):
//! GltfModelExporter.Anim.cs (AnimationWriter, ReduceKeyframes), SkeletonRetargeter, AnimationClip, ClipAnimation,
//! SequenceAnimation, AnimationSegmentTable and the CCompressed* segment decoders, AnimationGraphLoader.
//!
//! Matrices here are glam's column-vector ones, so VRF's row-vector `a * b` reads `b * a`.

use crate::bkv3::{self, KV};
use crate::gltfw::Writer;
use crate::resource::Resource;
use crate::vmdl::{bake, quat_of, vec3_of, Model};
use crate::vpkfs::Loader;
use glam::{Mat4, Quat, Vec3};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

// ---------------------------------------------------------------- skeletons

struct Skel {
    names: Vec<String>,
    parents: Vec<i32>,
    pos: Vec<Vec3>,
    rot: Vec<Quat>,
    scale: Vec<f32>,
    /// Bone indices with every parent before its children.
    order: Vec<usize>,
}

impl Skel {
    fn new(names: Vec<String>, parents: Vec<i32>, pos: Vec<Vec3>, rot: Vec<Quat>, scale: Vec<f32>) -> Skel {
        let n = names.len();
        let mut kids: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut roots = Vec::new();
        for i in 0..n {
            let p = parents[i];
            if p >= 0 && (p as usize) < n && p as usize != i {
                kids[p as usize].push(i);
            } else {
                roots.push(i);
            }
        }
        let mut order = Vec::with_capacity(n);
        let mut stack: Vec<usize> = roots.into_iter().rev().collect();
        while let Some(b) = stack.pop() {
            order.push(b);
            for &k in kids[b].iter().rev() {
                stack.push(k);
            }
        }
        let parents = (0..n).map(|i| if order.contains(&i) { parents[i] } else { -1 }).collect();
        Skel { names, parents, pos, rot, scale, order }
    }

    fn of_model(model: &Model) -> Skel {
        let sk = model.data.at("m_modelSkeleton");
        let scales = sk.at("m_boneScaleParent").floats();
        let n = model.bones.len();
        Skel::new(
            model.bones.iter().map(|b| b.name.clone()).collect(),
            model.bones.iter().map(|b| if b.parent >= 0 && (b.parent as usize) < n { b.parent } else { -1 }).collect(),
            model.bones.iter().map(|b| b.pos).collect(),
            model.bones.iter().map(|b| b.rot).collect(),
            (0..n).map(|i| scales.get(i).copied().unwrap_or(1.0)).collect(),
        )
    }

    /// An AnimGraph 2 skeleton (.vnmskel DATA).
    fn of_nm(data: &KV) -> Skel {
        let names = data.at("m_boneIDs").strings();
        let n = names.len();
        let parents = data.at("m_parentIndices").ints();
        let pose = data.at("m_parentSpaceReferencePose").arr();
        let (mut pos, mut rot, mut scale) = (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
        for i in 0..n {
            let (p, s, r) = pose.get(i).map(transform_of).unwrap_or((Vec3::ZERO, 1.0, Quat::IDENTITY));
            pos.push(p);
            scale.push(s);
            rot.push(r);
        }
        let parents = (0..n).map(|i| parents.get(i).copied().unwrap_or(-1) as i32).collect();
        Skel::new(names, parents, pos, rot, scale)
    }

    fn len(&self) -> usize {
        self.names.len()
    }

    fn root(&self, i: usize) -> bool {
        self.parents[i] < 0
    }

    fn bind_local(&self, i: usize) -> Mat4 {
        Mat4::from_rotation_translation(self.rot[i], self.pos[i])
    }
}

/// `[x, y, z, scale, qx, qy, qz, qw]` (or 7 values without the scale): position, scale, rotation.
fn transform_of(v: &KV) -> (Vec3, f32, Quat) {
    let f = v.floats();
    let g = |i: usize| f.get(i).copied().unwrap_or(0.0);
    let compact = f.len() == 7;
    let o = if compact { 3 } else { 4 };
    (Vec3::new(g(0), g(1), g(2)), if compact { 1.0 } else { g(3) }, Quat::from_xyzw(g(o), g(o + 1), g(o + 2), g(o + 3)))
}

#[derive(Clone, Copy)]
struct FrameBone {
    pos: Vec3,
    rot: Quat,
    scale: f32,
}

impl FrameBone {
    fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(Vec3::splat(self.scale), self.rot, self.pos)
    }
}

fn bind_frame(s: &Skel) -> Vec<FrameBone> {
    (0..s.len()).map(|i| FrameBone { pos: s.pos[i], rot: s.rot[i], scale: 1.0 }).collect()
}

/// System.Numerics Matrix4x4.Decompose, step for step, so near-zero scales (bones hidden by scaling them to
/// nothing) come apart the same way. None for a matrix that is not scale-rotation-translation.
fn decompose(m: &Mat4) -> Option<(Vec3, Quat, Vec3)> {
    const EPS: f32 = 0.0001;
    let canonical = [Vec3::X, Vec3::Y, Vec3::Z];
    // the rows of the row-vector matrix are glam's columns
    let mut basis = [m.x_axis.truncate(), m.y_axis.truncate(), m.z_axis.truncate()];
    let mut scales = [basis[0].length(), basis[1].length(), basis[2].length()];
    let (mut a, mut b, mut c) = (0usize, 1usize, 2usize);
    let (x, y, z) = (scales[0], scales[1], scales[2]);
    if x < y {
        if y < z {
            std::mem::swap(&mut a, &mut c);
        } else if x < z {
            std::mem::swap(&mut a, &mut b);
        } else {
            std::mem::swap(&mut a, &mut b);
            std::mem::swap(&mut b, &mut c);
        }
    } else if x < z {
        std::mem::swap(&mut b, &mut c);
        std::mem::swap(&mut a, &mut c);
    } else if y < z {
        std::mem::swap(&mut b, &mut c);
    }
    let norm = |v: Vec3| v / v.length();
    if scales[a] < EPS {
        basis[a] = canonical[a];
    }
    basis[a] = norm(basis[a]);
    if scales[b] < EPS {
        let f = basis[a].abs();
        let cc = if f.x < f.y {
            if f.y < f.z || f.x < f.z { 0 } else { 2 }
        } else if f.x < f.z || f.y < f.z {
            1
        } else {
            2
        };
        basis[b] = basis[a].cross(canonical[cc]);
    }
    basis[b] = norm(basis[b]);
    if scales[c] < EPS {
        basis[c] = basis[a].cross(basis[b]);
    }
    basis[c] = norm(basis[c]);
    let mut det = basis[0].dot(basis[1].cross(basis[2]));
    if det.is_sign_negative() {
        scales[a] = -scales[a];
        basis[a] = -basis[a];
        det = -det;
    }
    det -= 1.0;
    det *= det;
    if EPS < det || det.is_nan() {
        return None;
    }
    // Quaternion.CreateFromRotationMatrix over the rows
    let r = |i: usize, j: usize| basis[i][j];
    let trace = r(0, 0) + r(1, 1) + r(2, 2);
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt();
        let inv = 0.5 / s;
        Quat::from_xyzw((r(1, 2) - r(2, 1)) * inv, (r(2, 0) - r(0, 2)) * inv, (r(0, 1) - r(1, 0)) * inv, s * 0.5)
    } else if r(0, 0) >= r(1, 1) && r(0, 0) >= r(2, 2) {
        let s = (1.0 + r(0, 0) - r(1, 1) - r(2, 2)).sqrt();
        let inv = 0.5 / s;
        Quat::from_xyzw(0.5 * s, (r(0, 1) + r(1, 0)) * inv, (r(0, 2) + r(2, 0)) * inv, (r(1, 2) - r(2, 1)) * inv)
    } else if r(1, 1) > r(2, 2) {
        let s = (1.0 + r(1, 1) - r(0, 0) - r(2, 2)).sqrt();
        let inv = 0.5 / s;
        Quat::from_xyzw((r(1, 0) + r(0, 1)) * inv, 0.5 * s, (r(2, 1) + r(1, 2)) * inv, (r(2, 0) - r(0, 2)) * inv)
    } else {
        let s = (1.0 + r(2, 2) - r(0, 0) - r(1, 1)).sqrt();
        let inv = 0.5 / s;
        Quat::from_xyzw((r(2, 0) + r(0, 2)) * inv, (r(2, 1) + r(1, 2)) * inv, 0.5 * s, (r(0, 1) - r(1, 0)) * inv)
    };
    Some((Vec3::new(scales[0], scales[1], scales[2]), q, m.w_axis.truncate()))
}

fn invert(m: &Mat4) -> Mat4 {
    let d = m.determinant();
    if d == 0.0 || !d.is_finite() {
        Mat4::IDENTITY
    } else {
        m.inverse()
    }
}

// ---------------------------------------------------------------- animation sources

struct Movement {
    pos: Vec3,
    /// Degrees about Z.
    angle: f32,
}

trait Source: Sync {
    fn frame_count(&self) -> usize;
    fn fps(&self) -> f32;
    fn additive(&self) -> bool;
    /// AnimGraph 2 root motion keeps its vertical travel, legacy movement is planar.
    fn is_clip(&self) -> bool;
    fn has_movement(&self) -> bool;
    fn movement(&self, frame: usize) -> Movement;
    fn decode(&self, frame: usize, bones: &mut [FrameBone]);
}

// AnimGraph 2 clip (.vnmclip)

struct TrackSetting {
    t_start: Vec3,
    t_len: Vec3,
    s_start: f32,
    s_len: f32,
    rot: Quat,
    rot_static: bool,
    t_static: bool,
    s_static: bool,
}

struct Clip {
    /// Resource path without the extension: "models/heroes_wip/nurse/clips/ui_shop".
    name: String,
    skeleton: String,
    frames: usize,
    duration: f32,
    additive: bool,
    tracks: Vec<TrackSetting>,
    pose: Vec<u16>,
    offsets: Vec<usize>,
    root_motion: Vec<Movement>,
}

fn range_of(v: &KV) -> (f32, f32) {
    (v.at("m_flRangeStart").f32(), v.at("m_flRangeLength").f32())
}

/// ToEulerAngles(q).Y in degrees: the yaw of a rotation.
fn yaw_of(q: Quat) -> f32 {
    let fx = 1.0 - 2.0 * (q.y * q.y + q.z * q.z);
    let fy = 2.0 * (q.x * q.y + q.w * q.z);
    let xy = (fx * fx + fy * fy).sqrt();
    let yaw = if xy > 0.001 {
        fy.atan2(fx)
    } else {
        let lx = 2.0 * (q.x * q.y - q.w * q.z);
        let ly = 1.0 - 2.0 * (q.x * q.x + q.z * q.z);
        (-lx).atan2(ly)
    };
    yaw.to_degrees()
}

impl Clip {
    fn load(loader: &Loader, path: &str) -> Option<Clip> {
        let bytes = loader.read_compiled(path)?;
        let res = Resource::parse(bytes).ok()?;
        let d = res.kv("DATA").ok()?;
        let tracks = d
            .at("m_trackCompressionSettings")
            .arr()
            .iter()
            .map(|s| {
                let (x0, xl) = range_of(s.at("m_translationRangeX"));
                let (y0, yl) = range_of(s.at("m_translationRangeY"));
                let (z0, zl) = range_of(s.at("m_translationRangeZ"));
                let (s0, sl) = range_of(s.at("m_scaleRange"));
                TrackSetting {
                    t_start: Vec3::new(x0, y0, z0),
                    t_len: Vec3::new(xl, yl, zl),
                    s_start: s0,
                    s_len: sl,
                    rot: quat_of(s.at("m_constantRotation")),
                    rot_static: s.at("m_bIsRotationStatic").bool(),
                    t_static: s.at("m_bIsTranslationStatic").bool(),
                    s_static: s.at("m_bIsScaleStatic").bool(),
                }
            })
            .collect();
        let raw = d.at("m_compressedPoseData").bytes().map(|b| b.into_owned()).unwrap_or_default();
        let pose = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let transforms = d.at("m_rootMotion").at("m_transforms").arr();
        let mut root_motion = Vec::new();
        if transforms.len() > 1 {
            let mut prev = 0f32;
            for t in transforms {
                let (p, _, r) = transform_of(t);
                let mut yaw = yaw_of(r);
                yaw += 360.0 * ((prev - yaw) / 360.0).round_ties_even();
                prev = yaw;
                root_motion.push(Movement { pos: p, angle: yaw });
            }
        }
        let name = path.strip_suffix(".vnmclip").unwrap_or(path).to_string();
        Some(Clip {
            name,
            skeleton: d.at("m_skeleton").str().to_string(),
            frames: d.at("m_nNumFrames").int().max(0) as usize,
            duration: d.at("m_flDuration").f32(),
            additive: d.at("m_bIsAdditive").bool(),
            tracks,
            pose,
            offsets: d.at("m_compressedPoseOffsets").ints().into_iter().map(|o| o.max(0) as usize).collect(),
            root_motion,
        })
    }
}

fn unorm(v: u16, start: f32, len: f32) -> f32 {
    (v as f32 / 65535.0) * len + start
}

fn decode_clip_quat(d: &[u16]) -> Quat {
    let min = -1.0 / 2f32.sqrt();
    let mul = (2.0 / 2f32.sqrt()) / 32767.0;
    let x = ((d[0] & 0x7FFF) as f32).mul_add(mul, min);
    let y = ((d[1] & 0x7FFF) as f32).mul_add(mul, min);
    let z = (d[2] as f32).mul_add(mul, min);
    let w = (1.0 - (x * x + y * y + z * z)).max(0.0).sqrt();
    match ((d[0] >> 14) & 2) | (d[1] >> 15) {
        0 => Quat::from_xyzw(w, x, y, z),
        1 => Quat::from_xyzw(x, w, y, z),
        2 => Quat::from_xyzw(x, y, w, z),
        _ => Quat::from_xyzw(x, y, z, w),
    }
}

impl Source for Clip {
    fn frame_count(&self) -> usize {
        self.frames
    }
    fn fps(&self) -> f32 {
        if self.duration > 0.0 && self.frames > 1 {
            (self.frames - 1) as f32 / self.duration
        } else {
            1.0
        }
    }
    fn additive(&self) -> bool {
        self.additive
    }
    fn is_clip(&self) -> bool {
        true
    }
    fn has_movement(&self) -> bool {
        !self.root_motion.is_empty()
    }
    fn movement(&self, frame: usize) -> Movement {
        let m = &self.root_motion[frame.min(self.root_motion.len() - 1)];
        Movement { pos: m.pos, angle: m.angle }
    }
    fn decode(&self, frame: usize, bones: &mut [FrameBone]) {
        let Some(&start) = self.offsets.get(frame) else { return };
        let mut d = self.pose.get(start..).unwrap_or(&[]);
        for (i, t) in self.tracks.iter().enumerate().take(bones.len()) {
            let mut b = FrameBone { pos: t.t_start, rot: t.rot, scale: t.s_start };
            if !t.rot_static {
                if d.len() < 3 {
                    return;
                }
                b.rot = decode_clip_quat(d);
                d = &d[3..];
            }
            if !t.t_static {
                if d.len() < 3 {
                    return;
                }
                b.pos = Vec3::new(
                    unorm(d[0], t.t_start.x, t.t_len.x),
                    unorm(d[1], t.t_start.y, t.t_len.y),
                    unorm(d[2], t.t_start.z, t.t_len.z),
                );
                d = &d[3..];
            }
            if !t.s_static {
                if d.is_empty() {
                    return;
                }
                b.scale = unorm(d[0], t.s_start, t.s_len);
                d = &d[1..];
            }
            bones[i] = b;
        }
    }
}

// Embedded sequence (segment-compressed legacy animation)

#[derive(Clone, Copy, PartialEq)]
enum Attr {
    Position,
    Angle,
    Scale,
    Other,
}

#[derive(Clone, Copy)]
enum Codec {
    StaticFullVector3,
    StaticVector3,
    StaticQuaternion,
    StaticFloat,
    FullVector3,
    DeltaVector3,
    AnimVector3,
    AnimQuaternion,
    FullQuaternion,
    FullFloat,
    Ignored,
}

struct Segment {
    codec: Codec,
    attr: Attr,
    elements: usize,
    data: Vec<u8>,
    /// (element in the segment, bone)
    pairs: Vec<(usize, usize)>,
}

fn f32_at(d: &[u8], i: usize) -> Option<f32> {
    d.get(i * 4..i * 4 + 4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
fn vec3_at(d: &[u8], i: usize) -> Option<Vec3> {
    Some(Vec3::new(f32_at(d, i * 3)?, f32_at(d, i * 3 + 1)?, f32_at(d, i * 3 + 2)?))
}
fn half3_at(d: &[u8], i: usize) -> Option<Vec3> {
    let b = d.get(i * 6..i * 6 + 6)?;
    let h = |k: usize| half::f16::from_bits(u16::from_le_bytes([b[k], b[k + 1]])).to_f32();
    Some(Vec3::new(h(0), h(2), h(4)))
}
fn quat_full_at(d: &[u8], i: usize) -> Option<Quat> {
    Some(Quat::from_xyzw(f32_at(d, i * 4)?, f32_at(d, i * 4 + 1)?, f32_at(d, i * 4 + 2)?, f32_at(d, i * 4 + 3)?))
}

/// The 48-bit quaternion of the legacy segments (SegmentHelpers.ReadQuaternion).
fn quat48_at(d: &[u8], i: usize) -> Option<Quat> {
    let b = d.get(i * 6..i * 6 + 6)?;
    let w1 = u16::from_le_bytes([b[0], b[1]]) as i32;
    let w2 = u16::from_le_bytes([b[2], b[3]]) as i32;
    let w3 = u16::from_le_bytes([b[4], b[5]]) as i32;
    const SCALE: f32 = 0.707_106_77 / 16384.0;
    let c = |w: i32| {
        let v = w & 0x3FFF;
        if w & 0x4000 == 0 {
            SCALE * (v - 16384) as f32
        } else {
            SCALE * v as f32
        }
    };
    let (x, y, z) = (c(w1), c(w2), c(w3));
    let mut w = (1.0 - x * x - y * y - z * z).max(0.0).sqrt();
    if w3 & 0x8000 != 0 {
        w = -w;
    }
    Some(match (w1 & 0x8000 != 0, w2 & 0x8000 != 0) {
        (true, true) => Quat::from_xyzw(y, z, w, x),
        (true, false) => Quat::from_xyzw(z, w, x, y),
        (false, true) => Quat::from_xyzw(w, x, y, z),
        (false, false) => Quat::from_xyzw(x, y, z, w),
    })
}

impl Segment {
    fn read(&self, frame: usize, out: &mut [FrameBone]) {
        let off = frame * self.elements;
        let d = &self.data;
        for &(e, bone) in &self.pairs {
            let Some(b) = out.get_mut(bone) else { continue };
            match (self.codec, self.attr) {
                (Codec::StaticFullVector3, Attr::Position) => vec3_at(d, e).map(|v| b.pos = v),
                (Codec::StaticVector3, Attr::Position) => half3_at(d, e).map(|v| b.pos = v),
                (Codec::FullVector3, Attr::Position) => vec3_at(d, off + e).map(|v| b.pos = v),
                (Codec::AnimVector3, Attr::Position) => half3_at(d, off + e).map(|v| b.pos = v),
                (Codec::DeltaVector3, Attr::Position) => {
                    let base = vec3_at(d, e);
                    let delta = d.get(self.elements * 12..).and_then(|dd| half3_at(dd, off + e));
                    base.zip(delta).map(|(a, c)| b.pos = a + c)
                }
                (Codec::StaticQuaternion, Attr::Angle) => quat48_at(d, e).map(|q| b.rot = q),
                (Codec::AnimQuaternion, Attr::Angle) => quat48_at(d, off + e).map(|q| b.rot = q),
                (Codec::FullQuaternion, Attr::Angle) => quat_full_at(d, off + e).map(|q| b.rot = q),
                (Codec::StaticFloat, Attr::Scale) => f32_at(d, e).map(|s| b.scale = s),
                (Codec::FullFloat, Attr::Scale) => f32_at(d, off + e).map(|s| b.scale = s),
                _ => None,
            };
        }
    }
}

struct FrameBlock {
    start: usize,
    end: usize,
    segments: Vec<usize>,
}

struct Sequence<'a> {
    name: String,
    fps: f32,
    frames: usize,
    additive: bool,
    blocks: Vec<FrameBlock>,
    segments: &'a [Segment],
    /// (end frame, position, angle)
    movements: Vec<(i64, Vec3, f32)>,
}

impl Source for Sequence<'_> {
    fn frame_count(&self) -> usize {
        self.frames
    }
    fn fps(&self) -> f32 {
        self.fps
    }
    fn additive(&self) -> bool {
        self.additive
    }
    fn is_clip(&self) -> bool {
        false
    }
    fn has_movement(&self) -> bool {
        !self.movements.is_empty()
    }
    fn movement(&self, frame: usize) -> Movement {
        let f = frame as i64;
        let i = self.movements.iter().position(|m| m.0 > f).unwrap_or(self.movements.len() - 1);
        let (a_pos, a_angle) = if i == 0 { (Vec3::ZERO, 0.0) } else { (self.movements[i - 1].1, self.movements[i - 1].2) };
        let (end, b_pos, b_angle) = self.movements[i];
        let t = frame as f32 / end as f32;
        Movement { pos: a_pos.lerp(b_pos, t), angle: a_angle + (b_angle - a_angle) * t }
    }
    fn decode(&self, frame: usize, bones: &mut [FrameBone]) {
        for b in &self.blocks {
            if frame >= b.start && frame <= b.end {
                for &s in &b.segments {
                    if let Some(seg) = self.segments.get(s) {
                        seg.read(frame - b.start, bones);
                    }
                }
            }
        }
    }
}

fn block_kv(res: &Resource, index: i64) -> Option<KV> {
    let b = res.blocks.get(usize::try_from(index).ok()?)?;
    bkv3::parse(res.bytes_of(b)).ok()
}

/// The segment table of the embedded animation data, decoded onto the model skeleton.
fn segments_of(anim: &KV, decode_key: &KV, skel: &Skel) -> Vec<Segment> {
    let decoders: Vec<String> = anim.at("m_decoderArray").arr().iter().map(|d| d.at("m_szName").str().to_string()).collect();
    // bone name -> first index, case-insensitive
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (i, n) in skel.names.iter().enumerate() {
        by_name.entry(n.to_lowercase()).or_insert(i);
    }
    let channels: Vec<(Attr, Vec<i64>)> = decode_key
        .at("m_dataChannelArray")
        .arr()
        .iter()
        .map(|c| {
            let var = c.at("m_szVariableName").str();
            let attr = match (c.at("m_szChannelClass").str(), var) {
                ("MorphChannel", _) | ("UserChannel", _) => Attr::Other,
                (_, "Position") => Attr::Position,
                (_, "Angle") => Attr::Angle,
                (_, "Scale") => Attr::Scale,
                _ => Attr::Other,
            };
            // bone -> channel element
            let mut remap = vec![-1i64; skel.len()];
            if attr != Attr::Other {
                let names = c.at("m_szElementNameArray").strings();
                let idx = c.at("m_nElementIndexArray").ints();
                for (k, &e) in idx.iter().enumerate() {
                    if let Some(&b) = names.get(k).and_then(|n| by_name.get(&n.to_lowercase())) {
                        remap[b] = e;
                    }
                }
            }
            (attr, remap)
        })
        .collect();
    anim.at("m_segmentArray")
        .arr()
        .iter()
        .map(|s| {
            let raw = s.at("m_container").bytes().map(|b| b.into_owned()).unwrap_or_default();
            let rd = |o: usize| raw.get(o..o + 2).map(|b| i16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
            let decoder = decoders.get(rd(0).max(0) as usize).map(String::as_str).unwrap_or("");
            let n = rd(4).max(0) as usize;
            let end = (8 + n * 2).min(raw.len());
            let elements: Vec<i16> = (0..n).map(|k| rd(8 + k * 2)).collect();
            let (attr, remap) = channels.get(s.at("m_nLocalChannel").int().max(0) as usize).cloned().unwrap_or((Attr::Other, Vec::new()));
            let codec = match decoder {
                "CCompressedStaticFullVector3" => Codec::StaticFullVector3,
                "CCompressedStaticVector3" => Codec::StaticVector3,
                "CCompressedStaticQuaternion" => Codec::StaticQuaternion,
                "CCompressedStaticFloat" => Codec::StaticFloat,
                "CCompressedFullVector3" => Codec::FullVector3,
                "CCompressedDeltaVector3" => Codec::DeltaVector3,
                "CCompressedAnimVector3" => Codec::AnimVector3,
                "CCompressedAnimQuaternion" => Codec::AnimQuaternion,
                "CCompressedFullQuaternion" => Codec::FullQuaternion,
                "CCompressedFullFloat" => Codec::FullFloat,
                _ => Codec::Ignored,
            };
            // element position of each channel element (the first one when repeated)
            let mut first: HashMap<i64, usize> = HashMap::new();
            for (k, &e) in elements.iter().enumerate().rev() {
                if e >= 0 {
                    first.insert(e as i64, k);
                }
            }
            let pairs = remap.iter().enumerate().filter_map(|(bone, &e)| first.get(&e).map(|&k| (k, bone))).collect();
            Segment { codec, attr, elements: n, data: raw[end..].to_vec(), pairs }
        })
        .collect()
}

fn sequence_of<'a>(name: String, desc: Option<&KV>, segments: &'a [Segment], delta: bool) -> Sequence<'a> {
    let mut seq = Sequence { name, fps: 0.0, frames: 0, additive: delta, blocks: Vec::new(), segments, movements: Vec::new() };
    if let Some(d) = desc {
        let flags = d.at("m_flags");
        seq.additive |= flags.at("m_bAnimGraphAdditive").bool();
        seq.fps = d.at("fps").f32();
        let pdata = d.get("m_pData").filter(|p| !p.is_null());
        seq.frames = match pdata {
            Some(p) => p.at("m_nFrames").int(),
            None => d.at("numframes").int(),
        }
        .max(0) as usize;
        seq.blocks = pdata
            .unwrap_or(d)
            .at("m_frameblockArray")
            .arr()
            .iter()
            .map(|b| FrameBlock {
                start: b.at("m_nStartFrame").int().max(0) as usize,
                end: b.at("m_nEndFrame").int().max(0) as usize,
                segments: b.at("m_segmentIndexArray").ints().into_iter().map(|s| s.max(0) as usize).collect(),
            })
            .collect();
        seq.movements = d
            .at("m_movementArray")
            .arr()
            .iter()
            .map(|m| (m.at("endframe").int(), vec3_of(m.at("position")), m.at("angle").f32()))
            .collect();
    }
    seq
}

/// The model's embedded sequences, like SequenceAnimation.FromSequenceData / FromData.
fn embedded<'a>(model: &Model, anim: &KV, seqs: Option<&KV>, segments: &'a [Segment]) -> Vec<Sequence<'a>> {
    let anims = anim.at("m_animArray").arr();
    let mut out = Vec::new();
    if anims.is_empty() {
        return out;
    }
    let _ = model;
    let lookup: HashMap<String, &KV> = anims.iter().map(|a| (a.at("m_name").str().to_lowercase(), a)).collect();
    let Some(sd) = seqs else {
        for a in anims {
            let delta = a.at("m_flags").at("m_bDelta").bool();
            out.push(sequence_of(a.at("m_name").str().to_string(), Some(a), segments, delta));
        }
        return out;
    };
    let names = sd.at("m_localSequenceNameArray").strings();
    let descs = sd.at("m_localS1SeqDescArray").arr();
    let first_ref = |s: &KV| -> Option<String> {
        let r = s.at("m_fetch").at("m_localReferenceArray").ints();
        let i = *r.first()?;
        names.get(usize::try_from(i).ok()?).cloned()
    };
    let mut seq_lookup: HashMap<String, &KV> = HashMap::new();
    for s in descs {
        if let Some(a) = first_ref(s).and_then(|n| lookup.get(&n.to_lowercase()).copied()) {
            seq_lookup.insert(s.at("m_sName").str().to_lowercase(), a);
        }
    }
    let mut done = HashSet::new();
    for s in descs {
        let refs = s.at("m_fetch").at("m_localReferenceArray").ints();
        if refs.is_empty() {
            continue;
        }
        let Some(ref_name) = first_ref(s) else { continue };
        let key = ref_name.to_lowercase();
        let desc = lookup.get(&key).or_else(|| seq_lookup.get(&key)).copied();
        if desc.is_none() && refs.len() == 1 {
            continue;
        }
        let name = s.at("m_sName").str().to_string();
        done.insert(name.to_lowercase());
        let delta = s.at("m_flags").at("m_bLegacyDelta").bool() || desc.is_some_and(|d| d.at("m_flags").at("m_bDelta").bool());
        out.push(sequence_of(name, desc, segments, delta));
    }
    for a in anims {
        let n = a.at("m_name").str();
        if done.contains(&n.to_lowercase()) {
            continue;
        }
        let delta = a.at("m_flags").at("m_bDelta").bool();
        out.push(sequence_of(n.to_string(), Some(a), segments, delta));
    }
    out
}

// ---------------------------------------------------------------- the writer (AnimationWriter.WriteCore)

struct Track {
    node: usize,
    path: &'static str,
    times: Vec<f32>,
    values: Vec<f32>,
    comps: usize,
}

struct Anim {
    name: String,
    additive: bool,
    tracks: Vec<Track>,
}

struct Retarget<'a> {
    source: &'a Skel,
    /// model bone -> source bone
    map: Vec<Option<usize>>,
}

impl<'a> Retarget<'a> {
    fn new(model: &Skel, source: &'a Skel) -> Option<Retarget<'a>> {
        // by string token (lower-cased name), the last bone of a repeated name winning, like Skeleton[name]
        let by_name: HashMap<String, usize> = source.names.iter().enumerate().map(|(i, n)| (n.to_lowercase(), i)).collect();
        let map: Vec<Option<usize>> = model.names.iter().map(|n| by_name.get(&n.to_lowercase()).copied()).collect();
        map.iter().any(|m| m.is_some()).then_some(Retarget { source, map })
    }
}

const ROTATION_TOLERANCE: f32 = 0.01 * std::f32::consts::PI / 180.0;
const VECTOR_TOLERANCE: f32 = 1e-5;

/// System.Numerics Quaternion.Slerp (not normalized).
fn slerp(a: Quat, b: Quat, t: f32) -> Quat {
    let mut cos = a.dot(b);
    let flip = cos < 0.0;
    if flip {
        cos = -cos;
    }
    let (s1, mut s2) = if cos > 1.0 - 1e-6 {
        (1.0 - t, t)
    } else {
        let omega = cos.acos();
        let inv = 1.0 / omega.sin();
        (((1.0 - t) * omega).sin() * inv, (t * omega).sin() * inv)
    };
    if flip {
        s2 = -s2;
    }
    Quat::from_xyzw(s1 * a.x + s2 * b.x, s1 * a.y + s2 * b.y, s1 * a.z + s2 * b.z, s1 * a.w + s2 * b.w)
}

/// System.Numerics Quaternion.Lerp (normalized, shortest way).
fn nlerp(a: Quat, b: Quat, t: f32) -> Quat {
    let t1 = 1.0 - t;
    let s = if a.dot(b) >= 0.0 { t } else { -t };
    let r = Quat::from_xyzw(t1 * a.x + s * b.x, t1 * a.y + s * b.y, t1 * a.z + s * b.z, t1 * a.w + s * b.w);
    let l = r.length();
    Quat::from_xyzw(r.x / l, r.y / l, r.z / l, r.w / l)
}

fn angle_between(a: Quat, b: Quat) -> f32 {
    let d = a.conjugate() * b;
    let sine = Vec3::new(d.x, d.y, d.z).length();
    2.0 * sine.atan2(d.w.abs())
}

fn rotation_error(from: Quat, to: Quat, t: f32, actual: Quat) -> f32 {
    angle_between(slerp(from, to, t), actual).max(angle_between(nlerp(from, to, t), actual))
}

fn vector_error(from: Vec3, to: Vec3, t: f32, actual: Vec3) -> f32 {
    from.lerp(to, t).distance(actual)
}

/// Ramer-Douglas-Peucker over linear interpolation; a constant channel keeps only its first key.
fn reduce<T: Copy>(times: &[f32], values: &[T], tol: f32, err: impl Fn(T, T, f32, T) -> f32) -> Vec<usize> {
    let n = values.len();
    if n == 0 {
        return Vec::new();
    }
    let first = values[0];
    if (1..n).all(|i| err(first, first, 0.0, values[i]) <= tol) {
        return vec![0];
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((s, e)) = stack.pop() {
        let dur = times[e] - times[s];
        let mut worst = None;
        let mut worst_err = tol;
        for i in s + 1..e {
            let a = (times[i] - times[s]) / dur;
            let er = err(values[s], values[e], a, values[i]);
            if er > worst_err {
                worst_err = er;
                worst = Some(i);
            }
        }
        if let Some(w) = worst {
            keep[w] = true;
            stack.push((s, w));
            stack.push((w, e));
        }
    }
    (0..n).filter(|&i| keep[i]).collect()
}

fn sanitize(v: Vec3) -> Vec3 {
    Vec3::new(
        if v.x.is_finite() { v.x } else { 0.0 },
        if v.y.is_finite() { v.y } else { 0.0 },
        if v.z.is_finite() { v.z } else { 0.0 },
    )
}

fn write_core(model: &Skel, src: &dyn Source, name: String, retarget: Option<&Retarget>, pins: &[ClothPin]) -> Anim {
    let n = model.len();
    let deltas = src.additive();
    // no cloth solver here: each procedural cloth root follows its anchor bone rigidly (not for deltas)
    let pin_of: HashMap<usize, &ClothPin> = if deltas { HashMap::new() } else { pins.iter().map(|p| (p.bone, p)).collect() };
    let mut anchors: Vec<usize> = pin_of.values().map(|p| p.anchor).collect();
    anchors.sort_unstable();
    anchors.dedup();
    let mut anchor_pose: HashMap<usize, Mat4> = HashMap::new();
    let mut frame: Vec<FrameBone> = if deltas {
        vec![FrameBone { pos: Vec3::ZERO, rot: Quat::IDENTITY, scale: 1.0 }; n]
    } else {
        bind_frame(model)
    };
    let mut clip_frame: Vec<FrameBone> = retarget.map(|r| bind_frame(r.source)).unwrap_or_default();
    let mut source_world = vec![Mat4::IDENTITY; retarget.map_or(0, |r| r.source.len())];
    let mut model_world = vec![Mat4::IDENTITY; n];
    let mut inv_world = vec![Mat4::IDENTITY; n];

    let mut fps = src.fps();
    if fps <= 0.0 || fps.is_nan() {
        fps = 1.0;
    }
    let root_motion = src.has_movement() && !deltas;
    let frames = src.frame_count();
    let mut times = Vec::with_capacity(frames.max(1));
    let mut rots: Vec<Vec<Quat>> = vec![Vec::with_capacity(frames.max(1)); n];
    let mut poss: Vec<Vec<Vec3>> = vec![Vec::with_capacity(frames.max(1)); n];
    let mut scls: Vec<Vec<Vec3>> = vec![Vec::with_capacity(frames.max(1)); n];
    let mut lp = vec![Vec3::ZERO; n];
    let mut lr = vec![Quat::IDENTITY; n];
    let mut ls = vec![Vec3::ONE; n];

    for f in 0..frames {
        if let Some(rt) = retarget {
            src.decode(f, &mut clip_frame);
            if src.additive() {
                // ComposeAdditiveOverBindPose on the source skeleton (a clip's delta is the bone itself)
                for (i, b) in clip_frame.iter_mut().enumerate() {
                    let s = rt.source;
                    *b = FrameBone { pos: s.pos[i] + b.pos, scale: s.scale[i] + b.scale, rot: s.rot[i] * b.rot };
                }
            }
            for &i in &rt.source.order {
                let m = clip_frame[i].matrix();
                let p = rt.source.parents[i];
                source_world[i] = if p >= 0 { source_world[p as usize] * m } else { m };
            }
            for &i in &model.order {
                let p = model.parents[i];
                model_world[i] = match rt.map[i] {
                    Some(s) => source_world[s],
                    None if p >= 0 => model_world[p as usize] * model.bind_local(i),
                    None => model.bind_local(i),
                };
            }
            for i in 0..n {
                inv_world[i] = invert(&model_world[i]);
            }
            for i in 0..n {
                let p = model.parents[i];
                let local = if p >= 0 { inv_world[p as usize] * model_world[i] } else { model_world[i] };
                match decompose(&local) {
                    Some((s, r, t)) => {
                        lp[i] = t;
                        lr[i] = r;
                        ls[i] = s;
                    }
                    None => {
                        lp[i] = local.w_axis.truncate();
                        lr[i] = Quat::IDENTITY;
                        ls[i] = Vec3::ONE;
                    }
                }
            }
        } else {
            src.decode(f, &mut frame);
            for i in 0..n {
                lp[i] = frame[i].pos;
                lr[i] = frame[i].rot;
                ls[i] = if deltas { Vec3::ONE } else { Vec3::splat(frame[i].scale) };
            }
        }
        for s in ls.iter_mut() {
            *s = sanitize(*s);
        }
        let time = f as f32 / fps;
        times.push(time);
        let motion = if root_motion {
            let m = src.movement(f);
            let p = if src.is_clip() { m.pos } else { Vec3::new(m.pos.x, m.pos.y, 0.0) };
            Mat4::from_rotation_translation(Quat::from_rotation_z(m.angle.to_radians()), p)
        } else {
            Mat4::IDENTITY
        };
        for &a in &anchors {
            // AccumulateLocalPose: the anchor's model-space pose from this frame's locals
            let mut m = Mat4::IDENTITY;
            let mut b = a as i32;
            while b >= 0 {
                let k = b as usize;
                m = Mat4::from_scale_rotation_translation(ls[k], lr[k], lp[k]) * m;
                b = model.parents[k];
            }
            anchor_pose.insert(a, m);
        }
        for i in 0..n {
            let (mut p, mut r, mut s) = (lp[i], lr[i], ls[i]);
            let root = model.root(i);
            if let Some(pin) = pin_of.get(&i) {
                // pinned to the anchor; cloth roots are roots, so root motion applies too
                let mut local = anchor_pose[&pin.anchor] * pin.offset;
                if root_motion {
                    local = motion * local;
                }
                if let Some((ss, rr, tt)) = decompose(&local) {
                    p = tt;
                    r = rr;
                    s = ss;
                }
            } else if root_motion && root {
                let local = motion * Mat4::from_scale_rotation_translation(s, r, p);
                match decompose(&local) {
                    Some((ss, rr, tt)) => {
                        p = tt;
                        r = rr;
                        s = ss;
                    }
                    None => p += motion.w_axis.truncate(),
                }
            }
            if deltas && retarget.is_some() {
                p -= model.pos[i];
                r = model.rot[i].conjugate() * r;
                s = Vec3::ONE;
            }
            let (bp, br) = bake(p, r, root);
            rots[i].push(if deltas { r } else { br });
            poss[i].push(bp);
            scls[i].push(s);
        }
    }

    let last_time = (frames as f32 - 1.0) / fps;
    let mut tracks = Vec::new();
    for i in 0..n {
        if frames == 0 {
            let (p, r) = if deltas { (Vec3::ZERO, Quat::IDENTITY) } else { bake(model.pos[i], model.rot[i], model.root(i)) };
            if times.is_empty() {
                times.push(0.0);
            }
            rots[i].push(r);
            poss[i].push(p);
            scls[i].push(Vec3::ONE);
        }
        let rs = &mut rots[i];
        for k in 1..rs.len() {
            if rs[k - 1].dot(rs[k]) < 0.0 {
                rs[k] = -rs[k];
            }
        }
        let node = i + 1;
        let keep = reduce(&times, rs, ROTATION_TOLERANCE, rotation_error);
        let mut t: Vec<f32> = keep.iter().map(|&k| times[k]).collect();
        let mut v: Vec<f32> = keep.iter().flat_map(|&k| rs[k].to_array()).collect();
        if i == 0 && keep.len() == 1 && frames > 1 {
            t.push(last_time);
            v.extend_from_slice(&rs[rs.len() - 1].to_array());
        }
        tracks.push(Track { node, path: "rotation", times: t, values: v, comps: 4 });
        let ps = &poss[i];
        let keep = reduce(&times, ps, VECTOR_TOLERANCE, vector_error);
        tracks.push(Track {
            node,
            path: "translation",
            times: keep.iter().map(|&k| times[k]).collect(),
            values: keep.iter().flat_map(|&k| ps[k].to_array()).collect(),
            comps: 3,
        });
        let ss = &scls[i];
        if ss.iter().any(|s| s.distance(Vec3::ONE) > VECTOR_TOLERANCE) {
            let keep = reduce(&times, ss, VECTOR_TOLERANCE, vector_error);
            tracks.push(Track {
                node,
                path: "scale",
                times: keep.iter().map(|&k| times[k]).collect(),
                values: keep.iter().flat_map(|&k| ss[k].to_array()).collect(),
                comps: 3,
            });
        }
    }
    Anim { name, additive: src.additive(), tracks }
}

// ---------------------------------------------------------------- cloth roots (Model.GetClothRootPins)

const FLAG_CLOTH: i64 = 0x8;
const FLAG_PROCEDURAL_CLOTH: i64 = 0x8 | 0x400000;

/// A procedural cloth root held to the animated bone it hangs from (the cloth is not simulated).
struct ClothPin {
    bone: usize,
    anchor: usize,
    /// The root's bind pose in the anchor's model-space bind frame.
    offset: Mat4,
}

/// Each procedural cloth root bone, pinned to the first animated bone up the parent chain of its cloth control
/// node (the model's embedded FeModel), or else to the first plain cloth bone. Roots with neither stay unpinned.
fn cloth_pins(model: &Model, skel: &Skel) -> Vec<ClothPin> {
    let flags = model.data.at("m_modelSkeleton").at("m_nFlag").ints();
    let phys = model.res.kv("CTRL").ok().and_then(|c| {
        let e = c.at("embedded_physics");
        if e.is_null() { None } else { block_kv(&model.res, e.at("phys_data_block").int()) }
    });
    pins_of(skel, &flags, phys.as_ref().map(|p| p.at("m_pFeModel")))
}

/// Cloth pins from the bone flags and the cloth model (PHYS m_pFeModel).
fn pins_of(skel: &Skel, flags: &[i64], fe: Option<&KV>) -> Vec<ClothPin> {
    let flag = |i: usize| flags.get(i).copied().unwrap_or(0);
    let is_pc = |i: usize| flag(i) & FLAG_PROCEDURAL_CLOTH == FLAG_PROCEDURAL_CLOTH;
    let roots: Vec<usize> = (0..skel.len()).filter(|&i| skel.root(i) && is_pc(i)).collect();
    if roots.is_empty() {
        return Vec::new();
    }
    let fallback = (0..skel.len()).find(|&i| flag(i) & FLAG_PROCEDURAL_CLOTH == FLAG_CLOTH);
    // bone lookup by name like StringToken hashes (case-insensitive, the last bone of a name wins)
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (i, n) in skel.names.iter().enumerate() {
        by_name.insert(n.to_lowercase(), i);
    }
    let mut node_names: Vec<String> = Vec::new();
    let mut node_anchor: Vec<i64> = Vec::new();
    if let Some(fe) = fe.filter(|f| !f.at("m_CtrlName").is_empty()) {
        node_names = fe.at("m_CtrlName").strings();
        let count = node_names.len();
        let mut parents = vec![-1i64; count];
        for o in fe.at("m_CtrlOffsets").arr() {
            let child = o.at("nCtrlChild").int();
            if child >= 0 && (child as usize) < count {
                parents[child as usize] = o.at("nCtrlParent").int();
            }
        }
        for (node, &p) in fe.at("m_SkelParents").ints().iter().enumerate().take(count) {
            if p >= 0 {
                parents[node] = p;
            }
        }
        let animated: Vec<i64> = node_names
            .iter()
            .map(|n| match by_name.get(&n.to_lowercase()) {
                Some(&b) if !is_pc(b) => b as i64,
                _ => -1,
            })
            .collect();
        node_anchor = vec![-1; count];
        for node in 0..count {
            let mut p = parents[node];
            let mut depth = 0;
            while depth < count && p >= 0 && (p as usize) < count {
                if animated[p as usize] >= 0 {
                    node_anchor[node] = animated[p as usize];
                    break;
                }
                p = parents[p as usize];
                depth += 1;
            }
        }
    }
    // model-space bind poses (rotation and translation only, like Bone.BindPose)
    let mut world = vec![Mat4::IDENTITY; skel.len()];
    for &i in &skel.order {
        let p = skel.parents[i];
        world[i] = if p >= 0 { world[p as usize] * skel.bind_local(i) } else { skel.bind_local(i) };
    }
    let mut pins = Vec::new();
    for r in roots {
        let mut anchor = fallback.map(|f| f as i64).unwrap_or(-1);
        if let Some(node) = node_names.iter().position(|n| *n == skel.names[r]) {
            if node_anchor[node] >= 0 {
                anchor = node_anchor[node];
            }
        }
        if anchor < 0 {
            continue;
        }
        let a = anchor as usize;
        pins.push(ClothPin { bone: r, anchor: a, offset: invert(&world[a]) * skel.bind_local(r) });
    }
    pins
}

// ---------------------------------------------------------------- AnimGraph 2 clip discovery

fn collect_clips(loader: &Loader, graph: &str, visited: &mut HashSet<String>, clips: &mut Vec<String>) {
    if !visited.insert(graph.to_lowercase()) {
        return;
    }
    let Some(bytes) = loader.read_compiled(graph) else { return };
    let Ok(res) = Resource::parse(bytes) else { return };
    let Ok(d) = res.kv("DATA") else { return };
    for r in d.at("m_resources").strings() {
        let l = r.to_lowercase();
        if l.ends_with(".vnmclip") {
            if visited.insert(l) {
                clips.push(r);
            }
        } else if l.ends_with(".vnmgraph") {
            collect_clips(loader, &r, visited, clips);
        }
    }
}

// ---------------------------------------------------------------- legacy sequence sources

/// One block of segment-compressed animation data with its decode key (and the sequence descriptions of an
/// embedded group).
struct AnimSet {
    anim: KV,
    key: KV,
    seqs: Option<KV>,
}

/// The model's embedded animation (CTRL embedded_animation: ANIM, AGRP and ASEQ blocks).
fn embedded_set(res: &Resource) -> Option<AnimSet> {
    let ctrl = res.kv("CTRL").ok()?;
    let e = ctrl.at("embedded_animation");
    if e.is_null() {
        return None;
    }
    let group = block_kv(res, e.at("group_data_block").int())?;
    let anim = block_kv(res, e.at("anim_data_block").int())?;
    let si = e.at("seqgroup_data_block").int();
    let seqs = if si > 0 { block_kv(res, si) } else { None };
    Some(AnimSet { anim, key: group.at("m_decodeKey").clone(), seqs })
}

/// The standalone animation groups (.vagrp) a model references (AnimationGroupLoader): the group's own ANIM
/// block, or else each animation file of m_localHAnimArray, all with the group's decode key.
fn group_sets(loader: &Loader, data: &KV) -> Vec<Option<AnimSet>> {
    let mut out = Vec::new();
    for g in data.at("m_refAnimGroups").strings() {
        if g.is_empty() {
            continue;
        }
        let Some(res) = loader.read_compiled(&g).and_then(|b| Resource::parse(b).ok()) else { continue };
        let Ok(gd) = res.kv("DATA") else { continue };
        let key = gd.at("m_decodeKey").clone();
        if res.block("ANIM").is_some() {
            out.push(res.kv("ANIM").ok().map(|anim| AnimSet { anim, key: key.clone(), seqs: None }));
        } else {
            for f in gd.at("m_localHAnimArray").strings() {
                if f.is_empty() {
                    continue;
                }
                let anim = loader.read_compiled(&f).and_then(|b| Resource::parse(b).ok()).and_then(|r| r.kv("DATA").ok());
                out.push(anim.map(|anim| AnimSet { anim, key: key.clone(), seqs: None }));
            }
        }
    }
    out
}

// ---------------------------------------------------------------- AnimGraph 1 additive sequences

/// Sequence names an AnimGraph 1 graph (the model key values' anim_graph_resource) only ever plays as additive
/// layers (AnimationGraph1Additive): what sits under an add node's additive input or an additive aim matrix,
/// lower-cased and without the '@' prefix. `included` are the names of the sequences of included models, which
/// follow the model's own in a compiled graph's sequence indices.
fn ag1_additive_sequences(loader: &Loader, model: &Model, included: &[String]) -> HashSet<String> {
    let out = HashSet::new();
    let text = model.data.at("m_modelInfo").at("m_keyValueText").str();
    if !text.starts_with("<!-- kv3 ") || text.len() < 140 {
        return out;
    }
    let Ok(kv) = crate::kv3::parse(text) else { return out };
    let kv = KV::from_kv3(&kv);
    let graph = kv.at("anim_graph_resource").str();
    if graph.is_empty() {
        return out;
    }
    let Some(root) = loader.read_compiled(graph).and_then(|b| Resource::parse(b).ok()).and_then(|r| r.kv("DATA").ok()) else { return out };
    // a compiled graph's m_hSequence indexes the model's non-empty local sequence names, then the included
    // models' sequences
    let ctrl = model.res.kv("CTRL").ok();
    let si = ctrl.as_ref().map(|c| c.at("embedded_animation").at("seqgroup_data_block").int()).unwrap_or(-1);
    let seqs = if si > 0 { block_kv(&model.res, si) } else { None };
    let mut names: Vec<String> = seqs.map(|s| s.at("m_localSequenceNameArray").strings()).unwrap_or_default();
    names.extend(included.iter().cloned());
    names.retain(|n| !n.is_empty());
    ag1_additive_in(&root, &names)
}

/// The additive-only sequences of an AnimGraph 1 graph's DATA (`names`: sequence index to name).
fn ag1_additive_in(root: &KV, names: &[String]) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut add = |name: &str| {
        if !name.is_empty() {
            out.insert(name.strip_prefix('@').unwrap_or(name).to_lowercase());
        }
    };
    if root.at("_class").str() == "CAnimationGraph" {
        // uncompiled: nodes keyed by id, links are { m_id } under keys naming a child or node
        let mut nodes: HashMap<i64, &KV> = HashMap::new();
        for e in root.at("m_nodes").arr() {
            nodes.insert(e.at("key").at("m_id").int(), e.at("value"));
        }
        fn links(v: &KV, key: Option<&str>, out: &mut Vec<i64>) {
            let child_key = key.is_some_and(|k| {
                let k = k.to_lowercase();
                k.contains("child") || k.contains("node")
            });
            if child_key && matches!(v, KV::Obj(_)) && v.get("m_id").is_some() {
                out.push(v.at("m_id").int());
                return;
            }
            match v {
                KV::Obj(o) => o.iter().for_each(|(k, x)| links(x, Some(k), out)),
                KV::Arr(a) => a.iter().for_each(|x| links(x, None, out)),
                _ => {}
            }
        }
        let mut roots = Vec::new();
        let mut ids: Vec<&i64> = nodes.keys().collect();
        ids.sort();
        for id in ids {
            let n = nodes[id];
            match n.at("_class").str() {
                "CAddAnimNode" if n.get("m_additiveChildID").is_some() => roots.push(n.at("m_additiveChildID").at("m_id").int()),
                "CAimMatrixAnimNode" if n.at("m_blendMode").str().contains("Additive") => add(n.at("m_sequenceName").str()),
                _ => {}
            }
        }
        let mut visited = HashSet::new();
        let mut stack: Vec<i64> = roots.into_iter().rev().collect();
        while let Some(id) = stack.pop() {
            if id == 0xFFFF_FFFF || !visited.insert(id) {
                continue;
            }
            let Some(n) = nodes.get(&id) else { continue };
            match n.at("_class").str() {
                "CSubtractAnimNode" => continue,
                "CSequenceAnimNode" => add(n.at("m_sequenceName").str()),
                _ => {}
            }
            let mut kids = Vec::new();
            if let KV::Obj(o) = n {
                o.iter().for_each(|(k, x)| links(x, Some(k), &mut kids));
            }
            stack.extend(kids.into_iter().rev());
        }
    } else {
        // compiled: nodes by index, links are { m_nodeIndex } anywhere under a node
        let container = root.get("m_pSharedData").unwrap_or(root);
        let nodes = container.at("m_nodes").arr();
        let seq_of = |n: &KV, add: &mut dyn FnMut(&str)| {
            if let Some(i) = n.get("m_hSequence").map(|h| h.int()).filter(|&i| i >= 0) {
                match names.get(i as usize) {
                    Some(s) => add(s),
                    None => add(&format!("sequence_{i}")),
                }
            }
        };
        fn links(v: &KV, out: &mut Vec<i64>) {
            let kids: Vec<&KV> = match v {
                KV::Obj(o) => o.iter().map(|(_, x)| x).collect(),
                KV::Arr(a) => a.iter().collect(),
                _ => return,
            };
            for x in kids {
                if matches!(x, KV::Obj(_)) && x.get("m_nodeIndex").is_some() {
                    out.push(x.at("m_nodeIndex").int());
                } else {
                    links(x, out);
                }
            }
        }
        let mut roots = Vec::new();
        for n in nodes {
            match n.at("_class").str() {
                "CAddUpdateNode" => {
                    if let Some(c) = n.get("m_pChild2").filter(|c| c.get("m_nodeIndex").is_some()) {
                        roots.push(c.at("m_nodeIndex").int());
                    }
                }
                "CAimMatrixUpdateNode" if n.at("m_opFixedSettings").at("m_eBlendMode").str().contains("Additive") => seq_of(n, &mut add),
                _ => {}
            }
        }
        let mut visited = HashSet::new();
        let mut stack: Vec<i64> = roots.into_iter().rev().collect();
        while let Some(i) = stack.pop() {
            if i < 0 || i as usize >= nodes.len() || !visited.insert(i) {
                continue;
            }
            let n = &nodes[i as usize];
            if n.at("_class").str() == "CSubtractUpdateNode" {
                continue;
            }
            seq_of(n, &mut add);
            let mut kids = Vec::new();
            links(n, &mut kids);
            stack.extend(kids.into_iter().rev());
        }
    }
    out
}

// ---------------------------------------------------------------- export

/// Every animation of the hero as glTF animations (bone i is node `bone_nodes[i]`), written into `w`.
pub fn export(loader: &Loader, model: &Model, bone_nodes: &[usize], w: &mut Writer) -> Result<Vec<Value>, String> {
    let skel = Skel::of_model(model);
    if skel.len() == 0 {
        return Ok(Vec::new());
    }
    let d = &model.data;
    let pins = cloth_pins(model, &skel);

    // AnimGraph 2 clips, loaded in parallel
    let mut visited = HashSet::new();
    let mut clip_names = Vec::new();
    for r in d.at("m_animGraph2Refs").arr() {
        let g = r.at("m_hGraph").str();
        if !g.is_empty() {
            collect_clips(loader, g, &mut visited, &mut clip_names);
        }
    }
    let clips: Vec<Clip> = crate::vdecode::parallel_vec(&clip_names, |c| Clip::load(loader, c)).into_iter().flatten().collect();
    // legacy sequences (Model.GetAllAnimations order: embedded, standalone animation groups, then the models
    // whose animations this one includes), each set decoded onto this skeleton
    let mut sets: Vec<AnimSet> = embedded_set(&model.res).into_iter().chain(group_sets(loader, d).into_iter().flatten()).collect();
    let own = sets.len();
    for m in d.at("m_refAnimIncludeModels").strings() {
        if m.is_empty() {
            continue;
        }
        let Some(res) = loader.read_compiled(&m).and_then(|b| Resource::parse(b).ok()) else { continue };
        let Ok(md) = res.kv("DATA") else { continue };
        sets.extend(embedded_set(&res));
        sets.extend(group_sets(loader, &md).into_iter().flatten());
    }
    let segments: Vec<Vec<Segment>> = sets.iter().map(|s| segments_of(&s.anim, &s.key, &skel)).collect();
    let mut list: Vec<Sequence> = Vec::new();
    let mut included_names = Vec::new();
    for (i, (set, segs)) in sets.iter().zip(&segments).enumerate() {
        let seqs = embedded(model, &set.anim, set.seqs.as_ref(), segs);
        if i >= own {
            included_names.extend(seqs.iter().map(|s| s.name.clone()));
        }
        list.extend(seqs);
    }

    // additive flags: AnimGraph 1 additive inputs, clips of the same name, both through '@' aliases
    let mut additive_stems = ag1_additive_sequences(loader, model, &included_names);
    additive_stems.extend(clips.iter().filter(|c| c.additive).map(|c| c.name.rsplit('/').next().unwrap_or(&c.name).to_lowercase()));
    for s in &mut list {
        let stem = s.name.strip_prefix('@').unwrap_or(&s.name).to_lowercase();
        s.additive |= additive_stems.contains(&stem);
    }
    let mut anims: Vec<Anim> = Vec::new();
    let mut written = HashSet::new();
    let done = crate::vdecode::parallel_vec(&list, |s| write_core(&skel, s, s.name.clone(), None, &pins));
    for a in done {
        written.insert(a.name.clone());
        anims.push(a);
    }

    // clips, retargeted from their skeletons
    let mut skels: HashMap<String, Option<Skel>> = HashMap::new();
    for c in &clips {
        skels.entry(c.skeleton.clone()).or_insert_with(|| {
            let bytes = loader.read_compiled(&c.skeleton)?;
            let res = Resource::parse(bytes).ok()?;
            Some(Skel::of_nm(&res.kv("DATA").ok()?))
        });
    }
    let retargets: HashMap<&str, Option<Retarget>> =
        skels.iter().map(|(k, s)| (k.as_str(), s.as_ref().and_then(|s| Retarget::new(&skel, s)))).collect();
    let todo: Vec<&Clip> = clips.iter().filter(|c| !written.contains(&c.name)).collect();
    let mut seen = written;
    let todo: Vec<&Clip> = todo.into_iter().filter(|c| seen.insert(c.name.clone())).collect();
    let done = crate::vdecode::parallel_vec(&todo, |c| {
        let rt = retargets.get(c.skeleton.as_str()).and_then(|r| r.as_ref())?;
        Some(write_core(&skel, *c, c.name.clone(), Some(rt), &pins))
    });
    anims.extend(done.into_iter().flatten());

    // AddMissingScaleChannels
    let scaled: HashSet<usize> = anims.iter().flat_map(|a| a.tracks.iter().filter(|t| t.path == "scale").map(|t| t.node)).collect();
    if !scaled.is_empty() {
        for a in &mut anims {
            let animated: HashSet<usize> = a.tracks.iter().map(|t| t.node).collect();
            let has: HashSet<usize> = a.tracks.iter().filter(|t| t.path == "scale").map(|t| t.node).collect();
            let mut add: Vec<usize> = scaled.iter().copied().filter(|n| animated.contains(n) && !has.contains(n)).collect();
            add.sort_unstable();
            for node in add {
                a.tracks.push(Track { node, path: "scale", times: vec![0.0], values: vec![1.0, 1.0, 1.0], comps: 3 });
            }
        }
    }

    for a in &mut anims {
        for t in &mut a.tracks {
            t.node = bone_nodes[t.node - 1];
        }
    }
    Ok(anims.into_iter().map(|a| anim_json(w, a)).collect())
}

fn anim_json(w: &mut Writer, a: Anim) -> Value {
    let mut samplers = Vec::with_capacity(a.tracks.len());
    let mut channels = Vec::with_capacity(a.tracks.len());
    for (i, t) in a.tracks.into_iter().enumerate() {
        let input = w.anim_floats(&t.times, 1, true);
        let output = w.anim_floats(&t.values, t.comps, false);
        samplers.push(json!({ "input": input, "output": output, "interpolation": "LINEAR" }));
        channels.push(json!({ "sampler": i, "target": { "node": t.node, "path": t.path } }));
    }
    let mut v = json!({ "name": a.name, "samplers": samplers, "channels": channels });
    if a.additive {
        v["extras"] = json!({ "additive": true, "additive_base": "bindpose", "additive_composed": false });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(v: Vec<(&str, KV)>) -> KV {
        KV::Obj(v.into_iter().map(|(k, x)| (k.to_string(), x)).collect())
    }
    fn link(key: &str, i: i64) -> (&str, KV) {
        (key, obj(vec![("m_nodeIndex", KV::Int(i))]))
    }

    struct Frames {
        frames: Vec<Vec<FrameBone>>,
        additive: bool,
    }
    impl Source for Frames {
        fn frame_count(&self) -> usize {
            self.frames.len()
        }
        fn fps(&self) -> f32 {
            30.0
        }
        fn additive(&self) -> bool {
            self.additive
        }
        fn is_clip(&self) -> bool {
            false
        }
        fn has_movement(&self) -> bool {
            false
        }
        fn movement(&self, _: usize) -> Movement {
            Movement { pos: Vec3::ZERO, angle: 0.0 }
        }
        fn decode(&self, frame: usize, bones: &mut [FrameBone]) {
            bones.copy_from_slice(&self.frames[frame]);
        }
    }

    /// root -> arm, and a procedural cloth root whose cloth node hangs from the arm's node
    fn skel() -> (Skel, Vec<i64>, KV) {
        let s = Skel::new(
            vec!["root".into(), "arm".into(), "cape".into()],
            vec![-1, 0, -1],
            vec![Vec3::ZERO, Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 12.0)],
            vec![Quat::IDENTITY; 3],
            vec![1.0; 3],
        );
        let flags = vec![0x40, 0x40, FLAG_PROCEDURAL_CLOTH];
        let fe = obj(vec![
            ("m_CtrlName", KV::Arr(vec![KV::Str("arm".into()), KV::Str("$cloth_0".into()), KV::Str("cape".into())])),
            ("m_SkelParents", KV::Arr(vec![KV::Int(-1), KV::Int(0), KV::Int(-1)])),
            ("m_CtrlOffsets", KV::Arr(vec![obj(vec![("nCtrlParent", KV::Int(1)), ("nCtrlChild", KV::Int(2))])])),
        ]);
        (s, flags, fe)
    }

    #[test]
    fn cloth_roots_pin_to_the_animated_bone_above_their_cloth_node() {
        let (s, flags, fe) = skel();
        let pins = pins_of(&s, &flags, Some(&fe));
        assert_eq!(pins.len(), 1);
        assert_eq!((pins[0].bone, pins[0].anchor), (2, 1));
        // without a cloth model nothing is a plain cloth bone, so there is no anchor to fall back on
        assert!(pins_of(&s, &flags, None).is_empty());
        let mut f2 = flags.clone();
        f2[1] = FLAG_CLOTH;
        assert_eq!(pins_of(&s, &f2, None)[0].anchor, 1);
    }

    #[test]
    fn pinned_cloth_root_follows_its_anchor() {
        let (s, flags, fe) = skel();
        let pins = pins_of(&s, &flags, Some(&fe));
        let turn = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let mut frame = bind_frame(&s);
        frame[0].rot = turn;
        // the cape's own (solver-less) data is ignored
        frame[2].pos = Vec3::new(100.0, 0.0, 0.0);
        let src = Frames { frames: vec![frame.clone(), frame], additive: false };
        let a = write_core(&s, &src, "turn".into(), None, &pins);
        let t = a.tracks.iter().find(|t| t.node == 3 && t.path == "translation").unwrap();
        let r = a.tracks.iter().find(|t| t.node == 3 && t.path == "rotation").unwrap();
        let (bp, br) = bake(turn * Vec3::new(0.0, 0.0, 12.0), turn, true);
        assert!(Vec3::from_slice(&t.values[..3]).distance(bp) < 1e-5, "{:?} vs {bp:?}", &t.values[..3]);
        assert!(Quat::from_slice(&r.values[..4]).dot(br).abs() > 0.99999);
        // additive deltas are written as they are
        let mut d = vec![FrameBone { pos: Vec3::ZERO, rot: Quat::IDENTITY, scale: 1.0 }; 3];
        d[2].pos = Vec3::new(1.0, 0.0, 0.0);
        let a = write_core(&s, &Frames { frames: vec![d], additive: true }, "d".into(), None, &pins);
        let t = a.tracks.iter().find(|t| t.node == 3 && t.path == "translation").unwrap();
        assert!(Vec3::from_slice(&t.values[..3]).distance(bake(Vec3::X, Quat::IDENTITY, true).0) < 1e-6);
    }

    #[test]
    fn ag1_additive_inputs_of_a_compiled_graph() {
        let nodes = KV::Arr(vec![
            obj(vec![("_class", KV::Str("CAddUpdateNode".into())), link("m_pChild1", 6), link("m_pChild2", 1)]),
            obj(vec![("_class", KV::Str("CBlendUpdateNode".into())), ("m_children", KV::Arr(vec![obj(vec![link("m_pChild", 2)]), obj(vec![("m_nodeIndex", KV::Int(3))])]))]),
            obj(vec![("_class", KV::Str("CSequenceUpdateNode".into())), ("m_hSequence", KV::Int(1))]),
            obj(vec![("_class", KV::Str("CSubtractUpdateNode".into())), link("m_pChild1", 4)]),
            obj(vec![("_class", KV::Str("CSequenceUpdateNode".into())), ("m_hSequence", KV::Int(0))]),
            obj(vec![("_class", KV::Str("CAimMatrixUpdateNode".into())), ("m_opFixedSettings", obj(vec![("m_eBlendMode", KV::Str("AimMatrixBlendMode_Additive".into()))])), ("m_hSequence", KV::Int(2))]),
            obj(vec![("_class", KV::Str("CSequenceUpdateNode".into())), ("m_hSequence", KV::Int(3))]),
        ]);
        let root = obj(vec![("m_pSharedData", obj(vec![("m_nodes", nodes)]))]);
        let names: Vec<String> = ["idle", "@flinch", "aim", "run"].iter().map(|s| s.to_string()).collect();
        let got = ag1_additive_in(&root, &names);
        let mut got: Vec<_> = got.into_iter().collect();
        got.sort();
        assert_eq!(got, ["aim", "flinch"]);
    }

    #[test]
    fn ag1_additive_inputs_of_an_uncompiled_graph() {
        let id = |i: i64| obj(vec![("m_id", KV::Int(i))]);
        let node = |i: i64, v: KV| obj(vec![("key", id(i)), ("value", v)]);
        let nodes = KV::Arr(vec![
            node(1, obj(vec![("_class", KV::Str("CAddAnimNode".into())), ("m_baseChildID", id(4)), ("m_additiveChildID", id(2))])),
            node(2, obj(vec![("_class", KV::Str("CChoiceAnimNode".into())), ("m_children", KV::Arr(vec![obj(vec![("m_nodeID", id(3))]), obj(vec![("m_nodeID", id(0xFFFF_FFFF))])])), ("m_paramID", id(4))])),
            node(3, obj(vec![("_class", KV::Str("CSequenceAnimNode".into())), ("m_sequenceName", KV::Str("@Gesture_Wave".into()))])),
            node(4, obj(vec![("_class", KV::Str("CSequenceAnimNode".into())), ("m_sequenceName", KV::Str("idle".into()))])),
        ]);
        let root = obj(vec![("_class", KV::Str("CAnimationGraph".into())), ("m_nodes", nodes)]);
        let got: Vec<_> = ag1_additive_in(&root, &[]).into_iter().collect();
        assert_eq!(got, ["gesture_wave"]);
    }
}
