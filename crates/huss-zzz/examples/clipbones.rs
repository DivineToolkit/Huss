//! Which rig bones a packed clip moves, and which it leaves still (left to the game's physics):
//! cargo run -p huss-zzz --example clipbones --release -- <rig dir> <clip.hclip> [name filter]
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dir = std::path::Path::new(&a[0]);
    let rig = huss_zzz::gamerig::load_fbx(&dir.join("model.fbx")).unwrap();
    let clip = huss_core::pack::unpack_clips(&std::fs::read(&a[1]).unwrap()).unwrap().pop().unwrap();
    let filter = a.get(2).map(|f| f.to_lowercase());
    let tracked: std::collections::HashSet<u32> = clip.tracks.iter().filter(|t| t.r.times.len() > 1 || t.t.times.len() > 1).map(|t| t.bone_hash).collect();
    let (mut moved, mut still) = (0, 0);
    for b in &rig.bones {
        let m = tracked.contains(&b.hash);
        if m { moved += 1 } else { still += 1 }
        if filter.as_ref().is_none_or(|f| b.name.to_lowercase().contains(f.as_str())) {
            println!("{} {}", if m { "moves" } else { "still" }, b.name);
        }
    }
    println!("{} bones: {moved} move, {still} still; clip {:.2}s", rig.bones.len(), clip.duration);
}
