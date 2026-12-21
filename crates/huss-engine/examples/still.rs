//! Headless check of the picture renderer: renders a skin with some looks to PNGs, natively.
//!
//! cargo run -p huss-engine --example still --release -- <skin> <out dir> [width height samples] [look...]

use huss_core::settings::{self, Settings};
use huss_engine::cine::{Cine, encode_png};
use huss_engine::{Caps, jobs, readback::block_on};
use std::cell::RefCell;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let skin = args.first().expect("skin path");
    let out_dir = Path::new(args.get(1).map(|s| s.as_str()).unwrap_or("."));
    let num = |i: usize, d: u32| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let (w, h, samples) = (num(2, 960), num(3, 540), num(4, 128));
    let mut looks: Vec<String> = args.iter().skip(5).cloned().collect();
    if looks.is_empty() {
        looks = vec!["Cinematic".into()];
    }
    std::fs::create_dir_all(out_dir).unwrap();

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .expect("adapter");
    let features = adapter.features() & Caps::wanted();
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: None,
        required_features: features,
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .expect("device");
    println!(
        "adapter: {} ({:?})",
        adapter.get_info().name,
        adapter.get_info().backend
    );
    let caps = Caps::from(device.features());

    // a ZZZ mod or dump (folder, zip or ini) opens with the ZZZ adapter; anything else is a League skin
    use huss_core::adapter::{Claim, GameAdapter};
    let zzz = huss_zzz::Zzz.claim(Path::new(skin)) == Claim::Yes;
    let lib = (!zzz).then(|| huss_league::skin::Library::open(Path::new(skin)).expect("open skin"));
    let (model, zzz_clips) = match &lib {
        Some(lib) => (lib.load(lib.models[0].id).expect("load model").0, Vec::new()),
        None => {
            let l = huss_zzz::prepare(Path::new(skin)).and_then(|p| p.load_full(0, None)).expect("load ZZZ model");
            for w in &l.warnings {
                println!("note: {w}");
            }
            (l.model, l.clips)
        }
    };
    println!(
        "model {}: {} verts, {} parts",
        model.name,
        model.positions.len(),
        model.parts.len()
    );

    let cine = RefCell::new(Cine::new(device, queue, caps));
    cine.borrow_mut().set_model(&model);
    if std::env::var("HUSS_PARTS").is_ok() {
        for p in &model.parts {
            println!("part {:24} {:6} tris role {:?} alpha {:?} front {}", p.name, p.index_count / 3, p.role, p.alpha, p.front);
        }
    }
    // HUSS_HIDE="a,b": hide the parts whose names hold any of these
    if let Ok(hide) = std::env::var("HUSS_HIDE") {
        for (i, p) in model.parts.iter().enumerate() {
            if hide.split(',').any(|h| !h.is_empty() && p.name.contains(h)) {
                println!("hiding {}", p.name);
                cine.borrow_mut().set_part_visible(i, false);
            }
        }
    }

    // HUSS_POSE=1: pose with the skin's idle at its calmest frame (the rig from pose/)
    if std::env::var("HUSS_POSE").is_ok() {
        let clips = match lib.as_ref() {
            Some(lib) => lib.load_clips(lib.models[0].id).expect("clips").0,
            None => zzz_clips.clone(),
        };
        if std::env::var("HUSS_CLIPS").is_ok() {
            for c in &clips {
                println!("clip {}", c.name);
            }
        }
        let pick = std::env::var("HUSS_CLIP").ok().and_then(|n| clips.iter().position(|c| c.name == n));
        let named: Vec<(&str, &huss_core::anim::Clip)> = clips.iter().map(|c| (c.name.as_str(), c)).collect();
        match pick.or_else(|| huss_engine::pose::find_idle(&named)) {
            Some(i) => {
                let clip = std::sync::Arc::new(clips[i].clone());
                let mut rig = huss_engine::pose::Rig::new(&model);
                let mut best = huss_engine::pose::best_time(&mut rig, &clip, true);
                // HUSS_TIME=seconds: a set moment of the clip
                if let Some(t) = std::env::var("HUSS_TIME").ok().and_then(|t| t.parse().ok()) {
                    best.time = t;
                }
                rig.pose_from(Some(&clip), best.time, None);
                let faces: Vec<String> = rig.morph_weights().filter(|w| w.1.abs() > 0.01).map(|(n, w)| format!("{n} {w:.2}")).collect();
                if !faces.is_empty() {
                    println!("face: {}", faces.join(", "));
                }
                let mut c = cine.borrow_mut();
                c.set_skin_matrices(rig.skin_matrices());
                c.set_morphed(rig.morphed());
                let l = rig.landmarks();
                c.focus_point = Some(l.head.as_vec3());
                c.set_landmarks(Some(l.into()));
                c.frame_default();
                println!("posed with {} at {:.2}s", clip.name, best.time);
            }
            None => println!("no idle clip among {} clips", clips.len()),
        }
    }
    for look in &looks {
        let mut s = settings::defaults();
        settings::apply_look(&mut s, look);
        if let Ok(extra) = std::env::var("HUSS_SETTINGS") {
            settings::merge(&mut s, &serde_json::from_str(&extra).unwrap());
        }
        cine.borrow_mut().set_settings(Settings::from_value(&s));
        if let Ok(kind) = std::env::var("HUSS_FRAME") {
            cine.borrow_mut().frame_shot(&kind, true);
            // HUSS_ANGLE="turn,height" in degrees (0,0 straight on)
            if let Some((t, h)) = std::env::var("HUSS_ANGLE").ok().and_then(|a| a.split_once(',').map(|(t, h)| (t.parse().unwrap_or(0.0), h.parse().unwrap_or(0.0)))) {
                cine.borrow_mut().set_angle(t, h);
            }
        }
        // HUSS_SHIFT="x,y,z": move the camera's target (model units); HUSS_ZOOM=f: the distance times f
        if let Ok(v) = std::env::var("HUSS_SHIFT") {
            let p: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if p.len() == 3 {
                cine.borrow_mut().orbit.target += glam::Vec3::new(p[0], p[1], p[2]);
            }
        }
        if let Some(z) = std::env::var("HUSS_ZOOM").ok().and_then(|z| z.parse::<f32>().ok()) {
            cine.borrow_mut().orbit.distance *= z;
        }
        println!("camera target {:?} distance {}", cine.borrow().orbit.target, cine.borrow().orbit.distance);
        let t = std::time::Instant::now();
        let ev = block_on(jobs::auto_exposure(&cine));
        let px = block_on(jobs::render_still(&cine, w, h, samples, |_| {})).expect("render");
        let name = look.to_lowercase().replace([' ', '&'], "-");
        let path = out_dir.join(format!("{name}.png"));
        std::fs::write(&path, encode_png(&px, w, h).unwrap()).unwrap();
        println!(
            "{look}: auto EV {ev}, {samples} samples in {:?} -> {}",
            t.elapsed(),
            path.display()
        );
    }
}
