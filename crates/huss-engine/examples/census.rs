//! Blind census of ZZZ mods: opens each mod through the same calls the app makes (prepare, then load_look per
//! model and per toggle value), renders a posed full-body picture of every look and writes what happened.
//!
//! cargo run -p huss-engine --example census --release -- <out dir> [--ini] [--no-toggles] <mod>...
//!
//! Per mod (`<out>/<mod folder name>/`):
//! - `census.tsv`: one line per look: model, look, path (replay / ini reader), parts, ms, changed pixels, notes;
//! - `<model>_rep.png`: the default look as the app opens it; `<model>_ini.png` with `--ini` (the ini reader alone);
//! - `<model>_t<k>_<v>.png`: toggle k at value v (every other toggle at its start);
//! - `toggles.txt`: the toggles with their labels and value names, `parts.txt`: every part of the default look.
//!
//! The path comes from the replay log (`replay.log` in the replay cache): a load that wrote "ini reader used" fell
//! back. Run with HUSS_REPLAY_CACHE / HUSS_ZZZ_CACHE / LOCALAPPDATA pointed off C: for tests.
//! CENSUS_W / CENSUS_H set the picture size (360 x 540); CENSUS_REST=1 renders the rest pose; CENSUS_PARTS=1 also
//! renders each part of the default look alone (`<model>_p<part>.png`, numbered as in parts.txt).
//! CENSUS_POSES="Idle|Agent details|..." also renders the default look in each of those poses (a pose label of the
//! loaded clips), as `<model>_pose_<label>.png`. The camera is framed for the app's default export shape (16:9), so a
//! portrait picture loses its sides; CENSUS_SHAPE=1 frames for the picture's own shape instead. CENSUS_FRAMING=1
//! prints the framing landmarks.
//! CENSUS_QA=1 runs the automatic checks (census_qa/mod.rs) on the default look in each of those poses, sampled
//! across each clip, and writes `qa.tsv` (and `<out>/qa.tsv` for all mods): one line per flag, or one `clean` line.
//! It also writes `<model>_qa_<pose>_app.png` (the app's view) and `_full.png` (framed full body on the pose).
//! CENSUS_REF=<dir> holds the game's own pictures per agent (`<Agent>_face.png`, `<Agent>_ad.png`) the face and
//! look checks compare with; CENSUS_MAKEREF=1 writes them there (run it on mods that change nothing of the agent).

use huss_core::settings::{self, Settings};
use huss_engine::cine::{Cine, encode_png};
use huss_engine::{Caps, jobs, readback::block_on};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

#[path = "census_qa/mod.rs"]
mod qa;

fn read_png(p: &std::path::Path) -> Option<qa::Shot> {
    let d = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(p).ok()?));
    let mut r = d.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    buf.truncate(info.buffer_size());
    Some(qa::Shot { px: buf, w: info.width, h: info.height })
}

/// Whether the mod draws any mesh of its own (an ini binding an index buffer or drawing), else it only swaps
/// textures or hides parts: its look should be the game's where it does not hide.
fn draws_own_mesh(m: &std::path::Path) -> bool {
    let Ok(src) = huss_zzz::source::Source::open(m) else { return true };
    src.files().iter().filter(|f| f.to_lowercase().ends_with(".ini")).any(|f| {
        let t = String::from_utf8_lossy(&src.read(f).unwrap_or_default()).to_lowercase();
        t.lines().map(str::trim).any(|l| ["drawindexed", "draw ", "draw=", "ib ", "ib="].iter().any(|k| l.starts_with(k)) && !l.starts_with("ib = null"))
    })
}

/// CENSUS_QA: the automatic checks of one loaded look; returns the flags.
fn run_qa(cine: &RefCell<Cine>, l: &huss_zzz::mesh::Loaded, dir: &std::path::Path, mname: &str, own_mesh: bool, w: u32, h: u32) -> Vec<qa::Flag> {
    let model = &l.model;
    cine.borrow_mut().set_model(model);
    let mut rig = huss_engine::pose::Rig::new(model);
    {
        let mut c = cine.borrow_mut();
        for (i, p) in model.parts.iter().enumerate() {
            c.set_part_visible(i, p.visible);
        }
        let mut s = settings::defaults();
        settings::apply_look(&mut s, "Cinematic");
        c.set_settings(Settings::from_value(&s));
    }
    let mut flags = qa::structural(model, rig.height);
    let (eye, target, opening) = qa::opening_camera(cine, &mut rig, &l.clips);
    let agent = l.agent.clone().unwrap_or_default();
    let refdir = std::env::var_os("CENSUS_REF").map(PathBuf::from);
    let make_ref = std::env::var_os("CENSUS_MAKEREF").is_some();
    let save = |s: &qa::Shot, name: String| {
        let _ = std::fs::write(dir.join(name), encode_png(&s.px, s.w, s.h).unwrap());
    };
    let mut idle_best = None;
    for p in std::env::var("CENSUS_POSES").unwrap_or_default().split('|').filter(|p| !p.is_empty()) {
        let Some(ci) = l.clips.iter().position(|c| c.name.eq_ignore_ascii_case(p)) else { continue };
        let clip = std::sync::Arc::new(l.clips[ci].clone());
        // the frame the app shows the pose at (its pose tile's best frame)
        let best = huss_engine::pose::best_time(&mut rig, &clip, false).time;
        if p.eq_ignore_ascii_case("Idle") {
            idle_best = Some((clip.clone(), best));
        }
        flags.extend(qa::pose_checks(&mut rig, model, &clip, p, best));
        let (f, app, full) = qa::view_checks(cine, &mut rig, &l.clips, opening, &clip, best, (eye, target), p, w, h);
        flags.extend(f);
        let tag = safe(p, 20);
        if let Some(s) = &app {
            save(s, format!("{mname}_qa_{tag}_app.png"));
        }
        if let Some(s) = &full {
            save(s, format!("{mname}_qa_{tag}_full.png"));
            if p.eq_ignore_ascii_case("Agent details") {
                if make_ref && let Some(d) = &refdir {
                    let _ = std::fs::create_dir_all(d);
                    let _ = std::fs::write(d.join(format!("{agent}_ad.png")), encode_png(&s.px, s.w, s.h).unwrap());
                } else if !own_mesh && let Some(r) = refdir.as_ref().and_then(|d| read_png(&d.join(format!("{agent}_ad.png")))) {
                    let gap = qa::silhouette_gap(s, &r);
                    if gap > 0.35 {
                        flags.push(qa::Flag { pose: p.to_string(), check: "look", value: gap, note: "the silhouette differs from the game's own agent though the mod draws no mesh of its own".into() });
                    }
                }
            }
        }
    }
    let (fc, fb) = match &idle_best {
        Some((c, b)) => (Some(c), *b),
        None => (None, 0.0),
    };
    if let Some(s) = qa::face_shot(cine, &mut rig, fc, fb, 360, 360) {
        save(&s, format!("{mname}_qa_face.png"));
        if make_ref && let Some(d) = &refdir {
            let _ = std::fs::create_dir_all(d);
            let _ = std::fs::write(d.join(format!("{agent}_face.png")), encode_png(&s.px, s.w, s.h).unwrap());
        } else if !agent.is_empty() {
            // (a model of no agent, a lone weapon, has no face to check)
            let r = refdir.as_ref().and_then(|d| read_png(&d.join(format!("{agent}_face.png"))));
            flags.extend(qa::face_check(&s, r.as_ref()));
        }
    }
    flags
}

fn log_path() -> PathBuf {
    huss_zzz::replay::table::replay_dir().join("replay.log")
}

fn log_len() -> u64 {
    std::fs::metadata(log_path()).map(|m| m.len()).unwrap_or(0)
}

/// The replay log written since `from`.
fn log_since(from: u64) -> String {
    let b = std::fs::read(log_path()).unwrap_or_default();
    String::from_utf8_lossy(b.get(from as usize..).unwrap_or(&[])).into_owned()
}

fn safe(s: &str, n: usize) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).take(n).collect()
}

struct Shot {
    px: Vec<u8>,
}

fn render(cine: &RefCell<Cine>, l: &huss_zzz::mesh::Loaded, w: u32, h: u32) -> Option<Shot> {
    render_with(cine, l, w, h, None, None)
}

/// `pose`: the clip of that name (else the idle the app opens on). `only`: that part alone (the others hidden),
/// framed as the whole model.
fn render_with(cine: &RefCell<Cine>, l: &huss_zzz::mesh::Loaded, w: u32, h: u32, pose: Option<&str>, only: Option<usize>) -> Option<Shot> {
    let model = &l.model;
    cine.borrow_mut().set_model(model);
    let named: Vec<(&str, &huss_core::anim::Clip)> = l.clips.iter().map(|c| (c.name.as_str(), c)).collect();
    let mut rig = huss_engine::pose::Rig::new(model);
    let pick = match pose {
        Some(p) => l.clips.iter().position(|c| c.name.eq_ignore_ascii_case(p)),
        None => huss_engine::pose::find_idle(&named),
    };
    if let Some(ci) = pick.filter(|_| std::env::var("CENSUS_REST").is_err()) {
        let clip = std::sync::Arc::new(l.clips[ci].clone());
        let best = huss_engine::pose::best_time(&mut rig, &clip, true);
        rig.pose_from(Some(&clip), best.time, None);
    }
    {
        let mut c = cine.borrow_mut();
        for (i, p) in model.parts.iter().enumerate() {
            c.set_part_visible(i, p.visible && only.is_none_or(|o| o == i));
        }
        c.set_skin_matrices(rig.skin_matrices());
        c.set_morphed(rig.morphed());
        let lm = rig.framing_landmarks();
        if std::env::var("CENSUS_FRAMING").is_ok() {
            for (i, p) in model.parts.iter().enumerate().filter(|(_, p)| p.visible) {
                let s = p.start_index as usize;
                let (mut lo, mut hi) = (glam::DVec3::INFINITY, glam::DVec3::NEG_INFINITY);
                for &v in model.indices.get(s..s + p.index_count as usize).unwrap_or(&[]) {
                    let q = rig.skinned_position(v as usize);
                    lo = lo.min(q);
                    hi = hi.max(q);
                }
                eprintln!("  part {i} {} x {:.0}..{:.0} y {:.0}..{:.0} z {:.0}..{:.0}", p.name, lo.x, hi.x, lo.y, hi.y, lo.z, hi.z);
                if std::env::var("CENSUS_BONES").is_ok() {
                    let mut c: HashMap<usize, usize> = HashMap::new();
                    for &v in model.indices.get(s..s + p.index_count as usize).unwrap_or(&[]) {
                        let (j, w) = (model.joints[v as usize], model.weights[v as usize]);
                        let k = (0..4).max_by(|&a, &b| w[a].total_cmp(&w[b])).unwrap_or(0);
                        *c.entry(j[k] as usize).or_default() += 1;
                    }
                    let mut c: Vec<_> = c.into_iter().collect();
                    c.sort_by(|a, b| b.1.cmp(&a.1));
                    for (bn, cnt) in c.into_iter().take(3) {
                        let mut chain = Vec::new();
                        let mut q = Some(bn);
                        while let Some(x) = q { chain.push(rig.bones[x].name.clone()); q = rig.bones[x].parent; }
                        eprintln!("      {cnt} {}", chain.join(" < "));
                    }
                }
            }
            eprintln!("framing {:?} feet {:.1} top {:.1} reach {:?} center {:?} front {:?} spread {:?}", pose, lm.feet, lm.top, lm.reach, lm.center, lm.front.map(f64::to_degrees), lm.spread.map(|v| v.round()));
        }
        c.focus_point = Some(lm.head.as_vec3());
        c.set_landmarks(Some(lm.into()));
        let mut s = settings::defaults();
        settings::apply_look(&mut s, "Cinematic");
        if std::env::var("CENSUS_SHAPE").is_ok() {
            // frame for the picture's own shape, not the app's default export shape (1920 x 1080), whose sides the
            // portrait picture cuts off
            s["export"]["size"] = serde_json::json!(format!("{w}x{h}"));
        }
        c.set_settings(Settings::from_value(&s));
        c.frame_shot("Full body", true);
    }
    block_on(jobs::auto_exposure(cine));
    block_on(jobs::render_still(cine, w, h, 4, |_| {})).ok().map(|px| Shot { px })
}

/// Pixels that differ clearly between two pictures of one size.
fn changed(a: &Shot, b: &Shot) -> usize {
    a.px.chunks(4).zip(b.px.chunks(4)).filter(|(x, y)| x.iter().zip(y.iter()).any(|(p, q)| (*p as i32 - *q as i32).abs() > 24)).count()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = PathBuf::from(&args[0]);
    let with_ini = args.iter().any(|a| a == "--ini");
    let toggles = !args.iter().any(|a| a == "--no-toggles");
    let mods: Vec<PathBuf> = args[1..].iter().filter(|a| !a.starts_with("--")).map(PathBuf::from).collect();
    std::fs::create_dir_all(&out).unwrap();
    let num = |k: &str, d: u32| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let (w, h) = (num("CENSUS_W", 360), num("CENSUS_H", 540));

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::PRIMARY, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() })).expect("adapter");
    let features = adapter.features() & Caps::wanted();
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: None, required_features: features, required_limits: adapter.limits(), ..Default::default() })).expect("device");
    let caps = Caps::from(device.features());
    let cine = RefCell::new(Cine::new(device, queue, caps));
    let mut all = std::fs::OpenOptions::new().create(true).append(true).open(out.join("census.tsv")).unwrap();
    let do_qa = std::env::var_os("CENSUS_QA").is_some();
    let mut qa_all = std::fs::OpenOptions::new().create(true).append(true).open(out.join("qa.tsv")).unwrap();

    for m in &mods {
        let tag = m.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let dir = out.join(safe(&tag, 40));
        let _ = std::fs::create_dir_all(&dir);
        let mut tsv = std::fs::File::create(dir.join("census.tsv")).unwrap();
        let mut line = |s: String| {
            println!("{s}");
            let _ = writeln!(tsv, "{s}");
            let _ = writeln!(all, "{tag}\t{s}");
        };
        let t = Instant::now();
        let prep = match huss_zzz::prepare(m) {
            Ok(p) => p,
            Err(e) => {
                line(format!("-\t-\tPREPARE\t0\t{}\t-\t{e}", t.elapsed().as_millis()));
                continue;
            }
        };
        let mut tog_txt = String::new();
        let mut parts_txt = String::new();
        for (i, e) in prep.models.iter().enumerate() {
            let mname = format!("{i}{}", safe(&e.label, 20));
            if with_ini {
                // SAFETY: single-threaded between loads
                unsafe { std::env::set_var("HUSS_ZZZ_REPLAY", "0") };
                let t = Instant::now();
                match prep.load_look(i, None, &HashMap::new()) {
                    Ok(l) => {
                        let ms = t.elapsed().as_millis();
                        if let Some(s) = render(&cine, &l, w, h) {
                            std::fs::write(dir.join(format!("{mname}_ini.png")), encode_png(&s.px, w, h).unwrap()).unwrap();
                        }
                        line(format!("{}\tdefault\tini\t{}\t{ms}\t-\t{}", e.label, l.model.parts.len(), l.warnings.join(" | ")));
                    }
                    Err(err) => line(format!("{}\tdefault\tini-FAIL\t0\t{}\t-\t{err}", e.label, t.elapsed().as_millis())),
                }
                unsafe { std::env::remove_var("HUSS_ZZZ_REPLAY") };
            }
            let from = log_len();
            let t = Instant::now();
            let base = match prep.load_look(i, None, &HashMap::new()) {
                Ok(l) => {
                    let ms = t.elapsed().as_millis();
                    let log = log_since(from);
                    let path = if log.contains("ini reader used") { "INI-FALLBACK" } else { "replay" };
                    let why = log.lines().find(|l| l.contains("ini reader used")).map(|l| l.splitn(2, ' ').nth(1).unwrap_or("").to_string()).unwrap_or_default();
                    let shot = render(&cine, &l, w, h);
                    if let Some(s) = &shot {
                        std::fs::write(dir.join(format!("{mname}_rep.png")), encode_png(&s.px, w, h).unwrap()).unwrap();
                    }
                    // CENSUS_PARTS=1: each part alone too (`<model>_p<part>.png`), to tell which part is which
                    if std::env::var_os("CENSUS_PARTS").is_some() {
                        for pi in 0..l.model.parts.len() {
                            if let Some(s) = render_with(&cine, &l, w, h, None, Some(pi)) {
                                std::fs::write(dir.join(format!("{mname}_p{pi:02}.png")), encode_png(&s.px, w, h).unwrap()).unwrap();
                            }
                        }
                    }
                    for p in std::env::var("CENSUS_POSES").unwrap_or_default().split('|').filter(|p| !p.is_empty()) {
                        if !l.clips.iter().any(|c| c.name.eq_ignore_ascii_case(p)) {
                            continue;
                        }
                        if let Some(s) = render_with(&cine, &l, w, h, Some(p), None) {
                            std::fs::write(dir.join(format!("{mname}_pose_{}.png", safe(p, 20))), encode_png(&s.px, w, h).unwrap()).unwrap();
                        }
                    }
                    if do_qa {
                        let flags = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_qa(&cine, &l, &dir, &mname, draws_own_mesh(m), w, h))).unwrap_or_else(|_| vec![qa::Flag { pose: "-".into(), check: "panic", value: 0.0, note: String::new() }]);
                        let mut q = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("qa.tsv")).unwrap();
                        let agent = l.agent.clone().unwrap_or_default();
                        let rows: Vec<String> = if flags.is_empty() { vec![format!("{}\t{agent}\t-\tclean\t0\t", e.label)] } else { flags.iter().map(|f| format!("{}\t{agent}\t{}\t{}\t{:.3}\t{}", e.label, f.pose, f.check, f.value, f.note)).collect() };
                        for r in rows {
                            let _ = writeln!(q, "{r}");
                            let _ = writeln!(qa_all, "{tag}\t{r}");
                        }
                    }
                    parts_txt += &format!("== {} (agent {:?})\n", e.label, l.agent);
                    for p in &l.model.parts {
                        parts_txt += &format!("  {:40} {:7} idx{}{}\n", p.name, p.index_count, if p.visible { "" } else { " (hidden)" }, if p.texture.is_none() { " (notex)" } else { "" });
                    }
                    let vis = l.model.parts.iter().filter(|p| p.visible).count();
                    line(format!("{}\tdefault\t{path}\t{vis}/{}\t{ms}\t-\t{} {why}", e.label, l.model.parts.len(), l.warnings.join(" | ")));
                    shot
                }
                Err(err) => {
                    line(format!("{}\tdefault\tFAIL\t0\t{}\t-\t{err}", e.label, t.elapsed().as_millis()));
                    None
                }
            };
            let looks = prep.looks(i);
            tog_txt += &format!("== {}\n", e.label);
            for (k, tg) in looks.iter().enumerate() {
                tog_txt += &format!("  t{k} {:30} var={} start={} values={:?} names={:?}\n", tg.label, tg.var, tg.start, tg.values, tg.names);
            }
            if !toggles {
                continue;
            }
            for (k, tg) in looks.iter().enumerate() {
                for (vi, &v) in tg.values.iter().enumerate() {
                    if (v - tg.start).abs() < 1e-9 {
                        continue;
                    }
                    let look: HashMap<String, f64> = [(tg.var.clone(), v)].into();
                    let from = log_len();
                    let t = Instant::now();
                    let vname = tg.names.get(vi).cloned().unwrap_or_default();
                    match prep.load_look(i, None, &look) {
                        Ok(l) => {
                            let ms = t.elapsed().as_millis();
                            let log = log_since(from);
                            let path = if log.contains("ini reader used") { "INI-FALLBACK" } else { "replay" };
                            let missed = log.lines().find(|l| l.contains("could not reach")).map(|s| s.to_string()).unwrap_or_default();
                            let shot = render(&cine, &l, w, h);
                            let diff = match (&shot, &base) {
                                (Some(a), Some(b)) => changed(a, b).to_string(),
                                _ => "-".into(),
                            };
                            if let Some(s) = &shot {
                                std::fs::write(dir.join(format!("{mname}_t{k}_{v}.png")), encode_png(&s.px, w, h).unwrap()).unwrap();
                            }
                            let vis = l.model.parts.iter().filter(|p| p.visible).count();
                            line(format!("{}\tt{k} {}={} ({vname})\t{path}\t{vis}/{}\t{ms}\t{diff}\t{missed}", e.label, tg.label, v, l.model.parts.len()));
                        }
                        Err(err) => line(format!("{}\tt{k} {}={} ({vname})\tFAIL\t0\t{}\t-\t{err}", e.label, tg.label, v, t.elapsed().as_millis())),
                    }
                }
            }
        }
        let _ = std::fs::write(dir.join("toggles.txt"), tog_txt);
        let _ = std::fs::write(dir.join("parts.txt"), parts_txt);
        println!("{tag}: done in {} s", t.elapsed().as_secs());
    }
    huss_zzz::replay::helper::stop();
}
