//! Prints the packed model/clip hashes of each hero of the skins (to compare two builds).
fn digest(b: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(b).iter().take(8).map(|x| format!("{x:02x}")).collect()
}
fn main() {
    for skin in std::env::args().skip(1) {
        let prep = huss_deadlock::skin::prepare(std::path::Path::new(&skin), &|_| {}).unwrap();
        for (id, m) in prep.models.iter().enumerate() {
            let glb = prep.glb_path(id).unwrap();
            let buf = std::fs::read(&glb).unwrap();
            let h = huss_deadlock::hero::convert(&buf, glb.parent().unwrap(), &m.hero, &m.label, m.mesh_visible.as_deref(), m.constraints.as_deref()).unwrap();
            if let Ok(d) = std::env::var("DUMP") { std::fs::write(format!("{d}/{}.model", m.hero), huss_core::pack::pack(&h.model)).unwrap(); }
            println!("{} model {} clips {} notes {:?}", m.hero, digest(&huss_core::pack::pack(&h.model)), digest(&huss_core::pack::pack_clips(&h.clips)), h.warnings);
        }
    }
}
