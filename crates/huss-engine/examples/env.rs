//! Headless check of the backgrounds: a skin posed on a League map, a studio or a Deadlock map, rendered natively.
//!
//! cargo run -p huss-engine --example env -- <skin> <out.png> <background> [width height samples]
//!   background: "map11/base_srx" (League, from the installed game), "studio/amber", "deadlock/<map>" (prepared
//!   1.2.7 cache), or "none".
//! env HUSS_BG: JSON of settings.video fields (mood, sun, side, face, spotX, spotZ, turn, bgBlur, vignette, blend,
//! sceneLight); HUSS_SETTINGS: settings merged over the defaults; HUSS_FRAME: a framing ("Full body");
//! HUSS_ANGLE: [turn, height] degrees; HUSS_MINIMAP=<png>: also write the top view; HUSS_NOAUTO: no auto exposure;
//! HUSS_NOSURF: Deadlock layered surfaces by their first layer only, no pickups or effects (the look before M6).

use huss_core::settings::{self, Settings};
use huss_engine::cine::{Cine, encode_png};
use huss_engine::env::{BackgroundSettings, jobs as env_jobs};
use huss_engine::{Caps, jobs, readback::block_on};
use serde_json::Value;
use std::cell::RefCell;
use std::path::Path;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let skin = &args[0];
    let out = Path::new(&args[1]);
    let bg_id = args.get(2).map(|s| s.as_str()).unwrap_or("map11/base_srx");
    let num = |i: usize, d: u32| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let (w, h, samples) = (num(3, 960), num(4, 540), num(5, 64));

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::PRIMARY, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() })).expect("adapter");
    let features = adapter.features() & Caps::wanted();
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: None, required_features: features, required_limits: adapter.limits(), ..Default::default() })).expect("device");
    let caps = Caps::from(device.features());
    println!("adapter: {} bc={}", adapter.get_info().name, caps.bc);

    // the character
    let t = Instant::now();
    let cine = RefCell::new(Cine::new(device, queue, caps));
    let is_deadlock_skin = skin.to_lowercase().ends_with(".zip") && !skin.to_lowercase().contains("fantome");
    if is_deadlock_skin {
        let hero = huss_deadlock_hero(skin);
        cine.borrow_mut().set_model(&hero.0);
        pose(&cine, &hero.0, &hero.1);
    } else {
        let lib = huss_league::skin::Library::open(Path::new(skin)).expect("open skin");
        let (model, _) = lib.load(lib.models[0].id).expect("load model");
        cine.borrow_mut().set_model(&model);
        let (clips, _) = lib.load_clips(lib.models[0].id).unwrap_or_default();
        pose(&cine, &model, &clips);
    }
    println!("character ready in {:?}", t.elapsed());

    let mut s = settings::defaults();
    if let Ok(extra) = std::env::var("HUSS_SETTINGS") {
        settings::merge(&mut s, &serde_json::from_str(&extra).unwrap());
    }
    cine.borrow_mut().set_settings(Settings::from_value(&s));
    cine.borrow_mut().frame_shot(&std::env::var("HUSS_FRAME").unwrap_or("Full body".into()), true);
    if let Ok(a) = std::env::var("HUSS_ANGLE") {
        let a: Vec<f32> = serde_json::from_str(&a).unwrap();
        cine.borrow_mut().set_angle(a[0], a[1]);
    }

    // the background
    let t = Instant::now();
    if let Some(key) = bg_id.strip_prefix("studio/") {
        cine.borrow_mut().backdrop.set_studio(key);
    } else if let Some(name) = bg_id.strip_prefix("deadlock/") {
        let near = bg_value("near").and_then(|v| serde_json::from_value::<[f32; 2]>(v).ok());
        let (mut scene, baked) = huss_deadlock::map_scene::load(name, near, caps.bc, "balanced", &|m| println!("  {m}")).expect("deadlock map");
        if std::env::var("HUSS_NOSURF").is_ok() {
            // the layered surfaces drawn by their first layer, no pickups or effects (before M6)
            for m in &mut scene.materials {
                m.surface = None;
            }
            scene.props.clear();
        }
        let bytes = huss_core::scene::pack_scene(&scene).len() + baked.as_ref().map_or(0, |b| huss_core::baked::pack_baked(b).len());
        println!("deadlock map: {} meshes, {} materials, {} textures, {:.1} MB packed, baked light: {}", scene.meshes.len(), scene.materials.len(), scene.textures.len(), bytes as f64 / 1e6, baked.is_some());
        let tex: usize = scene.textures.iter().flat_map(|t| t.levels.iter()).map(|l| l.data.len()).sum();
        let verts: usize = scene.meshes.iter().map(|m| m.positions.len()).sum();
        let idx: usize = scene.meshes.iter().map(|m| m.indices.len()).sum();
        let bk = baked.as_ref().map_or(0, |b| huss_core::baked::pack_baked(b).len());
        println!("  textures {:.1} MB, {} vertices, {} indices, baked {:.1} MB", tex as f64 / 1e6, verts, idx, bk as f64 / 1e6);
        cine.borrow_mut().backdrop.set_deadlock(name, &scene, baked).expect("set map");
    } else if bg_id != "none" {
        let game = huss_league::game::Game::find(None).expect("League not found");
        let (scene, warn) = game.load_map(bg_id, caps.bc, &|_| {}).expect("map");
        let packed = huss_core::scene::pack_scene(&scene);
        println!("league map {}: {} meshes, {} textures, {:.1} MB packed, warnings {:?}", scene.name, scene.meshes.len(), scene.textures.len(), packed.len() as f64 / 1e6, warn);
        let t2 = Instant::now();
        let scene = huss_core::scene::unpack_scene(&packed).unwrap();
        println!("  unpack {:?}", t2.elapsed());
        cine.borrow_mut().backdrop.set_league(&scene).expect("set map");
    }
    println!("background loaded in {:?}, GPU {:.1} MB", t.elapsed(), cine.borrow().backdrop.gpu_bytes() as f64 / 1e6);

    let mut bg = BackgroundSettings { on: bg_id != "none", ..Default::default() };
    if let Some(v) = std::env::var("HUSS_BG").ok().and_then(|j| serde_json::from_str::<Value>(&j).ok()) {
        let f = |k: &str, d: f32| v.get(k).and_then(|x| x.as_f64()).map_or(d, |x| x as f32);
        bg.mood = v.get("mood").and_then(|m| m.as_str()).unwrap_or("Cinematic").to_string();
        bg.sun = f("sun", bg.sun);
        bg.side = f("side", bg.side);
        bg.face = f("face", bg.face);
        bg.spot_x = f("spotX", bg.spot_x);
        bg.spot_z = f("spotZ", bg.spot_z);
        bg.turn = f("turn", bg.turn);
        bg.bg_blur = f("bgBlur", bg.bg_blur);
        bg.vignette = f("vignette", bg.vignette);
        bg.blend = f("blend", bg.blend);
        bg.scene_light = v.get("sceneLight").and_then(|x| x.as_bool()).unwrap_or(true);
        if v.get("spotX").is_none() && cine.borrow().backdrop.loaded() {
            let (x, z) = cine.borrow().backdrop.ground.find_spot();
            bg.spot_x = x;
            bg.spot_z = z;
            println!("found a spot: {x:.1}, {z:.1}");
        }
    }
    let t = Instant::now();
    let y = block_on(env_jobs::apply_background(&cine, &bg));
    {
        let c = cine.borrow();
        let b = &c.backdrop;
        println!(
            "placed at ({:.1}, {:.1}, {:.1}) turn {}, typical y {:.1}, view {:?}, scene light {} ({:?})",
            bg.spot_x, y, bg.spot_z, bg.turn, b.ground.typical_y, b.ground.view, c.env_light.is_some(), t.elapsed()
        );
        if let Some(l) = &c.env_light {
            println!("  sun {:?} x{:.2}, ambient {:.2}, sky tint {:?}, fill {:?}, probe up {:?} down {:?} side {:?}", l.sun_color, l.sun, l.ambient, l.sky_tint, l.fill.map(|f| f.power), l.probe.sample(glam::Vec3::Y), l.probe.sample(-glam::Vec3::Y), l.probe.sample(glam::Vec3::X));
        }
    }
    if let Ok(p) = std::env::var("HUSS_MINIMAP") {
        if let Some(px) = block_on(huss_engine::env::topview::minimap(&cine, 612)) {
            std::fs::write(&p, encode_png(&px, 612, 612).unwrap()).unwrap();
            println!("minimap -> {p}");
        }
    }
    // the app measures the exposure once the light is set (app.js autoExposure); HUSS_NOAUTO=1 skips it
    if std::env::var("HUSS_NOAUTO").is_err() {
        let ev = block_on(jobs::auto_exposure(&cine));
        println!("auto exposure {ev} EV");
    }
    let t = Instant::now();
    let px = block_on(jobs::render_still(&cine, w, h, samples, |_| {})).expect("render");
    std::fs::write(out, encode_png(&px, w, h).unwrap()).unwrap();
    println!("{samples} samples in {:?} -> {}", t.elapsed(), out.display());
}

fn bg_value(k: &str) -> Option<Value> {
    std::env::var("HUSS_BG").ok().and_then(|j| serde_json::from_str::<Value>(&j).ok()).and_then(|v| v.get(k).cloned())
}

fn pose(cine: &RefCell<Cine>, model: &huss_core::model::Model, clips: &[huss_core::anim::Clip]) {
    let named: Vec<(&str, &huss_core::anim::Clip)> = clips.iter().map(|c| (c.name.as_str(), c)).collect();
    let mut rig = huss_engine::pose::Rig::new(model);
    let mut c = cine.borrow_mut();
    if let Some(i) = huss_engine::pose::find_idle(&named) {
        let clip = std::sync::Arc::new(clips[i].clone());
        let best = huss_engine::pose::best_time(&mut rig, &clip, true);
        rig.pose_from(Some(&clip), best.time, None);
        c.set_skin_matrices(rig.skin_matrices());
        c.set_morphed(rig.morphed());
        println!("posed with {} at {:.2}s", clip.name, best.time);
    }
    let l = rig.landmarks();
    c.focus_point = Some(l.head.as_vec3());
    c.set_landmarks(Some(l.into()));
    c.frame_default();
}

fn huss_deadlock_hero(path: &str) -> (huss_core::model::Model, Vec<huss_core::anim::Clip>) {
    // prepared once (Source 2 Viewer decodes the hero), then cached like 1.2.7
    let prep = huss_deadlock::skin::prepare(Path::new(path), &|m| println!("  {m}")).expect("prepare Deadlock skin");
    let m = &prep.models[0];
    let glb = prep.glb_path(0).unwrap();
    let h = huss_deadlock::hero::load(&glb, &m.hero, &m.label, m.mesh_visible.as_deref(), m.constraints.as_deref()).expect("hero");
    (h.model, h.clips)
}
