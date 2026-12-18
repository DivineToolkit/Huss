use huss_thumb::{editor::Session, edits::Edits, fonts::FontBook, template};
use std::path::PathBuf;

fn bundled_paths() -> template::Paths {
    let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../templates");
    template::Paths { templates: PathBuf::from("Z:/no-templates-here"), app_templates: app, cache_root: std::env::temp_dir().join("huss-thumb-test-cache"), bundle: false }
}

#[test]
fn cache_key_matches_1_2_7() {
    // the keys 1.2.7 gave the two real PSDs on this PC (the folders under %LOCALAPPDATA%\SkinShot Studio\thumb)
    let p = template::Paths::from_env(PathBuf::from("."));
    for (game, want) in [("league", "a283d368fcc2"), ("deadlock", "1826533d2d1e")] {
        let psd = p.psd(game);
        if !psd.exists() || std::fs::metadata(&psd).map(|m| m.len()).unwrap_or(0) == 0 {
            eprintln!("skipped: {} is not here", psd.display());
            continue;
        }
        let k = template::cache_key(&psd).unwrap();
        if p.cache_root.join(game).join(want).exists() {
            assert_eq!(k, want, "{game}");
        }
    }
}

#[test]
fn bundled_templates_render() {
    let paths = bundled_paths();
    for game in ["league", "deadlock"] {
        let t = template::load(game, &paths).unwrap();
        assert_eq!(t.key, "bundled");
        let mut s = Session::new(t, FontBook::new(paths.fonts()));
        assert!(s.missing_fonts().is_empty(), "{:?}", s.missing_fonts());
        let e = Edits::from_json(&serde_json::json!({}));
        let a = s.render(&e, None);
        assert_eq!((a.width, a.height), (1920, 1080));
        // kept units give the same picture
        let b = s.render(&e, None);
        assert!(a.data == b.data);
        // a title moved: its box moves with it
        let (title, _) = s.titles();
        let id = title.unwrap().id;
        let b0 = s.layer_info(&e).into_iter().find(|l| l.id == id).unwrap().bounds.unwrap();
        let e2 = Edits::from_json(&serde_json::json!({ id.clone(): { "x": 50, "y": -20 } }));
        s.render(&e2, Some("#3fa7ff"));
        let b1 = s.layer_info(&e2).into_iter().find(|l| l.id == id).unwrap().bounds.unwrap();
        assert!((b1.x - b0.x - 50.0).abs() < 1e-6 && (b1.y - b0.y + 20.0).abs() < 1e-6);
        assert_eq!(s.pick(&e2, b1.x + b1.w / 2.0, b1.y + b1.h / 2.0), Some(id));
        let prev = s.previews(&e2, 80, 48);
        assert!(prev.iter().any(|(_, p)| p.data.chunks_exact(4).any(|q| q[3] > 0)));
    }
}

#[test]
fn psd_read_into_a_fresh_cache_matches_bundled() {
    let real = template::Paths::from_env(PathBuf::from("."));
    let cache = std::env::temp_dir().join(format!("huss-thumb-psd-cache-{}", std::process::id()));
    let paths = template::Paths { templates: real.templates.clone(), app_templates: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../templates"), cache_root: cache.clone(), bundle: false };
    for (game, dir) in [("league", "thumbnail"), ("deadlock", "thumbnail-deadlock")] {
        if !paths.psd(game).exists() {
            eprintln!("skipped: no PSD");
            continue;
        }
        let t = template::load(game, &paths).unwrap();
        assert!(t.dir.starts_with(&cache) && t.dir.join("model.json").exists() && t.dir.join("composite.png").exists());
        let bundled: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(paths.app_templates.join(dir).join("model.json")).unwrap()).unwrap();
        if bundled["key"].as_str() == Some(t.key.as_str()) {
            let mut b = bundled.clone();
            b.as_object_mut().unwrap().remove("key");
            let m = serde_json::to_value(&t.model).unwrap();
            assert!(huss_thumb::json_eq(&m, &b), "{game}");
            for f in t.model.files() {
                let a = huss_thumb::image::read_png(&t.dir.join(&f)).unwrap();
                let b = huss_thumb::image::read_png(&paths.app_templates.join(dir).join(&f)).unwrap();
                assert!(a == b, "{game} {f}");
            }
        }
        // read again: now from the cache
        let t2 = template::load(game, &paths).unwrap();
        assert_eq!(t2.key, t.key);
    }
    let _ = std::fs::remove_dir_all(&cache);
}
