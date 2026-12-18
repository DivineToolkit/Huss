use huss_thumb::color::*;
use huss_thumb::raster::*;

#[test]
fn hsl_round_trip_and_accent() {
    for c in [[239.0, 131.0, 156.0], [10.0, 200.0, 30.0], [255.0, 255.0, 255.0], [0.0, 0.0, 0.0], [154.0, 63.0, 84.0]] {
        assert_eq!(hsl_to_rgb(rgb_to_hsl(c)), c);
    }
    // no accent: unchanged; greys stay; the design colour becomes the accent (hue + saturation, lightness kept)
    assert_eq!(Shift::new(DESIGN, None).apply([1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]);
    let s = Shift::new(DESIGN, Some(hex_to_rgb("#3fa7ff")));
    assert_eq!(s.apply([128.0, 128.0, 128.0]), [128.0, 128.0, 128.0]);
    let a = rgb_to_hsl(s.apply(DESIGN));
    let want = rgb_to_hsl(hex_to_rgb("#3fa7ff"));
    assert!((a[0] - want[0]).abs() < 1.5 && (a[2] - rgb_to_hsl(DESIGN)[2]).abs() < 0.01);
    assert_eq!(rgb_to_hex([239.0, 131.0, 156.0]), "#ef839c");
}

#[test]
fn clamped_store_rounds_half_to_even() {
    assert_eq!(clamp_u8(2.5), 2);
    assert_eq!(clamp_u8(3.5), 4);
    assert_eq!(clamp_u8(-3.0), 0);
    assert_eq!(clamp_u8(300.0), 255);
    assert_eq!(clamp_u8(f64::NAN), 0);
}

fn solid(r: u8, g: u8, b: u8, a: u8) -> Canvas {
    let mut c = canvas(4, 4);
    put_image_data(&mut c, &[r, g, b, a].repeat(16));
    c
}

#[test]
fn composite_ops() {
    // multiply / screen / lighter (linear dodge) on opaque colours, W3C formulas
    let px = |c: &Canvas| get_image_data(c)[..4].to_vec();
    let mut d = solid(200, 100, 50, 255);
    draw(&mut d, &solid(128, 255, 0, 255), 0, 0, blend_of(Some("multiply")), 1.0);
    let p = px(&d);
    assert!((p[0] as i32 - 100).abs() <= 1 && (p[1] as i32 - 100).abs() <= 1 && p[2] == 0, "{p:?}");
    let mut d = solid(200, 100, 50, 255);
    draw(&mut d, &solid(128, 255, 0, 255), 0, 0, blend_of(Some("screen")), 1.0);
    let p = px(&d);
    assert!((p[0] as i32 - 228).abs() <= 1 && p[1] == 255 && (p[2] as i32 - 50).abs() <= 1, "{p:?}");
    let mut d = solid(200, 100, 50, 255);
    draw(&mut d, &solid(100, 100, 100, 255), 0, 0, blend_of(Some("linear dodge")), 0.5);
    let p = px(&d);
    assert!(p[0] == 250 && p[1] == 150 && p[2] == 100, "{p:?}");
    // source-over with alpha
    let mut d = solid(0, 0, 0, 255);
    draw(&mut d, &solid(255, 255, 255, 255), 0, 0, BlendMode::SourceOver, 0.25);
    let p = px(&d);
    assert!((p[0] as i32 - 64).abs() <= 1);
    assert_eq!(blend_of(Some("pass through")), BlendMode::SourceOver);
    assert_eq!(blend_of(Some("soft light")), BlendMode::SoftLight);
}

#[test]
fn blur_spreads_like_a_gaussian() {
    // a 5 px wide white band, blurred with sigma 10: its spread across is sqrt(sigma^2 + (25 - 1) / 12)
    let (w, h) = (201usize, 60usize);
    let mut c = canvas(w as u32, h as u32);
    let mut d = vec![0u8; w * h * 4];
    for y in 0..h { for x in 98..103 { d[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[255; 4]); } }
    put_image_data(&mut c, &d);
    blur(&mut c, 10.0);
    let row: Vec<f64> = (0..w).map(|x| c.data()[((30 * w) + x) * 4 + 3] as f64).collect();
    let total: f64 = row.iter().sum();
    assert!((total - 5.0 * 255.0).abs() < 30.0, "energy {total}");
    let var: f64 = row.iter().enumerate().map(|(x, a)| a * (x as f64 - 100.0).powi(2)).sum::<f64>() / total;
    let sigma = (var - 2.0).sqrt();
    assert!((sigma - 10.0).abs() < 1.0, "sigma {sigma}");
}

#[test]
fn unpremultiply_round_trip() {
    let mut c = canvas(1, 1);
    put_image_data(&mut c, &[200, 100, 50, 128]);
    let d = get_image_data(&c);
    assert!(d.iter().zip([200u8, 100, 50, 128]).all(|(a, b)| (*a as i32 - b as i32).abs() <= 1), "{d:?}");
}

#[test]
fn title_case_and_swatches() {
    assert_eq!(huss_thumb::editor::title_case("pool party"), "Pool Party");
    assert_eq!(huss_thumb::editor::title_case("KAI'SA star-guardian"), "Kai'sa Star-Guardian");
    // a red and a blue picture: two swatches, red first (more of it), boosted bright
    let mut img = huss_thumb::Rgba::new(10, 10);
    for (i, p) in img.data.chunks_exact_mut(4).enumerate() {
        p.copy_from_slice(if i < 70 { &[200, 20, 20, 255] } else { &[20, 20, 200, 255] });
    }
    let s = huss_thumb::editor::skin_colours(&img);
    assert_eq!(s.len(), 2);
    assert!(s[0].starts_with("#e0"), "{s:?}");
}
