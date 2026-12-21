//! Downloads an agent's original files into the cache, as Huss does for texture-only mods:
//! cargo run -p huss-zzz --example fetchagent -- <Agent>
fn main() {
    let a = std::env::args().nth(1).unwrap();
    let d = huss_zzz::library::ensure_agent(&a, &|s| println!("{s}")).unwrap();
    println!("{}", d.display());
}
