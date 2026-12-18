//! cargo run -p huss-league --example anims --release -- <skin path> [dump dir]
//! Lists each model's animations, loads them all, prints sizes/timings; with a dump dir, writes
//! every .anm (as <index>.anm) plus list.json and samples.json (Rust samples for the JS parity check).
use huss_league::skin::Library;
use std::fmt::Write as _;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("skin path");
    let dump = args.next();
    let t = std::time::Instant::now();
    let lib = Library::open(std::path::Path::new(&path)).expect("open");
    println!("opened in {:?}", t.elapsed());
    let mut list_json = String::from("[");
    let mut samples = String::from("[");
    for m in &lib.models {
        let t = std::time::Instant::now();
        let anims = lib.animations(m.id).expect("animations");
        println!("model {} '{}': {} animations listed in {:?}", m.id, m.label, anims.len(), t.elapsed());
        let t = std::time::Instant::now();
        let (clips, warn) = lib.load_clips(m.id).expect("clips");
        let packed = huss_core::pack::pack_clips(&clips);
        println!("  loaded {} clips in {:?}, packed {:.2} MB, warnings {:?}", clips.len(), t.elapsed(), packed.len() as f64 / 1048576.0, warn);
        let mut kinds = std::collections::HashMap::new();
        for c in &clips {
            *kinds.entry(format!("{:?}", c.interp)).or_insert(0) += 1;
        }
        println!("  interp kinds {kinds:?}");
        for (k, a) in anims.iter().enumerate() {
            if k < 8 || k + 3 > anims.len() {
                println!("  - {} ({})", a.name, a.path);
            }
            if let Some(dir) = &dump {
                let bytes = lib.read(a.file).unwrap();
                std::fs::write(format!("{dir}/{}_{k}.anm", m.id), &bytes).unwrap();
                write!(list_json, "{}{{\"model\":{},\"name\":{:?},\"path\":{:?},\"file\":\"{}_{k}.anm\"}}", if list_json.len() > 1 { "," } else { "" }, m.id, a.name, a.path, m.id).unwrap();
                let Ok(c) = lib.load_clip(a) else { continue };
                for tr in (0..c.tracks.len()).step_by(3) {
                    for &frac in &[0.0f32, 0.13, 0.37, 0.5, 0.71, 0.99, 1.0] {
                        let time = c.duration * frac;
                        let s = c.sample(tr, time);
                        let f = |o: Option<Vec<f32>>| o.map_or("null".to_string(), |v| format!("{v:?}"));
                        write!(
                            samples,
                            "{}{{\"file\":\"{}_{k}.anm\",\"track\":{tr},\"hash\":{},\"time\":{:.12},\"t\":{},\"r\":{},\"s\":{}}}",
                            if samples.len() > 1 { "," } else { "" },
                            m.id,
                            c.tracks[tr].bone_hash,
                            time as f64,
                            f(s.t.map(|v| v.to_vec())),
                            f(s.r.map(|v| v.to_vec())),
                            f(s.s.map(|v| v.to_vec()))
                        )
                        .unwrap();
                    }
                }
            }
        }
    }
    if let Some(dir) = &dump {
        std::fs::write(format!("{dir}/list.json"), list_json + "]").unwrap();
        std::fs::write(format!("{dir}/samples.json"), samples + "]").unwrap();
    }
}
