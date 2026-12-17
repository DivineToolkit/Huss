fn main() {
    let p = std::env::args().nth(1).unwrap();
    let pkg = huss_league::package::Package::open(std::path::Path::new(&p)).unwrap();
    println!("wads {:?}", pkg.wad_names());
    for f in pkg.files.iter().filter(|f| f.hash.is_none()).take(60) { println!("{} {}", f.path, f.size); }
    println!("hashed: {}", pkg.files.iter().filter(|f| f.hash.is_some()).count());
}
