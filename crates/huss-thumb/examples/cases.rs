//! Guards the picture while the drawing is made faster: `cases <dir>` renders a set of edit states for both games with
//! the bundled templates, each in a new session, into <dir>/<name>.png (when missing) and compares with the one
//! there; the same states one after the other in one session (as the editor does) must give the same pictures.
//! `cases time` prints how long one frame of each kind of drag takes.
use huss_thumb::{edits::Edits, editor::Session, fonts::FontBook, image::*, template};
use serde_json::{json, Value};
use std::path::PathBuf;

fn paths() -> template::Paths {
    let mut p = template::Paths::from_env(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../templates"));
    p.bundle = false;
    p.templates = PathBuf::from("Z:/none");
    p
}
fn session(game: &str, fonts: &FontBook, character: bool) -> Session {
    let t = template::load(game, &paths()).unwrap();
    let (w, h) = (t.model.width, t.model.height);
    let imgs = t.images.clone();
    let mut s = Session::new(t, fonts.clone());
    if character {
        // the template's own character picture in a full frame
        let p = s.render_layer().unwrap().picture().unwrap().image.clone().unwrap();
        let img = &imgs[&p.file];
        let mut f = Rgba::new(w, h);
        for y in 0..img.height {
            for x in 0..img.width {
                let (fx, fy) = (x as i32 + p.x, y as i32 + p.y);
                if fx >= 0 && fy >= 0 && fx < w as i32 && fy < h as i32 {
                    let (si, di) = (((y * img.width + x) * 4) as usize, ((fy as u32 * w + fx as u32) * 4) as usize);
                    f.data[di..di + 4].copy_from_slice(&img.data[si..si + 4]);
                }
            }
        }
        s.set_character(Some(&f));
    }
    s
}
fn picture(w: u32, h: u32) -> Rgba {
    let mut r = Rgba::new(w, h);
    for (i, p) in r.data.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        p.copy_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, ((x ^ y) & 255) as u8, 255]);
    }
    r
}

/// (name, edits, accent)
fn cases(game: &str) -> Vec<(String, Value, Option<&'static str>)> {
    // (render, background, title, skin name, light, light hue)
    let (r, bg, t, n, li, hu) = if game == "league" { ("L4", "L2", "L11", "L12", "L6", "L7") } else { ("L7", "L2", "L18", "L19", "L9", "L10") };
    let pair = |a: (&str, Value), b: (&str, Value)| { let mut m = serde_json::Map::new(); m.insert(a.0.into(), a.1); m.insert(b.0.into(), b.1); Value::Object(m) };
    let one = |a: &str, v: Value| { let mut m = serde_json::Map::new(); m.insert(a.into(), v); Value::Object(m) };
    let extras = json!([
        { "id": "a", "type": "text", "text": "Showcase", "font": "Goldich-Black", "size": 84, "color": "#ffffff", "style": "white", "x": 140, "y": 560 },
        { "id": "b", "type": "badge", "text": "NEW SKIN", "color": "accent", "textColor": "#ffffff", "x": 460, "y": 160, "rot": -4 },
        { "id": "c", "type": "icon", "x": 150, "y": 160, "size": 190, "ring": "accent" },
        { "id": "d", "type": "arrow", "x": 1120, "y": 380, "len": 300, "angle": -30, "color": "accent" },
        { "id": "e", "type": "circle", "x": 1400, "y": 420, "w": 360, "h": 300, "color": "accent" }]);
    let mut v: Vec<(&str, Value, Option<&str>)> = vec![
        ("plain", json!({}), None),
        ("titles", pair((t, json!({ "text": "Ezreal" })), (n, json!({ "text": "A very long skin name that has to fit" }))), None),
        ("accent", one(t, json!({ "text": "Ezreal" })), Some("#33bbff")),
        ("title_moved", one(t, json!({ "x": 41, "y": -73 })), None),
        ("title_moved2", one(t, json!({ "x": 44, "y": -71 })), None),
        ("title_scaled", one(t, json!({ "scale": 1.317, "x": 12 })), Some("#33bbff")),
        ("title_off", one(t, json!({ "hidden": true })), None),
        ("title_opacity", one(t, json!({ "opacity": 0.43 })), None),
        ("gradient", pair((t, json!({ "gradient": { "colors": ["#ff0000", "#00ffcc"], "angle": 35 } })), (n, json!({ "gradient": { "colors": ["#ffee00", "#ffffff"], "angle": 90 } }))), None),
        ("font", pair((t, json!({ "font": "Arial Black", "text": "Font" })), (n, json!({ "font": "Georgia" }))), None),
        ("outline", one(t, json!({ "style": "outline" })), None),
        ("neon", pair((t, json!({ "style": "neon" })), (n, json!({ "style": "neon", "scale": 0.8 }))), Some("#44ff88")),
        ("bold", pair((t, json!({ "style": "bold" })), (n, json!({ "style": "bold" }))), None),
        ("clean", pair((t, json!({ "style": "clean" })), (n, json!({ "style": "white" }))), None),
        ("char_moved", one(r, json!({ "x": -130, "y": 57 })), None),
        ("char_moved2", one(r, json!({ "x": -133, "y": 52 })), None),
        ("char_scaled", one(r, json!({ "scale": 1.213, "x": 40, "y": 11 })), None),
        ("char_flip", one(r, json!({ "flip": true, "scale": 0.87, "x": -33 })), None),
        ("char_blur", one(r, json!({ "blur": 7.5 })), None),
        ("char_fx", one(r, json!({ "shadow": { "amount": 0.8, "size": 44, "drop": 20 }, "glow": { "amount": 1.4, "size": 60, "color": "#44aaff" }, "outline": { "size": 6, "color": "#ffee88" } })), None),
        ("char_fx_moved", one(r, json!({ "x": 25, "y": -8, "shadow": { "amount": 0.8, "size": 44, "drop": 20 }, "glow": { "amount": 1.4, "size": 60, "color": "#44aaff" }, "outline": { "size": 6, "color": "#ffee88" } })), None),
        ("char_off", one(r, json!({ "hidden": true })), None),
        ("bg_hidden", pair((bg, json!({ "hidden": true })), ("L1", json!({ "hidden": true }))), None),
        ("bg_blur", one(bg, json!({ "blur": 12, "scale": 1.2, "x": 30, "flip": true })), None),
        ("light", pair((li, json!({ "x": -60, "opacity": 0.7 })), (hu, json!({ "hue": 64, "saturation": -20, "opacity": 0.6 }))), None),
        ("light_scaled", one(li, json!({ "scale": 1.4, "flip": true })), None),
        ("dark_oval", json!({ "__dark": { "mode": "oval", "x": 60, "scale": 1.3, "amount": 0.7 } }), None),
        ("dark_follow", json!({ "__dark": { "mode": "follow", "soft": 0.3, "spread": 0.9, "amount": 0.9, "x": 22, "y": -15, "scale": 1.1 } }), None),
        ("dark_off", json!({ "__dark": { "hidden": true } }), None),
        ("extras", json!({ "__extras": extras }), Some("#33bbff")),
        ("extras_moved", json!({ "__extras": extras, "b": { "x": 31, "y": 12, "scale": 1.3 }, "c": { "x": 5 }, "d": { "opacity": 0.5, "y": 40 }, "a": { "x": -200, "gradient": { "colors": ["#ff8800", "#ffffff"], "angle": 0 } } }), Some("#33bbff")),
        ("wide_names", pair((t, json!({ "text": "Aurelion Sol the star forger" })), ("__text", json!({ "maxW": 700 }))), None),
        ("no_fit", pair((t, json!({ "text": "Aurelion Sol the star forger" })), ("__text", json!({ "fit": false }))), None),
        ("f_punchy", json!({ "__finish": { "contrast": 1.15, "saturation": 1.25, "brightness": 1.03, "vignette": 0.25, "warmth": 0 } }), None),
        ("f_warm", json!({ "__finish": { "contrast": 1.08, "saturation": 1.1, "brightness": 1.02, "vignette": 0.2, "warmth": 0.35 } }), None),
        ("f_cool", json!({ "__finish": { "contrast": 1.08, "saturation": 1.05, "brightness": 1, "vignette": 0.2, "warmth": -0.35 } }), None),
        ("f_moody", json!({ "__finish": { "contrast": 1.2, "saturation": 0.9, "brightness": 0.92, "vignette": 0.5, "warmth": 0 } }), None),
        ("f_warm_moved", pair((t, json!({ "x": 80, "y": 20 })), ("__finish", json!({ "contrast": 1.08, "saturation": 1.1, "brightness": 1.02, "vignette": 0.2, "warmth": 0.35 }))), None),
        ("f_see_through", json!({ "L1": { "hidden": true }, "L2": { "opacity": 0.4 }, "__finish": { "contrast": 1.3, "saturation": 1.6, "brightness": 1.1, "vignette": 0.7, "warmth": -0.8 } }), None),
        ("half_px", pair((t, json!({ "x": 10.5, "y": 3.25 })), (r, json!({ "x": 0.5 }))), None),
    ];
    if game == "deadlock" {
        v.push(("curves_off", json!({ "L14": { "hidden": true }, "L15": { "opacity": 0.5 } }), None));
        v.push(("light1", json!({ "L4": { "x": -100, "y": 30 }, "L6": { "gamma": 1.7 } }), None));
    }
    v.into_iter().map(|(n, e, a)| (format!("{game}_{n}"), e, a)).collect()
}

fn diff(a: &Rgba, b: &Rgba) -> Option<String> {
    if a.data == b.data {
        return None;
    }
    let max = a.data.iter().zip(&b.data).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    let n = a.data.chunks_exact(4).zip(b.data.chunks_exact(4)).filter(|(a, b)| a != b).count();
    Some(format!("max {max}, {n} pixels"))
}

fn main() {
    let arg = std::env::args().nth(1).expect("dir or time");
    let fonts = FontBook::new(paths().fonts());
    if arg == "time" {
        return time(&fonts);
    }
    let dir = PathBuf::from(arg);
    let mut bad = 0;
    for game in ["league", "deadlock"] {
        let mut kept = session(game, &fonts, true);
        let mut all = cases(game);
        for (name, e, accent) in all.clone() {
            let e = Edits::from_json(&e);
            let img = session(game, &fonts, true).render(&e, accent);
            let p = dir.join(format!("{name}.png"));
            if !p.exists() {
                std::fs::write(&p, img.to_png()).unwrap();
            }
            let want = read_png(&p).unwrap();
            for (how, got) in [("new", img), ("kept", kept.render(&e, accent))] {
                if let Some(d) = diff(&got, &want) {
                    bad += 1;
                    println!("{name} ({how}): {d}");
                }
            }
        }
        // back through them in another order, and with a picture behind and no character
        all.reverse();
        for (name, e, accent) in all.clone().into_iter().step_by(3) {
            if let Some(d) = diff(&kept.render(&Edits::from_json(&e), accent), &read_png(&dir.join(format!("{name}.png"))).unwrap()) {
                bad += 1;
                println!("{name} (back): {d}");
            }
        }
        kept.set_character(None);
        kept.set_background(Some(&picture(1600, 1000)));
        kept.set_icon(Some(&picture(120, 120)));
        for (name, e, accent) in all.into_iter().step_by(2) {
            let img = kept.render(&Edits::from_json(&e), accent);
            let p = dir.join(format!("{name}_bg.png"));
            if !p.exists() {
                std::fs::write(&p, img.to_png()).unwrap();
            }
            if let Some(d) = diff(&img, &read_png(&p).unwrap()) {
                bad += 1;
                println!("{name} (background): {d}");
            }
        }
    }
    println!("{bad} differences");
}

fn time(fonts: &FontBook) {
    for game in ["league", "deadlock"] {
        let (r, bg, t, li, hu) = if game == "league" { ("L4", "L2", "L11", "L6", "L7") } else { ("L7", "L2", "L18", "L9", "L10") };
        let fin = json!({ "contrast": 1.08, "saturation": 1.1, "brightness": 1.02, "vignette": 0.2, "warmth": 0.35 });
        let f = |v: Value, i: usize| -> Value { serde_json::from_str(&v.to_string().replace("\"@\"", &i.to_string()).replace("\"@f\"", &format!("{:.3}", 0.6 + i as f64 * 0.01))).unwrap() };
        let badge = json!([{ "id": "b", "type": "badge", "text": "NEW SKIN", "color": "accent", "textColor": "#ffffff", "x": 460, "y": 160, "rot": -4 }]);
        let o = |id: &str, v: Value| { let mut m = serde_json::Map::new(); m.insert(id.into(), v); Value::Object(m) };
        let with = |a: Value, b: Value| { let mut m = a.as_object().unwrap().clone(); m.extend(b.as_object().unwrap().clone()); Value::Object(m) };
        for (name, v) in [
            ("nothing changed", json!({})),
            ("title move", o(t, json!({ "x": "@" }))),
            ("title move, finish", with(o(t, json!({ "x": "@" })), json!({ "__finish": fin }))),
            ("title size", o(t, json!({ "scale": "@f" }))),
            ("neon title size", o(t, json!({ "scale": "@f", "style": "neon" }))),
            ("badge move", json!({ "__extras": badge, "b": { "x": "@" } })),
            ("character move (follow)", o(r, json!({ "x": "@" }))),
            ("character move (oval)", with(o(r, json!({ "x": "@" })), json!({ "__dark": { "mode": "oval" } }))),
            ("character size (follow)", o(r, json!({ "scale": "@f" }))),
            ("character glow size", o(r, json!({ "glow": { "amount": 1, "size": "@" } }))),
            ("character outline", o(r, json!({ "outline": { "size": "@f" } }))),
            ("background size", o(bg, json!({ "scale": "@f" }))),
            ("background blur", o(bg, json!({ "blur": "@" }))),
            ("light hue", o(hu, json!({ "hue": "@" }))),
            ("light move", o(li, json!({ "x": "@" }))),
            ("dark shape move", json!({ "__dark": { "x": "@" } })),
            ("dark softness", json!({ "__dark": { "soft": "@f" } })),
            ("finish contrast", json!({ "__finish": { "contrast": "@f", "vignette": 0.2, "warmth": 0.3 } })),
        ] {
            let mut s = session(game, fonts, true);
            let mut ms = Vec::new();
            let mut first = 0.0;
            for i in 1..14 {
                let e = Edits::from_json(&f(v.clone(), i));
                let t0 = std::time::Instant::now();
                s.draw(&e, None);
                std::hint::black_box(s.view(false));
                let d = t0.elapsed().as_secs_f64() * 1000.0;
                if i == 1 { first = d } else if i > 3 { ms.push(d) }
            }
            ms.sort_by(f64::total_cmp);
            println!("{game:9} {name:26} {:6.1} ms  (first {first:.0})", ms[ms.len() / 2]);
        }
    }
}
