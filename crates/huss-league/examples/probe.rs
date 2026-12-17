//! cargo run -p huss-league --example probe --release -- <skin path>...
use huss_league::skin::Library;

fn main() {
    for arg in std::env::args().skip(1) {
        let t = std::time::Instant::now();
        println!("== {arg}");
        let lib = match Library::open(std::path::Path::new(&arg)) {
            Ok(l) => l,
            Err(e) => {
                println!("  open failed: {e}");
                continue;
            }
        };
        println!("  {} files, wads {:?}, opened in {:?}", lib.pkg.files.len(), lib.pkg.wad_names(), t.elapsed());
        for m in &lib.models {
            println!(
                "  model {} '{}' skn={} skl={:?} tex={:?} overrides={} hidden={:?} dup={} animBins={}",
                m.id, m.label, lib.file(m.skn).path, m.skl.map(|i| lib.file(i).path.clone()), m.texture.map(|i| lib.file(i).path.clone()),
                m.overrides.len(), m.hidden, m.duplicates, m.animation_bins.len()
            );
            let t = std::time::Instant::now();
            match lib.load(m.id) {
                Ok((model, warn)) => {
                    let (lo, hi) = model.body_bounds();
                    println!(
                        "    verts={} tris={} parts={} bones={} images={:?} bounds={:?}..{:?} in {:?}",
                        model.positions.len(), model.indices.len() / 3, model.parts.len(), model.bones.len(),
                        model.images.iter().map(|i| (i.width, i.height, i.has_alpha)).collect::<Vec<_>>(), lo, hi, t.elapsed()
                    );
                    for p in &model.parts {
                        println!("      part '{}' tris={} tex={:?} visible={} effect={} alpha={:?}", p.name, p.index_count / 3, p.texture, p.visible, p.is_effect, p.alpha);
                    }
                    for w in warn {
                        println!("    ! {w}");
                    }
                    let packed = huss_core::pack::pack(&model);
                    println!("    packed {} MB", packed.len() / (1 << 20));
                }
                Err(e) => println!("    load failed: {e}"),
            }
        }
    }
}
