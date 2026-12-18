//! Adjustments against 1.2.7's own JS (tests/fixtures/adjust_js.json, made by running thumbcomp.js's adjustImage
//! and lutFor under Node on fixed pixels for every adjustment layer of both templates and four edit sets).
use huss_thumb::adjust::{adjust_image, lut_for};
use huss_thumb::edits::LayerEdit;
use huss_thumb::model::Layer;

fn b64(s: &str) -> Vec<u8> {
    let t = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        if c == b'=' { break; }
        acc = (acc << 6) | t.iter().position(|&x| x == c).unwrap() as u32;
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((acc >> bits) as u8); acc &= (1 << bits) - 1; }
    }
    out
}

#[test]
fn adjustments_match_js() {
    let f: serde_json::Value = serde_json::from_str(include_str!("fixtures/adjust_js.json")).unwrap();
    let input = b64(f["input"].as_str().unwrap());
    let mut worst = 0;
    for c in f["cases"].as_array().unwrap() {
        let l: Layer = serde_json::from_value(c["layer"].clone()).unwrap();
        let e: LayerEdit = serde_json::from_value(c["edit"].clone()).unwrap();
        let want = b64(c["out"].as_str().unwrap());
        let mut got = input.clone();
        adjust_image(&mut got, &l, &e);
        let max = got.iter().zip(&want).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
        let n = got.iter().zip(&want).filter(|(a, b)| a != b).count();
        assert!(max <= 1 && n * 1000 <= got.len(), "{} {} {:?}: max diff {max}, {n} values differ", c["id"], c["kind"], c["edit"]);
        worst = worst.max(max);
    }
    println!("worst channel difference {worst}");
}

#[test]
fn colour_cube_matches_js() {
    let f: serde_json::Value = serde_json::from_str(include_str!("fixtures/adjust_js.json")).unwrap();
    let want = b64(f["lut"].as_str().unwrap());
    let m: huss_thumb::Model = serde_json::from_str(include_str!("../../../templates/thumbnail-deadlock/model.json")).unwrap();
    let run: Vec<(&Layer, LayerEdit)> = m.flat().into_iter().filter(|l| ["L14", "L15", "L16"].contains(&l.id.as_str())).map(|l| (l, LayerEdit::default())).collect();
    let got = lut_for(&run);
    assert_eq!(got.len(), want.len());
    let max = got.iter().zip(&want).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
    assert!(max <= 1, "cube differs by {max}");
}
