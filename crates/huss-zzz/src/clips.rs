//! Animations for the fitted skeleton (autorig.rs): a ZZZ mod has none of the game's, so Huss makes a few calm
//! standing loops of its own. The game holds its characters arms out; each clip first brings the arms down to the
//! sides, then breathes, sways or looks around on top.

use huss_core::anim::{Clip, Interp, Keys, Track};
use huss_core::model::Model;

type V3 = [f64; 3];
type Q = [f64; 4];

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(a: V3) -> V3 {
    let l = dot(a, a).sqrt().max(1e-12);
    [a[0] / l, a[1] / l, a[2] / l]
}
fn axis_angle(axis: V3, angle: f64) -> Q {
    let a = norm(axis);
    let s = (angle / 2.0).sin();
    [a[0] * s, a[1] * s, a[2] * s, (angle / 2.0).cos()]
}
fn qmul(a: Q, b: Q) -> Q {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}
fn qinv(q: Q) -> Q {
    [-q[0], -q[1], -q[2], q[3]]
}
/// The turn that takes direction `a` to direction `b`.
fn between(a: V3, b: V3) -> Q {
    let (a, b) = (norm(a), norm(b));
    let c = cross(a, b);
    let d = dot(a, b).clamp(-1.0, 1.0);
    if dot(c, c) < 1e-12 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    axis_angle(c, d.acos())
}
/// Euler angles in degrees (X nods forward, Y turns, Z tilts), applied Y, X, Z.
fn euler(x: f64, y: f64, z: f64) -> Q {
    let r = std::f64::consts::PI / 180.0;
    qmul(qmul(axis_angle([0.0, 1.0, 0.0], y * r), axis_angle([1.0, 0.0, 0.0], x * r)), axis_angle([0.0, 0.0, 1.0], z * r))
}

/// Bind world positions of the model's bones (bind rotations are identity, so they add up).
fn world(m: &Model) -> Vec<V3> {
    let mut w: Vec<V3> = Vec::with_capacity(m.bones.len());
    for b in &m.bones {
        let t = [b.t[0] as f64, b.t[1] as f64, b.t[2] as f64];
        let p = if b.parent >= 0 { w[b.parent as usize] } else { [0.0; 3] };
        w.push([p[0] + t[0], p[1] + t[1], p[2] + t[2]]);
    }
    w
}

/// One clip's pose at time `t` (0..1 of the loop): local rotations by bone name.
type PoseFn = dyn Fn(f64) -> Vec<(&'static str, Q)>;

/// The arms brought down to the sides: (upperarm, forearm) local rotations for one side.
fn arms_down(w: &[V3], idx: &dyn Fn(&str) -> Option<usize>, side: &str, out: f64, bend: f64) -> Option<(Q, Q)> {
    let s = if side == "l" { 1.0 } else { -1.0 };
    let (u, f) = (idx(&format!("{side}_upperarm"))?, idx(&format!("{side}_forearm"))?);
    let dir = [w[f][0] - w[u][0], w[f][1] - w[u][1], w[f][2] - w[u][2]];
    let r = std::f64::consts::PI / 180.0;
    // hanging, a little out from the body and a touch forward
    let target = [s * (out * r).sin(), -(out * r).cos(), 0.08];
    let ru = between(dir, target);
    // the elbow bends forward, around the side-to-side axis of the arm as it now hangs
    let bend_axis = cross(target, [0.0, 0.0, 1.0]);
    let rb = axis_angle(bend_axis, bend * r);
    // the forearm's local turn so that in the world it is the bend after the upper arm's turn
    let rf = qmul(qmul(qinv(ru), rb), ru);
    Some((ru, rf))
}

/// Huss's own animations for a model rigged by autorig (empty if it has no such skeleton).
pub fn clips(m: &Model) -> Vec<Clip> {
    let names: Vec<&str> = m.bones.iter().map(|b| b.name.as_str()).collect();
    if !names.contains(&"pelvis") || !names.contains(&"l_upperarm") {
        return Vec::new();
    }
    let w = world(m);
    let idx = |n: &str| names.iter().position(|x| *x == n);
    let tau = std::f64::consts::TAU;

    let (lu, lf) = arms_down(&w, &idx, "l", 9.0, 12.0).unwrap_or(([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0]));
    let (ru, rf) = arms_down(&w, &idx, "r", 9.0, 12.0).unwrap_or(([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0]));
    let (lu2, lf2) = arms_down(&w, &idx, "l", 14.0, 35.0).unwrap_or(([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0]));
    let (ru2, rf2) = arms_down(&w, &idx, "r", 6.0, 8.0).unwrap_or(([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0]));

    let idle = move |t: f64| {
        let b = (t * tau).sin();
        let b2 = (t * tau * 2.0).sin();
        vec![
            ("spine2", euler(0.6 * b2, 0.0, 0.0)),
            ("chest", euler(-1.2 * b2, 0.0, 0.0)),
            ("neck", euler(0.8 * b2, 0.0, 0.0)),
            ("head", euler(1.0 + 0.6 * b, 2.0 * b, 0.8 * b)),
            ("l_clavicle", euler(0.0, 0.0, 1.0 * b2)),
            ("r_clavicle", euler(0.0, 0.0, -1.0 * b2)),
            ("l_upperarm", qmul(euler(0.0, 0.0, 1.2 * b2), lu)),
            ("r_upperarm", qmul(euler(0.0, 0.0, -1.2 * b2), ru)),
            ("l_forearm", lf),
            ("r_forearm", rf),
        ]
    };
    let relaxed = move |t: f64| {
        let b = (t * tau).sin();
        vec![
            ("pelvis", euler(0.0, 3.0, -3.5 + 0.5 * b)),
            ("spine1", euler(0.0, -1.0, 2.0)),
            ("spine2", euler(0.5 * b, -1.0, 1.5)),
            ("chest", euler(0.0, -1.0, 1.0)),
            ("head", euler(3.0 + 0.6 * b, -6.0 + 2.0 * b, 5.0)),
            ("l_thigh", euler(0.0, 0.0, 3.5)),
            ("r_thigh", euler(-4.0, 0.0, 1.5)),
            ("r_calf", euler(6.0, 0.0, 0.0)),
            ("l_upperarm", lu2),
            ("l_forearm", lf2),
            ("r_upperarm", ru2),
            ("r_forearm", rf2),
        ]
    };
    let look = move |t: f64| {
        // a slow look left, back, right, back
        let turn = 22.0 * (t * tau).sin();
        let mut v = idle(t);
        v.retain(|x| x.0 != "head" && x.0 != "neck");
        v.push(("neck", euler(0.0, turn * 0.35, 0.0)));
        v.push(("head", euler(2.0, turn * 0.65, -turn * 0.08)));
        v.push(("chest", euler(0.0, turn * 0.15, 0.0)));
        v
    };
    let arms_out = |_t: f64| Vec::new();

    let list: Vec<(&str, f32, Box<PoseFn>)> =
        vec![("Idle", 4.0, Box::new(idle)), ("Idle (relaxed)", 5.0, Box::new(relaxed)), ("Look around", 8.0, Box::new(look)), ("Game pose", 1.0, Box::new(arms_out))];
    list.into_iter()
        .map(|(name, dur, pose)| {
            let fps = 30.0;
            let n = (dur * fps).round() as usize;
            let mut tracks: Vec<Track> = Vec::new();
            for k in 0..=n {
                let time = k as f32 / fps;
                for (bone, q) in pose(k as f64 / n as f64) {
                    let hash = huss_core::hash::elf(bone);
                    let tr = match tracks.iter_mut().position(|t| t.bone_hash == hash) {
                        Some(i) => &mut tracks[i],
                        None => {
                            tracks.push(Track { bone_hash: hash, ..Default::default() });
                            tracks.last_mut().unwrap()
                        }
                    };
                    tr.r.times.push(time);
                    tr.r.values.push([q[0] as f32, q[1] as f32, q[2] as f32, q[3] as f32]);
                }
            }
            // a still pose has a track on the pelvis so it counts as animating something
            if tracks.is_empty() {
                tracks.push(Track { bone_hash: huss_core::hash::elf("pelvis"), r: Keys { times: vec![0.0], values: vec![[0.0, 0.0, 0.0, 1.0]] }, ..Default::default() });
            }
            Clip { name: name.into(), path: format!("huss/{name}"), duration: dur, fps, interp: Interp::Linear, tracks, morphs: Vec::new() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn between_turns_a_onto_b() {
        let q = between([1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);
        // rotate (1,0,0) by q: v' = q v q*
        let v = qmul(qmul(q, [1.0, 0.0, 0.0, 0.0]), qinv(q));
        assert!((v[0]).abs() < 1e-9 && (v[1] + 1.0).abs() < 1e-9);
    }
}
