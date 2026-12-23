//! Opens ZZZ mods the old way (ini reader) and by the replay, timing each, and lists the replay's toggles.
//!   cargo run --release -p huss-zzz --example replayopen -- <mod path>...
//! HUSS_REPLAY_EXE names the helper when it is not beside this exe; HUSS_REPLAY_CACHE keeps the cache elsewhere.
//! Each replay result is cached per mod and look, so a second run of the same mod shows the cached time.
use std::collections::HashMap;
use std::time::Instant;

fn main() {
    for path in std::env::args().skip(1) {
        println!("== {path}");
        let t = Instant::now();
        let prep = match huss_zzz::prepare(std::path::Path::new(&path)) {
            Ok(p) => p,
            Err(e) => {
                println!("  prepare failed: {e}");
                continue;
            }
        };
        println!("  prepare {} ms, {} models", t.elapsed().as_millis(), prep.models.len());
        let none = HashMap::new();
        // SAFETY: single-threaded here; only this example reads the variable between loads
        unsafe { std::env::set_var("HUSS_ZZZ_REPLAY", "0") };
        let t = Instant::now();
        match prep.load_look(0, None, &none) {
            Ok(l) => println!("  ini reader: {} ms, {} parts, {} looks", t.elapsed().as_millis(), l.model.parts.len(), prep.looks(0).len()),
            Err(e) => println!("  ini reader failed in {} ms: {e}", t.elapsed().as_millis()),
        }
        unsafe { std::env::set_var("HUSS_ZZZ_REPLAY", "1") };
        let t = Instant::now();
        match prep.load_look(0, None, &none) {
            Ok(l) => {
                println!("  replay, first look: {} ms, {} parts", t.elapsed().as_millis(), l.model.parts.len());
                for p in &l.model.parts {
                    println!("    part {:?}: {} indices, {} vertices{}", p.name, p.index_count, p.vertex_count, if p.visible { "" } else { " (hidden)" });
                }
                for w in &l.warnings {
                    println!("    warning: {w}");
                }
            }
            Err(e) => println!("  replay failed in {} ms: {e}", t.elapsed().as_millis()),
        }
        let looks = prep.looks(0);
        for tg in &looks {
            println!("    toggle {:?} ({}) start {} values {:?} names {:?}", tg.label, tg.var, tg.start, tg.values, tg.names);
        }
        // a second look: the first toggle's next value
        if let Some(tg) = looks.iter().find(|t| !t.var.starts_with("__slot") && t.values.len() > 1) {
            let next = tg.values.iter().copied().find(|v| *v != tg.start).unwrap_or(tg.values[0]);
            let look: HashMap<String, f64> = [(tg.var.clone(), next)].into();
            let t = Instant::now();
            match prep.load_look(0, None, &look) {
                Ok(l) => println!("  replay, {} = {next}: {} ms, {} parts", tg.label, t.elapsed().as_millis(), l.model.parts.len()),
                Err(e) => println!("  replay ({} = {next}) failed in {} ms: {e}", tg.label, t.elapsed().as_millis()),
            }
        }
        let t = Instant::now();
        match prep.load_look(0, None, &none) {
            Ok(_) => println!("  replay, first look again: {} ms", t.elapsed().as_millis()),
            Err(e) => println!("  replay again failed: {e}"),
        }
    }
    huss_zzz::replay::helper::stop();
}
