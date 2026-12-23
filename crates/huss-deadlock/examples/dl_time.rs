//! Times the Deadlock open path and checks the hero cache gives the same bytes:
//! cargo run --release -p huss-deadlock --example dl_time -- <skin>...
use std::time::Instant;
fn digest(b: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(b).iter().take(8).map(|x| format!("{x:02x}")).collect()
}
fn main() {
    for skin in std::env::args().skip(1) {
        let t = Instant::now();
        let prep = huss_deadlock::skin::prepare(std::path::Path::new(&skin), &|s| println!("  step {s}")).unwrap();
        println!("prepare {:?} models {}", t.elapsed(), prep.models.len());
        for (id, m) in prep.models.iter().enumerate() {
            let glb = prep.glb_path(id).unwrap();
            let _ = std::fs::remove_file(glb.with_extension("hcache"));
            let t = Instant::now();
            let buf = std::fs::read(&glb).unwrap();
            let h = huss_deadlock::hero::convert(&buf, glb.parent().unwrap(), &m.hero, &m.label, m.mesh_visible.as_deref(), m.constraints.as_deref()).unwrap();
            let tc = t.elapsed();
            let (pm, pc) = (huss_core::pack::pack(&h.model), huss_core::pack::pack_clips(&h.clips));
            println!("{}: convert {tc:?} model {} ({} MB) clips {} ({} MB)", m.hero, digest(&pm), pm.len() / 1_000_000, digest(&pc), pc.len() / 1_000_000);
            for round in 0..3 {
                let t = Instant::now();
                let h2 = huss_deadlock::hero::load(&glb, &m.hero, &m.label, m.mesh_visible.as_deref(), m.constraints.as_deref()).unwrap();
                let tl = t.elapsed();
                let (qm, qc) = (huss_core::pack::pack(&h2.model), huss_core::pack::pack_clips(&h2.clips));
                println!("  load #{round} {tl:?} same model {} same clips {} same notes {}", qm == pm, qc == pc, h2.warnings == h.warnings);
                std::thread::sleep(std::time::Duration::from_millis(1500));
            }
            let c = glb.with_extension("hcache");
            println!("  hcache {} KB (glb {} MB)", std::fs::metadata(&c).map(|m| m.len() / 1000).unwrap_or(0), buf.len() / 1_000_000);
        }
    }
}
