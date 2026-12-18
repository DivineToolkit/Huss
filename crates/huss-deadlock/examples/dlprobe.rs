//! Deadlock checks against real files.
//!
//! cargo run -p huss-deadlock --example dlprobe --release -- open <skin.vpk|skin.zip>      prepare + load every hero
//! cargo run -p huss-deadlock --example dlprobe --release -- data <dump.txt>               constraints + mesh flags of a -b DATA dump
//! cargo run -p huss-deadlock --example dlprobe --release -- hero <x.glb> [out.json]       convert a cached hero (uses the .meshes/.constraints.json beside it)
//! cargo run -p huss-deadlock --example dlprobe --release -- map <name>                    prepare a map
//! ... -- kv3 <file>                     a KV3 file as JSON
//! ... -- light|env|ents <map> <dir>     decode one part of a map into a scratch folder
use huss_deadlock::{hero, maps, skin};
use std::path::Path;

fn stats(h: &hero::Hero) {
    let m = &h.model;
    let (lo, hi) = m.body_bounds();
    println!(
        "    verts={} tris={} parts={} bones={} images={} colors={} constraints={} clips={} bounds={:?}..{:?}",
        m.positions.len(),
        m.indices.len() / 3,
        m.parts.len(),
        m.bones.len(),
        m.images.len(),
        m.colors.len(),
        m.constraints.len(),
        h.clips.len(),
        lo,
        hi
    );
    for p in &m.parts {
        println!(
            "      part '{}' tris={} tex={:?} n={:?} orm={:?} visible={} alpha={:?} cutoff={} 2s={} vc={}",
            p.name,
            p.index_count / 3,
            p.texture,
            p.normal_tex,
            p.orm_tex,
            p.visible,
            p.alpha,
            p.cutoff,
            p.double_sided,
            p.vertex_color
        );
    }
    for w in &h.warnings {
        println!("    ! {w}");
    }
    let names: Vec<&str> = h.clips.iter().take(8).map(|c| c.name.as_str()).collect();
    println!("    first clips: {names:?}");
    println!("    packed model {} KB, clips {} KB", huss_core::pack::pack(m).len() / 1024, huss_core::pack::pack_clips(&h.clips).len() / 1024);
}

/// The converted hero as JSON for comparing with 1.2.7's glbhero + Character under Node.
fn dump(h: &hero::Hero, out: &Path) {
    let m = &h.model;
    let flat3 = |v: &[[f32; 3]]| v.iter().flatten().copied().collect::<Vec<f32>>();
    let clips: Vec<serde_json::Value> = h
        .clips
        .iter()
        .map(|c| {
            let mut samples = Vec::new();
            for (ti, tr) in c.tracks.iter().enumerate() {
                for k in 0..3 {
                    let t = c.duration * k as f32 / 2.0 + 0.0123;
                    let s = c.sample(ti, t);
                    samples.push(serde_json::json!({"hash": tr.bone_hash, "time": t, "t": s.t, "r": s.r, "s": s.s}));
                }
            }
            serde_json::json!({"name": c.name, "duration": c.duration, "tracks": c.tracks.len(), "samples": samples})
        })
        .collect();
    let j = serde_json::json!({
        "positions": flat3(&m.positions),
        "normals": flat3(&m.normals),
        "uvs": m.uvs.iter().flatten().copied().collect::<Vec<f32>>(),
        "indices": m.indices,
        "joints": m.joints.iter().flatten().copied().collect::<Vec<u16>>(),
        "weights": m.weights.iter().flatten().copied().collect::<Vec<f32>>(),
        "colors": m.colors.iter().flatten().copied().collect::<Vec<u8>>(),
        "parts": m.parts.iter().map(|p| serde_json::json!({"name": p.name, "startIndex": p.start_index, "indexCount": p.index_count, "startVertex": p.start_vertex, "vertexCount": p.vertex_count, "visible": p.visible, "cutout": p.alpha == huss_core::model::Alpha::Cutout, "cutoff": p.cutoff, "doubleSided": p.double_sided, "vertexColor": p.vertex_color, "tex": p.texture.is_some(), "normal": p.normal_tex.is_some(), "orm": p.orm_tex.is_some()})).collect::<Vec<_>>(),
        "bones": m.bones.iter().map(|b| serde_json::json!({"name": b.name, "hash": b.hash, "parent": b.parent, "t": b.t, "r": b.r, "s": b.s})).collect::<Vec<_>>(),
        "constraints": m.constraints.iter().map(|c| serde_json::json!({"type": if c.kind == huss_core::model::ConstraintKind::Orient {"orient"} else {"point"}, "bone": c.bone, "targets": c.targets.iter().map(|t| serde_json::json!({"bone": t.bone, "weight": t.weight, "q": t.q, "v": t.v})).collect::<Vec<_>>()})).collect::<Vec<_>>(),
        "clips": clips,
    });
    std::fs::write(out, serde_json::to_vec(&j).unwrap()).unwrap();
    println!("    wrote {}", out.display());
}

fn game_cache(name: &str) -> std::path::PathBuf {
    huss_deadlock::game::cache_dir().join("maps").join(name)
}

fn read_json<T: serde::de::DeserializeOwned>(p: &Path) -> Option<T> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let t0 = std::time::Instant::now();
    match args.first().map(String::as_str) {
        Some("open") => {
            let p = Path::new(&args[1]);
            println!("key {}", skin::cache_key(p).unwrap());
            let prep = skin::prepare(p, &|s| println!("  .. {s} ({:?})", t0.elapsed())).unwrap_or_else(|e| panic!("prepare failed: {e}"));
            println!("prepared in {:?}: root={} cache={} name={}", t0.elapsed(), prep.root, prep.cache, prep.name);
            for (i, m) in prep.models.iter().enumerate() {
                println!(
                    "  model {i} {} '{}' glb={} meshVisible={:?} constraints={:?}",
                    m.hero,
                    m.label,
                    m.glb,
                    m.mesh_visible,
                    m.constraints.as_ref().map(|c| c.len())
                );
                let t = std::time::Instant::now();
                let h = hero::load(&prep.glb_path(i).unwrap(), &m.hero, &m.label, m.mesh_visible.as_deref(), m.constraints.as_deref()).unwrap();
                println!("    loaded in {:?}", t.elapsed());
                stats(&h);
                if let Some(out) = args.get(2) {
                    dump(&h, Path::new(out));
                }
            }
        }
        Some("data") => {
            let text = std::fs::read_to_string(&args[1]).unwrap();
            println!("{}", serde_json::to_string(&skin::mesh_flags(&text)).unwrap());
            println!("{}", serde_json::to_string(&skin::constraints_of(&text)).unwrap());
        }
        Some("hero") => {
            let glb = Path::new(&args[1]);
            let stem = glb.file_stem().unwrap().to_string_lossy().into_owned();
            let mv: Option<Option<Vec<bool>>> = read_json(&glb.with_file_name(format!("{stem}.meshes.json")));
            let cs: Option<Option<Vec<hero::ConstraintDef>>> = read_json(&glb.with_file_name(format!("{stem}.constraints.json")));
            let (mv, cs) = (mv.flatten(), cs.flatten());
            let h = hero::load(glb, &stem, &stem, mv.as_deref(), cs.as_deref()).unwrap();
            println!("  converted in {:?}", t0.elapsed());
            stats(&h);
            if let Some(out) = args.get(2) {
                dump(&h, Path::new(out));
            }
        }
        Some("map") => {
            let r = maps::prepare_map(&args[1], &|s| println!("  .. {s} ({:?})", t0.elapsed())).unwrap_or_else(|e| panic!("map failed: {e}"));
            println!("{}", serde_json::to_string_pretty(&r).unwrap());
            println!("in {:?}", t0.elapsed());
        }
        Some("kv3") => {
            let text = String::from_utf8_lossy(&std::fs::read(&args[1]).unwrap()).into_owned();
            println!("{}", huss_deadlock::kv3::parse(&text).unwrap().to_json());
        }
        // decode one map's light / reflections / entities into a scratch folder (to compare with the cache)
        Some("light") | Some("env") | Some("ents") => {
            let (name, out) = (&args[1], Path::new(&args[2]));
            let game = huss_deadlock::game::find_game().unwrap();
            let vpk = game.join("maps").join(format!("{name}.vpk"));
            std::fs::create_dir_all(out).unwrap();
            match args[0].as_str() {
                "light" => {
                    let files: Vec<String> = ["env_light_probe_volume_atlas", "env_light_probe_volume_atlas_dlshd"].iter().map(|f| format!("maps/{name}/lightmaps/{f}.vtex_c")).collect();
                    let r = huss_deadlock::s2v::run(&["-i", &vpk.to_string_lossy(), "-f", &files.join(","), "-o", &out.to_string_lossy(), "-d", "-q"], std::time::Duration::from_secs(600));
                    println!("decode {:?} in {:?}", r.err(), t0.elapsed());
                    maps::flatten(out);
                    println!("atlas {:?}", maps::pack_probe_atlas(out));
                    println!("shadows {:?}", maps::pack_probe_shadows(out));
                }
                "env" => {
                    let ents: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(game_cache(name).join("entities.json")).unwrap()).unwrap();
                    println!("{:?}", maps::prepare_env(&vpk, game, name, out, Some(&ents["sky"])));
                }
                _ => println!("{:?}", maps::write_entities(&vpk, name, out, &out.join("entities.json"))),
            }
            println!("in {:?}", t0.elapsed());
        }
        _ => eprintln!("usage: dlprobe open|data|hero|map ..."),
    }
}
