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
    /// Blend shape weights over time (face expressions).
    pub morphs: Vec<MorphTrack>,
}

/// A blend shape's weight (0..1) over time, bound to a model morph by `hash`.
#[derive(Debug, Clone, Default)]
pub struct MorphTrack {
    pub hash: u32,
    pub keys: Keys<f32>,
}

/// One track sampled at a time; None for channels the clip does not animate.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sample {
    pub t: Option<[f32; 3]>,
    pub r: Option<[f32; 4]>,
    pub s: Option<[f32; 3]>,
}

// Sampling runs in f64 like anm.js (JS numbers), so poses match 1.2.7 to float32 precision.

fn dot4(a: [f32; 4], b: [f32; 4]) -> f64 {
    (0..4).map(|i| a[i] as f64 * b[i] as f64).sum()
}

/// Normalised; zero length gives the zero quaternion back unchanged (anm.js `len || 1`).
fn norm4(q: [f64; 4]) -> [f32; 4] {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    let l = if l > 0.0 { l } else { 1.0 };
    [(q[0] / l) as f32, (q[1] / l) as f32, (q[2] / l) as f32, (q[3] / l) as f32]
}

/// Index i such that times[i] <= t < times[i+1] (clamped), plus the blend amount.
fn segment(times: &[f32], t: f32) -> (usize, usize, f64) {
    let n = times.len();
    if n == 1 || t <= times[0] {
        return (0, 0, 0.0);
    }
    if t >= times[n - 1] {
        return (n - 1, n - 1, 0.0);
    }
    let i = times.partition_point(|&x| x <= t) - 1;
    let span = times[i + 1] as f64 - times[i] as f64;
    (i, i + 1, if span > 1e-8 { (t as f64 - times[i] as f64) / span } else { 0.0 })
}

/// Keys exactly one per frame from 0 (League palette clips): pick the frames from time * fps like
/// anm.js paletteClip does, which differs from searching the f32 key times right at frame edges.
fn frame_segment(times: &[f32], fps: f32, t: f32) -> Option<(usize, usize, f64)> {
    let n = times.len();
    if n < 2 || fps <= 0.0 || times[0] != 0.0 || times[n - 1] != ((n - 1) as f64 / fps as f64) as f32 {
        return None;
    }
    // League stores the frame duration (f32) and anm.js uses 1 / duration in f64; recover that rate
    // (integral rates, e.g. legacy clips, are exact already)
    let rate = if fps.fract() == 0.0 { fps as f64 } else { 1.0 / ((1.0 / fps as f64) as f32) as f64 };
    let f = (t as f64 * rate).clamp(0.0, (n - 1) as f64);
    let f0 = f.floor() as usize;
    let f1 = (f0 + 1).min(n - 1);
    Some((f0, f1, f - f0 as f64))
}

/// anm.js evalChannel weights for the 4-key curve.
fn curve_weights(times: &[f32], i1: usize, i2: usize, a: f64, param: bool) -> ([usize; 4], [f64; 4]) {
    let n = times.len();
    let i0 = i1.saturating_sub(1);
    let i3 = (i2 + 1).min(n - 1);
    let (mut ein, mut eout) = (0.5f64, 0.5f64);
    if param {
        let tm = |i: usize| times[i] as f64;
        let span = tm(i2) - tm(i1);
        let d_in = tm(i2) - tm(i0);
        let d_out = tm(i3) - tm(i1);
        // anm.js: 0.5 when the neighbours coincide
        ein = if d_in > 1e-8 { span / d_in } else { 0.5 };
        eout = if d_out > 1e-8 { span / d_out } else { 0.5 };
    }
    let w0 = ((2.0 - a) * a - 1.0) * (a * ein);
    let w1 = ((2.0 - eout) * a + (eout - 3.0)) * (a * a) + 1.0;
    let w2 = ((3.0 - ein * 2.0 + (ein - 2.0) * a) * a + ein) * a;
    let w3 = (a - 1.0) * a * (a * eout);
    ([i0, i1, i2, i3], [w0, w1, w2, w3])
}

impl Clip {
    /// Samples one track at `time` seconds (clamped to the clip).
    ///
    /// Linear: lerp T/S and nlerp R (short way) between the two keys around `time` (anm.js paletteClip,
    /// whose frames are keys at f / fps). League curves: anm.js evalChannel (4 keys, quaternions kept on
    /// the hemisphere of the segment start, then normalised).
    pub fn sample(&self, track: usize, time: f32) -> Sample {
        let Some(tr) = self.tracks.get(track) else { return Sample::default() };
        let time = time.clamp(0.0, self.duration.max(0.0));
        let curve = self.interp != Interp::Linear;
        let param = self.interp == Interp::LeagueCurveParam;
        let seg = |times: &[f32]| if curve { segment(times, time) } else { frame_segment(times, self.fps, time).unwrap_or_else(|| segment(times, time)) };
        let vec3 = |k: &Keys<[f32; 3]>| -> Option<[f32; 3]> {
            if k.is_empty() {
                return None;
            }
            let (i1, i2, a) = seg(&k.times);
            if i1 == i2 {
                return Some(k.values[i1]);
            }
            if !curve {
                let (p, q) = (k.values[i1], k.values[i2]);
                let l = |c: usize| (p[c] as f64 + (q[c] as f64 - p[c] as f64) * a) as f32;
                return Some([l(0), l(1), l(2)]);
            }
            let (ix, w) = curve_weights(&k.times, i1, i2, a, param);
            let mut out = [0f64; 3];
            for j in 0..4 {
                for c in 0..3 {
                    out[c] += k.values[ix[j]][c] as f64 * w[j];
                }
            }
            Some([out[0] as f32, out[1] as f32, out[2] as f32])
        };
        let quat = |k: &Keys<[f32; 4]>| -> Option<[f32; 4]> {
            if k.is_empty() {
                return None;
            }
            let (i1, i2, a) = seg(&k.times);
            if i1 == i2 {
                return Some(k.values[i1]);
            }
            if !curve {
                let (p, q) = (k.values[i1], k.values[i2]);
                let sign = if dot4(p, q) < 0.0 { -1.0 } else { 1.0 };
                let l = |c: usize| p[c] as f64 + (q[c] as f64 * sign - p[c] as f64) * a;
                return Some(norm4([l(0), l(1), l(2), l(3)]));
            }
            let (ix, w) = curve_weights(&k.times, i1, i2, a, param);
            let q1 = k.values[ix[1]];
            let mut out = [0f64; 4];
            for j in 0..4 {
                let q = k.values[ix[j]];
                // keep every key on q1's hemisphere
                let wj = if j != 1 && dot4(q, q1) < 0.0 { -w[j] } else { w[j] };
                for c in 0..4 {
                    out[c] += q[c] as f64 * wj;
                }
            }
            Some(norm4(out))
        };
        Sample { t: vec3(&tr.t), r: quat(&tr.r), s: vec3(&tr.s) }
    }

    /// A morph track's weight at `time` seconds (clamped to the clip), linear between keys.
    pub fn sample_morph(&self, track: usize, time: f32) -> f32 {
        let Some(k) = self.morphs.get(track).map(|m| &m.keys) else { return 0.0 };
        if k.is_empty() {
            return 0.0;
        }
        let (i1, i2, a) = segment(&k.times, time.clamp(0.0, self.duration.max(0.0)));
        (k.values[i1] as f64 + (k.values[i2] as f64 - k.values[i1] as f64) * a) as f32
    }

    /// Track index per bone hash.
    pub fn track_of(&self, bone_hash: u32) -> Option<usize> {
        self.tracks.iter().position(|t| t.bone_hash == bone_hash)
    }
}
