//! Automatic quality checks for the census (CENSUS_QA=1): what a person used to look for in the pictures, measured.
//!
//! Every check writes flags (`qa.tsv`: model, pose, check, value, note); a mod is clean when it has none.
//! - `untextured`: a visible part with no colour map (drawn white): a lost or missing texture.
//! - `doubled`: two visible parts lying on each other over most of one of them (a surface drawn twice: z-fighting).
//! - `nonfinite` / `huge`: a posed vertex that is NaN or infinite, or more than 10 body heights away.
//! - `stray`: a part whose posed vertices lie well outside the box of the body's own bones (a part flung away).
//! - `jump`: a part whose distance to its own bones changes a lot across one clip (posed through the wrong bind).
//! - `blank`: the app's view of a pose (the camera of the opening frame, the subject from the pose, as the app sets
//!   them) shows (almost) nothing.
//! - `small`: framed "Full body" on the pose, the character fills too little of the frame (framing thrown by outliers).
//! - `face`: the eye band of a front close-up has far less contrast than the game's own face for that agent
//!   (no irises), or the face colour is far off it.
//! - `look`: the Agent details picture differs hugely from the game's own one where the mod draws only the game's
//!   meshes (a texture- or face-only mod).
//!
//! Each pose is sampled at 8 times across the clip plus the frame the app opens it on.

use glam::{DVec3, Vec3};
use huss_core::anim::Clip;
use huss_core::model::{Model, Role};
use huss_engine::cine::Cine;
use huss_engine::look::Subject;
use huss_engine::pose::{self, Rig};
use huss_engine::{jobs, readback::block_on};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

pub struct Flag {
    pub pose: String,
    pub check: &'static str,
    pub value: f64,
    pub note: String,
}

fn flag(pose: &str, check: &'static str, value: f64, note: String) -> Flag {
    Flag { pose: pose.to_string(), check, value, note }
}

/// Each visible part's own vertices (each once), at most `max` per part, evenly spread.
fn part_vertices(m: &Model, max: usize) -> Vec<(usize, Vec<u32>)> {
    let mut out = Vec::new();
    for (pi, p) in m.parts.iter().enumerate() {
        if !p.visible || p.is_effect {
            continue;
        }
        let s = (p.start_index as usize).min(m.indices.len());
        let e = (s + p.index_count as usize).min(m.indices.len());
        let mut v: Vec<u32> = m.indices[s..e].to_vec();
        v.sort_unstable();
        v.dedup();
        v.retain(|&i| (i as usize) < m.positions.len());
        if v.is_empty() {
            continue;
        }
        let step = v.len().div_ceil(max).max(1);
        out.push((pi, v.into_iter().step_by(step).collect()));
    }
    out
}

fn decal(r: Role) -> bool {
    !matches!(r, Role::Normal | Role::EyeWhite)
}

/// Checks on the loaded model itself (no pose).
pub fn structural(m: &Model, height: f64) -> Vec<Flag> {
    let mut out = Vec::new();
    for p in m.parts.iter().filter(|p| p.visible && !p.is_effect) {
        if p.texture.is_none() && !p.vertex_color && p.role != Role::EyeLayer && p.index_count >= 30 {
            out.push(flag("-", "untextured", p.index_count as f64, p.name.clone()));
        }
    }
    // doubled surfaces: a part whose vertices mostly lie on another part's (within 0.2% of the height), when the two
    // are not one mesh (submeshes of one buffer share vertices) and neither is an overlay (eye layers, brows)
    let parts = part_vertices(m, 1500);
    let eps = (height * 0.002).max(1e-4);
    let cell = |p: [f32; 3]| -> (i64, i64, i64) { ((p[0] as f64 / eps).floor() as i64, (p[1] as f64 / eps).floor() as i64, (p[2] as f64 / eps).floor() as i64) };
    let mut grid: HashMap<(i64, i64, i64), Vec<(usize, u32)>> = HashMap::new();
    let all = part_vertices(m, usize::MAX);
    let sets: Vec<std::collections::HashSet<u32>> = all.iter().map(|(_, v)| v.iter().copied().collect()).collect();
    for (k, (pi, vs)) in all.iter().enumerate() {
        if decal(m.parts[*pi].role) {
            continue;
        }
        for &v in vs {
            grid.entry(cell(m.positions[v as usize])).or_default().push((k, v));
        }
    }
    for (k, (pi, vs)) in parts.iter().enumerate() {
        if decal(m.parts[*pi].role) || vs.len() < 100 {
            continue;
        }
        let mut hits: HashMap<usize, usize> = HashMap::new();
        for &v in vs {
            let p = m.positions[v as usize];
            let c = cell(p);
            let mut seen: Vec<usize> = Vec::new();
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        for &(o, ov) in grid.get(&(c.0 + dx, c.1 + dy, c.2 + dz)).map_or(&[][..], |l| &l[..]) {
                            if o == k || seen.contains(&o) {
                                continue;
                            }
                            let q = m.positions[ov as usize];
                            let d2 = (0..3).map(|i| ((p[i] - q[i]) as f64).powi(2)).sum::<f64>();
                            if d2 <= eps * eps {
                                seen.push(o);
                            }
                        }
                    }
                }
            }
            for o in seen {
                *hits.entry(o).or_default() += 1;
            }
        }
        for (&o, &n) in &hits {
            let share = n as f64 / vs.len() as f64;
            // (parts of one mesh share vertices: not two surfaces)
            // (submeshes of one vertex buffer are one model's own layers: eyes over the face)
            let one_buffer = m.parts[*pi].start_vertex == m.parts[all[o].0].start_vertex;
            // (one surface drawn twice with one colour map looks the same as once: the game itself does it)
            let same_look = m.parts[*pi].texture.is_some() && m.parts[*pi].texture == m.parts[all[o].0].texture;
            if share >= 0.6 && sets[k].is_disjoint(&sets[o]) && !one_buffer && !same_look {
                out.push(flag("-", "doubled", share, format!("{} on {}", m.parts[*pi].name, m.parts[all[o].0].name)));
            }
        }
    }
    out
}

fn main_bone(m: &Model, v: usize) -> Option<usize> {
    let (j, w) = (m.joints.get(v)?, m.weights.get(v)?);
    let k = (0..4).max_by(|&a, &b| w[a].total_cmp(&w[b]))?;
    (w[k] > 0.0).then_some(j[k] as usize)
}

fn pct(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() - 1) as f64 * q).round() as usize]
}

/// The times a pose is checked at: 8 across the clip and the frame the app opens it on.
pub fn sample_times(clip: &Clip, best: f32) -> Vec<f32> {
    let d = clip.duration.max(0.0);
    let mut t: Vec<f32> = (0..8).map(|k| d * (k as f32 + 0.5) / 8.0).collect();
    t.push(best.clamp(0.0, d));
    t
}

/// Posed-geometry checks of one clip, sampled across it.
pub fn pose_checks(rig: &mut Rig, m: &Model, clip: &Arc<Clip>, pose_name: &str, best: f32) -> Vec<Flag> {
    let parts = part_vertices(m, 600);
    let h = rig.height.max(1e-3);
    let mut out = Vec::new();
    let (mut nonfinite, mut huge) = (0usize, 0usize);
    let mut huge_part = String::new();
    // per part: the median distance to its own main bones per sample, and its worst stray share and distance
    let mut dist: Vec<Vec<f64>> = vec![Vec::new(); parts.len()];
    let mut stray: Vec<(f64, f64, f32)> = vec![(0.0, 0.0, 0.0); parts.len()];
    for t in sample_times(clip, best) {
        rig.clip = Some(clip.clone());
        rig.time = t;
        rig.apply_pose();
        // the body's own box: the posed vertices of the core parts (the largest, together most of the model), their
        // outermost 1% trimmed
        let mut order: Vec<usize> = (0..parts.len()).collect();
        order.sort_by_key(|&k| std::cmp::Reverse(m.parts[parts[k].0].index_count));
        let total: u64 = parts.iter().map(|(pi, _)| m.parts[*pi].index_count as u64).sum();
        let (mut acc, mut core) = (0u64, Vec::new());
        for k in order {
            if acc * 10 >= total * 6 {
                break;
            }
            acc += m.parts[parts[k].0].index_count as u64;
            core.push(k);
        }
        let (mut bx, mut by, mut bz) = (Vec::new(), Vec::new(), Vec::new());
        for &k in &core {
            for &v in parts[k].1.iter().step_by(2) {
                let p = rig.skinned_position(v as usize);
                if p.is_finite() {
                    bx.push(p.x);
                    by.push(p.y);
                    bz.push(p.z);
                }
            }
        }
        let lo = DVec3::new(pct(&mut bx, 0.01), pct(&mut by, 0.01), pct(&mut bz, 0.01));
        let hi = DVec3::new(pct(&mut bx, 0.99), pct(&mut by, 0.99), pct(&mut bz, 0.99));
        let center = (lo + hi) * 0.5;
        let margin = 0.45 * h;
        for (k, (pi, vs)) in parts.iter().enumerate() {
            let mut d = Vec::with_capacity(vs.len());
            let (mut out_n, mut out_d) = (0usize, 0.0f64);
            for &v in vs {
                let p = rig.skinned_position(v as usize);
                if !p.is_finite() {
                    nonfinite += 1;
                    continue;
                }
                if center.is_finite() && (p - center).length() > 10.0 * h {
                    huge += 1;
                    huge_part = m.parts[*pi].name.clone();
                }
                if let Some(b) = main_bone(m, v as usize).filter(|&b| b < rig.bones.len()) {
                    let q = rig.world_position(b);
                    if q.is_finite() {
                        d.push((p - q).length());
                    }
                }
                if lo.is_finite() && hi.is_finite() {
                    let o = (lo - p).max(p - hi).max(DVec3::ZERO).length();
                    if o > margin {
                        out_n += 1;
                        out_d = out_d.max(o);
                    }
                }
            }
            if !d.is_empty() {
                dist[k].push(pct(&mut d, 0.5));
            }
            if std::env::var_os("CENSUS_QA_DEBUG").is_some() && t == best {
                let c = vs.iter().map(|&v| rig.skinned_position(v as usize)).fold(DVec3::ZERO, |a, p| a + p) / vs.len() as f64;
                eprintln!("QAPOS {pose_name} {} at {:.0},{:.0},{:.0} box {:.0},{:.0},{:.0}..{:.0},{:.0},{:.0}", m.parts[*pi].name, c.x, c.y, c.z, lo.x, lo.y, lo.z, hi.x, hi.y, hi.z);
            }
            let share = out_n as f64 / vs.len() as f64;
            if share > stray[k].0 {
                stray[k] = (share, out_d, t);
            }
        }
    }
    if nonfinite > 0 {
        out.push(flag(pose_name, "nonfinite", nonfinite as f64, String::new()));
    }
    if huge > 0 {
        out.push(flag(pose_name, "huge", huge as f64, huge_part));
    }
    for (k, (pi, vs)) in parts.iter().enumerate() {
        let name = &m.parts[*pi].name;
        if std::env::var_os("CENSUS_QA_DEBUG").is_some() {
            eprintln!("QADBG {pose_name} {name}: stray {:.2} at {:.2}h t={:.2}; bone dist {:?}", stray[k].0, stray[k].1 / h, stray[k].2, dist[k].iter().map(|d| (d / h * 100.0).round() / 100.0).collect::<Vec<_>>());
        }
        if vs.len() >= 20 && stray[k].0 > 0.25 {
            out.push(flag(pose_name, "stray", stray[k].1 / h, format!("{name} ({:.0}% at {:.2}s)", stray[k].0 * 100.0, stray[k].2)));
        }
        let d = &dist[k];
        if d.len() >= 2 {
            let (mn, mx) = d.iter().fold((f64::MAX, f64::MIN), |a, &x| (a.0.min(x), a.1.max(x)));
            if (mx - mn) / h > 0.12 {
                out.push(flag(pose_name, "jump", (mx - mn) / h, name.clone()));
            }
        }
    }
    out
}

/// Sets the renderer up for the rig's current pose as the app does after every pose change (web_pose.rs `push`):
/// skin, the subject from the pose's bone box, the head as focus, the landmarks.
pub fn push(c: &mut Cine, rig: &mut Rig) {
    c.set_skin_matrices(rig.skin_matrices());
    c.set_morphed(rig.morphed());
    let (lo, hi) = rig.pose_bounds();
    c.set_subject(Subject { center: ((lo + hi) * 0.5).as_vec3(), anchor: Vec3::ZERO, radius: rig.radius as f32, height: rig.height as f32, ground_y: 0.0 });
    c.focus_point = rig.head_bone.map(|h| rig.world_position(h).as_vec3());
    if !rig.bones.is_empty() {
        c.set_landmarks(Some(rig.landmarks().into()));
    }
}

pub struct Shot {
    pub px: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

impl Shot {
    /// Share of the frame the character covers, and its box (x0, y0, x1, y1) in pixels.
    pub fn coverage(&self) -> (f64, Option<(u32, u32, u32, u32)>) {
        let (mut n, mut b) = (0usize, None::<(u32, u32, u32, u32)>);
        for y in 0..self.h {
            for x in 0..self.w {
                if self.px[((y * self.w + x) * 4 + 3) as usize] > 8 {
                    n += 1;
                    b = Some(match b {
                        None => (x, y, x, y),
                        Some(o) => (o.0.min(x), o.1.min(y), o.2.max(x), o.3.max(y)),
                    });
                }
            }
        }
        (n as f64 / (self.w * self.h) as f64, b)
    }
}

pub fn still(cine: &RefCell<Cine>, w: u32, h: u32) -> Option<Shot> {
    block_on(jobs::auto_exposure(cine));
    block_on(jobs::render_still(cine, w, h, 4, |_| {})).ok().map(|px| Shot { px, w, h })
}

/// The view checks of one pose at the app's frame: `blank` (the app's camera, kept from the opening frame) and
/// `small` (framed "Full body" on the pose). Returns the flags and the full-body shot.
#[allow(clippy::too_many_arguments)]
pub fn view_checks(cine: &RefCell<Cine>, rig: &mut Rig, clips: &[Clip], opening: Option<(usize, f32)>, clip: &Arc<Clip>, best: f32, opening_cam: (Vec3, Vec3), pose_name: &str, w: u32, h: u32) -> (Vec<Flag>, Option<Shot>, Option<Shot>) {
    let mut out = Vec::new();
    // the app: the camera as framed on the opening frame (with that frame's pose measured), then the pose chosen
    {
        let mut c = cine.borrow_mut();
        rig.clip = opening.map(|(i, _)| Arc::new(clips[i].clone()));
        rig.time = opening.map_or(0.0, |o| o.1);
        rig.apply_pose();
        push(&mut c, rig);
        c.set_camera(opening_cam.0, opening_cam.1);
        rig.clip = Some(clip.clone());
        rig.time = best;
        rig.apply_pose();
        push(&mut c, rig);
    }
    let app = still(cine, w, h);
    if let Some(s) = &app {
        let (cov, _) = s.coverage();
        if cov < 0.002 {
            out.push(flag(pose_name, "blank", cov, "the app's view of this pose shows almost nothing".into()));
        }
    }
    cine.borrow_mut().frame_shot("Full body", true);
    let full = still(cine, w, h);
    if let Some(s) = &full {
        let (cov, b) = s.coverage();
        let tall = b.map_or(0.0, |b| (b.3 - b.1 + 1) as f64 / s.h as f64);
        if cov < 0.002 {
            out.push(flag(pose_name, "blank", cov, "full body view shows almost nothing".into()));
        } else if tall < 0.5 {
            out.push(flag(pose_name, "small", tall, format!("the character fills {:.0}% of the frame's height", tall * 100.0)));
        }
    }
    (out, app, full)
}

/// A front close-up of the face, for the face check.
pub fn face_shot(cine: &RefCell<Cine>, rig: &mut Rig, clip: Option<&Arc<Clip>>, best: f32, w: u32, h: u32) -> Option<Shot> {
    rig.clip = clip.cloned();
    rig.time = best;
    rig.apply_pose();
    {
        let mut c = cine.borrow_mut();
        push(&mut c, rig);
        c.frame_shot("Close-up", true);
        c.set_angle(0.0, 0.0);
    }
    still(cine, w, h)
}

/// The eye band of a close-up (eyes sit about 30-50% down a close-up, the middle half across): luminance spread
/// (p90 - p10) and the mean colour of the band.
pub fn eye_band(s: &Shot) -> Option<(f64, [f64; 3])> {
    let (y0, y1) = ((s.h as f64 * 0.28) as u32, (s.h as f64 * 0.52) as u32);
    let (x0, x1) = ((s.w as f64 * 0.25) as u32, (s.w as f64 * 0.75) as u32);
    let mut lum = Vec::new();
    let mut sum = [0.0f64; 3];
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * s.w + x) * 4) as usize;
            if s.px[i + 3] < 200 {
                continue;
            }
            let (r, g, b) = (s.px[i] as f64, s.px[i + 1] as f64, s.px[i + 2] as f64);
            lum.push(0.299 * r + 0.587 * g + 0.114 * b);
            sum[0] += r;
            sum[1] += g;
            sum[2] += b;
        }
    }
    if lum.len() < 50 {
        return None;
    }
    let n = lum.len() as f64;
    let spread = pct(&mut lum.clone(), 0.9) - pct(&mut lum, 0.1);
    Some((spread, sum.map(|x| x / n)))
}

/// Share of the face box (the middle of a close-up) drawn near white: a face with no colour map comes out white.
pub fn white_share(s: &Shot) -> f64 {
    let (mut on, mut white) = (0usize, 0usize);
    for y in (s.h as f64 * 0.25) as u32..(s.h as f64 * 0.7) as u32 {
        for x in (s.w as f64 * 0.3) as u32..(s.w as f64 * 0.7) as u32 {
            let i = ((y * s.w + x) * 4) as usize;
            if s.px[i + 3] < 200 {
                continue;
            }
            on += 1;
            if s.px[i].min(s.px[i + 1]).min(s.px[i + 2]) > 235 {
                white += 1;
            }
        }
    }
    white as f64 / on.max(1) as f64
}

/// `face`: the eye band against the game's own face for the agent (`reference`), else against a floor.
pub fn face_check(s: &Shot, reference: Option<&Shot>) -> Vec<Flag> {
    let mut out = Vec::new();
    let Some((spread, col)) = eye_band(s) else {
        out.push(flag("Idle", "face", 0.0, "no face in the close-up".into()));
        return out;
    };
    let ws = white_share(s);
    if std::env::var_os("CENSUS_QA_DEBUG").is_some() {
        eprintln!("QAFACE white {ws:.3} ref {:?} band {:?} ref {:?}", reference.map(white_share), eye_band(s), reference.and_then(eye_band));
    }
    let rw = reference.map_or(0.05, white_share);
    if ws > rw + 0.15 {
        out.push(flag("Idle", "face", ws, format!("{:.0}% of the face is drawn white (the game's: {:.0}%)", ws * 100.0, rw * 100.0)));
    }
    match reference.and_then(eye_band) {
        Some((rs, rc)) => {
            if spread < 0.5 * rs {
                out.push(flag("Idle", "face", spread / rs.max(1.0), format!("eye band contrast {spread:.0} against the game's {rs:.0}")));
            }
            let d = ((col[0] - rc[0]).powi(2) + (col[1] - rc[1]).powi(2) + (col[2] - rc[2]).powi(2)).sqrt();
            if d > 90.0 {
                out.push(flag("Idle", "face", d, format!("face colour {:.0},{:.0},{:.0} against the game's {:.0},{:.0},{:.0}", col[0], col[1], col[2], rc[0], rc[1], rc[2])));
            }
        }
        None => {
            if spread < 35.0 {
                out.push(flag("Idle", "face", spread, format!("eye band contrast {spread:.0} (no game face to compare)")));
            }
        }
    }
    out
}

/// `look`: share of the frame where the mod's and the game's Agent details pictures disagree on the silhouette,
/// over their union.
pub fn silhouette_gap(a: &Shot, b: &Shot) -> f64 {
    if a.w != b.w || a.h != b.h {
        return 1.0;
    }
    let (mut uni, mut xor) = (0usize, 0usize);
    for i in 0..(a.w * a.h) as usize {
        let (x, y) = (a.px[i * 4 + 3] > 8, b.px[i * 4 + 3] > 8);
        if x || y {
            uni += 1;
        }
        if x != y {
            xor += 1;
        }
    }
    xor as f64 / uni.max(1) as f64
}

/// The camera (eye, target) the app frames on opening: "Thumbnail" on its calmest idle frame.
pub fn opening_camera(cine: &RefCell<Cine>, rig: &mut Rig, clips: &[Clip]) -> (Vec3, Vec3, Option<(usize, f32)>) {
    let names: Vec<&str> = clips.iter().map(|c| c.name.as_str()).collect();
    let list = pose::analysis::opening_idles(&names, false);
    let mut best: Option<(usize, pose::BestFrame)> = None;
    for i in list {
        let a = Arc::new(clips[i].clone());
        let b = pose::best_time(rig, &a, true);
        if best.is_none_or(|(_, f)| b.strain < f.strain) {
            best = Some((i, b));
        }
    }
    match best {
        Some((i, b)) => {
            rig.clip = Some(Arc::new(clips[i].clone()));
            rig.time = b.time;
        }
        None => rig.clip = None,
    }
    rig.apply_pose();
    let mut c = cine.borrow_mut();
    push(&mut c, rig);
    c.frame_shot("Thumbnail", true);
    let eye = c.orbit.eye();
    (eye, c.orbit.target, best.map(|(i, b)| (i, b.time)))
}
