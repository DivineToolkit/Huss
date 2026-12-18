//! The real thumbnail PSDs read with huss_thumb::psd must give exactly what 1.2.7 (thumbtemplate.js + ag-psd)
//! gave: the bundled templates/thumbnail[-deadlock] are that extraction. Skipped where the PSDs are absent
//! (set HUSS_TEMPLATES to the Templates folder, default: this PC's).

use huss_thumb::image::read_png;
use std::path::{Path, PathBuf};

fn templates() -> PathBuf {
    std::env::var("HUSS_TEMPLATES").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(r"D:\Only Edit\After Effects + Plugins\Projects\MY Projects\Templates"))
}

fn check(psd: &str, bundled: &str) {
    let path = templates().join(psd);
    let Ok(bytes) = std::fs::read(&path) else {
        eprintln!("{} not found: skipped", path.display());
        return;
    };
    let ex = huss_thumb::psd::extract(&bytes, &path.file_name().unwrap().to_string_lossy()).unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates").join(bundled);
    let mut theirs: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("model.json")).unwrap()).unwrap();
    let key = theirs.as_object_mut().unwrap().remove("key");
    // both through text, so serde_json's float reading treats them alike
    let mine: serde_json::Value = serde_json::from_str(&serde_json::to_string(&ex.model).unwrap()).unwrap();
    if !huss_thumb::json_eq(&mine, &theirs) {
        eprintln!("the bundled template may be from another PSD version (key {key:?}); comparing pixels anyway");
        panic!("model.json differs:\nmine   {mine}\ntheirs {theirs}");
    }
    for (name, img) in &ex.files {
        if name == "composite.png" {
            continue; // not bundled
        }
        let r = read_png(&dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((img.width, img.height), (r.width, r.height), "{name} size");
        assert!(img.data == r.data, "{name} pixels differ");
    }
}

#[test]
fn league_psd_matches_1_2_7() {
    check(r"Spotlight Template\Spotlight Template.psd", "thumbnail");
}

#[test]
fn deadlock_psd_matches_1_2_7() {
    check(r"Deadlock Template\Deadlock Thumbnail Template.psd", "thumbnail-deadlock");
}
