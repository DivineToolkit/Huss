//! Prints a game rig's bones and meshes: cargo run -p huss-zzz --example gamebones -- <rig dir> [filter]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let r = huss_zzz::gamerig::load_dir(std::path::Path::new(&a[1])).unwrap();
    let f = a.get(2).map(|s| s.to_lowercase());
    for (i, b) in r.bones.iter().enumerate() {
        if f.as_ref().is_none_or(|f| b.name.to_lowercase().contains(f.as_str())) {
            println!("{i} {} parent {:?} t {:?}", b.name, b.parent, b.t);
        }
    }
    for m in &r.meshes { println!("mesh {} verts {}", m.name, m.positions.len()); }
}
