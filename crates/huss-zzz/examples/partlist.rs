//! Loads every model of every mod given (as Huss does, without pulling rigs from the game) and prints its parts
//! with their index and vertex counts, to compare the geometry two builds assemble:
//! cargo run -p huss-zzz --example partlist --release -- <mod>... > parts.txt
fn main() {
    // SAFETY: set before any thread starts
    unsafe { std::env::set_var("HUSS_NO_GAME_RIG", "1") };
    for p in std::env::args().skip(1) {
        let stem = std::path::Path::new(&p).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let prep = match huss_zzz::prepare(std::path::Path::new(&p)) {
            Ok(x) => x,
            Err(e) => {
                println!("{stem}\tPREPARE\t{e}");
                continue;
            }
        };
        for (i, m) in prep.models.iter().enumerate() {
            match prep.load_look(i, None, &Default::default()) {
                Ok(l) => {
                    let md = &l.model;
                    let tris: u32 = md.parts.iter().map(|p| p.index_count / 3).sum();
                    let untex = md.parts.iter().filter(|p| p.texture.is_none()).count();
                    // a vertex count of what the parts draw (vertices loaded but never drawn are not counted)
                    let mut used = std::collections::BTreeSet::new();
                    for p in &md.parts {
                        used.insert((p.start_vertex, p.vertex_count));
                    }
                    let drawn: u32 = used.iter().map(|(_, c)| c).sum();
                    let uvless = md.parts.iter().filter(|p| {
                        let r = p.start_vertex as usize..(p.start_vertex + p.vertex_count) as usize;
                        md.uvs.get(r).is_some_and(|u| !u.is_empty() && u.iter().all(|x| x[0] == 0.0 && x[1] == 0.0))
                    }).count();
                    println!("{stem}\t{i}\t{}\tparts={}\ttris={tris}\tverts={drawn}\tallverts={}\tuntex={untex}\tnouv={uvless}\tagent={:?}", m.label, md.parts.len(), md.positions.len(), l.agent);
                    for p in &md.parts {
                        println!("  part\t{}\t{}\t{}", p.name, p.index_count, p.vertex_count);
                    }
                    for w in &l.warnings {
                        if w.contains("vertex buffer") || w.contains("texture coordinates") || w.contains("past its") {
                            println!("  warn\t{w}");
                        }
                    }
                }
                Err(e) => println!("{stem}\t{i}\t{}\tERROR\t{e}", m.label),
            }
        }
    }
}
