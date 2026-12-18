//! Golden comparison against 1.2.7's JS compositor run in Chrome (see the harness in the report):
//! `golden <dir>`: writes char_<game>.png (the template's RENDER picture in a full frame), renders every case of
//! <dir>/cases.json with the bundled templates into rust_<name>.png, and diffs against js_<name>.png if present.
use huss_thumb::{editor::Session, edits::Edits, fonts::FontBook, image::*, template};
use std::path::{Path, PathBuf};

fn frame(t: &template::Template, s: &Session) -> Rgba {
    let r = s.render_layer().unwrap();
    let p = r.picture().unwrap().image.clone().unwrap();
    let img = &t.images[&p.file];
    let mut f = Rgba::new(t.model.width, t.model.height);
    for y in 0..img.height {
        for x in 0..img.width {
            let (fx, fy) = (x as i32 + p.x, y as i32 + p.y);
            if fx < 0 || fy < 0 || fx >= f.width as i32 || fy >= f.height as i32 { continue; }
            let si = ((y * img.width + x) * 4) as usize;
            let di = ((fy as u32 * f.width + fx as u32) * 4) as usize;
            f.data[di..di + 4].copy_from_slice(&img.data[si..si + 4]);
        }
    }
    f
}

pub fn diff(a: &Rgba, b: &Rgba) -> String {
    if a.width != b.width || a.height != b.height { return "size differs".into(); }
    let (mut max, mut sum, mut n1, mut n4, mut n16) = (0u32, 0f64, 0usize, 0usize, 0usize);
    for (p, q) in a.data.chunks_exact(4).zip(b.data.chunks_exact(4)) {
        let d = (0..4).map(|k| (p[k] as i32 - q[k] as i32).unsigned_abs()).max().unwrap();
        max = max.max(d);
        sum += (0..3).map(|k| (p[k] as f64 - q[k] as f64).abs()).sum::<f64>() / 3.0;
        if d > 1 { n1 += 1; }
        if d > 4 { n4 += 1; }
        if d > 16 { n16 += 1; }
    }
    let n = (a.width * a.height) as f64;
    format!("max {max}, mean {:.3}, >1: {:.2}%, >4: {:.2}%, >16: {:.2}%", sum / n, n1 as f64 / n * 100.0, n4 as f64 / n * 100.0, n16 as f64 / n * 100.0)
}

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).expect("dir"));
    let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../templates");
    let mut paths = template::Paths::from_env(app.clone());
    paths.bundle = false;
    paths.templates = PathBuf::from("Z:/no-templates-here");
    let cases: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(dir.join("cases.json")).unwrap()).unwrap();
    let fonts = FontBook::new(paths.fonts());
    for c in cases {
        let game = c["game"].as_str().unwrap();
        let name = c["name"].as_str().unwrap();
        let t = template::load(game, &paths).unwrap();
        let tf = template::load(game, &paths).unwrap();
        let mut s = Session::new(t, fonts.clone());
        let ch = frame(&tf, &s);
        let cp = dir.join(format!("char_{game}.png"));
        if !cp.exists() { std::fs::write(&cp, ch.to_png()).unwrap(); }
        s.set_character(Some(&ch));
        let e = Edits::from_json(&c["edits"]);
        let t0 = std::time::Instant::now();
        let img = s.render(&e, c["accent"].as_str());
        let ms = t0.elapsed();
        std::fs::write(dir.join(format!("rust_{name}.png")), img.to_png()).unwrap();
        let js = dir.join(format!("js_{name}.png"));
        let d = if js.exists() { diff(&img, &read_png(&js).unwrap()) } else { "no js reference".into() };
        println!("{name}: {ms:?}  {d}");
        for l in s.layer_info(&e) { if let Some(b) = l.bounds { if l.section.is_some() { println!("   {} {:.1},{:.1} {:.1}x{:.1}", l.id, b.x, b.y, b.w, b.h); } } }
        let _ = Path::new("");
    }
}
