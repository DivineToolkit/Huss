//! Lists the toggles the replay finds in mods (no XXMI run): label, variable, values, value names, gate keys.
//!   cargo run --release -p huss-zzz --example keysdump -- <ini>...          (inis XXMI loads together)
//!   cargo run --release -p huss-zzz --example keysdump -- --mods <mod>...   (each a folder, zip, rar or 7z: all its
//!                                                                         inis but switched-off ones, together)
fn dump(inis: &[huss_zzz::replay::keys::ModIni]) {
    for t in huss_zzz::replay::keys::toggles(inis) {
        println!("  {:28} {} [{}] start {} values {:?} names {:?} pre {:?}", t.toggle.label, t.toggle.var, t.key.section, t.toggle.start, t.toggle.values, t.toggle.names, t.key.pre);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--mods") {
        for m in &args[1..] {
            println!("== {m}");
            let src = match huss_zzz::source::Source::open(std::path::Path::new(m)) {
                Ok(s) => s,
                Err(e) => {
                    println!("  open failed: {e}");
                    continue;
                }
            };
            let off = |f: &str| f.to_lowercase().split('/').any(|c| c.starts_with("disabled")) || f.to_lowercase().ends_with("desktop.ini");
            let inis: Vec<huss_zzz::replay::keys::ModIni> = src
                .files()
                .iter()
                .filter(|f| f.to_lowercase().ends_with(".ini") && !off(f))
                .filter_map(|f| src.read(f).ok().map(|b| huss_zzz::replay::keys::ModIni::new(f, &String::from_utf8_lossy(&b))))
                .collect();
            dump(&inis);
        }
        return;
    }
    let inis: Vec<huss_zzz::replay::keys::ModIni> = args
        .iter()
        .map(|f| {
            let t = String::from_utf8_lossy(&std::fs::read(f).expect("read")).into_owned();
            huss_zzz::replay::keys::ModIni::new(&f.replace('\\', "/"), &t)
        })
        .collect();
    dump(&inis);
}
