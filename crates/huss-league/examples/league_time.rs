//! Times the League open path natively: cargo run --release -p huss-league --example league_time -- <skin> [ids...]
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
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
