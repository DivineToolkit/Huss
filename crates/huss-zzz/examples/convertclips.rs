//! Turns every Unity .anim under a folder into Huss clip files in a rig's anims folder:
//! cargo run -p huss-zzz --example convertclips --release -- <model.fbx> <anim folder> <rig anims folder>
fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(d).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "anim") {
            out.push(p);
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let rig = huss_zzz::gamerig::load_fbx(std::path::Path::new(&a[0])).unwrap();
    let mut files = Vec::new();
    walk(std::path::Path::new(&a[1]), &mut files);
    let dest = std::path::Path::new(&a[2]);
    std::fs::create_dir_all(dest).unwrap();
    let (mut ok, mut bad, mut bytes) = (0, Vec::new(), 0u64);
    for f in &files {
        match huss_zzz::gamerig::compact(f, &rig) {
            Ok(_) => {
                let h = f.with_extension("hclip");
                let stem = f.file_stem().unwrap().to_string_lossy().into_owned();
                let mut to = dest.join(format!("{stem}.hclip"));
                let mut k = 2;
                while to.exists() {
                    to = dest.join(format!("{stem}_{k}.hclip"));
                    k += 1;
                }
                bytes += std::fs::metadata(&h).unwrap().len();
                std::fs::rename(&h, &to).unwrap();
                ok += 1;
            }
            Err(e) => bad.push(e),
        }
    }
    println!("{ok} clips kept ({} MB), {} skipped", bytes / 1_000_000, bad.len());
    for e in bad.iter().take(30) {
        println!("  skipped: {e}");
    }
}
