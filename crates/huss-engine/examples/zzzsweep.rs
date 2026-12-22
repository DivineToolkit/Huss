//! Opens many ZZZ mods the way Huss does and reports each model: whether it loads, how well its parts sit on the
//! game's mesh, and a small posed picture of it (to look over many mods at once).
//!
//! cargo run -p huss-engine --example zzzsweep --release -- <out dir> <mod (zip, rar, 7z or folder)>...
//! HUSS_ZZZ_DIAG is set by it: the ZZZ loader then prints each part's fit (HUSSDIAG lines), collected per model.
//! SWEEP_LOW=1: also lists the posed parts that reach well under the floor (HUSSLOW lines; they skew the framing).

use huss_core::settings::{self, Settings};
use huss_engine::cine::{Cine, encode_png};
use huss_engine::{Caps, jobs, readback::block_on};
use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn unpack(src: &Path, work: &Path) -> Result<PathBuf, String> {
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if ext != "rar" && ext != "7z" || std::env::var("SWEEP_OWN_UNPACK").is_err() {
        return Ok(src.to_path_buf());
    }
    let dir = work.join(src.file_stem().unwrap());
    if !dir.is_dir() {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let ok = std::process::Command::new("tar").arg("-xf").arg(src).arg("-C").arg(&dir).status().map_err(|e| e.to_string())?;
        if !ok.success() {
            return Err(format!("tar could not unpack {}", src.display()));
        }
    }
    Ok(dir)
}

fn main() {
    // SAFETY: set before any thread starts
    unsafe { std::env::set_var("HUSS_ZZZ_DIAG", "1") };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = PathBuf::from(&args[0]);
    std::fs::create_dir_all(&out).unwrap();
    let work = out.join("_unpacked");
    let mods: Vec<PathBuf> = args[1..].iter().map(PathBuf::from).collect();

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::PRIMARY, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() })).expect("adapter");
    let features = adapter.features() & Caps::wanted();
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: None, required_features: features, required_limits: adapter.limits(), ..Default::default() })).expect("device");
    let caps = Caps::from(device.features());
    let cine = RefCell::new(Cine::new(device, queue, caps));
    let mut report = std::fs::OpenOptions::new().create(true).append(true).open(out.join("report.tsv")).unwrap();

    for (k, m) in mods.iter().enumerate() {
        let stem = m.file_stem().unwrap().to_string_lossy().to_string();
        let t = Instant::now();
        let path = match unpack(m, &work) {
            Ok(p) => p,
            Err(e) => {
                writeln!(report, "{stem}\t-\tUNPACK\t{e}").unwrap();
                continue;
            }
        };
        let prep = match huss_zzz::prepare(&path) {
            Ok(p) => p,
            Err(e) => {
                writeln!(report, "{stem}\t-\tPREPARE\t{e}").unwrap();
                println!("[{k}] {stem}: prepare failed: {e}");
                continue;
            }
        };
        println!("[{k}] {stem}: {} models ({:?})", prep.models.len(), t.elapsed());
        for (i, e) in prep.models.iter().enumerate() {
            let t = Instant::now();
            eprintln!("HUSSMODEL {k:03}_{i} {stem} | {}", e.label);
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| { let t0 = Instant::now(); prep.load_full(i, Some(Box::new(move |s: &str| eprintln!("HUSSSTEP {:.1}s {s}", t0.elapsed().as_secs_f32())))) }));
            let l = match res {
                Ok(Ok(l)) => l,
                Ok(Err(err)) => {
                    writeln!(report, "{stem}\t{}\tLOAD\t{err}", e.label).unwrap();
                    println!("    {}: {err}", e.label);
                    continue;
                }
                Err(_) => {
                    writeln!(report, "{stem}\t{}\tPANIC\t", e.label).unwrap();
                    continue;
                }
            };
            let mut l = l;
            // (SWEEP_ONLY=a,b: only the parts whose names hold one of those, to look at them alone)
            if let Ok(only) = std::env::var("SWEEP_ONLY") {
                let want: Vec<String> = only.split(',').map(|w| w.to_lowercase()).collect();
                for p in l.model.parts.iter_mut() {
                    p.visible = want.iter().any(|w| p.name.to_lowercase().contains(w.as_str()));
                }
            }
            let model = &l.model;
            let untextured = model.parts.iter().filter(|p| p.texture.is_none() && p.visible).count();
            let (lo, hi) = model.body_bounds();
            let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
            let secs = t.elapsed().as_secs_f32();

            // a picture: the idle at its calmest frame, framed as the thumbnail
            cine.borrow_mut().set_model(model);
            let named: Vec<(&str, &huss_core::anim::Clip)> = l.clips.iter().map(|c| (c.name.as_str(), c)).collect();
            let mut posed = "rest".to_string();
            let mut rig = huss_engine::pose::Rig::new(model);
            if let Some(ci) = huss_engine::pose::find_idle(&named).filter(|_| std::env::var("SWEEP_REST").is_err()) {
                let clip = std::sync::Arc::new(l.clips[ci].clone());
                let best = huss_engine::pose::best_time(&mut rig, &clip, true);
                rig.pose_from(Some(&clip), best.time, None);
                posed = clip.name.clone();
            }
            // what of the posed model lies well under the floor (it skews the framing), by part
            if std::env::var("SWEEP_LOW").is_ok() {
                for p in model.parts.iter().filter(|p| p.visible) {
                    let s = p.start_index as usize;
                    let idx = &model.indices[s.min(model.indices.len())..(s + p.index_count as usize).min(model.indices.len())];
                    let low = idx.iter().filter(|&&i| rig.skinned_position(i as usize).y < -40.0).count();
                    if low > 0 {
                        eprintln!("HUSSLOW {} {low}/{}", p.name, idx.len());
                    }
                }
            }
            {
                let mut c = cine.borrow_mut();
                c.set_skin_matrices(rig.skin_matrices());
                c.set_morphed(rig.morphed());
                let lm = rig.landmarks();
                c.focus_point = Some(lm.head.as_vec3());
                c.set_landmarks(Some(lm.into()));
                let mut s = settings::defaults();
                settings::apply_look(&mut s, "Cinematic");
                c.set_settings(Settings::from_value(&s));
                c.frame_shot("Full body", true);
            }
            block_on(jobs::auto_exposure(&cine));
            let (w, h) = (360, 540);
            let name = format!("{k:03}_{i}_{}", e.label.chars().filter(|c| c.is_alphanumeric()).take(24).collect::<String>());
            if let Ok(px) = block_on(jobs::render_still(&cine, w, h, 4, |_| {})) {
                std::fs::write(out.join(format!("{name}.png")), encode_png(&px, w, h).unwrap()).unwrap();
            }
            writeln!(
                report,
                "{stem}\t{}\tOK\tagent={:?} parts={} untextured={untextured} size={:.0}x{:.0}x{:.0} clips={} pose={posed} load={secs:.1}s warn={}\t{name}",
                e.label,
                l.agent,
                model.parts.len(),
                size[0],
                size[1],
                size[2],
                l.clips.len(),
                l.warnings.len()
            )
            .unwrap();
            println!("    {} -> {} parts, {:.1}s", e.label, model.parts.len(), secs);
        }
    }
}
