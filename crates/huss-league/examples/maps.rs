//! cargo run -p huss-league --example maps --release -- [map id] [dump dir]
//! Finds the League install (read-only), lists maps, champions and icons, loads one map and prints stats/timings.
//! With a dump dir, writes the map's .mapgeo / .materials.bin and a summary for the JS parity check.
use huss_league::game::Game;

fn main() {
    let mut args = std::env::args().skip(1);
    let id = args.next().unwrap_or_else(|| "map11/base_srx".into());
    let dump = args.next();
    let t = std::time::Instant::now();
    let game = Game::find(None).expect("League install not found");
    println!("install {} found in {:?}", game.root.display(), t.elapsed());
    let t = std::time::Instant::now();
    let maps = game.maps().expect("maps");
    println!("{} maps listed in {:?}", maps.len(), t.elapsed());
    for m in maps {
        println!("  {:<24} {:<36} {:>6.1} MB", m.id, m.label, m.size as f64 / 1048576.0);
    }
    let t = std::time::Instant::now();
    let lua = std::path::Path::new("D:/Only Edit/After Effects + Plugins/Projects/MY Projects/Templates/Tools/Ability Bar/Icons/_wiki/ChampionData.lua");
    let champs = game.champions(lua.exists().then_some(lua)).expect("champions");
    println!("{} champions in {:?}: {:?}", champs.len(), t.elapsed(), champs.iter().take(5).map(|c| format!("{}={}", c.id, c.name)).collect::<Vec<_>>());
    let icon = game.champion_icon("ezreal").unwrap().map(|d| huss_league::tex::decode(&d).map(|i| (i.width, i.height)));
    println!("ezreal icon {icon:?}");
    for (slot, i) in game.ability_icons("ezreal").unwrap() {
        println!("  ability {slot} {} {:?}", i.name, huss_league::tex::decode(&i.data).map(|i| (i.width, i.height)).ok());
    }
    if let Some(dir) = &dump {
        let q = |s: &str| format!("{s:?}");
        let maps_j: Vec<String> = maps.iter().map(|m| format!("[{},{},{}]", q(&m.id), q(&m.label), m.size)).collect();
        let champs_j: Vec<String> = champs.iter().map(|c| q(&format!("{}={}", c.id, c.name))).collect();
        let icons_j: Vec<String> = game.ability_icons("ezreal").unwrap().iter().map(|(s, i)| format!("{}:{}", q(s), q(&i.name))).collect();
        let len = game.champion_icon("ezreal").unwrap().map_or(0, |d| d.len());
        std::fs::write(
            format!("{dir}/game.json"),
            format!("{{\"maps\":[{}],\"champs\":[{}],\"icons\":{{{}}},\"iconLen\":{len}}}", maps_j.join(","), champs_j.join(","), icons_j.join(",")),
        )
        .unwrap();
    }
    for compressed in [true, false] {
        let t = std::time::Instant::now();
        let (scene, warn) = game.load_map(&id, compressed, &|_m| {}).expect("load map");
        let verts: usize = scene.meshes.iter().map(|m| m.positions.len()).sum();
        let tris: usize = scene.meshes.iter().flat_map(|m| m.submeshes.iter().map(|s| s.count as usize / 3)).sum();
        let tex_bytes: usize = scene.textures.iter().flat_map(|t| t.levels.iter().map(|l| l.data.len())).sum();
        let packed = huss_core::scene::pack_scene(&scene).len();
        println!(
            "{} (compressed={compressed}): layer {} meshes {} verts {} drawn tris {} materials {} textures {} ({:.1} MB) packed {:.1} MB in {:?}",
            scene.name, scene.layer, scene.meshes.len(), verts, tris, scene.materials.len(), scene.textures.len(), tex_bytes as f64 / 1048576.0, packed as f64 / 1048576.0, t.elapsed()
        );
        println!("  bounds {:?}..{:?} view {:?} typicalY {}", scene.bounds_min, scene.bounds_max, scene.view, scene.typical_y);
        for w in warn {
            println!("  ! {w}");
        }
        if compressed {
            if let Some(dir) = &dump {
                let (map, name) = id.split_once('/').unwrap();
                std::fs::write(format!("{dir}/geo.mapgeo"), game.read_map_file(map, &format!("data/maps/mapgeometry/{map}/{name}.mapgeo")).unwrap().unwrap()).unwrap();
                std::fs::write(format!("{dir}/mat.bin"), game.read_map_file(map, &format!("data/maps/mapgeometry/{map}/{name}.materials.bin")).unwrap().unwrap()).unwrap();
                let mats: Vec<String> = scene.materials.iter().map(|m| format!("{:?}", m.name)).collect();
                let first = &scene.meshes[0];
                std::fs::write(
                    format!("{dir}/rust.json"),
                    format!(
                        "{{\"layer\":{},\"meshes\":{},\"verts\":{},\"materials\":[{}],\"bounds\":[{:?},{:?}],\"view\":{:?},\"typicalY\":{},\"firstPos\":{:?},\"firstUv\":{:?}}}",
                        scene.layer, scene.meshes.len(), verts, mats.join(","), scene.bounds_min, scene.bounds_max, scene.view, scene.typical_y, first.positions[0], first.uvs[0]
                    ),
                )
                .unwrap();
            }
        }
    }
}
