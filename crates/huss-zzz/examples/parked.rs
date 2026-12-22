//! Bones under the floor in each shown clip's first frame: cargo run -p huss-zzz --example parked --release -- <Agent>
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dir = huss_zzz::gamerig::rig_dir(&a[0]);
    let rig = huss_zzz::gamerig::load_dir(&dir).unwrap();
    let (clips, _) = huss_zzz::gamerig::load_clips(&dir, &rig);
    for c in huss_zzz::gamerig::main_set(clips) {
        let at = huss_zzz::gamerig::first_frame(&c, &rig);
        let low: Vec<String> = (0..rig.bones.len()).filter(|&b| at[b][1] < -20.0).map(|b| format!("{}({:.0})", rig.bones[b].name, at[b][1])).collect();
        println!("{}: {} under -20: {:?}", c.name, low.len(), &low[..low.len().min(12)]);
    }
}
