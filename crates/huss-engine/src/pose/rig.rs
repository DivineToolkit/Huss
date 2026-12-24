//! The posable skeleton (1.2.7 character.js without the three.js drawing parts).
//!
//! Model data is already in the shared space (right-handed, +Y up, League's mirror applied by the
//! adapter), so nothing here mirrors again. Maths runs in f64 like three; the GPU gets f32.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use glam::{DMat4, DQuat, DVec3, Mat4};
use huss_core::anim::Clip;
use huss_core::model::{ConstraintKind, ConstraintTarget, Model};
use regex_lite::Regex;

use super::math::*;
use super::skinfix::SkinFix;

/// A local transform.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trs {
    pub t: DVec3,
    pub r: DQuat,
    pub s: DVec3,
}

impl Trs {
    pub fn matrix(&self) -> DMat4 {
        compose(self.t, self.r, self.s)
    }
}

#[derive(Debug, Clone)]
pub struct BoneInfo {
    pub name: String,
    pub hash: u32,
    /// None: hangs off the character root.
    pub parent: Option<usize>,
    /// In bone order (three's add order).
    pub children: Vec<usize>,
}

/// The custom-pose sliders, in radians (character.js restAdjust).
/// UI degrees map as in app.js pushAdjust: head_nod = -headUp, everything else as is.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Adjust {
    pub head_turn: f64,
    pub head_nod: f64,
    pub head_tilt: f64,
    pub body_twist: f64,
    pub body_lean: f64,
    pub body_side: f64,
    pub l_arm_raise: f64,
    pub l_arm_fwd: f64,
    pub l_elbow: f64,
    pub r_arm_raise: f64,
    pub r_arm_fwd: f64,
    pub r_elbow: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Arm {
    pub shoulder: Option<usize>,
    pub elbow: Option<usize>,
    pub hand: Option<usize>,
}

#[derive(Debug, Clone, Copy)]
struct Axes {
    up: DVec3,
    right: DVec3,
    fwd: DVec3,
}

#[derive(Debug, Clone)]
struct Torso {
    base: usize,
    members: Vec<(usize, f64)>,
}

#[derive(Debug, Clone, Copy)]
struct ClothBone {
    i: usize,
    depth: u32,
    phase: f64,
}

#[derive(Debug, Clone)]
struct Driven {
    kind: ConstraintKind,
    bone: usize,
    targets: Vec<ConstraintTarget>,
    total: f64,
}

/// The mesh data CPU skinning and the delta mush need (copied from the Model).
#[derive(Debug, Clone, Default)]
pub struct SkinMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    /// Bone indices, already clamped into the skeleton.
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
}

#[derive(Debug, Clone)]
pub struct PartInfo {
    pub name: String,
    pub start_index: u32,
    pub index_count: u32,
    pub start_vertex: u32,
    pub vertex_count: u32,
    pub visible: bool,
    pub is_effect: bool,
    /// Joints that move this part (weight > 0), sorted.
    pub bones: Vec<usize>,
}

/// A second clip blended in (poseFrom's `next`): weight 0..1 into `clip` at `time`.
#[derive(Clone, Copy)]
pub struct Blend<'a> {
    pub clip: &'a Clip,
    pub time: f32,
    pub weight: f32,
}

/// Where the body is in the current pose (character.js landmarks), world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Landmarks {
    pub feet: f64,
    pub knee: f64,
    pub pelvis: f64,
    pub chest: f64,
    pub chin: f64,
    pub eyes: f64,
    pub head_top: f64,
    /// Highest point of the body (raised weapons, ears and hats included).
    pub top: f64,
    /// Middle of the body seen from above (x, z).
    pub center: (f64, f64),
    pub head: DVec3,
    /// feet to head top.
    pub height: f64,
    /// How far the body reaches from `center` along SPREAD_DIRS directions in the ground plane (direction k is the
    /// yaw k * 22.5°, the way the camera's turn is counted). Zero when not measured (only ZZZ rigs measure it).
    pub spread: [f64; SPREAD_DIRS],
    /// Lowest and highest point of the whole model (held weapons in) over the clip (`feet` / `top` when not measured).
    pub reach: (f64, f64),
    /// The yaw the hips face (0: the way the character faces at bind). Only ZZZ rigs measure it.
    pub front: Option<f64>,
}

/// Directions `Landmarks::spread` is measured along.
pub const SPREAD_DIRS: usize = 16;

impl Landmarks {
    /// Plain landmarks: no spread, reach or turn measured.
    #[allow(clippy::too_many_arguments)]
    pub fn plain(feet: f64, knee: f64, pelvis: f64, chest: f64, chin: f64, eyes: f64, head_top: f64, top: f64, center: (f64, f64), head: DVec3, height: f64) -> Self {
        Self { feet, knee, pelvis, chest, chin, eyes, head_top, top, center, head, height, spread: [0.0; SPREAD_DIRS], reach: (feet, top), front: None }
    }
}

pub struct Rig {
    pub bones: Vec<BoneInfo>,
    bind: Vec<Trs>,
    /// Current local transforms (what the pose functions edit).
    pub local: Vec<Trs>,
    world: Vec<DMat4>,
    inverse_bind: Vec<DMat4>,
    order: Vec<usize>,
    bone_by_hash: HashMap<u32, usize>,
    skin64: Vec<DMat4>,
    skin32: Vec<Mat4>,

    pub mesh: SkinMesh,
    pub parts: Vec<PartInfo>,
    deform_bones: BTreeSet<usize>,
    /// Box around every vertex at bind (min, max).
    pub bind_box: (DVec3, DVec3),
    /// Box around the visible parts at load (None when they are empty).
    pub body_box: Option<(DVec3, DVec3)>,
    /// Ground (or lowest point) to top of the visible body at load.
    pub height: f64,
    pub radius: f64,

    pub head_bone: Option<usize>,
    pub chest_bone: Option<usize>,
    pub pelvis_bone: Option<usize>,
    pub neck_bone: Option<usize>,
    pub spine_bones: Vec<usize>,
    /// [left, right] (the character's own sides).
    pub arms: [Arm; 2],
    axes: HashMap<usize, Axes>,
    torso: Option<Torso>,

    /// Current clip and time for apply_pose (Character.clip / time).
    pub clip: Option<Arc<Clip>>,
    pub time: f32,
    pub adjust: Adjust,
    tweaks: BTreeMap<usize, DQuat>,
    anim_rotation: HashMap<usize, DQuat>,
    /// Deadlock heroes (lit models): cloth sway on while sway_time is set.
    pub cloth_sway: bool,
    pub sway_time: Option<f64>,
    cloth: Option<Vec<ClothBone>>,
    driven: Vec<Driven>,
    driven_bones: HashSet<usize>,

    pairs: Vec<(usize, usize, f64)>,
    pair_joints: Vec<usize>,

    fix: Option<SkinFix>,
    fix_dirty: bool,
    /// The blend shapes moved the rest surface since the skin fix last looked at it.
    fix_morphed: bool,
    fine_pos: Vec<[f32; 3]>,
    fine_nor: Vec<[f32; 3]>,
    refined: bool,
    sample_cache: Option<(Vec<bool>, Vec<u32>)>,
    /// `model_sample`'s, the same way.
    model_cache: Option<(Vec<bool>, Vec<(u32, u32)>)>,
    scratch: Vec<[f32; 10]>,

    /// Blend shapes (face expressions), their current weights, and the first vertex plus bind
    /// positions of the span they move (the mesh holds the morphed positions there).
    morphs: Vec<huss_core::model::Morph>,
    morph_by_hash: HashMap<u32, usize>,
    morph_w: Vec<f32>,
    /// Expression overrides from the UI (blend shape index -> weight); they replace what the clip drives.
    morph_over: BTreeMap<usize, f32>,
    zzz: bool,
    morph_base: (usize, Vec<[f32; 3]>),
}

fn re(p: &str) -> Regex {
    Regex::new(&format!("(?i){p}")).expect("pose regex")
}

fn v3(a: [f32; 3]) -> DVec3 {
    DVec3::new(a[0] as f64, a[1] as f64, a[2] as f64)
}

/// Vector3.normalize (zero stays zero).
fn norm3(v: DVec3) -> DVec3 {
    let l = v.length();
    if l == 0.0 { v } else { v / l }
}

fn grow(b: &mut Option<(DVec3, DVec3)>, p: DVec3) {
    match b {
        Some((lo, hi)) => {
            *lo = lo.min(p);
            *hi = hi.max(p);
        }
        None => *b = Some((p, p)),
    }
}

fn height_radius(b: (DVec3, DVec3)) -> (f64, f64) {
    ((b.1.y - b.0.y.min(0.0)).max(1e-3), (b.1 - b.0).length() / 2.0)
}

impl Rig {
    pub fn new(model: &Model) -> Rig {
        let n = model.bones.len();
        let nv = model.positions.len();

        // ---------- bones
        let mut parent: Vec<Option<usize>> = model
            .bones
            .iter()
            .enumerate()
            .map(|(i, b)| (b.parent >= 0 && (b.parent as usize) < n && b.parent as usize != i).then_some(b.parent as usize))
            .collect();
        // a broken file could loop: such a bone hangs off the root instead
        for i in 0..n {
            let mut seen = HashSet::new();
            let mut p = parent[i];
            seen.insert(i);
            while let Some(q) = p {
                if !seen.insert(q) {
                    parent[i] = None;
                    break;
                }
                p = parent[q];
            }
        }
        let mut children = vec![Vec::new(); n];
        for i in 0..n {
            if let Some(p) = parent[i] {
                children[p].push(i);
            }
        }
        let mut order = Vec::with_capacity(n);
        let mut stack: Vec<usize> = (0..n).filter(|&i| parent[i].is_none()).rev().collect();
        while let Some(i) = stack.pop() {
            order.push(i);
            for &c in children[i].iter().rev() {
                stack.push(c);
            }
        }
        let bones: Vec<BoneInfo> = model
            .bones
            .iter()
            .enumerate()
            .map(|(i, b)| BoneInfo { name: b.name.clone(), hash: b.hash, parent: parent[i], children: children[i].clone() })
            .collect();
        let bind: Vec<Trs> = model
            .bones
            .iter()
            .map(|b| Trs {
                t: v3(b.t),
                r: DQuat::from_xyzw(b.r[0] as f64, b.r[1] as f64, b.r[2] as f64, b.r[3] as f64),
                s: v3(b.s),
            })
            .collect();
        let mut bone_by_hash = HashMap::new();
        for (i, b) in model.bones.iter().enumerate() {
            bone_by_hash.insert(b.hash, i);
        }

        // ---------- mesh
        let joints: Vec<[u16; 4]> = model
            .joints
            .iter()
            .map(|j| j.map(|b| if (b as usize) < n { b } else { 0 }))
            .collect();
        let mesh = SkinMesh {
            positions: model.positions.clone(),
            normals: model.normals.clone(),
            indices: model.indices.clone(),
            joints,
            weights: model.weights.clone(),
        };
        let skinned = n > 0 && mesh.joints.len() == nv && mesh.weights.len() == nv;
        let mut deform_bones = BTreeSet::new();
        let mut parts: Vec<PartInfo> = model
            .parts
            .iter()
            .map(|p| PartInfo {
                name: p.name.clone(),
                start_index: p.start_index,
                index_count: p.index_count,
                start_vertex: p.start_vertex,
                vertex_count: p.vertex_count,
                visible: p.visible,
                is_effect: p.is_effect,
                bones: Vec::new(),
            })
            .collect();
        if skinned {
            // the bones each vertex range leans on, ascending (a flag per bone: a tree set per vertex weight was slow)
            let used = |range: std::ops::Range<usize>| -> Vec<usize> {
                let mut on: Vec<bool> = Vec::new();
                for v in range {
                    for k in 0..4 {
                        if mesh.weights[v][k] > 0.0 {
                            let j = mesh.joints[v][k] as usize;
                            if j >= on.len() {
                                on.resize(j + 1, false);
                            }
                            on[j] = true;
                        }
                    }
                }
                on.iter().enumerate().filter(|x| *x.1).map(|x| x.0).collect()
            };
            deform_bones.extend(used(0..nv));
            for p in &mut parts {
                let end = nv.min((p.start_vertex + p.vertex_count) as usize);
                p.bones = used((p.start_vertex as usize).min(end)..end);
            }
        }

        let mut bind_box = None;
        for p in &mesh.positions {
            grow(&mut bind_box, v3(*p));
        }
        let bind_box = bind_box.unwrap_or((DVec3::ZERO, DVec3::ZERO));
        let (mut height, mut radius) = height_radius(bind_box);
        let mut body = None;
        for p in parts.iter().filter(|p| p.visible) {
            let s = (p.start_index as usize).min(mesh.indices.len());
            let e = (s + p.index_count as usize).min(mesh.indices.len());
            for &i in &mesh.indices[s..e] {
                if let Some(v) = mesh.positions.get(i as usize) {
                    grow(&mut body, v3(*v));
                }
            }
        }
        if let Some(b) = body {
            (height, radius) = height_radius(b);
        }

        // ---------- shared skin between joint pairs (poseStress)
        let mut pairs = Vec::new();
        let mut pair_joints = Vec::new();
        if skinned {
            let mut index: HashMap<(usize, usize), usize> = HashMap::new();
            let mut share: Vec<((usize, usize), f64)> = Vec::new();
            for v in 0..nv {
                let w = mesh.weights[v];
                let j = mesh.joints[v];
                for a in 0..4 {
                    let wa = w[a] as f64;
                    if wa <= 0.02 {
                        continue;
                    }
                    for b in a + 1..4 {
                        let wb = w[b] as f64;
                        let (ja, jb) = (j[a] as usize, j[b] as usize);
                        if wb <= 0.02 || ja == jb {
                            continue;
                        }
                        let key = (ja.min(jb), ja.max(jb));
                        let k = *index.entry(key).or_insert_with(|| {
                            share.push((key, 0.0));
                            share.len() - 1
                        });
                        share[k].1 += wa * wb;
                    }
                }
            }
            share.sort_by(|x, y| y.1.partial_cmp(&x.1).unwrap_or(std::cmp::Ordering::Equal));
            pairs = share.into_iter().take(300).map(|((a, b), c)| (a, b, c)).collect::<Vec<_>>();
            let mut seen = HashSet::new();
            for &(a, b, _) in &pairs {
                for j in [a, b] {
                    if seen.insert(j) {
                        pair_joints.push(j);
                    }
                }
            }
        }

        // ---------- driven joints (Deadlock constraints), parents first
        let depth = |mut i: usize| {
            let mut d = 0;
            while let Some(p) = parent[i] {
                d += 1;
                i = p;
            }
            d
        };
        let mut driven: Vec<Driven> = model
            .constraints
            .iter()
            .filter(|c| (c.bone as usize) < n && !c.targets.is_empty() && c.targets.iter().all(|t| (t.bone as usize) < n))
            .map(|c| Driven {
                kind: c.kind,
                bone: c.bone as usize,
                targets: c.targets.clone(),
                total: c.targets.iter().map(|t| t.weight as f64).sum(),
            })
            .filter(|d| d.kind == ConstraintKind::Orient || d.total.abs() >= 1e-3)
            .collect();
        driven.sort_by_key(|d| depth(d.bone));
        let driven_bones = driven.iter().map(|d| d.bone).collect();

        let mut rig = Rig {
            bones,
            local: bind.clone(),
            bind,
            world: vec![DMat4::IDENTITY; n],
            inverse_bind: vec![DMat4::IDENTITY; n],
            order,
            bone_by_hash,
            skin64: vec![DMat4::IDENTITY; n],
            skin32: vec![Mat4::IDENTITY; n],
            mesh,
            parts,
            deform_bones,
            bind_box,
            body_box: body,
            height,
            radius,
            head_bone: None,
            chest_bone: None,
            pelvis_bone: None,
            neck_bone: None,
            spine_bones: Vec::new(),
            arms: [Arm::default(); 2],
            axes: HashMap::new(),
            torso: None,
            clip: None,
            time: 0.0,
            adjust: Adjust::default(),
            tweaks: BTreeMap::new(),
            anim_rotation: HashMap::new(),
            cloth_sway: model.lit,
            sway_time: None,
            cloth: None,
            driven,
            driven_bones,
            pairs,
            pair_joints,
            fix: None,
            fix_dirty: true,
            fix_morphed: false,
            fine_pos: Vec::new(),
            fine_nor: Vec::new(),
            refined: false,
            sample_cache: None,
            model_cache: None,
            scratch: Vec::new(),
            morph_by_hash: model.morphs.iter().enumerate().map(|(i, m)| (m.hash, i)).collect(),
            morph_w: vec![0.0; model.morphs.len()],
            morph_over: BTreeMap::new(),
            zzz: model.game == "zzz",
            morph_base: {
                let span = model.morphs.iter().flat_map(|m| m.vertices.iter().copied()).filter(|&v| (v as usize) < nv);
                let lo = span.clone().min().unwrap_or(0) as usize;
                let hi = span.max().map_or(lo, |v| v as usize + 1);
                (lo, model.positions[lo..hi].to_vec())
            },
            morphs: model.morphs.clone(),
        };
        rig.update_world();
        rig.inverse_bind = rig.world.iter().map(|m| m.inverse()).collect();
        rig.update_skin();
        if skinned {
            rig.fix = Some(SkinFix::new());
        }
        rig.find_named_bones();
        rig
    }

    // ------------------------------------------------------------ named joints

    fn find_named_bones(&mut self) {
        let buff = re("buffbone");
        let find = |r: &Regex| self.bones.iter().position(|b| r.is_match(&b.name) && !buff.is_match(&b.name));
        self.head_bone = find(&re(r"^(c_|bip\d* )?head$")).or_else(|| find(&re("head")));
        self.chest_bone = find(&re(r"^(c_)?(spine|chest)\d?$")).or_else(|| find(&re("spine|chest")));
        self.pelvis_bone = find(&re("pelvis|hip"));
        self.neck_bone = find(&re("neck"));
        let sc = re("spine|chest");
        self.spine_bones = (0..self.bones.len())
            .filter(|&i| sc.is_match(&self.bones[i].name) && !buff.is_match(&self.bones[i].name))
            .take(3)
            .collect();

        // the axes each adjustable joint had at bind, where the character faces +Z
        for b in [self.head_bone, self.neck_bone].into_iter().flatten().chain(self.spine_bones.clone()) {
            if self.axes.contains_key(&b) {
                continue;
            }
            let inv = qinv(world_quat(&self.world[b]));
            self.axes.insert(
                b,
                Axes {
                    up: norm3(qrot(inv, DVec3::Y)),
                    right: norm3(qrot(inv, DVec3::X)),
                    fwd: norm3(qrot(inv, DVec3::Z)),
                },
            );
        }
        self.torso = self.find_flat_torso();

        let skip = re("buffbone|twist|snap|clav|helper|ik|target|attach|weapon");
        let side_bone = |side: &Regex, r: &Regex| {
            self.bones.iter().position(|b| side.is_match(&b.name) && r.is_match(&b.name) && !skip.is_match(&b.name))
        };
        let hand_re = re("hand|wrist");
        // "l_upperarm", "upperarm_l", or 3ds Max Biped "Bip001 L UpperArm"
        for (k, side) in [re(r"^(l|left)[_ ]|_l$|^bip\d* l "), re(r"^(r|right)[_ ]|_r$|^bip\d* r ")].iter().enumerate() {
            let shoulder = side_bone(side, &re("shoulder|upperarm|uparm|arm_upper"));
            let elbow = side_bone(side, &re("elbow|forearm|lowerarm|arm_lower"));
            let hand = elbow.and_then(|e| {
                let ch = &self.bones[e].children;
                ch.iter().copied().find(|&c| hand_re.is_match(&self.bones[c].name)).or_else(|| ch.first().copied())
            });
            self.arms[k] = Arm { shoulder, elbow, hand };
        }
    }

    /// Flat League rigs (spine, chest, neck and shoulders all hanging off the root): the body
    /// controls turn the whole upper body about the base of the spine. None for chained rigs.
    fn find_flat_torso(&self) -> Option<Torso> {
        let base = *self.spine_bones.first()?;
        let head = self.head_bone?;
        let mut p = Some(head);
        while let Some(b) = p {
            if b == base {
                return None;
            }
            p = self.bones[b].parent;
        }
        let height = |b: usize| self.world[b].w_axis.y;
        let low = height(base);
        let high = self.spine_bones.iter().map(|&b| height(b)).fold(f64::NEG_INFINITY, f64::max);
        let base_parent = self.bones[base].parent;
        let skip = re("snap|ground|world|layout|healthbar|overhead|center_loc|channel");
        let mut members = Vec::new();
        for (i, bone) in self.bones.iter().enumerate() {
            let top_level = bone.parent.is_none() || bone.parent == base_parent;
            if !top_level || Some(i) == base_parent {
                continue;
            }
            if skip.is_match(&bone.name) {
                continue;
            }
            let y = height(i);
            if y < low - 1e-3 {
                continue;
            }
            let share = if high > low { ((y - low) / (high - low)).clamp(0.0, 1.0) } else { 1.0 };
            members.push((i, share));
        }
        Some(Torso { base, members })
    }

    pub fn has_arms(&self) -> bool {
        self.arms.iter().all(|a| a.shoulder.is_some() && a.elbow.is_some())
    }

    /// True for flat rigs, where body twist/lean/side turn the upper body about the spine base.
    pub fn is_flat_torso(&self) -> bool {
        self.torso.is_some()
    }

    // ------------------------------------------------------------ accessors

    pub fn bone_count(&self) -> usize {
        self.bones.len()
    }

    pub fn bone_by_hash(&self, hash: u32) -> Option<usize> {
        self.bone_by_hash.get(&hash).copied()
    }

    pub fn world(&self, i: usize) -> DMat4 {
        self.world[i]
    }

    pub fn world_position(&self, i: usize) -> DVec3 {
        self.world[i].w_axis.truncate()
    }

    pub fn inverse_bind(&self, i: usize) -> DMat4 {
        self.inverse_bind[i]
    }

    /// boneWorld * inverseBind per bone, f32, for GPU skinning (4 weights, not renormalised).
    pub fn skin_matrices(&self) -> &[Mat4] {
        &self.skin32
    }

    pub fn bind_trs(&self, i: usize) -> Trs {
        self.bind[i]
    }

    pub fn is_driven(&self, i: usize) -> bool {
        self.driven_bones.contains(&i)
    }

    pub fn set_part_visible(&mut self, part: usize, visible: bool) {
        if let Some(p) = self.parts.get_mut(part) {
            if p.visible != visible {
                p.visible = visible;
                self.fix_dirty = true;
            }
        }
    }

    /// Call after showing / hiding parts some other way (the clean-up pass only works on what is visible).
    pub fn parts_changed(&mut self) {
        self.fix_dirty = true;
    }

    // ------------------------------------------------------------ world matrices

    pub fn update_world(&mut self) {
        for k in 0..self.order.len() {
            let i = self.order[k];
            let local = self.local[i].matrix();
            self.world[i] = match self.bones[i].parent {
                Some(p) => self.world[p] * local,
                None => local,
            };
        }
    }

    /// Updates one joint and its parents (Object3D.updateWorldMatrix(true, false)).
    fn refresh_chain(&mut self, i: usize) {
        let mut chain = vec![i];
        let mut p = self.bones[i].parent;
        while let Some(q) = p {
            chain.push(q);
            p = self.bones[q].parent;
        }
        for &b in chain.iter().rev() {
            let local = self.local[b].matrix();
            self.world[b] = match self.bones[b].parent {
                Some(p) => self.world[p] * local,
                None => local,
            };
        }
    }

    fn update_skin(&mut self) {
        for i in 0..self.bones.len() {
            let m = self.world[i] * self.inverse_bind[i];
            self.skin64[i] = m;
            self.skin32[i] = m.as_mat4();
        }
    }

    fn parent_world(&self, i: usize) -> DMat4 {
        self.bones[i].parent.map(|p| self.world[p]).unwrap_or(DMat4::IDENTITY)
    }

    // ------------------------------------------------------------ posing

    fn rest(&mut self) {
        self.local.copy_from_slice(&self.bind);
    }

    /// Put the bones where a clip has them at a moment (bones the clip does not move are left alone).
    pub fn sample_clip(&mut self, clip: &Clip, time: f32) {
        let t = time.max(0.0).min(clip.duration);
        for k in 0..clip.tracks.len() {
            let Some(&bi) = self.bone_by_hash.get(&clip.tracks[k].bone_hash) else { continue };
            let s = clip.sample(k, t);
            let b = &mut self.local[bi];
            if let Some(v) = s.t {
                b.t = v3(v);
            }
            if let Some(q) = s.r {
                b.r = DQuat::from_xyzw(q[0] as f64, q[1] as f64, q[2] as f64, q[3] as f64);
            }
            if let Some(v) = s.s {
                b.s = v3(v);
            }
        }
    }

    /// Morph weights from a clip at a moment (shapes the clip does not drive go to 0).
    fn sample_morphs(&self, clip: Option<&Clip>, time: f32, out: &mut [f32]) {
        out.fill(0.0);
        let Some(c) = clip else { return };
        let t = time.max(0.0).min(c.duration);
        for k in 0..c.morphs.len() {
            if let Some(&i) = self.morph_by_hash.get(&c.morphs[k].hash) {
                out[i] = c.sample_morph(k, t);
            }
        }
    }

    /// Sets the morph weights and rebuilds the morphed span of the mesh when they changed.
    fn set_morph_weights(&mut self, w: Vec<f32>) {
        if w == self.morph_w {
            return;
        }
        let (lo, base) = (self.morph_base.0, &self.morph_base.1);
        let span = &mut self.mesh.positions[lo..lo + base.len()];
        span.copy_from_slice(base);
        for (m, &k) in self.morphs.iter().zip(&w) {
            if k.abs() < 1e-4 {
                continue;
            }
            for (&v, d) in m.vertices.iter().zip(&m.deltas) {
                if let Some(p) = span.get_mut((v as usize).wrapping_sub(lo)) {
                    p[0] += d[0] * k;
                    p[1] += d[1] * k;
                    p[2] += d[2] * k;
                }
            }
        }
        self.morph_w = w;
        self.fix_morphed = true;
    }

    /// The morphed span of the mesh (first vertex, positions) to draw in place of the bind ones;
    /// None when the model has no blend shapes.
    pub fn morphed(&self) -> Option<(usize, &[[f32; 3]])> {
        let (lo, n) = (self.morph_base.0, self.morph_base.1.len());
        (n > 0).then(|| (lo, &self.mesh.positions[lo..lo + n]))
    }

    /// Names of the model's blend shapes, in index order.
    pub fn morph_names(&self) -> Vec<&str> {
        self.morphs.iter().map(|m| m.name.as_str()).collect()
    }

    /// Replaces the expression overrides: `(name, weight)` pairs; unknown names are skipped. Re-pose afterwards.
    pub fn set_morph_overrides(&mut self, over: &[(String, f32)]) {
        self.morph_over.clear();
        for (n, k) in over {
            if let Some(i) = self.morphs.iter().position(|m| &m.name == n) {
                self.morph_over.insert(i, if self.zzz { k.max(0.0) } else { *k });
            }
        }
    }

    /// The expression overrides as `(name, weight)`.
    pub fn morph_overrides(&self) -> Vec<(&str, f32)> {
        self.morph_over.iter().map(|(&i, &k)| (self.morphs[i].name.as_str(), k)).collect()
    }

    /// Current weight per blend shape name (for tools and tests).
    pub fn morph_weights(&self) -> impl Iterator<Item = (&str, f32)> {
        self.morphs.iter().zip(&self.morph_w).map(|(m, &w)| (m.name.as_str(), w))
    }

    /// Bind pose + `self.clip` at `self.time` + adjustments and tweaks (Character.applyPose).
    pub fn apply_pose(&mut self) {
        let clip = self.clip.clone();
        self.pose_from(clip.as_deref(), self.time, None);
    }

    /// Pose from any clip at any moment, optionally part-way into a second clip (Character.poseFrom).
    /// Leaves world matrices and skin matrices up to date.
    pub fn pose_from(&mut self, clip: Option<&Clip>, time: f32, next: Option<Blend>) {
        self.rest();
        if let Some(c) = clip {
            self.sample_clip(c, time);
        }
        if !self.morphs.is_empty() {
            let mut w = vec![0.0; self.morphs.len()];
            self.sample_morphs(clip, time, &mut w);
            if let Some(nx) = next.as_ref().filter(|n| n.weight > 0.0) {
                let mut w2 = vec![0.0; w.len()];
                self.sample_morphs(Some(nx.clip), nx.time, &mut w2);
                let k = nx.weight.min(1.0);
                for (a, b) in w.iter_mut().zip(&w2) {
                    *a += (b - *a) * k;
                }
            }
            for (&i, &k) in &self.morph_over {
                if let Some(a) = w.get_mut(i) {
                    *a = k;
                }
            }
            if self.zzz {
                // skowt.cc's viewer, and so the game's face, applies a blend shape from 0 up; the clips' curves
                // dip below it (eye open -0.23, mouth -0.56) and following them pulls the lids out of shape
                for a in w.iter_mut() {
                    *a = a.max(0.0);
                }
            }
            self.set_morph_weights(w);
        }
        if let Some(nx) = next.filter(|n| n.weight > 0.0) {
            // three keeps the first pose in Float32Arrays
            let mut saved = std::mem::take(&mut self.scratch);
            saved.clear();
            saved.extend(self.local.iter().map(|b| {
                [b.t.x as f32, b.t.y as f32, b.t.z as f32, b.r.x as f32, b.r.y as f32, b.r.z as f32, b.r.w as f32, b.s.x as f32, b.s.y as f32, b.s.z as f32]
            }));
            self.rest();
            self.sample_clip(nx.clip, nx.time);
            let w = (nx.weight as f64).min(1.0);
            let u = 1.0 - w;
            for (b, p) in self.local.iter_mut().zip(&saved) {
                let f = |k: usize| p[k] as f64;
                b.t = DVec3::new(f(0) * u + b.t.x * w, f(1) * u + b.t.y * w, f(2) * u + b.t.z * w);
                b.s = DVec3::new(f(7) * u + b.s.x * w, f(8) * u + b.s.y * w, f(9) * u + b.s.z * w);
                b.r = slerp(DQuat::from_xyzw(f(3), f(4), f(5), f(6)), b.r, w);
            }
            self.scratch = saved;
        }
        if self.cloth_sway {
            if let Some(t) = self.sway_time {
                self.apply_sway(t);
            }
        }
        self.apply_adjust();
        self.apply_tweaks(false);
        self.apply_driven();
        self.update_world();
        self.update_skin();
    }

    fn turn(&mut self, bone: Option<usize>, yaw: f64, pitch: f64, roll: f64) {
        let Some(b) = bone else { return };
        let Some(ax) = self.axes.get(&b).copied() else { return };
        let q = &mut self.local[b].r;
        if yaw != 0.0 && !yaw.is_nan() {
            *q = qmul(*q, axis_angle(ax.up, yaw));
        }
        if pitch != 0.0 && !pitch.is_nan() {
            *q = qmul(*q, axis_angle(ax.right, pitch));
        }
        if roll != 0.0 && !roll.is_nan() {
            *q = qmul(*q, axis_angle(ax.fwd, roll));
        }
    }

    /// Twist / lean / side-bend of a flat rig: turn each upper-body joint about the base of the spine.
    fn bend_torso(&mut self, twist: f64, lean: f64, side: f64) {
        if twist == 0.0 && lean == 0.0 && side == 0.0 {
            return;
        }
        let Some(torso) = self.torso.clone() else { return };
        let Some(ax) = self.axes.get(&torso.base).copied() else { return };
        self.update_world();
        let wq = world_quat(&self.world[torso.base]);
        let (up, right, fwd) = (qrot(wq, ax.up), qrot(wq, ax.right), qrot(wq, ax.fwd));
        let pivot = self.world[torso.base].w_axis.truncate();
        for &(bone, share) in &torso.members {
            if share <= 0.0 {
                continue;
            }
            let q = qmul(qmul(axis_angle(up, twist * share), axis_angle(right, lean * share)), axis_angle(fwd, side * share));
            let mut m = DMat4::from_translation(pivot) * compose(DVec3::ZERO, q, DVec3::ONE) * DMat4::from_translation(-pivot);
            m *= self.world[bone];
            if let Some(p) = self.bones[bone].parent {
                m = self.world[p].inverse() * m;
            }
            let (t, r, s) = decompose(&m);
            self.local[bone] = Trs { t, r, s };
        }
    }

    /// Turn a joint about a world-space axis, whatever its parents are doing.
    fn world_spin(&mut self, bone: usize, axis: DVec3, angle: f64) {
        self.refresh_chain(bone);
        let wq = world_quat(&self.world[bone]);
        let q = axis_angle(axis, angle);
        self.local[bone].r = qmul(self.local[bone].r, qmul(qmul(qinv(wq), q), wq));
        self.update_world();
    }

    fn dir(&self, from: usize, to: usize) -> DVec3 {
        norm3(self.world[to].w_axis.truncate() - self.world[from].w_axis.truncate())
    }

    /// Upper arm up / forward and elbow fold, from wherever the arm currently points.
    fn apply_arm(&mut self, arm: Arm, raise: f64, forward: f64, bend: f64) {
        let (Some(sh), Some(el)) = (arm.shoulder, arm.elbow) else { return };
        let nz = |x: f64| x != 0.0 && !x.is_nan();
        if !nz(raise) && !nz(forward) && !nz(bend) {
            return;
        }
        if nz(raise) {
            let axis = self.dir(sh, el).cross(DVec3::Y);
            if axis.length_squared() > 1e-8 {
                self.world_spin(sh, norm3(axis), raise);
            }
        }
        if nz(forward) {
            let axis = self.dir(sh, el).cross(DVec3::Z);
            if axis.length_squared() > 1e-8 {
                self.world_spin(sh, norm3(axis), forward);
            }
        }
        if let (true, Some(hand)) = (nz(bend), arm.hand) {
            let upper = self.dir(sh, el);
            let fore = self.dir(el, hand);
            let mut axis = upper.cross(fore); // the plane the elbow already bends in
            if axis.length_squared() < 1e-4 {
                axis = fore.cross(DVec3::Z); // straight arm: fold it forward
            }
            if axis.length_squared() > 1e-8 {
                self.world_spin(el, norm3(axis), bend);
            }
        }
    }

    /// Head, torso and arm adjustments, on top of the animation frame.
    fn apply_adjust(&mut self) {
        let a = self.adjust;
        let n = self.spine_bones.len().max(1) as f64;
        if self.torso.is_some() {
            self.bend_torso(a.body_twist, a.body_lean, a.body_side);
        } else {
            for b in self.spine_bones.clone() {
                self.turn(Some(b), a.body_twist / n, a.body_lean / n, a.body_side / n);
            }
        }
        let share = if self.neck_bone.is_some() && self.neck_bone != self.head_bone { 0.35 } else { 0.0 };
        if share != 0.0 {
            self.turn(self.neck_bone, a.head_turn * share, a.head_nod * share, a.head_tilt * share);
        }
        self.turn(self.head_bone, a.head_turn * (1.0 - share), a.head_nod * (1.0 - share), a.head_tilt * (1.0 - share));
        let any = [a.l_arm_raise, a.l_arm_fwd, a.l_elbow, a.r_arm_raise, a.r_arm_fwd, a.r_elbow].iter().any(|&x| x != 0.0 && !x.is_nan());
        if any {
            self.update_world();
            self.apply_arm(self.arms[0], a.l_arm_raise, a.l_arm_fwd, a.l_elbow);
            self.apply_arm(self.arms[1], a.r_arm_raise, a.r_arm_fwd, a.r_elbow);
        }
    }

    /// Cloth sway for Deadlock heroes: every chain of cloth joints swings on its own phase,
    /// a slow wave running from root to tip. Depends on time alone.
    fn apply_sway(&mut self, t: f64) {
        if self.cloth.is_none() {
            let cloth_re = re(r"(coat|cape|cloak|cloth|skirt|tail|robe|scarf|tassel|ribbon|ponytail|braid|sash|hair|flap|drape|tie_|necktie|apron|belt_?(?:end|tip))");
            let skip = re("iktarget|_end$|end_|helper|twist|root");
            let is_cloth = |b: Option<usize>| b.is_some_and(|b| cloth_re.is_match(&self.bones[b].name) && !skip.is_match(&self.bones[b].name));
            let mut list = Vec::new();
            for i in 0..self.bones.len() {
                if !is_cloth(Some(i)) {
                    continue;
                }
                let (mut depth, mut top) = (1u32, i);
                while is_cloth(self.bones[top].parent) {
                    depth += 1;
                    top = self.bones[top].parent.unwrap();
                }
                let mut h: u32 = 0;
                for c in self.bones[top].name.encode_utf16() {
                    h = h.wrapping_mul(31).wrapping_add(c as u32);
                }
                list.push(ClothBone { i, depth, phase: (h % 1000) as f64 / 1000.0 * std::f64::consts::PI * 2.0 });
            }
            self.cloth = Some(list);
        }
        let d = std::f64::consts::PI / 180.0;
        let cloth = self.cloth.take().unwrap_or_default();
        for c in &cloth {
            let lag = c.depth as f64 * 0.55;
            let swing = (t * 2.3 + c.phase - lag).sin() * 3.5 + (t * 3.7 + c.phase * 1.7 - lag).sin() * 1.5;
            let sway = (t * 1.6 + c.phase * 0.6 - lag).sin() * 2.5;
            let q = euler_xyz(swing * d, 0.0, sway * d);
            self.local[c.i].r = qmul(self.local[c.i].r, q);
        }
        self.cloth = Some(cloth);
    }

    fn apply_tweaks(&mut self, driven_ones: bool) {
        for (&i, &q) in &self.tweaks {
            if i >= self.local.len() || self.driven_bones.contains(&i) != driven_ones {
                continue;
            }
            self.anim_rotation.insert(i, self.local[i].r);
            self.local[i].r = qmul(self.local[i].r, q);
        }
    }

    /// Joints the game turns or moves to follow other joints (Deadlock constraints), parents first.
    fn apply_driven(&mut self) {
        if self.driven.is_empty() {
            return;
        }
        self.update_world();
        for k in 0..self.driven.len() {
            let b = self.driven[k].bone;
            if let Some(p) = self.bones[b].parent {
                self.refresh_chain(p);
            }
            for t in 0..self.driven[k].targets.len() {
                let tb = self.driven[k].targets[t].bone as usize;
                self.refresh_chain(tb);
            }
            let d = &self.driven[k];
            match d.kind {
                ConstraintKind::Orient => {
                    let t = &d.targets[0];
                    let wq = world_quat(&self.world[t.bone as usize]);
                    let pq = self.bones[b].parent.map(|p| world_quat(&self.world[p])).unwrap_or(DQuat::IDENTITY);
                    let off = DQuat::from_xyzw(t.q[0] as f64, t.q[1] as f64, t.q[2] as f64, t.q[3] as f64);
                    self.local[b].r = qnorm(qmul(qmul(qinv(pq), wq), off));
                }
                ConstraintKind::Point => {
                    let mut acc = DVec3::ZERO;
                    for t in &d.targets {
                        acc += xform(&self.world[t.bone as usize], v3(t.v)) * (t.weight as f64 / d.total);
                    }
                    self.local[b].t = xform(&self.parent_world(b).inverse(), acc);
                }
            }
        }
        self.apply_tweaks(true);
    }

    // ------------------------------------------------------------ tweaks (joint gizmo)

    /// The user's joint turns (bone -> rotation on top of the animation).
    pub fn tweaks(&self) -> &BTreeMap<usize, DQuat> {
        &self.tweaks
    }

    pub fn set_tweaks(&mut self, tweaks: BTreeMap<usize, DQuat>) {
        self.tweaks = tweaks;
    }

    /// Before a gizmo starts rotating a bone: makes sure the bone has a tweak slot.
    pub fn begin_tweak(&mut self, bone: usize) {
        if bone < self.local.len() && !self.tweaks.contains_key(&bone) {
            self.tweaks.insert(bone, DQuat::IDENTITY);
            self.anim_rotation.insert(bone, self.local[bone].r);
        }
    }

    /// The gizmo set the bone's local rotation: store it relative to the animation (commitTweak),
    /// and update the world and skin matrices.
    pub fn commit_tweak(&mut self, bone: usize, local_rotation: DQuat) {
        let Some(&base) = self.anim_rotation.get(&bone) else { return };
        self.begin_tweak(bone);
        self.local[bone].r = local_rotation;
        self.tweaks.insert(bone, qnorm(qmul(qinv(base), local_rotation)));
        self.update_world();
        self.update_skin();
    }

    /// Forgets one tweak (or all with None) and re-poses (clearTweak).
    pub fn clear_tweak(&mut self, bone: Option<usize>) {
        match bone {
            Some(b) => {
                self.tweaks.remove(&b);
            }
            None => self.tweaks.clear(),
        }
        self.apply_pose();
    }

    /// Head turn / nod (radians) that point the face at a world position; None without a head joint.
    pub fn aim_head_at(&mut self, point: DVec3) -> Option<(f64, f64)> {
        let head = self.head_bone?;
        let ax = *self.axes.get(&head)?;
        let saved = self.adjust;
        self.adjust.head_turn = 0.0;
        self.adjust.head_nod = 0.0;
        self.apply_pose();
        let w = world_quat(&self.world[head]);
        let (r, u, f) = (qrot(w, ax.right), qrot(w, ax.up), qrot(w, ax.fwd));
        let d = norm3(point - self.world_position(head));
        self.adjust = saved;
        self.apply_pose();
        let clamp = |v: f64, m: f64| v.clamp(-m, m);
        Some((clamp(d.dot(r).atan2(d.dot(f)), 1.2), clamp(-clamp(d.dot(u), 1.0).asin(), 0.7)))
    }

    // ------------------------------------------------------------ skinning on the CPU

    /// One vertex skinned with the current pose (three SkinnedMesh.getVertexPosition).
    pub fn skinned_position(&self, v: usize) -> DVec3 {
        let p = v3(self.mesh.positions[v]);
        if self.bones.is_empty() || self.mesh.weights.len() <= v {
            return p;
        }
        let mut out = DVec3::ZERO;
        let (j, w) = (self.mesh.joints[v], self.mesh.weights[v]);
        for k in 0..4 {
            if w[k] != 0.0 {
                out += xform(&self.skin64[j[k] as usize], p) * w[k] as f64;
            }
        }
        out
    }

    /// Every vertex position and normal skinned on the CPU the way the GPU does it (linear blend,
    /// weights as stored). Normals are turned by the skin matrices and normalised.
    pub fn skin_cpu(&self, positions: &mut Vec<[f32; 3]>, normals: &mut Vec<[f32; 3]>) {
        let n = self.mesh.positions.len();
        positions.clear();
        normals.clear();
        for v in 0..n {
            let p = self.skinned_position(v);
            positions.push([p.x as f32, p.y as f32, p.z as f32]);
            let a = self.mesh.normals.get(v).map(|x| v3(*x)).unwrap_or(DVec3::Y);
            let mut q = a;
            if !self.bones.is_empty() && self.mesh.weights.len() > v {
                q = DVec3::ZERO;
                let (j, w) = (self.mesh.joints[v], self.mesh.weights[v]);
                for k in 0..4 {
                    if w[k] != 0.0 {
                        q += self.skin64[j[k] as usize].transform_vector3(a) * w[k] as f64;
                    }
                }
            }
            let q = norm3(q);
            normals.push([q.x as f32, q.y as f32, q.z as f32]);
        }
    }

    // ------------------------------------------------------------ delta mush ("Smooth bends")

    /// Cleans up the skin for the current pose. strength <= 0.001 switches back to plain skinning
    /// and returns false. When it returns true, `refined_mesh()` holds the positions and normals to draw
    /// (an unskinned copy of the mesh).
    pub fn refine(&mut self, strength: f64) -> bool {
        let Some(fix) = self.fix.as_mut() else {
            self.refined = false;
            return false;
        };
        if strength <= 0.001 {
            self.refined = false;
            return false;
        }
        if self.fix_dirty {
            self.fix_dirty = false;
            let ranges: Vec<(usize, usize)> =
                self.parts.iter().filter(|p| p.visible).map(|p| (p.start_index as usize, p.index_count as usize)).collect();
            fix.build(&self.mesh, &ranges);
            self.fix_morphed = false;
        }
        if self.fix_morphed {
            // the smooth bends remember the rest surface's detail; with the face's blend shapes moving it the
            // detail must be the one of this moment, else the smoothing undoes the shapes (lids stay open)
            self.fix_morphed = false;
            if self.zzz {
                fix.rest_changed(&self.mesh);
            }
        }
        let n = self.mesh.positions.len();
        if self.fine_pos.len() != n {
            self.fine_pos = self.mesh.positions.clone();
            self.fine_nor = self.mesh.normals.clone();
            self.fine_nor.resize(n, [0.0, 1.0, 0.0]);
        }
        fix.compute(&self.mesh, &self.skin32, &mut self.fine_pos, &mut self.fine_nor, strength);
        self.refined = true;
        true
    }

    pub fn show_refined(&mut self, on: bool) {
        self.refined = on && self.fix.is_some() && !self.fine_pos.is_empty();
    }

    pub fn refined(&self) -> bool {
        self.refined
    }

    /// The smoothed positions and normals while refined.
    pub fn refined_mesh(&self) -> Option<(&[[f32; 3]], &[[f32; 3]])> {
        self.refined.then_some((&self.fine_pos[..], &self.fine_nor[..]))
    }

    /// The delta mush itself, e.g. to change its iteration count.
    pub fn skin_fix_mut(&mut self) -> Option<&mut SkinFix> {
        self.fix_dirty = true;
        self.fix.as_mut()
    }

    // ------------------------------------------------------------ measuring the pose

    /// How hard the current pose strains the skin: joints that share a lot of skin and are turned
    /// far apart score high.
    pub fn pose_stress(&self) -> f64 {
        if self.pairs.is_empty() {
            return 0.0;
        }
        let mut q: HashMap<usize, DQuat> = HashMap::with_capacity(self.pair_joints.len());
        for &i in &self.pair_joints {
            q.insert(i, quat_from_rot(&self.skin64[i]));
        }
        let mut total = 0.0;
        for &(a, b, c) in &self.pairs {
            let ang = 2.0 * q[&a].dot(q[&b]).abs().min(1.0).acos();
            total += c * ang * ang;
        }
        total
    }

    /// Joints that deform at least one visible part (or every deforming joint).
    pub fn active_bones(&self) -> BTreeSet<usize> {
        let mut out = BTreeSet::new();
        for p in self.parts.iter().filter(|p| p.visible) {
            out.extend(p.bones.iter().copied());
        }
        if out.is_empty() { self.deform_bones.clone() } else { out }
    }

    /// World-space bounds of the current pose from the skinning joints, grown by 6% of the height.
    pub fn pose_bounds(&self) -> (DVec3, DVec3) {
        if self.bones.is_empty() {
            return self.bind_box;
        }
        let mut b = None;
        for i in self.active_bones() {
            grow(&mut b, self.world_position(i));
        }
        match b {
            None => self.bind_box,
            Some((lo, hi)) => {
                let e = DVec3::splat(self.height * 0.06);
                (lo - e, hi + e)
            }
        }
    }

    /// Vertex indices of the visible body parts (effects left out), at most `max`, evenly spread.
    pub fn body_sample(&mut self, max: usize) -> &[u32] {
        let key: Vec<bool> = self.parts.iter().map(|p| p.visible && !p.is_effect).collect();
        if self.sample_cache.as_ref().is_some_and(|(k, _)| *k == key) {
            return &self.sample_cache.as_ref().unwrap().1;
        }
        let nv = self.mesh.positions.len();
        // a held weapon (ZZZ's swords on "Skn_R_Wpn_01" and the like, or whatever hangs off a biped's prop bone,
        // "Bip001 Prop1", ZZZ) reaches past the body: it is no measure of it
        let zzz = self.zzz;
        let own: Vec<bool> = self.bones.iter().map(|b| {
            let l = b.name.to_lowercase();
            l.contains("wpn") || l.contains("weapon") || zzz && l.split(' ').any(|w| w.strip_prefix("prop").is_some_and(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit())))
        }).collect();
        let weapon: Vec<bool> = (0..self.bones.len())
            .map(|b| std::iter::successors(Some(b), |&x| self.bones[x].parent.filter(|_| zzz)).take(self.bones.len()).any(|x| own[x]))
            .collect();
        let held = |v: usize| self.mesh.joints.get(v).zip(self.mesh.weights.get(v)).is_some_and(|(j, w)| {
            let k = (0..4).max_by(|&a, &c| w[a].total_cmp(&w[c])).unwrap_or(0);
            w[k] > 0.0 && weapon.get(j[k] as usize).copied().unwrap_or(false)
        });
        let pick = |test: &dyn Fn(&PartInfo) -> bool| {
            let mut seen = vec![false; nv];
            let mut list = Vec::new();
            for p in &self.parts {
                if !test(p) {
                    continue;
                }
                let s = (p.start_index as usize).min(self.mesh.indices.len());
                let e = (s + p.index_count as usize).min(self.mesh.indices.len());
                for &v in &self.mesh.indices[s..e] {
                    if (v as usize) < nv && !seen[v as usize] && !held(v as usize) {
                        seen[v as usize] = true;
                        list.push(v);
                    }
                }
            }
            list
        };
        let mut list = pick(&|p| p.visible && !p.is_effect);
        if list.is_empty() {
            list = pick(&|p| p.visible);
        }
        if list.is_empty() {
            list = pick(&|_| true);
        }
        // ZZZ: the body is what hangs under the pelvis; a prop on a branch of its own (a weapon with its own bones, a
        // mech, a seat) is no measure of it either, wherever a clip puts it (kept when most of the model is such)
        if let Some(pelvis) = self.pelvis_bone.filter(|_| self.zzz) {
            let under = |b: usize| std::iter::successors(Some(b), |&x| self.bones[x].parent).take(self.bones.len()).any(|x| x == pelvis);
            let body: Vec<bool> = (0..self.bones.len()).map(under).collect();
            let on_body = |v: u32| self.mesh.joints.get(v as usize).zip(self.mesh.weights.get(v as usize)).is_none_or(|(j, w)| {
                let k = (0..4).max_by(|&a, &c| w[a].total_cmp(&w[c])).unwrap_or(0);
                body.get(j[k] as usize).copied().unwrap_or(true)
            });
            let kept: Vec<u32> = list.iter().copied().filter(|&v| on_body(v)).collect();
            if kept.len() * 2 >= list.len() {
                list = kept;
            }
        }
        let step = list.len().div_ceil(max.max(1)).max(1);
        let sample: Vec<u32> = list.into_iter().step_by(step).collect();
        self.sample_cache = Some((key, sample));
        &self.sample_cache.as_ref().unwrap().1
    }

    /// Vertex indices of the whole visible model (effects left out, held weapons in), at most `max`, evenly spread,
    /// each with its part: what a framing of the whole model has to hold.
    pub fn model_sample(&mut self, max: usize) -> &[(u32, u32)] {
        let key: Vec<bool> = self.parts.iter().map(|p| p.visible && !p.is_effect).collect();
        if self.model_cache.as_ref().is_none_or(|(k, _)| *k != key) {
            let nv = self.mesh.positions.len();
            let mut seen = vec![false; nv];
            let mut list = Vec::new();
            for (pi, p) in self.parts.iter().enumerate().filter(|(_, p)| p.visible && !p.is_effect) {
                let s = (p.start_index as usize).min(self.mesh.indices.len());
                let e = (s + p.index_count as usize).min(self.mesh.indices.len());
                for &v in &self.mesh.indices[s..e] {
                    if (v as usize) < nv && !seen[v as usize] {
                        seen[v as usize] = true;
                        list.push((v, pi as u32));
                    }
                }
            }
            let step = list.len().div_ceil(max.max(1)).max(1);
            self.model_cache = Some((key, list.into_iter().step_by(step).collect()));
        }
        &self.model_cache.as_ref().unwrap().1
    }

    /// Reference body every framing is designed on (Pool Party Briar), heights from feet (0) to head top (1).
    pub const REF_KNEE: f64 = 0.332;
    pub const REF_PELVIS: f64 = 0.616;
    pub const REF_CHEST: f64 = 0.716;
    pub const REF_CHIN: f64 = 0.798;
    pub const REF_EYES: f64 = 0.899;
    /// Briar's head top as a share of the height her video moves were tuned on: 193 / 203.
    pub const REF_HEADTOP: f64 = 0.951;

    /// Where the body is in the current pose, measured from the visible body itself (character.js landmarks).
    pub fn landmarks(&mut self) -> Landmarks {
        let sample = self.body_sample(5000).to_vec();
        let n = sample.len();
        let mut xs = Vec::with_capacity(n);
        let mut ys = Vec::with_capacity(n);
        let mut zs = Vec::with_capacity(n);
        for &v in &sample {
            let p = self.skinned_position(v as usize);
            xs.push(p.x as f32);
            ys.push(p.y as f32);
            zs.push(p.z as f32);
        }
        if self.zzz {
            main_cluster(&mut xs, &mut ys, &mut zs, self.height * 0.5);
        }
        let n = xs.len();
        let pct = |arr: &[f32], q: f64| -> f64 {
            if arr.is_empty() {
                return f64::NAN;
            }
            let mut s = arr.to_vec();
            s.sort_by(|a, b| a.total_cmp(b));
            let i = js_round(q * (s.len() - 1) as f64).max(0.0).min((s.len() - 1) as f64) as usize;
            s[i] as f64
        };
        let feet = pct(&ys, 0.005);
        let top = pct(&ys, 0.995);
        let center = (pct(&xs, 0.5), pct(&zs, 0.5));
        let span = (top - feet).max(1e-3);
        let y = |b: Option<usize>| b.map(|b| self.world[b].w_axis.y).unwrap_or(f64::NAN);
        let in_body = |h: f64| h.is_finite() && h > feet && h < top + span * 0.05;

        let head = self.head_bone.filter(|&h| in_body(y(Some(h)))).map(|h| self.world_position(h));
        let mut head_top = top;
        if let Some(h) = head {
            let r = span * 0.2;
            let near: Vec<f32> = (0..n)
                .filter(|&i| ys[i] as f64 > h.y && (xs[i] as f64 - h.x).hypot(zs[i] as f64 - h.z) < r)
                .map(|i| ys[i])
                .collect();
            if near.len() > 10 {
                head_top = pct(&near, 0.998);
            }
        }
        let hh = (head_top - feet).max(1e-3);
        let at = |k: f64| feet + k * hh;
        let mut chin = if in_body(y(self.neck_bone)) {
            y(self.neck_bone)
        } else if let Some(h) = head {
            h.y
        } else {
            at(Self::REF_CHIN)
        };
        let mut pelvis = if in_body(y(self.pelvis_bone)) { y(self.pelvis_bone) } else { at(Self::REF_PELVIS) };
        if !(chin > feet + 0.4 * hh && chin < head_top) {
            chin = at(Self::REF_CHIN);
        }
        if !(pelvis > feet + 0.15 * hh && pelvis < chin - 0.1 * hh) {
            pelvis = at(Self::REF_PELVIS);
        }
        let chest = pelvis + (chin - pelvis) * ((Self::REF_CHEST - Self::REF_PELVIS) / (Self::REF_CHIN - Self::REF_PELVIS));
        let knee = feet + (pelvis - feet) * (Self::REF_KNEE / Self::REF_PELVIS);
        let eyes = chin + (head_top - chin) * ((Self::REF_EYES - Self::REF_CHIN) / (1.0 - Self::REF_CHIN));
        let top = top.max(head_top);
        let mut spread = [0.0; SPREAD_DIRS];
        let mut reach = (feet, top);
        let mut front = None;
        if self.zzz {
            // the whole model (held weapons too) in its main group: how far it reaches each way. A part counts when
            // it touches the body (some point of it within a tenth of the body's height of the body's box): a weapon
            // in hand, a seat under her; not one the clip leaves lying away from her (a spear on the floor a metre
            // off), nor one the bind pose lays out beside her
            let g = 0.1 * hh;
            let (bx, bz) = ((pct(&xs, 0.005) - g, pct(&xs, 0.995) + g), (pct(&zs, 0.005) - g, pct(&zs, 0.995) + g));
            let (by0, by1) = (feet - g, top + g);
            let mut parts: std::collections::BTreeMap<u32, (bool, Vec<DVec3>)> = std::collections::BTreeMap::new();
            for (v, pi) in self.model_sample(8000).to_vec() {
                // (a piece the clip shrinks to nothing is not there to frame)
                if let (Some(j), Some(w)) = (self.mesh.joints.get(v as usize), self.mesh.weights.get(v as usize))
                    && (0..4).all(|k| w[k] <= 0.0 || self.skin64.get(j[k] as usize).is_none_or(|m| m.x_axis.truncate().length() < 0.01))
                {
                    continue;
                }
                let p = self.skinned_position(v as usize);
                let e = parts.entry(pi).or_default();
                e.0 |= p.x >= bx.0 && p.x <= bx.1 && p.z >= bz.0 && p.z <= bz.1 && p.y >= by0 && p.y <= by1;
                e.1.push(p);
            }
            let (mut mx, mut my, mut mz) = (Vec::new(), Vec::new(), Vec::new());
            for p in parts.into_values().filter(|e| e.0).flat_map(|e| e.1) {
                mx.push(p.x as f32);
                my.push(p.y as f32);
                mz.push(p.z as f32);
            }
            main_cluster(&mut mx, &mut my, &mut mz, self.height * 0.5);
            for (k, s) in spread.iter_mut().enumerate() {
                let (sx, cz) = (k as f64 * std::f64::consts::TAU / SPREAD_DIRS as f64).sin_cos();
                *s = (0..mx.len()).map(|i| (mx[i] as f64 - center.0) * sx + (mz[i] as f64 - center.1) * cz).fold(0.0, f64::max);
            }
            let lo = my.iter().fold(f32::INFINITY, |a, &b| a.min(b)) as f64;
            let hi = my.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b)) as f64;
            if lo <= hi {
                reach = (feet.min(lo), top.max(hi));
            }
            front = self.hips_turn();
        }
        Landmarks {
            feet,
            knee,
            pelvis,
            chest,
            chin,
            eyes,
            head_top,
            top,
            center,
            head: head.unwrap_or(DVec3::new(center.0, (chin + head_top) / 2.0, center.1)),
            height: hh,
            spread,
            reach,
            front,
        }
    }

    /// The yaw the hips face in the current pose (the character faces +Z, yaw 0, at bind); None without hips or when
    /// they point up or down.
    fn hips_turn(&self) -> Option<f64> {
        let p = self.pelvis_bone?;
        let turn = self.world[p] * self.inverse_bind[p];
        let f = turn.transform_vector3(DVec3::Z);
        (f.x.hypot(f.z) >= 0.3).then(|| f.x.atan2(f.z))
    }

    /// `landmarks`, with the body's spread and reach taken over the whole current clip (sampled at 12 times), so a
    /// framing built on them holds the model while it plays. The pose is put back as it was. Other games' rigs get
    /// `landmarks` alone.
    pub fn framing_landmarks(&mut self) -> Landmarks {
        let mut l = self.landmarks();
        let Some(clip) = self.clip.clone().filter(|c| self.zzz && c.duration >= 0.1) else { return l };
        let (now, local, morph) = (self.time, self.local.clone(), self.morph_w.clone());
        for i in 0..12 {
            self.time = clip.duration * i as f32 / 12.0;
            self.apply_pose();
            let m = self.landmarks();
            let (dx, dz) = (m.center.0 - l.center.0, m.center.1 - l.center.1);
            for (k, s) in l.spread.iter_mut().enumerate() {
                let (sx, cz) = (k as f64 * std::f64::consts::TAU / SPREAD_DIRS as f64).sin_cos();
                *s = s.max(m.spread[k] + dx * sx + dz * cz);
            }
            l.reach = (l.reach.0.min(m.reach.0), l.reach.1.max(m.reach.1));
        }
        self.time = now;
        self.local = local;
        if !self.morphs.is_empty() {
            self.set_morph_weights(morph);
        }
        self.update_world();
        self.update_skin();
        l
    }
}

/// Keeps the main group of body points (x, y, z kept in step): sorted by distance from the middle point, the points
/// past the first empty shell wider than `gap` go, when the ones before it are most of the body. ZZZ clips stage an
/// agent away from parts they leave behind (Velina's fan a dozen metres below her in Main menu, Seed's scooter at
/// the scene origin while she sits on the mech): those are not in the game's picture.
fn main_cluster(xs: &mut Vec<f32>, ys: &mut Vec<f32>, zs: &mut Vec<f32>, gap: f64) {
    let n = xs.len();
    if n < 8 || !(gap > 0.0) {
        return;
    }
    let mid = |a: &[f32]| {
        let mut s = a.to_vec();
        s.sort_by(|p, q| p.total_cmp(q));
        s[s.len() / 2] as f64
    };
    let (mx, my, mz) = (mid(xs), mid(ys), mid(zs));
    let d: Vec<f64> = (0..n).map(|i| DVec3::new(xs[i] as f64 - mx, ys[i] as f64 - my, zs[i] as f64 - mz).length()).collect();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| d[a].total_cmp(&d[b]));
    let Some(cut) = (n / 2..n - 1).find(|&k| d[order[k + 1]] - d[order[k]] > gap) else { return };
    let keep: Vec<usize> = { let mut k = order[..=cut].to_vec(); k.sort_unstable(); k };
    for a in [xs, ys, zs] {
        *a = keep.iter().map(|&i| a[i]).collect();
    }
}
#[cfg(test)]
mod cluster_tests {
    use super::main_cluster;

    #[test]
    fn a_far_group_is_left_out_and_a_whole_body_is_kept() {
        // 40 body points within 1 of the origin, 10 far off (a piece a clip leaves behind)
        let mut xs: Vec<f32> = (0..50).map(|i| if i < 40 { (i as f32 * 0.37).sin() } else { 50.0 + i as f32 * 0.01 }).collect();
        let mut ys = vec![0.0f32; 50];
        let mut zs = vec![0.0f32; 50];
        main_cluster(&mut xs, &mut ys, &mut zs, 5.0);
        assert_eq!((xs.len(), ys.len(), zs.len()), (40, 40, 40));
        assert!(xs.iter().all(|x| x.abs() <= 1.0));
        // one body, no gap: all kept, in order
        let body: Vec<f32> = (0..30).map(|i| i as f32 * 0.1).collect();
        let (mut xs, mut ys, mut zs) = (body.clone(), vec![0.0f32; 30], vec![0.0f32; 30]);
        main_cluster(&mut xs, &mut ys, &mut zs, 5.0);
        assert_eq!(xs, body);
    }
}
