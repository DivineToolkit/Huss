//! Reads the real thumbnail PSDs with huss_thumb::psd and compares the result with 1.2.7's extraction.
//! `cargo run -p huss-thumb --release --example psd_extract -- [out_dir] [ref_root]`
//! out_dir gets <game>/model.json + PNGs; ref_root holds <game>/<key>/ from thumbtemplate.js.

use huss_thumb::image::{read_png, Rgba};
use std::path::{Path, PathBuf};

const TEMPLATES: &str = r"D:\Only Edit\After Effects + Plugins\Projects\MY Projects\Templates";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| r"C:\Users\PC\AppData\Local\Temp\claude\s\668114395820\scratchpad\rustpsd".into()));
    let refs = args.get(2).cloned().unwrap_or_else(|| r"C:\Users\PC\AppData\Local\Temp\claude\s\668114395820\scratchpad\ref\lad\SkinShot Studio\thumb".into());
    let mut bad = 0;
    for (game, psd) in [("league", r"Spotlight Template\Spotlight Template.psd"), ("deadlock", r"Deadlock Template\Deadlock Thumbnail Template.psd")] {
        let path = Path::new(TEMPLATES).join(psd);
        let Ok(bytes) = std::fs::read(&path) else {
            println!("{game}: {} not found, skipped", path.display());
            continue;
        };
        let t = std::time::Instant::now();
        let ex = huss_thumb::psd::extract(&bytes, &path.file_name().unwrap().to_string_lossy()).expect("extract");
        println!("{game}: read in {:?}", t.elapsed());
        let dir = out.join(game);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("model.json"), serde_json::to_string(&ex.model).unwrap()).unwrap();
        for (name, img) in &ex.files {
            std::fs::write(dir.join(name), img.to_png()).unwrap();
        }
        // the reference: the one key folder under <ref_root>/<game>
        let Some(rdir) = std::fs::read_dir(Path::new(&refs).join(game)).ok().and_then(|mut d| d.next()).and_then(|e| e.ok()).map(|e| e.path()) else {
            println!("{game}: no reference");
            continue;
        };
        bad += compare(&ex, &rdir);
    }
    if bad > 0 {
        std::process::exit(1);
    }
}

fn compare(ex: &huss_thumb::psd::Extracted, rdir: &Path) -> usize {
    let mut bad = 0;
    // through text both ways: serde_json (without float_roundtrip) reads some numbers 1 ulp off, the same way for both
    let mine: serde_json::Value = serde_json::from_str(&serde_json::to_string(&ex.model).unwrap()).unwrap();
    let theirs: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(rdir.join("model.json")).unwrap()).unwrap();
    if huss_thumb::json_eq(&mine, &theirs) {
        println!("  model.json: same");
    } else {
        bad += 1;
        println!("  model.json: DIFFERENT\n    mine:   {}\n    theirs: {}", mine, theirs);
    }
    let mut names: Vec<String> = std::fs::read_dir(rdir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".png")).collect();
    names.sort();
    for (n, _) in &ex.files {
        if !names.contains(n) {
            bad += 1;
            println!("  {n}: extra (not in the reference)");
        }
    }
    for n in names {
        let Some((_, img)) = ex.files.iter().find(|(f, _)| *f == n) else {
            bad += 1;
            println!("  {n}: MISSING");
            continue;
        };
        let r = read_png(&rdir.join(&n)).unwrap();
        let (count, max) = diff(img, &r);
        if count > 0 || img.width != r.width || img.height != r.height {
            bad += 1;
        }
        println!("  {n}: {}x{} vs {}x{}, differing pixels {count}, max abs diff {max}", img.width, img.height, r.width, r.height);
    }
    bad
}

fn diff(a: &Rgba, b: &Rgba) -> (usize, u8) {
    if a.width != b.width || a.height != b.height {
        return (usize::MAX, 255);
    }
    let mut count = 0;
    let mut max = 0u8;
    for (p, q) in a.data.chunks_exact(4).zip(b.data.chunks_exact(4)) {
        let d = p.iter().zip(q).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        if d > 0 {
            count += 1;
            max = max.max(d);
        }
    }
    (count, max)
}
