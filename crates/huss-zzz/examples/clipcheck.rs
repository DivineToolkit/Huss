//! Compacts a clip and reports the size and the worst drift from the original:
//! cargo run -p huss-zzz --example clipcheck --release -- <model.fbx> <clip.anim> <out dir>
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let rig = huss_zzz::gamerig::load_fbx(std::path::Path::new(&a[0])).unwrap();
    let src = std::path::Path::new(&a[1]);
    let out = std::path::Path::new(&a[2]).join(src.file_name().unwrap());
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    std::fs::copy(src, &out).unwrap();
    let t = std::time::Instant::now();
    let full = huss_zzz::gamerig::load_anim(&out, &rig).unwrap();
    let small = huss_zzz::gamerig::compact(&out, &rig).unwrap();
    println!("converted in {:?}", t.elapsed());
    let keys = |c: &huss_core::anim::Clip| c.tracks.iter().map(|t| t.t.times.len() + t.r.times.len() + t.s.times.len()).sum::<usize>() + c.morphs.iter().map(|m| m.keys.times.len()).sum::<usize>();
    println!("keys {} -> {}; files {} MB -> {} KB", keys(&full), keys(&small), std::fs::metadata(&out).unwrap().len() / 1_000_000, std::fs::metadata(out.with_extension("hclip")).unwrap().len() / 1000);
    let (mut dr, mut dt, mut dm) = (0f32, 0f32, 0f32);
    let mut t = 0.0;
    while t <= full.duration {
        for k in 0..full.tracks.len() {
            let (x, y) = (full.sample(k, t), small.sample(k, t));
            if let (Some(p), Some(q)) = (x.r, y.r) {
                dr = dr.max(1.0 - (0..4).map(|i| p[i] * q[i]).sum::<f32>().abs());
            }
            if let (Some(p), Some(q)) = (x.t, y.t) {
                dt = dt.max((0..3).map(|i| (p[i] - q[i]).abs()).fold(0.0, f32::max));
            }
        }
        for k in 0..full.morphs.len() {
            dm = dm.max((full.sample_morph(k, t) - small.sample_morph(k, t)).abs());
        }
        t += 1.0 / 120.0;
    }
    println!("worst: rotation {:.4} deg, move {dt:.4} units, face {dm:.4}", (1.0 - dr).clamp(-1.0, 1.0).acos().to_degrees() * 2.0);
}
