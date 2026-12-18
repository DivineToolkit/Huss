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

    let lib = huss_league::skin::Library::open(Path::new(skin)).expect("open skin");
    let (model, _) = lib.load(lib.models[0].id).expect("load model");
    println!(
        "model {}: {} verts, {} parts",
        model.name,
        model.positions.len(),
        model.parts.len()
    );

    let cine = RefCell::new(Cine::new(device, queue, caps));
    cine.borrow_mut().set_model(&model);
    for look in &looks {
        let mut s = settings::defaults();
        settings::apply_look(&mut s, look);
        if let Ok(extra) = std::env::var("HUSS_SETTINGS") {
            settings::merge(&mut s, &serde_json::from_str(&extra).unwrap());
        }
        cine.borrow_mut().set_settings(Settings::from_value(&s));
        if let Ok(kind) = std::env::var("HUSS_FRAME") {
            cine.borrow_mut().frame_shot(&kind, true);
        }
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
