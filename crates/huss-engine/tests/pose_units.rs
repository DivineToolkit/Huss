//! Behaviour checks for the pose helpers that have no JS fixture.

use std::sync::Arc;

use glam::DVec3;
use huss_core::anim::{Clip, Interp, Keys, Track};
use huss_core::model::{Bone, Model, Part};
use huss_engine::pose::*;

fn rot_y(a: f32) -> [f32; 4] {
    [0.0, (a / 2.0).sin(), 0.0, (a / 2.0).cos()]
}

fn spin_clip(name: &str, duration: f32, end: f32) -> Clip {
    Clip {
        name: name.into(),
        duration,
        fps: 30.0,
        interp: Interp::Linear,
        tracks: vec![Track { bone_hash: 7, r: Keys { times: vec![0.0, duration], values: vec![rot_y(0.0), rot_y(end)] }, ..Default::default() }],
        ..Default::default()
    }
}

#[test]
fn pose_groups_and_filters() {
    assert_eq!(pose_group("Run_Haste"), PoseGroup::Move);
    assert_eq!(pose_group("Idle1_Base"), PoseGroup::Idle);
    assert_eq!(pose_group("Ezreal_Dance"), PoseGroup::Emote);
    assert_eq!(pose_group("Attack2"), PoseGroup::Attack);
    assert_eq!(pose_group("Spell4"), PoseGroup::Spell);
    assert_eq!(pose_group("Ezreal_Run"), PoseGroup::Move);
    assert_eq!(pose_group("Death"), PoseGroup::Other);
    assert!(analysis::in_filter(PoseGroup::Spell, false, true, "fight"));
    assert!(analysis::in_filter(PoseGroup::Other, false, false, "best"));
    assert!(!analysis::in_filter(PoseGroup::Other, false, true, "best"));
}

#[test]
fn rank_keeps_the_cleanest_share() {
    let strains: Vec<Option<f64>> = (0..40).map(|i| if i == 3 { None } else { Some(((i * 37) % 40) as f64) }).collect();
    let r = rank_poses(&strains);
    assert!(r[3].is_none());
    let top = r.iter().flatten().filter(|x| x.1).count();
    assert_eq!(top, 12); // round(39 * 0.3)
    let (best, _) = r.iter().enumerate().filter_map(|(i, x)| x.map(|x| (i, x))).min_by_key(|(_, x)| x.0).unwrap();
    assert_eq!(strains[best], Some(0.0));
    assert_eq!(rank_poses(&[Some(1.0), Some(0.5)]).iter().flatten().filter(|x| x.1).count(), 2);
}

#[test]
fn find_idle_takes_the_best_looping_idle() {
    let broken = spin_clip("idle1", 2.0, 0.5); // 28 degrees between ends
    let looping = spin_clip("idle_base", 2.0, 0.05);
    let short = spin_clip("idle1_base", 0.1, 0.0);
    assert!((loop_gap(&broken) - 0.5f64.to_degrees()).abs() < 1e-3);
    let list = [("idle_base", &looping), ("idle1", &broken), ("idle1_base", &short)];
    assert_eq!(find_idle(&list), Some(0));
    assert_eq!(analysis::opening_idles(&["attack1", "idle1", "idle_frenzy", "run"], false), vec![1]);
    assert_eq!(analysis::opening_idles(&["a/x", "b/primary_stand_idle", "c/weapon_stand_idle"], true), vec![2]);
}

fn tube_model() -> Model {
    // a closed tube (32 x 24 ring vertices) on a two-bone chain, bent in the middle
    let (rings, segs) = (24usize, 32usize);
    let mut m = Model::default();
    for r in 0..rings {
        let y = r as f32 * 5.0;
        let w = (r as f32 / (rings - 1) as f32).clamp(0.0, 1.0);
        for s in 0..segs {
            let a = s as f32 / segs as f32 * std::f32::consts::TAU;
            m.positions.push([a.cos() * 10.0, y, a.sin() * 10.0]);
            m.normals.push([a.cos(), 0.0, a.sin()]);
            m.joints.push([0, 1, 0, 0]);
            m.weights.push([1.0 - w, w, 0.0, 0.0]);
        }
    }
    for r in 0..rings - 1 {
        for s in 0..segs {
            let a = (r * segs + s) as u32;
            let b = (r * segs + (s + 1) % segs) as u32;
            let (c, d) = (a + segs as u32, b + segs as u32);
            m.indices.extend([a, c, b, b, c, d]);
        }
    }
    m.parts.push(Part { name: "body".into(), index_count: m.indices.len() as u32, vertex_count: m.positions.len() as u32, visible: true, ..Default::default() });
    m.bones = vec![
        Bone { name: "root".into(), hash: 1, parent: -1, t: [0.0; 3], r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] },
        Bone { name: "bend".into(), hash: 7, parent: 0, t: [0.0, 60.0, 0.0], r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] },
    ];
    m
}

#[test]
fn delta_mush_keeps_rigid_parts_and_smooths_bends() {
    let m = tube_model();
    let mut rig = Rig::new(&m);
    // at bind the clean-up gives the mesh back
    assert!(rig.refine(1.0));
    let (pos, nor) = rig.refined_mesh().unwrap();
    for v in 0..m.positions.len() {
        for k in 0..3 {
            assert!((pos[v][k] - m.positions[v][k]).abs() < 1e-3, "rest vertex {v} moved");
            assert!((nor[v][k] - m.normals[v][k]).abs() < 1e-3, "rest normal {v} turned");
        }
    }
    // bent 70 degrees about Z: the result differs from plain skinning near the bend
    let bend = Clip {
        duration: 1.0,
        tracks: vec![Track { bone_hash: 7, r: Keys { times: vec![0.0], values: vec![[0.0, 0.0, (0.35f32 * 1.2).sin(), (0.35f32 * 1.2).cos()]] }, ..Default::default() }],
        ..Default::default()
    };
    rig.pose_from(Some(&bend), 0.0, None);
    let (mut plain_p, mut plain_n) = (Vec::new(), Vec::new());
    rig.skin_cpu(&mut plain_p, &mut plain_n);
    assert!(rig.refine(1.0));
    let (pos, _) = rig.refined_mesh().unwrap();
    let moved = (0..pos.len()).filter(|&v| (0..3).any(|k| (pos[v][k] - plain_p[v][k]).abs() > 0.05)).count();
    assert!(moved > 50, "delta mush changed only {moved} vertices");
    // strength 0 is plain skinning
    assert!(!rig.refine(0.0));
    assert!(rig.refined_mesh().is_none());
}

#[test]
fn skin_matrices_are_world_times_inverse_bind() {
    let m = tube_model();
    let mut rig = Rig::new(&m);
    for s in rig.skin_matrices() {
        assert!(s.abs_diff_eq(glam::Mat4::IDENTITY, 1e-5));
    }
    rig.pose_from(Some(&spin_clip("x", 1.0, 1.0)), 1.0, None);
    let s = rig.skin_matrices()[1].as_dmat4();
    assert!(s.abs_diff_eq(rig.world(1) * rig.inverse_bind(1), 1e-5));
    let p = rig.skinned_position(m.positions.len() - 32);
    let q = s.transform_point3(DVec3::new(10.0, 115.0, 0.0));
    assert!((p - q).length() < 1e-4);
}

#[test]
fn framing_and_angles() {
    let l = Landmarks::plain(0.0, 50.0, 95.0, 125.0, 155.0, 175.0, 190.0, 200.0, (0.0, 0.0), DVec3::new(0.0, 172.0, 3.0), 190.0);
    let bounds = (DVec3::new(-40.0, -10.0, -20.0), DVec3::new(40.0, 210.0, 20.0));
    let fov = framing::fov_of_focal(70.0);
    let full = frame_shot("Full body", &l, bounds, fov, 4.0 / 5.0, None);
    let face = frame_shot("Close-up", &l, bounds, fov, 4.0 / 5.0, None);
    assert!(face.distance < full.distance);
    assert!((full.target.y - (200.0 + 9.5 + 0.0 - 9.5) / 2.0).abs() < 1e-9);
    // the vertical fit fills exactly the view height
    let half = (fov.to_radians() / 2.0).tan() * full.distance;
    assert!((half * 2.0 - (200.0 + 9.5 + 9.5)).abs() < 1e-6);
    let d = (full.position - full.target).normalize();
    assert!((d - angle_dir(18.0, 4.0)).length() < 1e-12);
    assert_eq!(ANGLES.len(), 7);
    assert!((framing::angle("Front").unwrap() - angle_dir(0.0, 3.0)).length() < 1e-12);
    assert!((framing::focal_change_distance(300.0, 70.0, 140.0) - 600.0).abs() < 1e-12);
}

#[test]
fn video_pose_flows_into_the_idle() {
    let m = tube_model();
    let mut rig = Rig::new(&m);
    let chosen = Arc::new(spin_clip("attack", 1.0, 1.0));
    let idle = Arc::new(spin_clip("idle", 2.0, 0.0));
    let anim = VideoAnim { chosen: Some(chosen.clone()), idle: Some(idle.clone()), timing: VideoTiming::default(), outro: false, pose_time: 0.0 };
    // at the end of the chosen clip the idle has fully taken over
    anim.pose(&mut rig, 1.5);
    assert!(rig.local[1].r.angle_between(glam::DQuat::IDENTITY) < 1e-6);
    // half way through the chosen clip it is its own pose, and the Poses timeline follows
    anim.pose(&mut rig, 0.5);
    assert!((rig.local[1].r.angle_between(glam::DQuat::IDENTITY) - 0.5).abs() < 1e-5);
    assert!((rig.time - 0.5).abs() < 1e-6);
    // measure sizes up the body over the shot
    let s = measure(&mut rig, &anim, 5.85, 0.0, None);
    assert!(s.height >= 1.0 && s.map.is_some());
    let map = s.map.as_ref().unwrap();
    assert!((map.map(Rig::REF_HEADTOP) - map.to[6]).abs() < 1e-12);
    let cam = shots::camera_at(shot("Push in").unwrap(), 2.0, 5.85, &s, &ShotOptions::default());
    assert!(cam.focus > 0.0 && cam.position.is_finite());
}

#[test]
fn a_zzz_bodys_measure_leaves_out_props_and_parts_off_the_pelvis() {
    // a ZZZ body (tube, 768 vertices, on the pelvis), a spear on the biped's prop bone under the hand (lying far
    // below), a seat on a branch of its own off the root; only the body measures the body
    let mut m = tube_model();
    m.game = "zzz".into();
    m.bones = vec![
        Bone { name: "Bone_Root".into(), hash: 1, parent: -1, t: [0.0; 3], r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] },
        Bone { name: "Bip001 Pelvis".into(), hash: 2, parent: 0, t: [0.0, 60.0, 0.0], r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] },
        Bone { name: "Bip001 R Hand".into(), hash: 3, parent: 1, t: [20.0, 40.0, 0.0], r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] },
        Bone { name: "Bip001 Prop1".into(), hash: 4, parent: 2, t: [0.0; 3], r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] },
        Bone { name: "Ctr_Wp_Pole_01".into(), hash: 5, parent: 3, t: [0.0; 3], r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] },
        Bone { name: "Seat_Root".into(), hash: 6, parent: 0, t: [0.0; 3], r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] },
    ];
    for w in m.joints.iter_mut() {
        *w = [1, 2, 0, 0];
    }
    let body = m.positions.len() as u32;
    let mut extra = |bone: u16, y: f32, m: &mut Model| {
        let s = m.positions.len() as u32;
        for k in 0..60 {
            m.positions.push([k as f32, y - k as f32, 0.0]);
            m.normals.push([0.0, 0.0, 1.0]);
            m.joints.push([bone, 0, 0, 0]);
            m.weights.push([1.0, 0.0, 0.0, 0.0]);
        }
        let first = m.indices.len() as u32;
        for k in 0..58 {
            m.indices.extend([s + k, s + k + 1, s + k + 2]);
        }
        m.parts.push(Part { name: "piece".into(), start_index: first, index_count: 58 * 3, vertex_count: 60, visible: true, ..Default::default() });
    };
    extra(4, -300.0, &mut m);
    extra(5, -600.0, &mut m);
    let mut rig = Rig::new(&m);
    let sample = rig.body_sample(100_000).to_vec();
    assert_eq!(sample.len(), body as usize);
    assert!(sample.iter().all(|&v| v < body));
    let l = rig.landmarks();
    assert!(l.feet > -1.0 && l.top < 120.0, "feet {} top {}", l.feet, l.top);
    // another game's rig keeps the old rule: only bones named for a weapon are left out
    m.game = String::new();
    let mut rig = Rig::new(&m);
    assert_eq!(rig.body_sample(100_000).len(), body as usize + 120);
}
