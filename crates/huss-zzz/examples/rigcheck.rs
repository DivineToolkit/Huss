//! Checks a game rig: cargo run -p huss-zzz --example rigcheck -- <model.fbx> [clip.anim]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let rig = huss_zzz::gamerig::load_fbx(std::path::Path::new(&a[1])).unwrap();
    println!("{} bones, {} paths", rig.bones.len(), rig.paths.len());
    for m in &rig.meshes {
        let (lo, hi) = m.positions.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(l, h), p| ([l[0].min(p[0]), l[1].min(p[1]), l[2].min(p[2])], [h[0].max(p[0]), h[1].max(p[1]), h[2].max(p[2])]));
        println!("mesh {:18} verts {:5} tris {:5} box {:?} {:?}", m.name, m.positions.len(), m.indices.len() / 3, lo, hi);
    }
    for b in rig.bones.iter().take(4) {
        println!("bone {:20} parent {:3} t {:?} r {:?} s {:?}", b.name, b.parent, b.t, b.r, b.s);
    }
    if let Some(p) = a.get(2) {
        let c = huss_zzz::gamerig::load_anim(std::path::Path::new(p), &rig).unwrap();
        println!("clip {} {}s {} fps, {} tracks", c.name, c.duration, c.fps, c.tracks.len());
        let mut worst = Vec::new();
        for (ti, t) in c.tracks.iter().enumerate() {
            let b = rig.bones.iter().find(|b| b.hash == t.bone_hash).unwrap();
            let s = c.sample(ti, 0.0);
            if let Some(q) = s.r {
                let d: f32 = (0..4).map(|k| q[k] * b.r[k]).sum::<f32>().abs().min(1.0);
                let ang = 2.0 * d.acos().to_degrees();
                let dt = s.t.map(|t| ((t[0] - b.t[0]).powi(2) + (t[1] - b.t[1]).powi(2) + (t[2] - b.t[2]).powi(2)).sqrt()).unwrap_or(0.0);
                worst.push((ang, dt, b.name.clone()));
            }
        }
        worst.sort_by(|a, b| a.0.total_cmp(&b.0));
        let n = worst.len();
        println!("rotation off rest: median {:.1} deg, 90% {:.1}, max {:.1} ({})", worst[n / 2].0, worst[n * 9 / 10].0, worst[n - 1].0, worst[n - 1].2);
        for w in worst.iter().filter(|w| ["Bip001", "Bip001 Pelvis", "Bip001 Spine", "Bip001 Head", "Bip001 L UpperArm", "Bip001 L Thigh"].contains(&w.2.as_str())) {
            println!("  {:20} {:.1} deg, t off {:.2}", w.2, w.0, w.1);
        }
    }
}
