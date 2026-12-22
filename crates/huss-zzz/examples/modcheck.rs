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
        // ID=1: how each ini scores as which character (huss_zzz::identify)
        if std::env::var("ID").is_ok() {
            let inis: Vec<String> = match &m.kind {
                huss_zzz::Kind::Mod(r) => vec![r.clone()],
                huss_zzz::Kind::Pack { inis, .. } => inis.clone(),
                _ => vec![],
            };
            for r in inis {
                let text = String::from_utf8_lossy(&prep.source.read(&r).unwrap_or_default()).into_owned();
                println!("   id {r}: {}", huss_zzz::identify::explain(&huss_zzz::ini::Ini::parse(&text), &r));
            }
        }
        match prep.load_look(i, None, &look) {
            Ok(l) if std::env::var_os("IMAGES").is_some() => {
                let px: usize = l.model.images.iter().map(|i| i.width as usize * i.height as usize).sum();
                let mut seen = std::collections::HashSet::new();
                let dup = l.model.images.iter().filter(|i| !seen.insert((i.width, i.height, i.rgba.len(), i.rgba.iter().step_by(4099).take(64).copied().collect::<Vec<u8>>()))).count();
                println!("   images {} ({} Mpx, {} MB rgba), duplicates {dup}", l.model.images.len(), px / 1_000_000, px * 4 / 1_000_000);
                for i in &l.model.images { if i.width >= 2048 { print!("{}x{} ", i.width, i.height); } }
                println!();
            }
            Ok(l) if std::env::var_os("SUMS").is_some() => {
                for p in &l.model.parts {
                    let sum = p.texture.and_then(|t| l.model.images.get(t as usize)).map(|i| i.rgba.iter().step_by(97).fold(0u64, |a, &b| a.wrapping_mul(31).wrapping_add(b as u64)));
                    println!("   part {} tex {:?}", p.name, sum);
                }
            }
            Ok(l) => println!("   -> agent {:?} {} parts: {:?}\n   warnings {:?}", l.agent, l.model.parts.len(), l.model.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), l.warnings),
            Err(e) => println!("   -> ERROR {e}"),
        }
    }
}
