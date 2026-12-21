//! A skeleton for a mod, fitted to its shape and skinned through its own weights.
//!
//! A ZZMI mod keeps, per vertex, four slots into its part's bone palette and their weights; the game's skeleton
//! itself is not in it (game_rig brings the real one when the agent's export is there). Without it, Huss fits a
//! plain humanoid skeleton to the model, which stands in the game's rest pose facing +Z:
//! 1. joints from the shape: the arms are the far left and right of the model (a line fitted through each, from
//!    the shoulder to the fingertips: elbow and wrist along it), the legs are what is below the hips, the spine
//!    runs up the middle to the neck just above the shoulders;
//! 2. each of the game's skin bones (a palette slot of a vertex buffer) goes to the skeleton bone nearest its
//!    centre of influence: hair to the head, sleeves to the arms, a skirt to the thighs;
//! 3. a vertex's weights are summed through that, so where the game blends two bones (an elbow) Huss blends
//!    the two it stands for. Vertices without weights (a hairpin) follow the nearest bone.
//!
//! Bind rotations are identity, so the pose controls, joint editing and Huss's own poses (poses.rs) work.

use crate::mesh::Builder;
use huss_core::model::Bone;
use std::collections::HashMap;

type V3 = [f64; 3];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn len(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn lerp(a: V3, b: V3, t: f64) -> V3 {
    add(a, mul(sub(b, a), t))
}

/// Distance from `p` to the segment a-b.
fn seg_dist(p: V3, a: V3, b: V3) -> f64 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 > 0.0 { (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    len(sub(p, add(a, mul(ab, t))))
}

/// The skeleton's bones: name and parent (index into this list).
pub const BONES: [(&str, i32); 22] = [
    ("pelvis", -1),
    ("spine1", 0),
    ("spine2", 1),
    ("chest", 2),
    ("neck", 3),
    ("head", 4),
    ("l_clavicle", 3),
    ("l_upperarm", 6),
    ("l_forearm", 7),
    ("l_hand", 8),
    ("r_clavicle", 3),
    ("r_upperarm", 10),
    ("r_forearm", 11),
    ("r_hand", 12),
    ("l_thigh", 0),
    ("l_calf", 14),
    ("l_foot", 15),
    ("r_thigh", 0),
    ("r_calf", 17),
    ("r_foot", 18),
    ("l_toe", 16),
    ("r_toe", 19),
];

fn bone(name: &str) -> usize {
    BONES.iter().position(|b| b.0 == name).unwrap()
}

/// Joint positions fitted to the vertices (Huss space: +Y up, facing +Z, the character's left at +X).
pub fn fit(pos: &[V3]) -> Vec<V3> {
    let (lo, hi) = pos.iter().fold(([f64::MAX; 3], [f64::MIN; 3]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1]), lo[2].min(p[2])], [hi[0].max(p[0]), hi[1].max(p[1]), hi[2].max(p[2])]));
    let h = (hi[1] - lo[1]).max(1e-3);
    let y = |f: f64| lo[1] + h * f;
    // the middle of what lies in a height band (and, for a side, on that side)
    let band = |y0: f64, y1: f64, side: f64| -> V3 {
        let mut s = [0.0; 3];
        let mut n = 0.0;
        for p in pos {
            if p[1] >= y0 && p[1] <= y1 && (side == 0.0 || p[0] * side > h * 0.01) && (side != 0.0 || p[0].abs() < h * 0.12) {
                s = add(s, *p);
                n += 1.0;
            }
        }
        if n > 0.0 { mul(s, 1.0 / n) } else { [0.0, (y0 + y1) / 2.0, 0.0] }
    };
    let cx = band(y(0.45), y(0.6), 0.0)[0];
    let mid_z = |yy: f64| band(yy - h * 0.03, yy + h * 0.03, 0.0)[2];
    let mut j = vec![[0.0; 3]; BONES.len()];

    // arms: the vertices out past the chest on each side, a line through them
    let mut shoulder_y = y(0.8);
    for (side, sign) in [("l", 1.0), ("r", -1.0)] {
        let arm: Vec<V3> = pos.iter().copied().filter(|p| (p[0] - cx) * sign > h * 0.13 && p[1] > y(0.35) && p[1] < y(0.95)).collect();
        let (s, e, w, t) = if arm.len() >= 20 {
            let c = mul(arm.iter().fold([0.0; 3], |a, p| add(a, *p)), 1.0 / arm.len() as f64);
            // direction: from the arm's middle out to its far end, refined by the spread along it
            let tip = *arm.iter().max_by(|a, b| (a[0] * sign).total_cmp(&(b[0] * sign))).unwrap();
            let mut dir = sub(tip, c);
            let l = len(dir).max(1e-6);
            dir = mul(dir, 1.0 / l);
            // the shoulder: on that line where it is 8.5% of the height out from the middle
            let k = ((cx + sign * h * 0.085) - c[0]) / if dir[0].abs() > 1e-6 { dir[0] } else { sign };
            let mut s = add(c, mul(dir, k));
            s[2] = mid_z(s[1]);
            let far = arm.iter().map(|p| dot(sub(*p, s), dir)).fold(0.0, f64::max);
            let t = add(s, mul(dir, far));
            (s, lerp(s, t, 0.41), lerp(s, t, 0.76), t)
        } else {
            // arms down at the sides: a guess along the body
            let s = [cx + sign * h * 0.085, y(0.8), mid_z(y(0.8))];
            let t = [cx + sign * h * 0.12, y(0.47), s[2]];
            (s, lerp(s, t, 0.41), lerp(s, t, 0.76), t)
        };
        shoulder_y = s[1];
        let _ = t;
        j[bone(&format!("{side}_upperarm"))] = s;
        j[bone(&format!("{side}_forearm"))] = e;
        j[bone(&format!("{side}_hand"))] = w;
        j[bone(&format!("{side}_clavicle"))] = [cx + sign * h * 0.02, s[1] - h * 0.01, s[2]];
    }
    // spine
    let pel = [cx, y(0.53), mid_z(y(0.53))];
    let neck_y = shoulder_y + h * 0.035;
    j[bone("pelvis")] = pel;
    for (name, f) in [("spine1", 0.25), ("spine2", 0.5), ("chest", 0.75)] {
        let yy = pel[1] + (shoulder_y - pel[1]) * f;
        j[bone(name)] = [cx, yy, mid_z(yy)];
    }
    j[bone("neck")] = [cx, neck_y, mid_z(neck_y)];
    let head_y = neck_y + h * 0.045;
    j[bone("head")] = [cx, head_y, mid_z(head_y)];
    // legs: hip, knee and ankle at the middle of each leg's band
    for (side, sign) in [("l", 1.0), ("r", -1.0)] {
        let knee = band(y(0.25), y(0.3), sign);
        let ankle = band(y(0.04), y(0.08), sign);
        let hip = [cx + sign * h * 0.055, y(0.5), pel[2]];
        j[bone(&format!("{side}_thigh"))] = hip;
        j[bone(&format!("{side}_calf"))] = [knee[0], y(0.275), knee[2]];
        j[bone(&format!("{side}_foot"))] = [ankle[0], y(0.06), ankle[2]];
        j[bone(&format!("{side}_toe"))] = [ankle[0], y(0.015), ankle[2] + h * 0.06];
    }
    j
}

/// The segment a skeleton bone covers (its joint to the next one along), for matching skin bones to it.
fn segments(j: &[V3], h: f64) -> Vec<(usize, V3, V3)> {
    let mut out = Vec::new();
    for (i, (_, _)) in BONES.iter().enumerate() {
        // its children, or straight on for the ends
        let kids: Vec<usize> = BONES.iter().enumerate().filter(|(_, b)| b.1 == i as i32).map(|(k, _)| k).collect();
        let name = BONES[i].0;
        let ends: Vec<V3> = if name == "head" {
            vec![add(j[i], [0.0, h * 0.12, 0.0])]
        } else if name.ends_with("_hand") {
            let fore = j[BONES[i].1 as usize];
            vec![add(j[i], mul(sub(j[i], fore), 0.7))]
        } else if name.ends_with("_toe") {
            vec![add(j[i], [0.0, 0.0, h * 0.03])]
        } else if name == "chest" {
            // the chest reaches up to the neck; the collarbones start there too
            vec![j[bone("neck")]]
        } else if name == "pelvis" {
            vec![j[bone("spine1")]]
        } else {
            kids.iter().map(|&k| j[k]).collect()
        };
        for e in ends {
            out.push((i, j[i], e));
        }
    }
    out
}

/// Gives the model the fitted skeleton, with joints and weights from its vertices' skin weights.
pub(crate) fn rig(b: &mut Builder) {
    let n = b.model.positions.len();
    if n == 0 {
        return;
    }
    let pos: Vec<V3> = b.model.positions.iter().map(|p| [p[0] as f64, p[1] as f64, p[2] as f64]).collect();
    let h = {
        let (a, c) = pos.iter().fold((f64::MAX, f64::MIN), |(a, c), p| (a.min(p[1]), c.max(p[1])));
        (c - a).max(1e-3)
    };
    let joints = fit(&pos);
    let segs = segments(&joints, h);
    let nearest = |p: V3| segs.iter().min_by(|a, c| seg_dist(p, a.1, a.2).total_cmp(&seg_dist(p, c.1, c.2))).map(|s| s.0).unwrap();

    // each skin bone's centre of influence -> the skeleton bone nearest it
    let mut acc: HashMap<(u32, u32), (V3, f64)> = HashMap::new();
    for v in 0..n {
        let Some((j, w)) = b.blend[v] else { continue };
        for k in 0..4 {
            if w[k] > 1e-4 {
                let e = acc.entry((b.group[v], j[k])).or_insert(([0.0; 3], 0.0));
                e.0 = add(e.0, mul(pos[v], w[k] as f64));
                e.1 += w[k] as f64;
            }
        }
    }
    let to_bone: HashMap<(u32, u32), usize> = acc.iter().map(|(&k, &(s, w))| (k, nearest(mul(s, 1.0 / w)))).collect();

    let mut vj = Vec::with_capacity(n);
    let mut vw = Vec::with_capacity(n);
    for v in 0..n {
        let mut l: Vec<(usize, f64)> = Vec::new();
        if let Some((j, w)) = b.blend[v] {
            for k in 0..4 {
                if w[k] > 1e-4
                    && let Some(&bn) = to_bone.get(&(b.group[v], j[k]))
                {
                    match l.iter_mut().find(|x| x.0 == bn) {
                        Some(x) => x.1 += w[k] as f64,
                        None => l.push((bn, w[k] as f64)),
                    }
                }
            }
        }
        if l.is_empty() {
            l.push((nearest(pos[v]), 1.0));
        }
        l.sort_by(|a, c| c.1.total_cmp(&a.1));
        l.truncate(4);
        let t: f64 = l.iter().map(|x| x.1).sum();
        let mut jj = [0u16; 4];
        let mut ww = [0f32; 4];
        for (k, &(i, wi)) in l.iter().enumerate() {
            jj[k] = i as u16;
            ww[k] = (wi / t) as f32;
        }
        vj.push(jj);
        vw.push(ww);
    }
    b.model.bones = BONES
        .iter()
        .enumerate()
        .map(|(i, &(name, parent))| {
            let t = if parent < 0 { joints[i] } else { sub(joints[i], joints[parent as usize]) };
            Bone { name: name.to_string(), hash: huss_core::hash::elf(name), parent, t: [t[0] as f32, t[1] as f32, t[2] as f32], r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] }
        })
        .collect();
    b.model.joints = vj;
    b.model.weights = vw;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stick figure in a T-pose, 100 tall: the arms come out level at 80, the legs stand apart.
    #[test]
    fn fits_a_t_pose() {
        let mut pos = Vec::new();
        for i in 0..=100 {
            let y = i as f64;
            pos.push([0.0, y.max(50.0), 0.0]); // trunk and head
            if y < 50.0 {
                pos.push([6.0, y, 0.0]);
                pos.push([-6.0, y, 0.0]);
            }
        }
        for i in 0..=40 {
            let x = 8.0 + i as f64 * 0.7;
            pos.push([x, 80.0, 0.0]);
            pos.push([-x, 80.0, 0.0]);
        }
        let j = fit(&pos);
        let at = |n: &str| j[bone(n)];
        assert!((at("l_upperarm")[0] - 8.5).abs() < 1.5 && (at("l_upperarm")[1] - 80.0).abs() < 1.0, "{:?}", at("l_upperarm"));
        assert!(at("l_forearm")[0] > at("l_upperarm")[0] && at("l_hand")[0] > at("l_forearm")[0]);
        assert!(at("r_hand")[0] < -20.0);
        assert!(at("neck")[1] > 80.0 && at("head")[1] > at("neck")[1]);
        assert!(at("l_calf")[0] > 3.0 && at("r_calf")[0] < -3.0);
    }
}
