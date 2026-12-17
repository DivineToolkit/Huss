//! Game-agnostic animation clips.
//!
//! Values are already in the shared model space (each adapter converts, e.g. League mirrors X:
//! t = (-x, y, z), q = (x, -y, -z, w); the mirror commutes with every interpolation used here).
//! Tracks bind to bones by `bone_hash` (huss_core::hash::elf of the bone name for both League and Deadlock).

/// How keys are interpolated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Interp {
    /// Lerp T/S, nlerp R along the short way (League v4/v5/legacy palette clips, glTF clips).
    #[default]
    Linear = 0,
    /// League compressed .anm: Catmull-Rom-like 4-key curve (anm.js evalChannel), ease 0.5.
    LeagueCurve = 1,
    /// Same, "parametrized" flag (flags & 4): ease from neighbouring key spacing.
    LeagueCurveParam = 2,
}

#[derive(Debug, Clone, Default)]
pub struct Keys<T> {
    /// Seconds, ascending.
    pub times: Vec<f32>,
    pub values: Vec<T>,
}

impl<T> Keys<T> {
    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Track {
    pub bone_hash: u32,
    pub t: Keys<[f32; 3]>,
    /// Quaternion x, y, z, w.
    pub r: Keys<[f32; 4]>,
    pub s: Keys<[f32; 3]>,
}

#[derive(Debug, Clone, Default)]
pub struct Clip {
    pub name: String,
    /// Where it came from (game path), for display and caching.
    pub path: String,
    pub duration: f32,
    pub fps: f32,
    pub interp: Interp,
    pub tracks: Vec<Track>,
}

/// One track sampled at a time; None for channels the clip does not animate.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sample {
    pub t: Option<[f32; 3]>,
    pub r: Option<[f32; 4]>,
    pub s: Option<[f32; 3]>,
}

fn lerp3(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k]
}

fn dot4(a: [f32; 4], b: [f32; 4]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}

fn norm4(q: [f32; 4]) -> [f32; 4] {
    let l = dot4(q, q).sqrt();
    if l > 0.0 { [q[0] / l, q[1] / l, q[2] / l, q[3] / l] } else { [0.0, 0.0, 0.0, 1.0] }
}

fn nlerp(a: [f32; 4], b: [f32; 4], k: f32) -> [f32; 4] {
    let b = if dot4(a, b) < 0.0 { [-b[0], -b[1], -b[2], -b[3]] } else { b };
    norm4([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k, a[3] + (b[3] - a[3]) * k])
}

/// Index i such that times[i] <= t < times[i+1] (clamped), plus the blend amount.
fn segment(times: &[f32], t: f32) -> (usize, usize, f32) {
    let n = times.len();
    if n == 1 || t <= times[0] {
        return (0, 0, 0.0);
    }
    if t >= times[n - 1] {
        return (n - 1, n - 1, 0.0);
    }
    let i = times.partition_point(|&x| x <= t) - 1;
    let span = times[i + 1] - times[i];
    (i, i + 1, if span > 0.0 { (t - times[i]) / span } else { 0.0 })
}

/// anm.js evalChannel weights for the 4-key curve.
fn curve_weights(times: &[f32], i1: usize, i2: usize, a: f32, param: bool) -> ([usize; 4], [f32; 4]) {
    let n = times.len();
    let i0 = i1.saturating_sub(1);
    let i3 = (i2 + 1).min(n - 1);
    let (mut ein, mut eout) = (0.5f32, 0.5f32);
    if param {
        let span = times[i2] - times[i1];
        let d_in = times[i2] - times[i0];
        let d_out = times[i3] - times[i1];
        if d_in > 0.0 {
            ein = span / d_in;
        }
        if d_out > 0.0 {
            eout = span / d_out;
        }
    }
    let w0 = ((2.0 - a) * a - 1.0) * (a * ein);
    let w1 = ((2.0 - eout) * a + (eout - 3.0)) * a * a + 1.0;
    let w2 = ((3.0 - 2.0 * ein + (ein - 2.0) * a) * a + ein) * a;
    let w3 = (a - 1.0) * a * (a * eout);
    ([i0, i1, i2, i3], [w0, w1, w2, w3])
}

impl Clip {
    /// Samples one track at `time` seconds (clamped to the clip).
    pub fn sample(&self, track: usize, time: f32) -> Sample {
        let Some(tr) = self.tracks.get(track) else { return Sample::default() };
        let time = time.clamp(0.0, self.duration.max(0.0));
        let curve = self.interp != Interp::Linear;
        let param = self.interp == Interp::LeagueCurveParam;
        let vec3 = |k: &Keys<[f32; 3]>| -> Option<[f32; 3]> {
            if k.is_empty() {
                return None;
            }
            let (i1, i2, a) = segment(&k.times, time);
            if i1 == i2 {
                return Some(k.values[i1]);
            }
            if !curve {
                return Some(lerp3(k.values[i1], k.values[i2], a));
            }
            let (ix, w) = curve_weights(&k.times, i1, i2, a, param);
            let mut out = [0f32; 3];
            for j in 0..4 {
                for c in 0..3 {
                    out[c] += k.values[ix[j]][c] * w[j];
                }
            }
            Some(out)
        };
        let quat = |k: &Keys<[f32; 4]>| -> Option<[f32; 4]> {
            if k.is_empty() {
                return None;
            }
            let (i1, i2, a) = segment(&k.times, time);
            if i1 == i2 {
                return Some(k.values[i1]);
            }
            if !curve {
                return Some(nlerp(k.values[i1], k.values[i2], a));
            }
            let (ix, w) = curve_weights(&k.times, i1, i2, a, param);
            let q1 = k.values[ix[1]];
            let mut out = [0f32; 4];
            for j in 0..4 {
                let mut q = k.values[ix[j]];
                // keep every key on q1's hemisphere
                if j != 1 && dot4(q, q1) < 0.0 {
                    q = [-q[0], -q[1], -q[2], -q[3]];
                }
                for c in 0..4 {
                    out[c] += q[c] * w[j];
                }
            }
            Some(norm4(out))
        };
        Sample { t: vec3(&tr.t), r: quat(&tr.r), s: vec3(&tr.s) }
    }

    /// Track index per bone hash.
    pub fn track_of(&self, bone_hash: u32) -> Option<usize> {
        self.tracks.iter().position(|t| t.bone_hash == bone_hash)
    }
}
