//! Lists a mod's files (any archive Huss opens) and prints those matching a filter:
//! cargo run -p huss-zzz --example srcls --release -- <mod> [print filter]
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let prep = huss_zzz::prepare(std::path::Path::new(&a[0])).unwrap();
    for f in prep.source.files() {
        let len = prep.source.read(f).map(|b| b.len()).unwrap_or(0);
        println!("{f} {len}");
        if a.get(1).is_some_and(|p| f.to_lowercase().contains(&p.to_lowercase())) {
            println!("{}", String::from_utf8_lossy(&prep.source.read(f).unwrap()));
        }
    }
}
