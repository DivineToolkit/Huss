//! Renders a game's template: `render <league|deadlock> <out.png> [edits.json] [character.png] [accent]`.
//! Without a character the template's own RENDER picture is used, placed in a full frame.
use huss_thumb::{editor::Session, edits::Edits, fonts::FontBook, template};
use std::path::PathBuf;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let game = a.get(1).map(|s| s.as_str()).unwrap_or("league");
    let out = a.get(2).cloned().unwrap_or_else(|| "thumb.png".into());
    let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../templates");
    let mut paths = template::Paths::from_env(app.clone());
    paths.bundle = false;
    if std::env::var("HUSS_BUNDLED").is_ok() {
        paths.templates = PathBuf::from("Z:/none");
    }
    let t0 = std::time::Instant::now();
    let t = template::load(game, &paths).unwrap();
    println!("template {} ({}) in {:?}", t.key, t.dir.display(), t0.elapsed());
    let edits: serde_json::Value = a.get(3).filter(|s| !s.is_empty() && *s != "-").map(|p| serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()).unwrap_or(serde_json::json!({}));
    let mut s = Session::new(t, FontBook::new(paths.fonts()));
    println!("missing fonts: {:?}", s.missing_fonts());
    let ch = match a.get(4).filter(|s| !s.is_empty() && *s != "-") {
        Some(p) => huss_thumb::image::read_png(std::path::Path::new(p)).unwrap(),
        None => {
            let r = s.render_layer().unwrap();
            let p = r.picture().unwrap().image.clone().unwrap();
            let img = huss_thumb::image::read_png(&s_dir(game, &paths).join(&p.file)).unwrap();
            let mut f = huss_thumb::Rgba::new(1920, 1080);
            for y in 0..img.height { for x in 0..img.width {
                let (fx, fy) = (x as i32 + p.x, y as i32 + p.y);
                if fx < 0 || fy < 0 || fx >= 1920 || fy >= 1080 { continue; }
                let si = ((y * img.width + x) * 4) as usize; let di = ((fy as u32 * 1920 + fx as u32) * 4) as usize;
                f.data[di..di + 4].copy_from_slice(&img.data[si..si + 4]);
            }}
            f
        }
    };
    s.set_character(Some(&ch));
    let e = Edits::from_json(&edits);
    let accent = a.get(5).map(|s| s.as_str());
    for i in 0..2 {
        let t1 = std::time::Instant::now();
        let img = s.render(&e, accent);
        println!("render {i} in {:?}", t1.elapsed());
        if i == 0 { std::fs::write(&out, img.to_png()).unwrap(); }
    }
    for l in s.layer_info(&e) { println!("{} {:?} {} {:?}", l.id, l.section, l.label, l.bounds); }
    println!("swatches {:?}", huss_thumb::editor::skin_colours(&ch));
    println!("name {}", s.export_name(&e));
}
fn s_dir(game: &str, p: &template::Paths) -> PathBuf { template::load(game, p).unwrap().dir }
