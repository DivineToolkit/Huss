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
