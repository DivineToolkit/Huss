//! Parity on a real League skin (not committed). Two ignored steps:
//!   HUSS_SKIN=<.fantome> HUSS_OUT=<dir> cargo test -p huss-engine --test real_skin -- --ignored dump
//!   (in a folder with three + src copies) node real_skin_ref.mjs <dir>/model.json > <dir>/ref.json
//!   HUSS_SKIN=... HUSS_OUT=<dir> cargo test -p huss-engine --test real_skin -- --ignored compare
//! The dump writes the model back in League file space (mirror undone) so character.js can rebuild it.

use glam::{DMat4, DVec3};
use huss_engine::pose::*;
use serde_json::{json, Value};

fn load() -> Option<huss_core::model::Model> {
    let skin = std::env::var("HUSS_SKIN").ok()?;
    let lib = huss_league::skin::Library::open(std::path::Path::new(&skin)).ok()?;
    let id = lib.models.first()?.id;
    Some(lib.load(id).ok()?.0)
}

fn adjusts() -> Vec<Adjust> {
    vec![
        Adjust::default(),
        Adjust { head_turn: 0.4, head_nod: -0.25, head_tilt: 0.15, ..Default::default() },
        Adjust { body_twist: 0.3, body_lean: 0.2, body_side: -0.15, ..Default::default() },
        Adjust { l_arm_raise: 0.6, l_arm_fwd: 0.3, l_elbow: 0.7, r_arm_raise: -0.5, r_arm_fwd: 0.4, r_elbow: 0.5, ..Default::default() },
    ]
}

#[test]
#[ignore]
fn dump() {
    let Some(m) = load() else { return };
    let out = std::env::var("HUSS_OUT").unwrap();
    let joints: Vec<Value> = m
        .bones
        .iter()
        .map(|b| json!({ "name": b.name, "hash": b.hash, "parent": b.parent, "t": [-b.t[0], b.t[1], b.t[2]], "r": [b.r[0], -b.r[1], -b.r[2], b.r[3]], "s": b.s }))
        .collect();
    let pos: Vec<f32> = m.positions.iter().flat_map(|p| [-p[0], p[1], p[2]]).collect();
    let nor: Vec<f32> = m.normals.iter().flat_map(|p| [-p[0], p[1], p[2]]).collect();
    let idx: Vec<u32> = m.indices.chunks(3).flat_map(|t| [t[0], t[2], t[1]]).collect();
    let bix: Vec<u16> = m.joints.iter().flatten().copied().collect();
    let w: Vec<f32> = m.weights.iter().flatten().copied().collect();
    let subs: Vec<Value> = m
        .parts
        .iter()
        .map(|p| json!({ "name": p.name, "startVertex": p.start_vertex, "vertexCount": p.vertex_count, "startIndex": p.start_index, "indexCount": p.index_count, "visible": p.visible }))
        .collect();
    let a: Vec<Value> = adjusts()
        .iter()
        .map(|a| {
            json!({ "headTurn": a.head_turn, "headNod": a.head_nod, "headTilt": a.head_tilt, "bodyTwist": a.body_twist, "bodyLean": a.body_lean, "bodySide": a.body_side,
            "lArmRaise": a.l_arm_raise, "lArmFwd": a.l_arm_fwd, "lElbow": a.l_elbow, "rArmRaise": a.r_arm_raise, "rArmFwd": a.r_arm_fwd, "rElbow": a.r_elbow })
        })
        .collect();
    let v = json!({ "joints": joints, "positions": pos, "normals": nor, "indices": idx, "boneIndices": bix, "weights": w, "submeshes": subs, "adjusts": a });
    std::fs::write(format!("{out}/model.json"), v.to_string()).unwrap();
}

#[test]
#[ignore]
fn compare() {
    let Some(m) = load() else { return };
    let out = std::env::var("HUSS_OUT").unwrap();
    let r: Value = serde_json::from_str(&std::fs::read_to_string(format!("{out}/ref.json")).unwrap()).unwrap();
    let mut rig = Rig::new(&m);
    let f = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    println!("bones {} head {:?} neck {:?} spine {:?} arms {:?} flat {}", rig.bone_count(), rig.head_bone, rig.neck_bone, rig.spine_bones, rig.arms, rig.is_flat_torso());
    assert_eq!(rig.head_bone.map(|x| x as i64).unwrap_or(-1), r["head"].as_i64().unwrap());
    assert_eq!(rig.is_flat_torso(), r["flat"].as_bool().unwrap());
    for (k, a) in adjusts().into_iter().enumerate() {
        rig.adjust = a;
        rig.pose_from(None, 0.0, None);
        let case = &r["cases"][k];
        let mut worst = 0f64;
        for (i, w) in case["world"].as_array().unwrap().iter().enumerate() {
            let js: Vec<f64> = w.as_array().unwrap().iter().map(f).collect();
            let js = DMat4::from_cols_slice(&js);
            for (x, y) in rig.world(i).to_cols_array().iter().zip(js.to_cols_array()) {
                worst = worst.max((x - y).abs() / (1.0 + y.abs()));
            }
        }
        let l = rig.landmarks();
        let jl = &case["landmarks"];
        let lw = [(l.feet, "feet"), (l.knee, "knee"), (l.pelvis, "pelvis"), (l.chest, "chest"), (l.chin, "chin"), (l.eyes, "eyes"), (l.head_top, "headTop"), (l.top, "top")]
            .iter()
            .map(|(v, k)| (v - f(&jl[*k])).abs())
            .fold(0f64, f64::max);
        let b = rig.pose_bounds();
        let jb: Vec<f64> = case["bounds"].as_array().unwrap().iter().map(f).collect();
        let bw = (b.0 - DVec3::new(jb[0], jb[1], jb[2])).abs().max_element().max((b.1 - DVec3::new(jb[3], jb[4], jb[5])).abs().max_element());
        let sw = (rig.pose_stress() - f(&case["stress"])).abs();
        assert!(rig.refine(1.0));
        let (pos, _) = rig.refined_mesh().unwrap();
        let jp: Vec<f64> = case["refined"].as_array().unwrap().iter().map(f).collect();
        let mw = (0..pos.len()).flat_map(|v| (0..3).map(move |c| (v, c))).map(|(v, c)| (pos[v][c] as f64 - jp[v * 3 + c]).abs()).fold(0f64, f64::max);
        println!("case {k}: world {worst:.2e} landmarks {lw:.2e} bounds {bw:.2e} stress {sw:.2e} delta mush {mw:.2e}");
        assert!(worst < 1e-5 && lw < 1e-3 && bw < 1e-3 && sw < 1e-6 && mw < 1e-2, "case {k} differs");
    }
}
