//! The agent a mod's names point at: cargo run -p huss-zzz --example hint -- <path>
fn main() {
    let p = std::env::args().nth(1).expect("path");
    let src = huss_zzz::source::Source::open(std::path::Path::new(&p)).unwrap();
    println!("{:?}", huss_zzz::name_hint(&p, &src));
}
