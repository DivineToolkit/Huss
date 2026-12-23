//! Times the League open path natively: cargo run --release -p huss-league --example league_time -- <skin> [ids...]
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.get(1).is_some_and(|x| x == "--seeks") {
        return seeks(&a[0]);
    }
    let t = Instant::now();
    let lib = huss_league::skin::Library::open(std::path::Path::new(&a[0])).unwrap();
    println!("open {:?} models {}", t.elapsed(), lib.models.len());
    let ids: Vec<usize> = a[1..].iter().map(|s| s.parse().unwrap()).collect();
    for id in if ids.is_empty() { vec![0] } else { ids } {
        let t = Instant::now();
        let (m, _) = lib.load(id).unwrap();
        let tl = t.elapsed();
        let t = Instant::now();
        let p = huss_core::pack::pack(&m);
        let tp = t.elapsed();
        let t = Instant::now();
        let list = lib.animations(id).unwrap();
        let ta = t.elapsed();
        let t = Instant::now();
        let (clips, _) = lib.load_clips(id).unwrap();
        let tc = t.elapsed();
        let t = Instant::now();
        let cp = huss_core::pack::pack_clips(&clips);
        let tcp = t.elapsed();
        println!("model {id}: load {tl:?} pack {tp:?} ({} MB, {} images {}px) | anim list {ta:?} ({}) clips {tc:?} pack {tcp:?} ({} MB)", p.len() / 1_000_000, m.images.len(), m.images.iter().map(|i| i.width).max().unwrap_or(0), list.len(), cp.len() / 1_000_000);
    }
}

/// How far the disk head travels for the reads of opening a game WAD (skin bins, then model 0's clips), in the order
/// the reads were made before (list order) and now (disk order): `league_time <wad> --seeks`.
#[allow(dead_code)]
pub fn seeks(path: &str) {
    use std::collections::HashMap;
    let b = std::fs::read(path).unwrap();
    let count = u32::from_le_bytes(b[268..272].try_into().unwrap()) as usize;
    let mut off: HashMap<u64, u64> = HashMap::new();
    for i in 0..count {
        let p = 272 + i * 32;
        off.insert(u64::from_le_bytes(b[p..p + 8].try_into().unwrap()), u32::from_le_bytes(b[p + 8..p + 12].try_into().unwrap()) as u64);
    }
    let lib = huss_league::skin::Library::open(std::path::Path::new(path)).unwrap();
    let champ = std::path::Path::new(path).file_name().unwrap().to_string_lossy().to_lowercase().replace(".wad.client", "");
    let bins: Vec<u64> = (0..=150).map(|n| huss_league::wad::path_hash(&format!("data/characters/{champ}/skins/skin{n}.bin"))).filter(|h| off.contains_key(h)).collect();
    let clips: Vec<u64> = lib.animations(0).unwrap().iter().filter_map(|a| lib.pkg.files[a.file].hash).collect();
    for (what, list) in [("skin bins", bins), ("model 0 clips", clips)] {
        let travel = |o: &[u64]| -> (u64, usize) {
            let mut at = 0u64;
            let (mut dist, mut back) = (0u64, 0usize);
            for &x in o {
                dist += x.abs_diff(at);
                back += (x < at) as usize;
                at = x;
            }
            (dist, back)
        };
        let before: Vec<u64> = list.iter().map(|h| off[h]).collect();
        let mut after = before.clone();
        after.sort();
        let (d0, b0) = travel(&before);
        let (d1, b1) = travel(&after);
        println!("{what}: {} reads; head travel before {} MB ({b0} backward jumps), now {} MB ({b1})", list.len(), d0 >> 20, d1 >> 20);
    }
}
