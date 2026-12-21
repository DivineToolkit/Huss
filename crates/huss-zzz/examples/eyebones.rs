//! What a clip does to the eye bones: cargo run -p huss-zzz --example eyebones -- <model.fbx> <clip.anim>
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let rig = huss_zzz::gamerig::load_fbx(std::path::Path::new(&a[0])).unwrap();
    let clip = huss_zzz::gamerig::load_anim(std::path::Path::new(&a[1]), &rig).unwrap();
    for (bi, b) in rig.bones.iter().enumerate() {
        if !b.name.contains("Eye") {
            continue;
        }
        println!("{bi} {} bind t {:?} r {:?} s {:?}", b.name, b.t, b.r, b.s);
        let Some(k) = clip.track_of(b.hash) else {
            println!("  not animated");
            continue;
        };
        for t in [0.0, 0.5, 2.5, 2.5833335, 2.65] {
            let s = clip.sample(k, t);
            println!("  t {t}: t {:?} r {:?} s {:?}", s.t, s.r, s.s);
        }
    }
}
