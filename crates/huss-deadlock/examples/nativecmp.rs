//! Native hero decoding checks.
//!
//! ... -- export <skin.vpk> <hero> <outdir> [noanim]    decode a hero natively (prints timings)
//! ... -- cmp <ref.glb> <new.glb> <hero>                 convert both through hero.rs and compare
use huss_deadlock::{game, hero, native};
use std::path::Path;

fn load(glb: &Path, hero: &str) -> hero::Hero {
    let dir = glb.parent().unwrap();
    let flags: Option<Vec<bool>> = std::fs::read_to_string(dir.join(format!("{hero}.meshes.json"))).ok().and_then(|t| serde_json::from_str(&t).ok()).flatten();
    let cons: Option<Vec<hero::ConstraintDef>> = std::fs::read_to_string(dir.join(format!("{hero}.constraints.json"))).ok().and_then(|t| serde_json::from_str(&t).ok()).flatten();
    hero::load(glb, hero, hero, flags.as_deref(), cons.as_deref()).unwrap()
}

fn maxdiff<const N: usize>(a: &[[f32; N]], b: &[[f32; N]]) -> (f32, f32) {
    let mut m = 0f32;
    let mut sum = 0f64;
    for (x, y) in a.iter().zip(b) {
        for k in 0..N {
            let d = (x[k] - y[k]).abs();
            m = m.max(d);
            sum += d as f64;
        }
    }
    (m, (sum / (a.len().max(1) * N) as f64) as f32)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a[1].as_str() {
        "export" => {
            let citadel = game::find_game().expect("no game");
            let skin = Path::new(&a[2]);
            let hero = &a[3];
            let p = huss_deadlock::vpkfs::Package::open(skin).unwrap();
            let re = regex::Regex::new(&format!(r"^models/heroes[a-z_]*/[^/]+/{hero}\.vmdl_c$")).unwrap();
            let vmdl = p.paths().find(|x| re.is_match(x)).expect("hero model not in skin").clone();
            let t = std::time::Instant::now();
            let opt = native::Options { animations: a.get(5).map(|s| s != "noanim").unwrap_or(true) };
            let glb = native::export(skin, citadel, &vmdl, Path::new(&a[4]), hero, &opt).unwrap();
            println!("native export {} in {:?}", glb.display(), t.elapsed());
        }
        "cmp" => {
            let hero = &a[4];
            let t = std::time::Instant::now();
            let r = load(Path::new(&a[2]), hero);
            let tr = t.elapsed();
            let t = std::time::Instant::now();
            let n = load(Path::new(&a[3]), hero);
            println!("load ref {:?}, new {:?}", tr, t.elapsed());
            let (rm, nm) = (&r.model, &n.model);
            println!("verts {} / {}   indices {} / {}   parts {} / {}   bones {} / {}   images {} / {}   constraints {} / {}   clips {} / {}",
                rm.positions.len(), nm.positions.len(), rm.indices.len(), nm.indices.len(), rm.parts.len(), nm.parts.len(),
                rm.bones.len(), nm.bones.len(), rm.images.len(), nm.images.len(), rm.constraints.len(), nm.constraints.len(), r.clips.len(), n.clips.len());
            if rm.positions.len() == nm.positions.len() {
                println!("positions max/mean {:?}", maxdiff(&rm.positions, &nm.positions));
                println!("normals   max/mean {:?}", maxdiff(&rm.normals, &nm.normals));
                println!("uvs       max/mean {:?}", maxdiff(&rm.uvs, &nm.uvs));
                println!("weights   max/mean {:?}", maxdiff(&rm.weights, &nm.weights));
                let jd = rm.joints.iter().zip(&nm.joints).zip(rm.weights.iter()).filter(|((x, y), w)| (0..4).any(|k| w[k] > 0.0 && x[k] != y[k])).count();
                println!("joints differing (weighted slots) {}", jd);
                println!("colors {} / {}", rm.colors.len(), nm.colors.len());
            }
            println!("indices equal: {}", rm.indices == nm.indices);
            let bd = rm.bones.iter().zip(&nm.bones).filter(|(x, y)| x.name != y.name || x.parent != y.parent).count();
            let bt = maxdiff(&rm.bones.iter().map(|b| b.t).collect::<Vec<_>>(), &nm.bones.iter().map(|b| b.t).collect::<Vec<_>>());
            let br = rm.bones.iter().zip(&nm.bones).map(|(x, y)| { let d: f32 = (0..4).map(|k| x.r[k] * y.r[k]).sum(); 1.0 - d.abs() }).fold(0f32, f32::max);
            println!("bones name/parent diffs {bd}, t max/mean {bt:?}, r max(1-|dot|) {br}");
            for (x, y) in rm.parts.iter().zip(&nm.parts) {
                let same = x.name == y.name && x.start_index == y.start_index && x.index_count == y.index_count && x.start_vertex == y.start_vertex && x.vertex_count == y.vertex_count && x.visible == y.visible && x.alpha == y.alpha && x.cutoff == y.cutoff && x.double_sided == y.double_sided && x.vertex_color == y.vertex_color;
                let img = |m: &huss_core::model::Model, t: Option<u32>| t.map(|t| { let i = &m.images[t as usize]; (i.width, i.height, i.has_alpha) });
                let imgs_same = img(rm, x.texture) == img(nm, y.texture) && img(rm, x.normal_tex) == img(nm, y.normal_tex) && img(rm, x.orm_tex) == img(nm, y.orm_tex);
                let diff = |a: Option<u32>, b: Option<u32>| -> String {
                    match (a, b) {
                        (Some(a), Some(b)) => {
                            let (ia, ib) = (&rm.images[a as usize], &nm.images[b as usize]);
                            if ia.rgba.len() != ib.rgba.len() { return "size".into(); }
                            let mut s = 0u64; let mut mx = 0u8;
                            for (p, q) in ia.rgba.iter().zip(&ib.rgba) { let d = p.abs_diff(*q); s += d as u64; mx = mx.max(d); }
                            format!("{:.3}/{}", s as f64 / ia.rgba.len() as f64, mx)
                        }
                        (None, None) => "-".into(),
                        _ => "MISSING".into(),
                    }
                };
                println!("  part {:40} {} imgs {} col {} nrm {} orm {}  [{:?} {} {} vis {}]", x.name, if same { "ok" } else { "DIFF" }, if imgs_same { "ok" } else { "DIFF" },
                    diff(x.texture, y.texture), diff(x.normal_tex, y.normal_tex), diff(x.orm_tex, y.orm_tex), y.alpha, y.cutoff, y.double_sided, y.visible);
                if !same {
                    println!("     ref {:?} {} {} {} {} {:?} {} {} vis {}", x.name, x.start_index, x.index_count, x.start_vertex, x.vertex_count, x.alpha, x.cutoff, x.double_sided, x.visible);
                    println!("     new {:?} {} {} {} {} {:?} {} {} vis {}", y.name, y.start_index, y.index_count, y.start_vertex, y.vertex_count, y.alpha, y.cutoff, y.double_sided, y.visible);
                }
            }
            // clips: same names, sampled poses
            let mut missing = 0;
            let (mut worst_r, mut worst_t, mut n_cmp) = (0f32, 0f32, 0);
            let mut worst_clip = String::new();
            for c in &r.clips {
                let Some(d) = n.clips.iter().find(|x| x.name == c.name) else { missing += 1; continue };
                if (c.duration - d.duration).abs() > 1e-3 { println!("  clip {} duration {} vs {}", c.name, c.duration, d.duration); }
                for (ti, tr) in c.tracks.iter().enumerate() {
                    let Some(tj) = d.tracks.iter().position(|x| x.bone_hash == tr.bone_hash) else { continue };
                    for s in 0..=8 {
                        let time = c.duration * s as f32 / 8.0;
                        let (a, b) = (c.sample(ti, time), d.sample(tj, time));
                        if let (Some(x), Some(y)) = (a.r, b.r) {
                            let dot: f32 = (0..4).map(|k| x[k] * y[k]).sum();
                            let e = 1.0 - dot.abs();
                            if e > worst_r { worst_r = e; worst_clip = c.name.clone(); }
                        }
                        if let (Some(x), Some(y)) = (a.t, b.t) {
                            let e = (0..3).map(|k| (x[k] - y[k]).abs()).fold(0f32, f32::max);
                            if e > worst_t { worst_t = e; }
                        }
                        n_cmp += 1;
                    }
                }
                let tracks_r = c.tracks.len();
                let tracks_n = d.tracks.len();
                if tracks_r != tracks_n { println!("  clip {} tracks {} vs {}", c.name, tracks_r, tracks_n); }
            }
            println!("clips missing in new: {missing}; samples {n_cmp}; worst rot (1-|dot|) {worst_r} in {worst_clip}; worst t {worst_t}");
            for w in &n.warnings { println!("  warning: {w}"); }
        }
        _ => eprintln!("export | cmp"),
    }
}
