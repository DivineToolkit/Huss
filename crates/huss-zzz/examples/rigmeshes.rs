//! Lists a cached game rig's meshes (vertices, bone list, scale, turn):
//! cargo run -p huss-zzz --example rigmeshes -- <Agent>
fn main() {
    let agent = std::env::args().nth(1).expect("agent");
    let rig = huss_zzz::gamerig::load_dir(&huss_zzz::gamerig::rig_dir(&agent)).unwrap();
    for m in &rig.meshes {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &m.positions {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let first: Vec<&str> = m.palette.iter().take(4).map(|&b| rig.bones.get(b as usize).map_or("?", |b| b.name.as_str())).collect();
        println!("{:40} v={:6} palette={:3} {:?} scale={} turn={} box={:?}..{:?}", m.name, m.positions.len(), m.palette.len(), first, m.scale, m.turn.is_some(), lo.map(|x| x.round()), hi.map(|x| x.round()));
    }
}
