//! Times opening a ZZZ mod the way Huss does: prepare, then each model loaded twice (the second as a look switch
//! would), with every step line and the silent gaps between them.
//! cargo run -p huss-zzz --example loadtime --release -- <mod>... (LOCALAPPDATA=<scratch> for a cold cache)
use std::sync::{Arc, Mutex};
use std::time::Instant;

fn main() {
    // RIGTIME=<agent>: how long reading its extracted rig and clips takes
    if let Ok(a) = std::env::var("RIGTIME") {
        let d = huss_zzz::gamerig::find(&a).expect("no rig");
        for _ in 0..2 {
            let t = Instant::now();
            let rig = huss_zzz::gamerig::load_dir(&d).unwrap();
            let t1 = t.elapsed();
            let (clips, _) = huss_zzz::gamerig::load_clips(&d, &rig);
            println!("{a}: load_dir {t1:?}, load_clips {:?} ({} clips)", t.elapsed() - t1, clips.len());
        }
        return;
    }
    for p in std::env::args().skip(1) {
        let t = Instant::now();
        let prep = match huss_zzz::prepare(std::path::Path::new(&p)) {
            Ok(x) => x,
            Err(e) => {
                println!("{p}: prepare: {e}");
                continue;
            }
        };
        println!("{p}: prepare {:.1}s, {} models", t.elapsed().as_secs_f32(), prep.models.len());
        if std::env::var_os("PREPARE_ONLY").is_some() {
            continue;
        }
        for (i, m) in prep.models.iter().enumerate() {
            for round in ["first", "again"] {
                let t0 = Instant::now();
                let last: Arc<Mutex<(f32, String)>> = Arc::new(Mutex::new((0.0, String::new())));
                let gap: Arc<Mutex<f32>> = Arc::new(Mutex::new(0.0));
                let (l2, g2) = (last.clone(), gap.clone());
                let step: Box<dyn Fn(&str) + Send> = Box::new(move |s: &str| {
                    let now = t0.elapsed().as_secs_f32();
                    let mut l = l2.lock().unwrap();
                    let mut g = g2.lock().unwrap();
                    *g = g.max(now - l.0);
                    // a percent line repeats: print only when the text before the percent changes
                    let head = s.split(" · ").next().unwrap_or(s).to_string();
                    if head != l.1 {
                        println!("   {now:6.1}s {s}");
                        l.1 = head;
                    }
                    l.0 = now;
                });
                let r = prep.load_look(i, Some(step), &Default::default());
                let secs = t0.elapsed().as_secs_f32();
                let tail = secs - last.lock().unwrap().0;
                match r {
                    Ok(l) if std::env::var_os("FINGERPRINT").is_some() => println!("  [{i}] {round} {}", fingerprint(&l)),
                    Ok(l) => println!("  [{i}] {} {round}: {secs:.1}s, {} parts, {} images, longest silence {:.1}s (end {tail:.1}s)", m.label, l.model.parts.len(), l.model.images.len(), gap.lock().unwrap().max(tail)),
                    Err(e) => println!("  [{i}] {} {round}: ERROR {e} ({secs:.1}s)", m.label),
                }
            }
        }
    }
}

/// What the model draws, as one line of hashes: each part (its name, triangles, textures and maps by their pixels),
/// the vertices, the skeleton and the clips. Two builds that draw the same give the same line.
fn fingerprint(l: &huss_zzz::mesh::Loaded) -> String {
    fn h(bytes: &[u8], mut x: u64) -> u64 {
        for &b in bytes {
            x = (x ^ b as u64).wrapping_mul(0x100000001b3);
        }
        x
    }
    let m = &l.model;
    let img = |t: Option<u32>| t.and_then(|t| m.images.get(t as usize)).map_or(0, |i| h(&i.rgba, h(format!("{}x{} {} {}", i.width, i.height, i.linear, i.has_alpha).as_bytes(), 0xcbf29ce484222325)) & 0xffff_ffff);
    let mut out = String::new();
    for p in &m.parts {
        let gm = p.game_material.as_deref();
        out.push_str(&format!(
            "{}:{}+{}/{}v{} t{:08x} n{:08x} l{:08x} m{:08x} p{} f{} a{:?};",
            p.name, p.start_index, p.index_count, p.start_vertex, p.vertex_count, img(p.texture), img(p.normal_tex), img(gm.and_then(|g| g.light_tex)), img(gm.and_then(|g| g.material_tex)), gm.map_or(0, |g| g.params.len()), p.flat, p.alpha
        ));
    }
    let pos: Vec<u8> = m.positions.iter().flat_map(|p| p.iter().flat_map(|f| f.to_le_bytes())).collect();
    let idx: Vec<u8> = m.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    let bones: String = m.bones.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(",");
    format!("parts={} images={} pos={:016x} idx={:016x} bones={:016x} clips={} | {:016x}", m.parts.len(), m.images.len(), h(&pos, 1), h(&idx, 1), h(bones.as_bytes(), 1), l.clips.len(), h(out.as_bytes(), 1))
}
