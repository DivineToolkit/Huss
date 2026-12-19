//! The minimap of every map named, natively: pictures and the checks that go with them.
//!
//! cargo run --release -p huss-engine --example minimaps -- <out dir> <pixels> <background>...
//!   background: "map11/base_srx" (League, from the installed game), "deadlock/<map>", or "all".
//! env HUSS_SPOTS: {"<background>": [[x, z], ...]}: marks those spots on the pictures and checks they are on them.

use huss_engine::cine::{Cine, encode_png};
use huss_engine::env::topview;
use huss_engine::{Caps, readback::block_on};
use std::cell::RefCell;
use std::path::Path;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, size) = (Path::new(&args[0]), args[1].parse::<u32>().unwrap());
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::PRIMARY, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() })).expect("adapter");
    let features = adapter.features() & Caps::wanted();
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor { required_features: features, required_limits: adapter.limits(), ..Default::default() })).expect("device");
    let caps = Caps::from(device.features());
    let game = huss_league::game::Game::find(None);
    let mut ids: Vec<String> = args[2..].to_vec();
    if ids.iter().any(|i| i == "all") {
        ids = vec!["deadlock/new_player_basics".into(), "deadlock/hero_testing".into()];
        ids.extend(game.iter().flat_map(|g| g.maps().unwrap().iter().map(|m| m.id.clone())));
    }
    let spots: serde_json::Value = std::env::var("HUSS_SPOTS").ok().and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
    std::fs::create_dir_all(dir).unwrap();
    for id in &ids {
        let cine = RefCell::new(Cine::new(device.clone(), queue.clone(), caps));
        let up = if let Some(n) = id.strip_prefix("deadlock/") {
            huss_deadlock::map_scene::load(n, None, caps.bc, "balanced", &|_| {}).and_then(|(s, b)| cine.borrow_mut().backdrop.set_deadlock(n, &s, b))
        } else {
            let map = game.as_ref().expect("League not found").load_map(id, caps.bc, &|_| {});
            map.map_err(|e| format!("{e:?}")).and_then(|(s, _)| cine.borrow_mut().backdrop.set_league(&s))
        };
        if let Err(e) = up {
            println!("{id}: {e}");
            continue;
        }
        let t = Instant::now();
        let mut px = block_on(topview::minimap(&cine, size)).expect("minimap");
        let first = t.elapsed();
        let t = Instant::now();
        assert_eq!(px, block_on(topview::minimap(&cine, size)).unwrap(), "{id}: two drawings differ");
        let c = cine.borrow();
        let g = &c.backdrop.ground;
        let start = g.find_spot();
        let on = |s: (f32, f32)| g.minimap_from_spot(s.0, s.1).filter(|(u, v)| (0.0..1.0).contains(u) && (0.0..1.0).contains(v));
        println!("{id}: {:?}, first spot {:?} {}, {first:?} then {:?}", g.top.unwrap(), start, if on(start).is_some() { "shown" } else { "OUTSIDE" }, t.elapsed());
        for s in spots[id.as_str()].as_array().into_iter().flatten() {
            let s = (s[0].as_f64().unwrap() as f32, s[1].as_f64().unwrap() as f32);
            let Some((u, v)) = on(s) else {
                println!("  {s:?} OUTSIDE");
                continue;
            };
            let (x, y) = ((u * size as f32) as i32, (v * size as f32) as i32);
            println!("  {s:?} at {x}, {y}, ground {:?}", g.ground_at(s.0, s.1));
            for d in -6..=6 {
                for (a, b) in [(x + d, y), (x, y + d)] {
                    if (0..size as i32).contains(&a) && (0..size as i32).contains(&b) {
                        px[(b * size as i32 + a) as usize * 4..][..4].copy_from_slice(&[255, 0, 0, 255]);
                    }
                }
            }
        }
        std::fs::write(dir.join(format!("{}.png", id.replace('/', "_"))), encode_png(&px, size, size).unwrap()).unwrap();
    }
}
