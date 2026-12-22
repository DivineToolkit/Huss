//! Lists an extracted rig's meshes (box, scale, turn, submeshes): cargo run -p huss-zzz --example rigmeshes -- <Agent>
fn main() {
    let a = std::env::args().nth(1).expect("agent");
    let rig = huss_zzz::gamerig::load_dir(&huss_zzz::gamerig::rig_dir(&a)).unwrap();
    for m in &rig.meshes {
        let (lo, hi) = m.positions.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(l, h), p| ([l[0].min(p[0]), l[1].min(p[1]), l[2].min(p[2])], [h[0].max(p[0]), h[1].max(p[1]), h[2].max(p[2])]));
        println!("{:40} v {:6} box {:?} {:?} scale {} turn {:?} subs {:?}", m.name, m.positions.len(), lo.map(|x| x.round()), hi.map(|x| x.round()), m.scale, m.turn, m.subs);
    }
}
