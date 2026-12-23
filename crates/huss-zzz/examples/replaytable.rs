//! Builds agents' replay draw tables and compares them with another table (the S3render spike's cache): hashes,
//! draws, and each comp's default and optional flags.
//!   cargo run -p huss-zzz --example replaytable -- <Agent>... [--against <dir of <Agent>/table.json>]
//! Set HUSS_REPLAY_CACHE to keep the tables away from the app's cache.
use huss_zzz::replay::table;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let against = args.iter().position(|a| a == "--against").and_then(|i| args.get(i + 1)).cloned();
    for agent in args.iter().filter(|a| !a.starts_with("--") && Some(*a) != against.as_ref()) {
        let t = std::time::Instant::now();
        let dir = table::table_dir(agent);
        let _ = std::fs::remove_dir_all(&dir);
        if let Err(e) = table::build(agent, &dir, &|s| eprintln!("  {s}")) {
            println!("{agent}: FAILED {e}");
            continue;
        }
        let tb = table::Table::load(&dir).unwrap();
        println!("{agent}: {} comps, {} draws, {} textures in {:.1}s ({})", tb.comps.len(), tb.draws.len(), tb.textures.len(), t.elapsed().as_secs_f32(), std::fs::read_to_string(dir.join("timing.txt")).unwrap_or_default().trim());
        let Some(base) = &against else { continue };
        let Ok(bytes) = std::fs::read(std::path::Path::new(base).join(agent).join("table.json")) else {
            println!("  no table to compare");
            continue;
        };
        let other: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let (mut same, mut total) = (0, 0);
        for c in other["components"].as_array().unwrap() {
            let name = c["name"].as_str().unwrap();
            let mine = tb.comps.iter().find(|m| m.name == name);
            if let Some(m) = mine {
                for (k, v) in [("default", m.default), ("optional", m.optional)] {
                    if c[k].as_bool().is_some_and(|x| x != v) {
                        println!("  FLAG {name} {k}: theirs {} mine {v}", c[k]);
                    }
                }
            }
            for k in ["ib", "position_vb", "texcoord_vb", "blend_vb", "draw_vb"] {
                let want = c["hash"][k].as_str();
                let got = mine.and_then(|m| match k {
                    "ib" => Some(m.hash.ib.as_str()),
                    "position_vb" => Some(m.hash.position_vb.as_str()),
                    "texcoord_vb" => Some(m.hash.texcoord_vb.as_str()),
                    "blend_vb" => m.hash.blend_vb.as_deref(),
                    _ => Some(m.hash.draw_vb.as_str()),
                });
                total += 1;
                if want == got {
                    same += 1;
                } else {
                    println!("  DIFF {name} {k}: theirs {want:?} mine {got:?}");
                }
            }
        }
        let theirs_draws = other["draws"].as_array().unwrap();
        let mut dsame = 0;
        for d in theirs_draws {
            let hit = tb.draws.iter().any(|m| {
                m.comp == d["comp"].as_str().unwrap()
                    && m.first as u64 == d["first"].as_u64().unwrap()
                    && m.count as u64 == d["count"].as_u64().unwrap()
                    && m.family.as_deref() == d["family"].as_str()
                    && m.slots.iter().map(|(s, n)| (s.to_string(), n.clone())).collect::<Vec<_>>()
                        == d["slots"].as_object().unwrap().iter().map(|(s, n)| (s.clone(), n.as_str().unwrap().to_string())).collect::<Vec<_>>()
            });
            if hit {
                dsame += 1;
            } else {
                println!("  DRAW DIFF {d}");
            }
        }
        println!("  hashes {same}/{total} same, comps {} vs {}, draws {dsame}/{} same (mine {})", tb.comps.len(), other["components"].as_array().unwrap().len(), theirs_draws.len(), tb.draws.len());
    }
}
