//! Headless check of the video renderer: renders a League skin's shot with its idle clip into ffmpeg
//! (the encoder's own mp4 arguments) and reports the frame rate.
//!
//! cargo run -p huss-engine --example video -- <skin> <out.mp4> [shot] [frames] [WxH] [fps] [samples]
//! HUSS_VIDEO='{"motionBlur":false,...}' merges into settings.video; HUSS_PNG=<dir> also writes a few frames.

use huss_core::settings::{self, Settings};
use huss_engine::cine::{Cine, encode_png};
use huss_engine::video_render::{self, VideoRender};
use huss_engine::{Caps, readback::block_on};
use std::cell::RefCell;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let skin = args.first().expect("skin path");
    let out = args.get(1).expect("out.mp4");
    let shot = args.get(2).cloned().unwrap_or_else(|| "Orbit".into());
    let frames_wanted: Option<u32> = args.get(3).and_then(|s| s.parse().ok());
    let size = args.get(4).cloned().unwrap_or_else(|| "640x360".into());
    let fps: f64 = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(30.0);
    let samples: u32 = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(8);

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
    println!("adapter: {} ({:?})", adapter.get_info().name, adapter.get_info().backend);
    let caps = Caps::from(device.features());

    let lib = huss_league::skin::Library::open(Path::new(skin)).expect("open skin");
    let (model, _) = lib.load(lib.models[0].id).expect("load model");
    let (clips, _) = lib.load_clips(lib.models[0].id).expect("clips");
    println!("model {}: {} verts, {} clips", model.name, model.positions.len(), clips.len());

    let cine = RefCell::new(Cine::new(device, queue, caps));
    cine.borrow_mut().set_model(&model);
    let mut s = settings::defaults();
    let mut video = serde_json::json!({ "shot": shot, "size": size, "fps": fps, "quality": samples, "format": "mp4" });
    if let Some(n) = frames_wanted {
        video["length"] = serde_json::json!(n as f64 / fps);
    }
    settings::merge(&mut s, &serde_json::json!({ "video": video }));
    if let Ok(extra) = std::env::var("HUSS_VIDEO") {
        settings::merge(&mut s, &serde_json::json!({ "video": serde_json::from_str::<serde_json::Value>(&extra).unwrap() }));
    }
    cine.borrow_mut().set_settings(Settings::from_value(&s));
    block_on(huss_engine::jobs::auto_exposure(&cine));

    let clips: Vec<std::sync::Arc<huss_core::anim::Clip>> = clips.into_iter().map(std::sync::Arc::new).collect();
    let mut rig = huss_engine::pose::Rig::new(&model);
    let mut v = VideoRender::new(false);
    let idle = video_render::auto_idle(&clips, false);
    println!("idle: {:?}", idle.map(|i| clips[i].name.clone()));
    // the idle is also the chosen animation (as when an idle is picked in Poses)
    let idle = idle.map(|i| clips[i].clone());
    v.set_clips(idle.clone(), idle, 0.0);
    let frames = v.begin(&mut cine.borrow_mut(), &mut rig).expect("begin");
    let (w, h, fps, motion) = (v.opts.width, v.opts.height, v.opts.fps, v.opts.motion_blur);
    let sub = v.subject.clone().unwrap();
    println!("{frames} frames {w}x{h} @ {fps} fps, {samples} samples, motion blur {motion}, subject height {:.1}", sub.height);

    // the encoder's mp4 arguments (src-tauri encoder.rs format("mp4")), one piece
    let mut ff = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}"), "-r", &format!("{fps}"), "-i", "pipe:0"])
        .args([
            "-vf", "premultiply=inplace=1,vflip,scale=out_color_matrix=bt709:out_range=tv,format=yuv420p", "-c:v", "libx264", "-preset", "slow", "-crf", "14",
            "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-movflags", "+faststart",
        ])
        .arg(out)
        .stdin(Stdio::piped())
        .spawn()
        .expect("ffmpeg");
    let mut pipe = ff.stdin.take().unwrap();
    let png_dir = std::env::var("HUSS_PNG").ok();
    let t0 = Instant::now();
    let mut render_time = 0.0;
    for f in 0..frames {
        let t = Instant::now();
        let mut px = block_on(video_render::render_frame(&cine, &mut rig, &v, f)).expect("frame");
        render_time += t.elapsed().as_secs_f64();
        assert_eq!(px.len(), (w * h * 4) as usize);
        pipe.write_all(&px).expect("ffmpeg pipe");
        if let Some(dir) = &png_dir {
            if f == 0 || f == frames / 2 || f + 1 == frames {
                video_render::flip_rows(&mut px, w, h); // back to top row first for the PNG
                std::fs::create_dir_all(dir).unwrap();
                std::fs::write(Path::new(dir).join(format!("frame{f:04}.png")), encode_png(&px, w, h).unwrap()).unwrap();
            }
        }
    }
    drop(pipe);
    let ok = ff.wait().expect("ffmpeg").success();
    v.end(&mut cine.borrow_mut());
    let all = t0.elapsed().as_secs_f64();
    println!(
        "{frames} frames in {all:.2} s: {:.2} fps overall, {:.2} fps rendering (pose + {samples} samples + read back); ffmpeg ok: {ok} -> {out}",
        frames as f64 / all,
        frames as f64 / render_time
    );
}
