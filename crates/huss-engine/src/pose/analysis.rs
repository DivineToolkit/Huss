//! Pose analysis used by the Poses panel (app.js bestTime, rankPoses, poseGroup, animationsShowing).

use std::sync::Arc;

use huss_core::anim::Clip;
use regex_lite::Regex;

use super::rig::Rig;

fn re(p: &str) -> Regex {
    Regex::new(&format!("(?i){p}")).expect("analysis regex")
}

/// One measured frame of an animation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BestFrame {
    pub time: f32,
    pub reach: f64,
    pub strain: f64,
}

/// The frame of an animation where the body is stretched out most while the skin is strained least;
/// with calm_only, simply the least strained frame. Leaves `rig.clip`/`rig.time` set to it like 1.2.7
/// (the rig is posed at the last sampled frame; call apply_pose after setting the time you want).
pub fn best_time(rig: &mut Rig, clip: &Arc<Clip>, calm_only: bool) -> BestFrame {
    rig.clip = Some(clip.clone());
    let d = clip.duration as f64;
    if d < 0.1 {
        rig.time = 0.0;
        rig.apply_pose();
        return BestFrame { time: 0.0, reach: 0.0, strain: rig.pose_stress() };
    }
    let mut frames = Vec::with_capacity(21);
    for i in 0..=20 {
        rig.time = (d * (0.08 + (0.84 * i as f64) / 20.0)) as f32;
        rig.apply_pose();
        let (lo, hi) = rig.pose_bounds();
        let s = hi - lo;
        frames.push(BestFrame { time: rig.time, reach: s.x + s.y * 0.6 + s.z * 0.5, strain: rig.pose_stress() });
    }
    let r_min = frames.iter().map(|f| f.reach).fold(f64::INFINITY, f64::min);
    let r_max = frames.iter().map(|f| f.reach).fold(f64::NEG_INFINITY, f64::max);
    let s_min = frames.iter().map(|f| f.strain).fold(f64::INFINITY, f64::min);
    let s_max = frames.iter().map(|f| f.strain).fold(f64::NEG_INFINITY, f64::max);
    let mut best = frames[0];
    let mut best_score = f64::NEG_INFINITY;
    for f in &frames {
        let score = if calm_only {
            -f.strain
        } else {
            (f.reach - r_min) / (r_max - r_min + 1e-6) - 1.2 * (f.strain - s_min) / (s_max + 1e-6)
        };
        if score > best_score {
            best_score = score;
            best = *f;
        }
    }
    best
}

/// Ranks the measured poses (strain per animation, None = not measured yet), lowest strain first.
/// Returns per animation (rank, top): the "Best" set is the cleanest 30% (at least 9).
pub fn rank_poses(strains: &[Option<f64>]) -> Vec<Option<(usize, bool)>> {
    let mut measured: Vec<(usize, f64)> = strains.iter().enumerate().filter_map(|(i, s)| s.map(|s| (i, s))).collect();
    measured.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    let keep = measured.len().min(9.max((measured.len() as f64 * 0.3 + 0.5).floor() as usize));
    let mut out = vec![None; strains.len()];
    for (rank, &(i, _)) in measured.iter().enumerate() {
        out[i] = Some((rank, rank < keep));
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PoseGroup {
    Move,
    Idle,
    Emote,
    Attack,
    Spell,
    Other,
}

/// Which group an animation name falls in (app.js poseGroup).
pub fn pose_group(name: &str) -> PoseGroup {
    let n = name.to_lowercase();
    let t = |p: &str| Regex::new(p).expect("group regex").is_match(&n);
    if t("^(run|walk)") {
        PoseGroup::Move
    } else if n.contains("idle") {
        PoseGroup::Idle
    } else if t("dance|joke|taunt|laugh|recall|respawn|emote") {
        PoseGroup::Emote
    } else if t("attack|crit") {
        PoseGroup::Attack
    } else if t("spell|channel|ult|passive") {
        PoseGroup::Spell
    } else if t("run|walk|dash|move") {
        PoseGroup::Move
    } else {
        PoseGroup::Other
    }
}

/// The pose filter chips: (id, label).
pub const POSE_FILTERS: &[(&str, &str)] = &[("best", "Best"), ("all", "All"), ("idle", "Idle"), ("emote", "Emote"), ("fight", "Fight"), ("other", "Other")];

/// app.js inFilter. `top` is the rank's top flag, `ranked` whether ranking has run.
pub fn in_filter(group: PoseGroup, top: bool, ranked: bool, filter: &str) -> bool {
    match filter {
        "all" => true,
        "best" => !ranked || top,
        "fight" => matches!(group, PoseGroup::Attack | PoseGroup::Spell),
        "other" => matches!(group, PoseGroup::Move | PoseGroup::Other),
        "idle" => group == PoseGroup::Idle,
        "emote" => group == PoseGroup::Emote,
        _ => false,
    }
}

/// An animation in which a part shows (app.js animationsShowing).
#[derive(Debug, Clone, PartialEq)]
pub struct Showing {
    /// Index into the clips given.
    pub index: usize,
    pub size: f64,
    pub duration: f32,
    /// A hand-over into or out of the form (idle to homeguard, mount in...).
    pub handover: bool,
}

/// The animations that show `part` (its bounds reach at least half their largest size), the form's own
/// loop first, then the hand-overs, longest first. Part visibility is restored; the rig is re-posed
/// with its own clip and time afterwards.
pub fn animations_showing(rig: &mut Rig, part: usize, clips: &[(&str, &Clip)]) -> Vec<Showing> {
    let saved: Vec<bool> = rig.parts.iter().map(|p| p.visible).collect();
    for (i, p) in rig.parts.iter_mut().enumerate() {
        p.visible = i == part;
    }
    let mut out = Vec::new();
    for (index, (_, clip)) in clips.iter().enumerate() {
        let mut best = 0f64;
        for f in [0.25f32, 0.5, 0.75] {
            rig.pose_from(Some(clip), clip.duration * f, None);
            let (lo, hi) = rig.pose_bounds();
            best = best.max((hi - lo).length());
        }
        out.push((index, best, clip.duration));
    }
    for (i, p) in rig.parts.iter_mut().enumerate() {
        p.visible = saved[i];
    }
    rig.apply_pose();
    let top = out.iter().map(|o| o.1).fold(0f64, f64::max);
    let hand = re(r"(^|_)tr_|to_?(idle|run|walk|attack|crit|homeguard)|mount_?(in|out)|(^|_)(in|out|enter|exit)$");
    let mut list: Vec<Showing> = out
        .into_iter()
        .filter(|o| o.1 > top * 0.5 && top > 0.0)
        .map(|(index, size, duration)| Showing { index, size, duration, handover: hand.is_match(clips[index].0) })
        .collect();
    list.sort_by(|a, b| {
        (a.handover as u8).cmp(&(b.handover as u8)).then(b.duration.partial_cmp(&a.duration).unwrap_or(std::cmp::Ordering::Equal))
    });
    list
}

/// How far a clip's last frame is from its first: the largest joint rotation between them, degrees.
pub fn loop_gap(clip: &Clip) -> f64 {
    let mut worst = 0f64;
    for k in 0..clip.tracks.len() {
        let Some(a) = clip.sample(k, 0.0).r else { continue };
        let Some(b) = clip.sample(k, clip.duration).r else { continue };
        let d = a[0] as f64 * b[0] as f64 + a[1] as f64 * b[1] as f64 + a[2] as f64 * b[2] as f64 + a[3] as f64 * b[3] as f64;
        worst = worst.max(2.0 * d.abs().min(1.0).acos() / (std::f64::consts::PI / 180.0));
    }
    worst
}

/// The model's base idle: the best-named idle whose end meets its start (video.js findIdle).
/// `idles`: (name, clip) of the idle clips. Returns the index into `idles`.
pub fn find_idle(idles: &[(&str, &Clip)]) -> Option<usize> {
    let order = [r"^idle1$", r"^idle1_?base$", r"^idle_?base$", r"^idle$", r"^idle1_?sway$", r"^idle1", r"^idle", r"idle"].map(re);
    let rank = |name: &str| order.iter().position(|r| r.is_match(name)).unwrap_or(order.len());
    let mut list: Vec<usize> = (0..idles.len()).collect();
    list.sort_by_key(|&i| rank(idles[i].0));
    list.into_iter().find(|&i| idles[i].1.duration > 0.2 && loop_gap(idles[i].1) < 8.0)
}

/// A Deadlock hero opens on the game's own standing idle (holding the weapon), not on aiming or reloading idles.
pub const DEADLOCK_IDLES: &[&str] = &[r"(^|[/])weapon_stand_idle$", r"(^|[/])primary_stand_idle$", r"(^|[/])out_of_combat_stand_idle$", r"(^|[/])crossbow_stand_idle$"];

/// The animations to measure with best_time(calm_only) on load; the calmest one opens (app.js loadModel).
pub fn opening_idles(names: &[&str], deadlock: bool) -> Vec<usize> {
    if deadlock {
        let standing: Vec<usize> = DEADLOCK_IDLES
            .iter()
            .filter_map(|p| {
                let r = re(p);
                names.iter().position(|n| r.is_match(n))
            })
            .collect();
        if !standing.is_empty() {
            return standing[..1].to_vec();
        }
    }
    let idle = re("idle");
    let frenzy = re("frenzy");
    let idles: Vec<usize> = (0..names.len()).filter(|&i| idle.is_match(names[i]) && !frenzy.is_match(names[i])).collect();
    if idles.is_empty() { (0..names.len().min(1)).collect() } else { idles }
}
