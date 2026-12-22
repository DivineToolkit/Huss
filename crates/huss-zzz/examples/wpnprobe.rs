//! Where a rig's weapon sits in the bind pose: cargo run -p huss-zzz --example wpnprobe -- <rig dir>
fn qrot(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
    let u = [x, y, z];
    let c = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let t = c(u, v).map(|e| e * 2.0);
    let ct = c(u, t);
    [v[0] + w * t[0] + ct[0], v[1] + w * t[1] + ct[1], v[2] + w * t[2] + ct[2]]
}
fn qmul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let r = huss_zzz::gamerig::load_dir(std::path::Path::new(&a[1])).unwrap();
    let n = r.bones.len();
    let mut wp = vec![[0f32; 3]; n];
    let mut wr = vec![[0f32, 0., 0., 1.]; n];
    for i in 0..n {
        let b = &r.bones[i];
        if b.parent >= 0 {
            let p = b.parent as usize;
            let t = qrot(wr[p], b.t);
            wp[i] = [wp[p][0] + t[0], wp[p][1] + t[1], wp[p][2] + t[2]];
            wr[i] = qmul(wr[p], b.r);
        } else {
            wp[i] = b.t;
            wr[i] = b.r;
        }
    }
    for (i, b) in r.bones.iter().enumerate() {
        if b.name.contains("Hand") && !b.name.contains("Finger") || b.name.contains("Wpn") {
            println!("{i} {} world {:?}", b.name, wp[i]);
        }
    }
    for m in &r.meshes {
        if !m.name.contains("Weapon") { continue; }
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for p in &m.positions { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
        let mut used = std::collections::BTreeMap::<u16, usize>::new();
        for s in &m.skin { if let Some(&(b, _)) = s.first() { *used.entry(b).or_default() += 1; } }
        let names: Vec<String> = used.iter().map(|(b, c)| format!("{}x{c}", r.bones[*b as usize].name)).collect();
        println!("mesh {} lo {lo:?} hi {hi:?} bones {names:?}", m.name);
        // the mesh in its main bone's space (the bind taken as the rest pose)
        if let Some((&b, _)) = used.iter().max_by_key(|x| x.1) {
            let b = b as usize;
            let inv = [-wr[b][0], -wr[b][1], -wr[b][2], wr[b][3]];
            let mut lo = [f32::MAX; 3];
            let mut hi = [f32::MIN; 3];
            for p in &m.positions {
                let q = qrot(inv, [p[0] - wp[b][0], p[1] - wp[b][1], p[2] - wp[b][2]]);
                for k in 0..3 { lo[k] = lo[k].min(q[k]); hi[k] = hi[k].max(q[k]); }
            }
            println!("   in bone {} space: lo {lo:?} hi {hi:?}  bone scale {:?}", r.bones[b].name, r.bones[b].s);
        }
    }
    let (clips, errs) = huss_zzz::gamerig::load_clips(std::path::Path::new(&a[1]), &r);
    let set = huss_zzz::gamerig::main_set(clips.clone());
    println!("main set: {:?}", set.iter().map(|c| c.name.clone()).collect::<Vec<_>>());
    println!("errs {errs:?}");
    for c in &clips {
        let w: Vec<String> = c.tracks.iter().filter_map(|t| r.bones.iter().find(|b| b.hash == t.bone_hash)).filter(|b| b.name.contains("Wpn")).map(|b| b.name.clone()).collect();
        let k = |n: &str| c.tracks.iter().find(|t| r.bones.iter().any(|b| b.hash == t.bone_hash && b.name == n)).map(|t| format!("t{:?} r{:?} s{:?}", t.t.values.first(), t.r.values.first(), t.s.values.first())).unwrap_or("-".into());
        println!("{} | {} wpn | R01 {}", c.name, w.len(), k("Skn_R_Wpn_01"));
    }
}
