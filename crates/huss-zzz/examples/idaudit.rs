//! Checks the character identifier (huss_zzz::identify) against the hash library on real mods: for every ini whose
//! hashes the library knows, the identifier must say the same character or nothing.
//! cargo run -p huss-zzz --example idaudit --release -- <mod> [<mod> ...]
fn main() {
    let (mut agree, mut silent, mut wrong, mut new) = (0, 0, 0, 0);
    for p in std::env::args().skip(1) {
        let Ok(prep) = huss_zzz::prepare(std::path::Path::new(&p)) else { continue };
        for m in &prep.models {
            let inis: Vec<String> = match &m.kind {
                huss_zzz::Kind::Mod(r) => vec![r.clone()],
                huss_zzz::Kind::Pack { inis, .. } => inis.clone(),
                _ => vec![],
            };
            for r in inis {
                let text = String::from_utf8_lossy(&prep.source.read(&r).unwrap_or_default()).into_owned();
                let hashes: Vec<String> = text.to_lowercase().lines().filter_map(|l| l.trim().strip_prefix("hash")).filter_map(|r| r.trim_start().strip_prefix('=')).map(|h| h.trim().to_string()).collect();
                let lib = huss_zzz::library::match_agent(&hashes).map(|(n, _)| n.to_string());
                let ini = huss_zzz::ini::Ini::parse(&text);
                let id = huss_zzz::identify::identify(&ini, &r);
                let base = |a: &str| huss_zzz::extract::entry(a).map(|e| e.base.clone().unwrap_or(e.avatar.clone()));
                match (&lib, id) {
                    (Some(l), Some(i)) if l == i => agree += 1,
                    (Some(l), Some(i)) if base(l) == base(i) => { agree += 1; println!("OUTFIT {p} {r}: library {l}, identify {i}") }
                    (Some(l), Some(i)) => { wrong += 1; println!("WRONG {p} {r}: library {l}, identify {i} [{}]", huss_zzz::identify::explain(&ini, &r)) }
                    (Some(_), None) => silent += 1,
                    (None, Some(i)) => { new += 1; println!("NEW {p} {r}: {i} [{}]", huss_zzz::identify::explain(&ini, &r)) }
                    (None, None) => println!("NONE {p} {r}: [{}]", huss_zzz::identify::explain(&ini, &r)),
                }
            }
        }
    }
    println!("agree {agree}, silent {silent}, wrong {wrong}, new {new}");
}
