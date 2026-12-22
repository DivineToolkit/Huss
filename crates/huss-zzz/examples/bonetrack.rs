//! A bone's track in each of a rig's shown clips (first key) beside its rest:
//! cargo run -p huss-zzz --example bonetrack --release -- <Agent> <bone name part>
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dir = huss_zzz::gamerig::rig_dir(&a[0]);
    let rig = huss_zzz::gamerig::load_dir(&dir).unwrap();
    let (clips, _) = huss_zzz::gamerig::load_clips(&dir, &rig);
    let clips = huss_zzz::gamerig::main_set(clips);
    let f = a[1].to_lowercase();
    for b in rig.bones.iter().filter(|b| b.name.to_lowercase().contains(&f)).take(6) {
        let parent = if b.parent >= 0 { rig.bones[b.parent as usize].name.as_str() } else { "-" };
        println!("{} (parent {parent}) rest t {:?} s {:?}", b.name, b.t, b.s);
        for c in &clips {
            match c.track_of(b.hash) {
                Some(k) => {
                    let s = c.sample(k, 0.0);
                    println!("   {:16} t {:?} s {:?}", c.name, s.t, s.s);
                }
                None => println!("   {:16} (no track)", c.name),
            }
        }
    }
}
