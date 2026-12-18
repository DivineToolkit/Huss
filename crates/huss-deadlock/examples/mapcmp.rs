//! Native map reader checks (parity with the Source 2 Viewer path).
//! cargo run -p huss-deadlock --example mapcmp -- tex <map> <file_c>...          texture headers
//! ... -- light|env|ents|mat|glb <map> <outdir> [ents.json for env]             one native part into a folder
//! ... -- bin <a.bin> <b.bin> [halves]                                           byte / half-float diff of two files
//! ... -- img <a> <b>                                                            pixel diff of two images (png / exr)
use huss_deadlock::{game, mapnative, vpkfs};
use std::path::Path;
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let t0 = Instant::now();
    match a[0].as_str() {
        "tex" => {
            let citadel = game::find_game().expect("no game");
            let vpk = citadel.join("maps").join(format!("{}.vpk", a[1]));
            let l = vpkfs::Loader::new(&vpk, citadel).unwrap();
            for f in &a[2..] {
                let t = huss_deadlock::vtexf::Tex::open(l.read(f).expect("missing")).unwrap();
                println!("{f}: {}x{}x{} format {} flags {:#x} hdr {} half {}", t.width, t.height, t.depth, t.format, t.flags, t.is_hdr(), t.is_half());
            }
        }
        "fx" => {
            // fx <outdir> <root.vpcf>...
            let citadel = game::find_game().expect("no game");
            let r = mapnative::effects(citadel, Path::new(&a[1]), &a[2..].to_vec()).unwrap();
            println!("models {:?} sheets {:?} in {:?}", r.models, r.sheets, t0.elapsed());
        }
        "dectex" => {
            // dectex <map> <outdir> <vtex>...: each texture as an RGBA PNG named after its file
            let citadel = game::find_game().expect("no game");
            let vpk = citadel.join("maps").join(format!("{}.vpk", a[1]));
            let l = vpkfs::Loader::new(&vpk, citadel).unwrap();
            for f in &a[3..] {
                let f = f.trim_end_matches("_c");
                let Some(b) = l.read_compiled(f) else {
                    println!("missing {f}");
                    continue;
                };
                let img = huss_deadlock::vtexf::Tex::open(b).and_then(|t| t.image()).unwrap();
                let name = f.rsplit('/').next().unwrap().replace(".vtex", ".png");
                let buf: Vec<u8> = img.px.iter().flatten().copied().collect();
                image::RgbaImage::from_raw(img.width as u32, img.height as u32, buf).unwrap().save(Path::new(&a[2]).join(name)).unwrap();
            }
        }
        "bc6dbg" => {
            let citadel = game::find_game().expect("no game");
            let vpk = citadel.join("maps").join(format!("{}.vpk", a[1]));
            let l = vpkfs::Loader::new(&vpk, citadel).unwrap();
            let t = huss_deadlock::vtexf::Tex::open(l.read(&a[2]).expect("missing")).unwrap();
            let lim: f32 = a[3].parse().unwrap();
            let mut modes = std::collections::BTreeMap::new();
            let mut bad = std::collections::BTreeMap::new();
            for d in 0..t.depth {
                for f in 0..if t.is_cube() { 6 } else { 1 } {
                    let raw = t.part(d, f).unwrap();
                    for b in raw.chunks_exact(16) {
                        let m = huss_deadlock::bc6h::mode_of(b);
                        *modes.entry(m).or_insert(0) += 1;
                        let mut out = [[0u16; 3]; 16];
                        huss_deadlock::bc6h::decode_bc6_block(b, &mut out, false);
                        if out.iter().flatten().any(|&h| half::f16::from_bits(h).to_f32() > lim) {
                            *bad.entry(m).or_insert(0) += 1;
                        }
                    }
                }
            }
            println!("modes {modes:?}\nover {lim}: {bad:?}");
            // the raw face 0 of slice 0 for an outside decoder
            std::fs::write("bc6_face.bin", t.part(0, a.get(4).map(|s| s.parse().unwrap()).unwrap_or(0)).unwrap()).unwrap();
        }
        "bc6blocks" => {
            // decode a raw BC6H face file: per block mode and 16 RGB floats, as text
            let raw = std::fs::read(&a[1]).unwrap();
            let mut out = String::new();
            for b in raw.chunks_exact(16) {
                let mut px = [[0u16; 3]; 16];
                huss_deadlock::bc6h::decode_bc6_block(b, &mut px, false);
                out += &format!("{}", huss_deadlock::bc6h::mode_of(b));
                for p in px.iter().flatten() {
                    out += &format!(" {}", half::f16::from_bits(*p).to_f32());
                }
                out += "\n";
            }
            std::fs::write(&a[2], out).unwrap();
        }
        "slice" => {
            // slice <map> <file_c> <depth> <face|ll> <out.exr>
            let citadel = game::find_game().expect("no game");
            let vpk = citadel.join("maps").join(format!("{}.vpk", a[1]));
            let l = vpkfs::Loader::new(&vpk, citadel).unwrap();
            let t = huss_deadlock::vtexf::Tex::open(l.read(&a[2]).expect("missing")).unwrap();
            let d: usize = a[3].parse().unwrap();
            let (w, h, px) = if a[4] == "ll" {
                let faces: Vec<_> = (0..6).map(|f| t.rgba_f32(d, f).unwrap()).collect();
                mapnative::latlong(&faces, t.width, t.height)
            } else {
                (t.width, t.height, t.rgba_f32(d, a[4].parse().unwrap()).unwrap())
            };
            let hb = |v: f32| half::f16::from_f32(v).to_bits();
            mapnative::write_exr_half(Path::new(&a[5]), w, h, &|y0, n| px[y0 * w..(y0 + n) * w].iter().map(|p| [hb(p[0]), hb(p[1]), hb(p[2]), hb(p[3])]).collect()).unwrap();
            println!("{w}x{h} in {:?}", t0.elapsed());
        }
        "light" | "env" | "ents" | "mat" | "glb" => {
            let citadel = game::find_game().expect("no game");
            let name = &a[1];
            let vpk = citadel.join("maps").join(format!("{name}.vpk"));
            let out = Path::new(&a[2]);
            std::fs::create_dir_all(out).unwrap();
            let r = match a[0].as_str() {
                "light" => mapnative::lightmaps(&vpk, citadel, name, out, &["directional_irradiance_sh2_dc", "directional_irradiance_sh2_lum", "direct_light_shadows"]),
                "env" => {
                    let ents: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&a[3]).unwrap()).unwrap();
                    mapnative::env(&vpk, citadel, name, out, Some(&ents["sky"]))
                }
                "ents" => mapnative::entities(&vpk, citadel, name, &out.join("entities.json")),
                "mat" => mapnative::material_textures(&vpk, citadel, Path::new(&a[3]), out).map(|n| println!("{n} textures")),
                "glb" => huss_deadlock::mapglb::export(&vpk, citadel, name, out).map(|(f, st)| {
                    println!("{} nodes {} meshes {} materials {} images {}", f.display(), st.nodes, st.meshes, st.materials, st.images);
                    for s in &st.skipped {
                        println!("  skipped {s}");
                    }
                }),
                _ => panic!("not yet"),
            };
            println!("{:?} in {:?}", r, t0.elapsed());
        }
        "bin" => {
            let (x, y) = (std::fs::read(&a[1]).unwrap(), std::fs::read(&a[2]).unwrap());
            println!("sizes {} {}", x.len(), y.len());
            if a.get(3).is_some_and(|s| s == "halves") {
                let h = |b: &[u8]| b.chunks_exact(2).map(|c| half::f16::from_bits(u16::from_le_bytes([c[0], c[1]])).to_f32()).collect::<Vec<f32>>();
                let (p, q) = (h(&x), h(&y));
                let (mut n, mut max, mut sum, mut big) = (0usize, 0f32, 0f64, 0usize);
                for (u, v) in p.iter().zip(&q) {
                    let d = (u - v).abs();
                    if d > 0.0 {
                        n += 1;
                    }
                    if d > 0.01 {
                        big += 1;
                    }
                    max = max.max(d);
                    sum += d as f64;
                }
                println!("values {} differ {} ({:.3}%) >0.01: {} max {} mean {:.3e}", p.len(), n, n as f64 * 100.0 / p.len() as f64, big, max, sum / p.len() as f64);
            } else {
                let n = x.iter().zip(&y).filter(|(u, v)| u != v).count();
                let max = x.iter().zip(&y).map(|(u, v)| (*u as i32 - *v as i32).abs()).max().unwrap_or(0);
                println!("bytes differ {n} ({:.3}%) max {max}", n as f64 * 100.0 / x.len().max(1) as f64);
            }
        }
        "img" => {
            let open = |f: &str| {
                let mut r = image::ImageReader::open(f).unwrap().with_guessed_format().unwrap();
                r.no_limits();
                r.decode().unwrap()
            };
            let (ia, ib) = (open(&a[1]), open(&a[2]));
            println!("{:?} {:?}  {}x{} vs {}x{}", ia.color(), ib.color(), ia.width(), ia.height(), ib.width(), ib.height());
            let (p, q) = (ia.to_rgba32f().into_raw(), ib.to_rgba32f().into_raw());
            let mut ch = [(0usize, 0f32, 0f64); 4];
            for (i, (u, v)) in p.iter().zip(&q).enumerate() {
                let d = (u - v).abs();
                let c = &mut ch[i % 4];
                if d > 1e-6 {
                    c.0 += 1;
                }
                c.1 = c.1.max(d);
                c.2 += d as f64;
            }
            let n = (p.len() / 4).max(1);
            for (k, c) in ch.iter().enumerate() {
                println!("  ch{k}: differ {} ({:.3}%) max {:.5} mean {:.3e}", c.0, c.0 as f64 * 100.0 / n as f64, c.1, c.2 / n as f64);
            }
        }
        _ => panic!("unknown command"),
    }
}
