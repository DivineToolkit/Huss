//! Which of a rig's clips leave the body at rest: cargo run -p huss-zzz --example clipscan --release -- <rig dir>
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let rig = huss_zzz::gamerig::load_fbx(&dir.join("model.fbx")).unwrap();
    let (clips, warn) = huss_zzz::gamerig::load_clips(&dir, &rig);
    println!("{} clips, {} warnings", clips.len(), warn.len());
    let find = |n: &str| rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case(n)).unwrap();
    let watch = ["Bip001 Pelvis", "Bip001 Spine", "Bip001 L UpperArm", "Bip001 R Forearm", "Bip001 L Thigh"];
    let mut bad = 0;
    for c in &clips {
        let mut moved = Vec::new();
        for w in watch {
            let b = &rig.bones[find(w)];
            let m = c.track_of(b.hash).map(|k| {
                let s = c.sample(k, c.duration * 0.5);
                s.r.map(|q| {
                    let d = (q[0] * b.r[0] + q[1] * b.r[1] + q[2] * b.r[2] + q[3] * b.r[3]).abs().min(1.0);
                    (2.0 * d.acos()).to_degrees()
                }).unwrap_or(-1.0)
            });
            moved.push(m);
        }
        let rest = moved[2].is_none_or(|d| d < 3.0) && moved[3].is_none_or(|d| d < 3.0);
        if rest {
            bad += 1;
            println!("REST  {:50} {:5.2}s tracks {:3} morphs {:2} arm {:?}", c.name, c.duration, c.tracks.len(), c.morphs.len(), &moved[2..4]);
        }
    }
    println!("{bad} clips keep the arms at rest");
}
