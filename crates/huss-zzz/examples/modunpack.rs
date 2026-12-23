//! Unpacks a mod archive (zip, rar, 7z) the way Huss reads it, to look at its files.
//!
//! cargo run -p huss-zzz --example modunpack --release -- <archive> <out dir> [--ini]
//!
//! `--ini`: only the inis and shaders (.hlsl), not the buffers and pictures.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(arch), Some(out)) = (args.first(), args.get(1)) else {
        eprintln!("usage: modunpack <archive> <out dir> [--ini]");
        std::process::exit(2);
    };
    let only_text = args.iter().any(|a| a == "--ini");
    let src = huss_zzz::source::Source::open(std::path::Path::new(arch)).expect("open");
    let mut n = 0;
    for f in src.files() {
        let low = f.to_lowercase();
        if only_text && !(low.ends_with(".ini") || low.ends_with(".hlsl") || low.ends_with(".txt")) {
            continue;
        }
        let Some(safe) = huss_zzz::source::normalize(f) else { continue };
        let to = std::path::Path::new(out).join(&safe);
        if let Some(p) = to.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        match src.read(f) {
            Ok(b) => {
                if std::fs::write(&to, b).is_ok() {
                    n += 1;
                }
            }
            Err(e) => eprintln!("{f}: {e}"),
        }
    }
    println!("{n} files");
}
