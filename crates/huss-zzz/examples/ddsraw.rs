//! Writes a DDS file's pixels as raw RGBA (with a 8-byte width/height header) for checking channels.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let img = huss_zzz::dds::decode(&std::fs::read(&a[1]).unwrap(), true).unwrap();
    let mut out = Vec::new();
    out.extend_from_slice(&img.width.to_le_bytes());
    out.extend_from_slice(&img.height.to_le_bytes());
    out.extend_from_slice(&img.rgba);
    std::fs::write(&a[2], out).unwrap();
    println!("{}x{} alpha {} linear {}", img.width, img.height, img.has_alpha, img.linear);
}
