//! Times ZZZ mod opens the way the app does them (replay first, no ini reader beforehand), one process per run:
//!   cargo run --release -p huss-zzz --example replayspeed -- [--toggles] [--ini] <mod path>...
//! `--ini` also times the ini reader (HUSS_ZZZ_REPLAY=0) after. HUSS_REPLAY_EXE / HUSS_REPLAY_CACHE as for replayopen.
use std::collections::HashMap;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let toggles = args.iter().any(|a| a == "--toggles");
    let ini = args.iter().any(|a| a == "--ini");
    let warm = args.iter().any(|a| a == "--warm");
    let ahead = args.iter().any(|a| a == "--ahead");
    huss_zzz::replay::set_ahead(ahead);
    if warm {
        let t = Instant::now();
        huss_zzz::replay::warm();
        huss_zzz::replay::wait_warm();
        println!("warm {} ms", t.elapsed().as_millis());
    }
    for path in args.iter().filter(|a| !a.starts_with("--")) {
        println!("== {path}");
        let t0 = Instant::now();
        let prep = match huss_zzz::prepare(std::path::Path::new(path)) {
            Ok(p) => p,
            Err(e) => {
                println!("  prepare failed: {e}");
                continue;
            }
        };
        let tp = t0.elapsed().as_millis();
        huss_zzz::replay::warm();
        let t = Instant::now();
        let none = HashMap::new();
        match prep.load_look(0, None, &none) {
            Ok(l) => {
                println!("  open: prepare {tp} ms + load {} ms = {} ms, {} parts", t.elapsed().as_millis(), t0.elapsed().as_millis(), l.model.parts.len());
                let px: usize = l.model.images.iter().map(|i| i.rgba.len()).sum();
                let t = Instant::now();
                let packed = huss_core::pack::pack(&l.model);
                println!("  model: {} images {} MB, packed {} MB in {} ms, {} vertices", l.model.images.len(), px >> 20, packed.len() >> 20, t.elapsed().as_millis(), l.model.positions.len());
                for w in l.warnings.iter().filter(|w| !w.starts_with("replay")).take(3) {
                    println!("  note: {w}");
                }
            }
            Err(e) => println!("  open failed: {e}"),
        }
        if ahead {
            // as a user would: look at the first image a moment before switching
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
        let looks = prep.looks(0);
        for tg in &looks {
            println!("    toggle {:?} ({}) start {} values {:?} names {:?}", tg.label, tg.var, tg.start, tg.values, tg.names);
        }
        if toggles {
            let mut look: HashMap<String, f64> = HashMap::new();
            for tg in looks.iter().filter(|t| t.values.len() > 1).take(3) {
                let next = tg.values.iter().copied().find(|v| *v != tg.start).unwrap_or(tg.values[0]);
                look.insert(tg.var.clone(), next);
                let t = Instant::now();
                match prep.load_look(0, None, &look) {
                    Ok(l) => println!("  toggle {} = {next}: {} ms, {} parts", tg.label, t.elapsed().as_millis(), l.model.parts.len()),
                    Err(e) => println!("  toggle failed: {e}"),
                }
            }
            let t = Instant::now();
            let _ = prep.load_look(0, None, &none);
            println!("  first look again: {} ms", t.elapsed().as_millis());
        }
        if ini {
            unsafe { std::env::set_var("HUSS_ZZZ_REPLAY", "0") };
            let t = Instant::now();
            let prep = huss_zzz::prepare(std::path::Path::new(path)).unwrap();
            match prep.load_look(0, None, &none) {
                Ok(l) => println!("  ini reader: {} ms, {} parts", t.elapsed().as_millis(), l.model.parts.len()),
                Err(e) => println!("  ini reader failed: {e}"),
            }
            unsafe { std::env::set_var("HUSS_ZZZ_REPLAY", "1") };
        }
    }
    huss_zzz::replay::helper::stop();
}
