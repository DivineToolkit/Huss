//! Where bones stand (world, units) in each shown clip at a time (default 0), after Huss's clip rules:
//! cargo run -p huss-zzz --example bonesat --release -- <Agent> <bone name part>[,<part>...] [time]
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dir = huss_zzz::gamerig::rig_dir(&a[0]);
    let rig = huss_zzz::gamerig::load_dir(&dir).unwrap();
    let (clips, _) = huss_zzz::gamerig::load_clips(&dir, &rig);
    let clips = huss_zzz::gamerig::main_set(clips);
    let parts: Vec<String> = a[1].to_lowercase().split(',').map(str::to_string).collect();
    for c in &clips {
        let at = huss_zzz::gamerig::first_frame(c, &rig);
        println!("== {} ({:.1} s)", c.name, c.duration);
        for (i, b) in rig.bones.iter().enumerate() {
            let l = b.name.to_lowercase();
            if parts.iter().any(|p| l.contains(p.as_str())) {
                let parent = usize::try_from(b.parent).ok().map_or("-", |p| rig.bones[p].name.as_str());
                println!("  {:28} {:8.1} {:8.1} {:8.1}  (under {parent})", b.name, at[i][0], at[i][1], at[i][2]);
            }
        }
    }
}
