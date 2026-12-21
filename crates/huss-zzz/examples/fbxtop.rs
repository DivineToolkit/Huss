//! Top-level nodes under an FBX's root: cargo run -p huss-zzz --example fbxtop -- <file.fbx>
fn main() {
    let p = std::env::args().nth(1).unwrap();
    let s = huss_zzz::fbx::scene(&huss_zzz::fbx::parse(&std::fs::read(&p).unwrap()).unwrap()).unwrap();
    let root: Vec<_> = s.models.iter().filter(|m| m.parent.is_none()).collect();
    for r in &root {
        println!("root {} {}", r.name, r.kind);
        for m in s.models.iter().filter(|m| m.parent == Some(r.id)) {
            println!("  {:40} {:6} t {:?} r {:?} s {:?}", m.name, m.kind, m.t, m.r, m.s);
        }
    }
    println!("{} models, {} geometries", s.models.len(), s.geometries.len());
}
