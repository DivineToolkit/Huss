//! Native hero decoding checks.
//!
//! ... -- export <skin.vpk> <hero|vmdl path> <outdir> [noanim]    decode a hero natively (prints timings)
//! ... -- heroes <outdir> [filter|-] [noanim]           every hero model in the game's packages, natively, with reasons
//! ... -- cmp <ref.glb> <new.glb> <hero>                 convert both through hero.rs and compare
//! ... -- cons <s2v DATA dump.txt> <constraints.json>   bone constraints, text path against native
//! ... -- prepare <skin.vpk|.zip>                        the app's skin::prepare (native first), then hero.rs
use huss_deadlock::{game, hero, native};
use std::path::Path;

fn load(glb: &Path, hero: &str, side: Option<&Path>) -> hero::Hero {
    // side files from `side` when the glb's own folder has none (older caches lack constraints.json)
    let own = glb.parent().unwrap();
    let dir = match side {
        Some(s) if !own.join(format!("{hero}.constraints.json")).exists() => s,
        _ => own,
    };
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
            // a hero name, or the model's path inside the package when several share the name
            let (vmdl, hero) = if a[3].contains('/') {
                (a[3].clone(), a[3].rsplit('/').next().unwrap().trim_end_matches(".vmdl_c").to_string())
            } else {
                let p = huss_deadlock::vpkfs::Package::open(skin).unwrap();
                let re = regex::Regex::new(&format!(r"^models/heroes[a-z_]*/[^/]+/{}\.vmdl_c$", a[3])).unwrap();
                let mut all: Vec<String> = p.paths().filter(|x| re.is_match(x)).cloned().collect();
                all.sort();
                assert!(all.len() == 1, "{} models match: {all:?}", all.len());
                (all.remove(0), a[3].clone())
            };
            let hero = &hero;
            let t = std::time::Instant::now();
            let opt = native::Options { animations: a.get(5).map(|s| s != "noanim").unwrap_or(true) };
            let glb = native::export(skin, citadel, &vmdl, Path::new(&a[4]), hero, &opt).unwrap();
            println!("native export {} in {:?}", glb.display(), t.elapsed());
        }
        "heroes" => {
            // heroes <outdir> [filter] [noanim]: every hero model in the game's own packages, exported natively one
            // by one (each output deleted after), with the reason for any that would fall back to Source 2 Viewer
            let citadel = game::find_game().expect("no game");
            let pak = citadel.join("pak01_dir.vpk");
            let p = huss_deadlock::vpkfs::Package::open(&pak).unwrap();
            let re = regex::Regex::new(r"(?i)^models/heroes(?:_[a-z]+)?/([^/]+)/([^/]+)\.vmdl_c$").unwrap();
            let mut list: Vec<(String, String)> = p.paths().filter_map(|x| re.captures(x).map(|c| (x.clone(), c[2].to_string()))).collect();
            list.sort();
            let filter = a.get(3).filter(|f| *f != "-").cloned();
            let opt = native::Options { animations: a.get(4).map(|s| s != "noanim").unwrap_or(true) };
            let (mut ok, mut bad) = (0, 0);
            for (vmdl, hero) in list {
                if filter.as_ref().is_some_and(|f| !vmdl.contains(f.as_str())) {
                    continue;
                }
                let out = Path::new(&a[2]).join(&hero);
                let t = std::time::Instant::now();
                let r = native::export(&pak, citadel, &vmdl, &out, &hero, &opt);
                let el = t.elapsed();
                match r {
                    Ok(_) => {
                        ok += 1;
                        println!("OK   {vmdl} {el:?}");
                    }
                    Err(e) => {
                        bad += 1;
                        println!("FAIL {vmdl} {el:?}: {e}");
                    }
                }
                let _ = std::fs::remove_dir_all(&out);
            }
            println!("native {ok}, fallback {bad}");
        }
        "prepare" => {
            // prepare <skin.vpk|zip>: the app's path (native first, Source 2 Viewer as the fallback), then hero.rs
            let t = std::time::Instant::now();
            let p = huss_deadlock::skin::prepare(Path::new(&a[2]), &|s| println!("  step: {s}")).unwrap();
            println!("prepared in {:?}", t.elapsed());
            for (i, m) in p.models.iter().enumerate() {
                let h = load(&p.glb_path(i).unwrap(), &m.hero, None);
                println!("  {} verts {} clips {} constraints {} visible {:?}", m.hero, h.model.positions.len(), h.clips.len(), h.model.constraints.len(), m.mesh_visible);
            }
        }
        "cons" => {
            // cons <s2v DATA dump.txt> <constraints.json>: the text path against the native one
            let text = std::fs::read_to_string(&a[2]).unwrap();
            let t = huss_deadlock::skin::constraints_of(&text);
            let n: Vec<hero::ConstraintDef> = serde_json::from_str::<Option<Vec<hero::ConstraintDef>>>(&std::fs::read_to_string(&a[3]).unwrap()).unwrap().unwrap_or_default();
            let (tj, nj) = (serde_json::to_value(&t).unwrap(), serde_json::to_value(&n).unwrap());
            println!("constraints text {} native {} equal {}", t.len(), n.len(), tj == nj);
        }
        "cmp" => {
            let hero = &a[4];
            let t = std::time::Instant::now();
            let r = load(Path::new(&a[2]), hero, Path::new(&a[3]).parent());
            let tr = t.elapsed();
            let t = std::time::Instant::now();
            let n = load(Path::new(&a[3]), hero, None);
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
            let mut per_clip: Vec<(f32, f32, String)> = Vec::new();
            let (mut sum_r, mut sum_t) = (0f64, 0f64);
            for (ci, c) in r.clips.iter().enumerate() {
                // the k-th clip of this name (short names repeat)
                let k = r.clips[..ci].iter().filter(|x| x.name == c.name).count();
                let Some(d) = n.clips.iter().filter(|x| x.name == c.name).nth(k) else { missing += 1; continue };
                let (mut cr, mut ct) = (0f32, 0f32);
                if (c.duration - d.duration).abs() > 1e-3 { println!("  clip {} duration {} vs {}", c.name, c.duration, d.duration); }
                for (ti, tr) in c.tracks.iter().enumerate() {
                    let Some(tj) = d.tracks.iter().position(|x| x.bone_hash == tr.bone_hash) else { continue };
                    for s in 0..=8 {
                        let time = c.duration * s as f32 / 8.0;
                        let (a, b) = (c.sample(ti, time), d.sample(tj, time));
                        if let (Some(x), Some(y)) = (a.r, b.r) {
                            let dot: f32 = (0..4).map(|k| x[k] * y[k]).sum();
                            let e = 1.0 - dot.abs();
                            if e > worst_r { worst_r = e; worst_clip = format!("{} bone {} at {time} ref {x:?} new {y:?}", c.name, r.model.bones.iter().find(|b| b.hash == tr.bone_hash).map(|b| b.name.as_str()).unwrap_or("?")); }
                            cr = cr.max(e);
                            sum_r += e as f64;
                        }
                        if let (Some(x), Some(y)) = (a.t, b.t) {
                            let e = (0..3).map(|k| (x[k] - y[k]).abs()).fold(0f32, f32::max);
                            if e > worst_t { worst_t = e; }
                            ct = ct.max(e);
                            sum_t += e as f64;
                        }
                        n_cmp += 1;
                    }
                }
                let tracks_r = c.tracks.len();
                let tracks_n = d.tracks.len();
                if tracks_r != tracks_n { println!("  clip {} tracks {} vs {}", c.name, tracks_r, tracks_n); }
                per_clip.push((cr, ct, c.name.clone()));
            }
            per_clip.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (cr, ct, name) in per_clip.iter().take(6) { println!("  worst clip {name}: rot {cr} t {ct}"); }
            println!("mean rot err {} mean t err {}", sum_r / n_cmp.max(1) as f64, sum_t / n_cmp.max(1) as f64);
            println!("clips missing in new: {missing}; samples {n_cmp}; worst rot (1-|dot|) {worst_r} in {worst_clip}; worst t {worst_t}");
            for w in &n.warnings { println!("  warning: {w}"); }
        }
        _ => eprintln!("export | cmp"),
    }
}
