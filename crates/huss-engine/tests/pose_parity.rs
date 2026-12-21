//! Pose / skin / shot parity against numbers produced by the 1.2.7 JavaScript (three r0.187).
//! Fixture: tests/fixtures/pose_ref.json, made by tests/fixtures/gen_pose_ref.mjs.

use std::sync::Arc;

use glam::{DMat4, DQuat, DVec3};
use huss_core::anim::{Clip, Interp, Keys, Track};
use huss_core::model::{Constraint, ConstraintKind, ConstraintTarget, Model, Part};
use huss_engine::pose::*;
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/pose_ref.json")).unwrap()
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn arr(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(f).collect()
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * (1.0 + b.abs())
}

fn assert_close(what: &str, a: f64, b: f64, tol: f64) {
    assert!(close(a, b, tol), "{what}: rust {a} vs js {b}");
}

fn mirror_q(q: &[f64]) -> [f32; 4] {
    [q[0] as f32, -q[1] as f32, -q[2] as f32, q[3] as f32]
}

/// Builds the Model the League adapter would make from the fixture's file-space data.
fn model(o: &Value, joints: &Value, lit: bool) -> Model {
    let skn = &o["skn"];
    let p = arr(&skn["positions"]);
    let n = arr(&skn["normals"]);
    let bi = arr(&skn["boneIndices"]);
    let w = arr(&skn["weights"]);
    let idx: Vec<u32> = arr(&skn["indices"]).iter().map(|&x| x as u32).collect();
    let nv = p.len() / 3;
    let mut m = Model {
        positions: (0..nv).map(|i| [-p[i * 3] as f32, p[i * 3 + 1] as f32, p[i * 3 + 2] as f32]).collect(),
        normals: (0..nv).map(|i| [-n[i * 3] as f32, n[i * 3 + 1] as f32, n[i * 3 + 2] as f32]).collect(),
        joints: (0..nv).map(|i| [0, 1, 2, 3].map(|k| bi[i * 4 + k] as u16)).collect(),
        weights: (0..nv).map(|i| [0, 1, 2, 3].map(|k| w[i * 4 + k] as f32)).collect(),
        indices: idx.chunks(3).flat_map(|t| [t[0], t[2], t[1]]).collect(),
        lit,
        ..Default::default()
    };
    let effect = regex_like_effect;
    for sm in skn["submeshes"].as_array().unwrap() {
        let name = sm["name"].as_str().unwrap().to_string();
        let is_effect = !lit && effect(&name);
        m.parts.push(Part {
            start_index: f(&sm["startIndex"]) as u32,
            index_count: f(&sm["indexCount"]) as u32,
            start_vertex: f(&sm["startVertex"]) as u32,
            vertex_count: f(&sm["vertexCount"]) as u32,
            visible: !is_effect,
            is_effect,
            name,
            ..Default::default()
        });
    }
    for j in joints.as_array().unwrap() {
        let t = arr(&j["t"]);
        m.bones.push(huss_core::model::Bone {
            name: j["name"].as_str().unwrap().into(),
            hash: f(&j["hash"]) as u32,
            parent: f(&j["parent"]) as i32,
            t: [-t[0] as f32, t[1] as f32, t[2] as f32],
            r: mirror_q(&arr(&j["r"])),
            s: arr(&j["s"]).iter().map(|&x| x as f32).collect::<Vec<_>>().try_into().unwrap(),
        });
    }
    m.repair_normals();
    m
}

fn regex_like_effect(name: &str) -> bool {
    let n = name.to_lowercase();
    ["recall", "particle", "vfx", "warp", "rift", "flash", "mist", "cloud", "smoke", "trail", "spark", "portal"].iter().any(|k| n.contains(k))
        || n.starts_with("fx")
        || n.contains("_fx")
}

fn clip(c: &Value) -> Arc<Clip> {
    let keys3 = |k: &Value, mirror: bool| -> Keys<[f32; 3]> {
        if k.is_null() {
            return Keys::default();
        }
        Keys {
            times: arr(&k["times"]).iter().map(|&x| x as f32).collect(),
            values: k["values"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    let v = arr(v);
                    [if mirror { -v[0] } else { v[0] } as f32, v[1] as f32, v[2] as f32]
                })
                .collect(),
        }
    };
    let tracks = c["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| Track {
            bone_hash: f(&t["hash"]) as u32,
            t: keys3(&t["t"], true),
            s: keys3(&t["s"], false),
            r: if t["r"].is_null() {
                Keys::default()
            } else {
                Keys {
                    times: arr(&t["r"]["times"]).iter().map(|&x| x as f32).collect(),
                    values: t["r"]["values"].as_array().unwrap().iter().map(|v| mirror_q(&arr(v))).collect(),
                }
            },
        })
        .collect();
    Arc::new(Clip { name: "c".into(), path: String::new(), duration: f(&c["duration"]) as f32, fps: 30.0, interp: Interp::Linear, tracks, morphs: Vec::new() })
}

fn check_worlds(what: &str, rig: &Rig, w: &Value) {
    for (i, m) in w.as_array().unwrap().iter().enumerate() {
        let js = DMat4::from_cols_slice(&arr(m));
        let rs = rig.world(i);
        for (k, (a, b)) in rs.to_cols_array().iter().zip(js.to_cols_array()).enumerate() {
            assert_close(&format!("{what} bone {i} ({}) [{k}]", rig.bones[i].name), *a, b, 2e-5);
        }
    }
}

fn check_landmarks(what: &str, l: &Landmarks, js: &Value) {
    for (k, v) in [("feet", l.feet), ("knee", l.knee), ("pelvis", l.pelvis), ("chest", l.chest), ("chin", l.chin), ("eyes", l.eyes), ("headTop", l.head_top), ("top", l.top), ("height", l.height)] {
        assert_close(&format!("{what} landmarks.{k}"), v, f(&js[k]), 1e-5);
    }
    let c = arr(&js["center"]);
    assert!((l.center.0 - c[0]).abs() < 1e-4 && (l.center.1 - c[1]).abs() < 1e-4, "{what} center {:?} vs {c:?}", l.center);
    let h = arr(&js["head"]);
    for k in 0..3 {
        assert_close(&format!("{what} head[{k}]"), l.head[k], h[k], 1e-5);
    }
}

fn check_bounds(what: &str, b: (DVec3, DVec3), js: &Value) {
    let j = arr(js);
    let r = [b.0.x, b.0.y, b.0.z, b.1.x, b.1.y, b.1.z];
    for k in 0..6 {
        assert_close(&format!("{what} bounds[{k}]"), r[k], j[k], 1e-5);
    }
}

fn adjust_of(a: &Value) -> Adjust {
    Adjust {
        head_turn: f(&a["headTurn"]),
        head_nod: f(&a["headNod"]),
        head_tilt: f(&a["headTilt"]),
        body_twist: f(&a["bodyTwist"]),
        body_lean: f(&a["bodyLean"]),
        body_side: f(&a["bodySide"]),
        l_arm_raise: f(&a["lArmRaise"]),
        l_arm_fwd: f(&a["lArmFwd"]),
        l_elbow: f(&a["lElbow"]),
        r_arm_raise: f(&a["rArmRaise"]),
        r_arm_fwd: f(&a["rArmFwd"]),
        r_elbow: f(&a["rElbow"]),
    }
}

fn quat(v: &Value) -> DQuat {
    let q = arr(v);
    DQuat::from_xyzw(q[0], q[1], q[2], q[3])
}

#[test]
fn rig_matches_character_js() {
    let o = fixture();
    let m = model(&o, &o["joints"], false);
    let ca = clip(&o["clips"]["A"]);
    let cb = clip(&o["clips"]["B"]);
    let mut rig = Rig::new(&m);

    // bind, named joints
    let b = &o["bind"];
    check_worlds("bind", &rig, &b["world"]);
    for (i, m) in b["inverse"].as_array().unwrap().iter().enumerate() {
        for (a, c) in rig.inverse_bind(i).to_cols_array().iter().zip(arr(m)) {
            assert_close("inverse bind", *a, c, 2e-5);
        }
    }
    assert_close("height", rig.height, f(&b["height"]), 1e-6);
    assert_close("radius", rig.radius, f(&b["radius"]), 1e-6);
    let idx = |x: Option<usize>| x.map(|i| i as i64).unwrap_or(-1);
    assert_eq!(idx(rig.head_bone), b["head"].as_i64().unwrap());
    assert_eq!(idx(rig.chest_bone), b["chest"].as_i64().unwrap());
    assert_eq!(idx(rig.pelvis_bone), b["pelvis"].as_i64().unwrap());
    assert_eq!(idx(rig.neck_bone), b["neck"].as_i64().unwrap());
    assert_eq!(rig.spine_bones.iter().map(|&i| i as i64).collect::<Vec<_>>(), arr(&b["spine"]).iter().map(|&x| x as i64).collect::<Vec<_>>());
    for (k, arm) in rig.arms.iter().enumerate() {
        let js = arr(&b["arms"][k]);
        assert_eq!([idx(arm.shoulder), idx(arm.elbow), idx(arm.hand)], [js[0] as i64, js[1] as i64, js[2] as i64]);
    }
    assert_eq!(rig.is_flat_torso(), b["flat"].as_bool().unwrap());
    check_bounds("bind", rig.pose_bounds(), &b["bounds"]);
    assert!((rig.pose_stress() - f(&b["stress"])).abs() < 1e-6);
    check_landmarks("bind", &rig.landmarks(), &b["landmarks"]);

    // sampled
    rig.pose_from(Some(&ca), 0.7, None);
    check_worlds("sampled", &rig, &o["sampled"]["world"]);
    assert_close("sampled stress", rig.pose_stress(), f(&o["sampled"]["stress"]), 1e-4);
    check_bounds("sampled", rig.pose_bounds(), &o["sampled"]["bounds"]);
    check_landmarks("sampled", &rig.landmarks(), &o["sampled"]["landmarks"]);

    // crossfade
    rig.pose_from(Some(&ca), 0.7, Some(Blend { clip: &cb, time: 0.3, weight: 0.4 }));
    check_worlds("blend", &rig, &o["blend"]["world"]);

    // adjustments + tweak
    let ad = &o["adjusted"];
    rig.adjust = adjust_of(&ad["adjust"]);
    let mut tw = std::collections::BTreeMap::new();
    tw.insert(f(&ad["tweak"][0]) as usize, quat(&ad["tweak"][1]));
    rig.set_tweaks(tw);
    rig.clip = Some(ca.clone());
    rig.time = 1.1;
    rig.apply_pose();
    check_worlds("adjusted", &rig, &ad["world"]);
    assert_close("adjusted stress", rig.pose_stress(), f(&ad["stress"]), 1e-4);
    check_bounds("adjusted", rig.pose_bounds(), &ad["bounds"]);
    check_landmarks("adjusted", &rig.landmarks(), &ad["landmarks"]);

    // delta mush
    assert!(rig.refine(1.0));
    let (pos, nor) = rig.refined_mesh().unwrap();
    let (jp, jn) = (arr(&ad["refined"]["pos"]), arr(&ad["refined"]["nor"]));
    let mut worst = (0f64, 0f64);
    for v in 0..pos.len() {
        for k in 0..3 {
            worst.0 = worst.0.max((pos[v][k] as f64 - jp[v * 3 + k]).abs());
            worst.1 = worst.1.max((nor[v][k] as f64 - jn[v * 3 + k]).abs());
        }
    }
    println!("delta mush worst position diff {:.2e}, normal diff {:.2e}", worst.0, worst.1);
    assert!(worst.0 < 2e-3 && worst.1 < 2e-3, "delta mush differs: {worst:?}");
    assert!(rig.refine(0.5));
    let (pos, _) = rig.refined_mesh().unwrap();
    let jp = arr(&ad["refinedHalf"]["pos"]);
    for v in 0..pos.len() {
        for k in 0..3 {
            assert!((pos[v][k] as f64 - jp[v * 3 + k]).abs() < 2e-3, "half-strength delta mush vertex {v}");
        }
    }

    // head aim
    let p = arr(&ad["aim"]["point"]);
    let (turn, nod) = rig.aim_head_at(DVec3::new(p[0], p[1], p[2])).unwrap();
    assert_close("aim turn", turn, f(&ad["aim"]["result"]["headTurn"]), 1e-6);
    assert_close("aim nod", nod, f(&ad["aim"]["result"]["headNod"]), 1e-6);

    // gizmo
    let g = &o["gizmo"];
    let bone = f(&g["bone"]) as usize;
    rig.begin_tweak(bone);
    rig.commit_tweak(bone, quat(&g["local"]));
    let t = rig.tweaks()[&bone];
    let jt = quat(&g["tweak"]);
    assert!(t.dot(jt).abs() > 1.0 - 1e-9, "tweak {t:?} vs {jt:?}");
    rig.apply_pose();
    check_worlds("gizmo", &rig, &g["world"]);
}

#[test]
fn best_time_matches_app_js() {
    let o = fixture();
    let m = model(&o, &o["joints"], false);
    let ca = clip(&o["clips"]["A"]);
    let cb = clip(&o["clips"]["B"]);
    let mut rig = Rig::new(&m);
    for (key, c, calm) in [("reach", &ca, false), ("calm", &ca, true), ("calmB", &cb, true)] {
        let r = best_time(&mut rig, c, calm);
        let js = &o["best"][key];
        assert_close(&format!("best {key} time"), r.time as f64, f(&js["time"]), 1e-6);
        assert_close(&format!("best {key} strain"), r.strain, f(&js["strain"]), 1e-4);
        assert_close(&format!("best {key} reach"), r.reach, f(&js["reach"]), 1e-5);
    }
}

#[test]
fn flat_rig_bends_the_torso_like_character_js() {
    let o = fixture();
    let fl = &o["flat"];
    let m = model(&o, &fl["joints"], false);
    let ca = clip(&o["clips"]["A"]);
    let mut rig = Rig::new(&m);
    assert_eq!(rig.is_flat_torso(), fl["flat"].as_bool().unwrap());
    rig.adjust = adjust_of(&o["adjusted"]["adjust"]);
    rig.pose_from(Some(&ca), 0.9, None);
    check_worlds("flat", &rig, &fl["world"]);
    check_landmarks("flat", &rig.landmarks(), &fl["landmarks"]);
}

#[test]
fn deadlock_sway_and_driven_joints_match() {
    let o = fixture();
    let dl = &o["deadlock"];
    let mut m = model(&o, &o["joints"], true);
    for d in dl["driven"].as_array().unwrap() {
        m.constraints.push(Constraint {
            kind: if d["type"] == "orient" { ConstraintKind::Orient } else { ConstraintKind::Point },
            bone: f(&d["bone"]) as u16,
            targets: d["targets"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| ConstraintTarget {
                    bone: f(&t["bone"]) as u16,
                    weight: f(&t["weight"]) as f32,
                    q: arr(&t["q"]).iter().map(|&x| x as f32).collect::<Vec<_>>().try_into().unwrap(),
                    v: arr(&t["v"]).iter().map(|&x| x as f32).collect::<Vec<_>>().try_into().unwrap(),
                })
                .collect(),
        });
    }
    let ca = clip(&o["clips"]["A"]);
    let mut rig = Rig::new(&m);
    assert!(rig.cloth_sway);
    rig.sway_time = Some(1.3);
    let tq = quat(&o["adjusted"]["tweak"][1]);
    let mut tw = std::collections::BTreeMap::new();
    tw.insert(20, tq);
    tw.insert(2, tq);
    rig.set_tweaks(tw);
    rig.pose_from(Some(&ca), 0.4, None);
    check_worlds("deadlock", &rig, &dl["world"]);
}

#[test]
fn shots_match_shots_js() {
    let o = fixture();
    let sh = &o["shots"];
    let from: [f64; 7] = arr(&sh["from"]).try_into().unwrap();
    let to: [f64; 7] = arr(&sh["to"]).try_into().unwrap();
    let subjects: Vec<Subject> = sh["subjects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let a = arr(&s["anchor"]);
            Subject {
                anchor: DVec3::new(a[0], a[1], a[2]),
                height: f(&s["height"]),
                body_bottom: f(&s["bodyBottom"]),
                map: s["map"].as_bool().unwrap().then(|| HeightMap { from, to }),
                metre: s["metre"].as_f64(),
            }
        })
        .collect();
    let opts: Vec<ShotOptions> = sh["opts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| ShotOptions { side: f(&o["side"]), zoom: f(&o["zoom"]), lift: f(&o["lift"]), reveal: f(&o["reveal"]), aspect: f(&o["aspect"]), blur: f(&o["blur"]) })
        .collect();
    let cases = sh["cases"].as_array().unwrap();
    assert_eq!(cases.len(), SHOTS.len() * 2 * 2 * 8);
    for c in cases {
        let s = shot(c["name"].as_str().unwrap()).unwrap();
        let r = shot_camera(s, f(&c["t"]), &subjects[f(&c["si"]) as usize], &opts[f(&c["oi"]) as usize]);
        let what = format!("{} t={}", s.name, f(&c["t"]));
        let (p, t, q) = (arr(&c["position"]), arr(&c["target"]), arr(&c["quaternion"]));
        for k in 0..3 {
            assert_close(&format!("{what} position"), r.position[k], p[k], 1e-9);
            assert_close(&format!("{what} target"), r.target[k], t[k], 1e-9);
        }
        let rq = [r.quaternion.x, r.quaternion.y, r.quaternion.z, r.quaternion.w];
        for k in 0..4 {
            assert_close(&format!("{what} quaternion"), rq[k], q[k], 1e-9);
        }
        assert_close(&format!("{what} fov"), r.fov, f(&c["fov"]), 1e-12);
        assert_close(&format!("{what} focus"), r.focus, f(&c["focus"]), 1e-9);
        assert_close(&format!("{what} lens"), r.lens, f(&c["lens"]), 1e-9);
        assert_close(&format!("{what} yaw"), r.yaw, f(&c["yaw"]), 1e-12);
    }
    let h = shots::hero();
    assert_close("frames tall", h.frames_tall, f(&o["hero"]["framesTall"]), 1e-12);
    for row in o["hero"]["aim"].as_array().unwrap() {
        let r = arr(row);
        assert_close("hero aim", h.aim(r[0]), r[1], 1e-12);
        assert_close("hero speed", h.speed.at(r[0]), r[2], 1e-12);
        assert_close("hero scale", h.scale.at(r[0]), r[3], 1e-12);
        assert_close("hero pitch", h.pitch.at(r[0]), r[4], 1e-12);
    }
}

#[test]
fn anim_at_matches_video_js() {
    let o = fixture();
    for c in o["animAt"].as_array().unwrap() {
        let v = &c["v"];
        let timing = VideoTiming {
            anim_delay: f(&v["animDelay"]),
            speed: f(&v["speed"]),
            anim_start: f(&v["animStart"]),
            anim_end: AnimEnd::parse(v["animEnd"].as_str().unwrap()),
            animate: true,
        };
        let idle = match c["idleMode"].as_str().unwrap() {
            "none" => None,
            "same" => Some((2.0, true)),
            _ => Some((3.2, false)),
        };
        let r = anim_at(f(&c["t"]), &timing, 2.0, idle);
        let name = |w: Which| if w == Which::Chosen { "chosen" } else { "idle" };
        let what = format!("{c}");
        assert_eq!(name(r.a), c["a"].as_str().unwrap(), "{what}");
        assert_close(&what, r.ta, f(&c["ta"]), 1e-12);
        match r.b {
            None => assert!(c["b"].is_null(), "{what}"),
            Some((w, tb, wt)) => {
                assert_eq!(name(w), c["b"].as_str().unwrap(), "{what}");
                assert_close(&what, tb, f(&c["tb"]), 1e-12);
                assert_close(&what, wt, f(&c["w"]), 1e-12);
            }
        }
    }
}
