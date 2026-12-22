//! Lists the models Huss finds in a ZZZ mod, their looks, and tries to load each:
//! cargo run -p huss-zzz --example modcheck -- <path> [var=value ...]
fn main() {
    let mut args = std::env::args().skip(1);
    let p = args.next().expect("path");
    let look: std::collections::HashMap<String, f64> = args.filter_map(|a| a.split_once('=').and_then(|(k, v)| Some((k.to_lowercase(), v.parse().ok()?)))).collect();
    let prep = match huss_zzz::prepare(std::path::Path::new(&p)) { Ok(x) => x, Err(e) => { println!("prepare: {e}"); return } };
    for (i, m) in prep.models.iter().enumerate() {
        println!("{i} {} {:?}", m.label, m.kind);
        if let (Ok(d), huss_zzz::Kind::Pack { inis, .. }) = (std::env::var("DUMP"), &m.kind) {
            std::fs::write(&d, huss_zzz::mesh::pack_texts(&prep.source, inis, &|_| true).unwrap()).unwrap();
        }
        for t in prep.looks(i) {
            println!("   look {} ({}): {:?} start {}", t.label, t.var, t.names, t.start);
        }
        match prep.load_look(i, None, &look) {
            Ok(l) => println!("   -> {} parts: {:?}\n   warnings {:?}", l.model.parts.len(), l.model.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), l.warnings),
            Err(e) => println!("   -> ERROR {e}"),
        }
    }
}
