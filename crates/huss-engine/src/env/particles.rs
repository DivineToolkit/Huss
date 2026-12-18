//! Source 2 particle systems (.vpcf), simulated on the CPU: a port of 1.2.7 `public/src/particles.js`
//! (its simulation and the per-frame state of its renderers; the three.js drawing is left to the caller).
//!
//! The backend decompiles a particle system and its children to KV3 and hands them over as JSON; an
//! [`EffectSource`] gives them here by path. Every number follows particles.js exactly: the seeded mulberry32
//! random numbers (one stream per system, seeded `Math.imul(seed, 7919) + serial * 104729`), the emitters,
//! initializers, operators and forces it has (the same ones count as unsupported), the fixed 1/60 s step and the
//! restart rule of `Effect.setTime`. Every value is an f64 like a JS number, and the JS quirks are kept
//! (`Math.min`/`Math.max` pass NaN on, `Math.round` rounds halves up, `Math.hypot` is V8's, a scalar field
//! outside the 48 of a particle reads NaN and ignores writes, and so on).
//!
//! Units are the game's: inches, z up.
//!
//! API:
//! ```ignore
//! pub trait EffectSource { fn def(&self, path: &str) -> Option<serde_json::Value>; }
//! pub struct ControlPoint { pub pos: [f64; 3], pub angles: [f64; 3] }       // angles: pitch, yaw, roll (degrees)
//! pub struct EffectOptions { pub seed: u32, pub prewarm: f64, pub trail_width: f64 } // Default: 1, 20, 1
//! impl Effect {
//!     pub fn new(src: &dyn EffectSource, root: &str, cps: &[(u32, ControlPoint)], opts: EffectOptions) -> Option<Effect>;
//!     pub fn set_time(&mut self, time: f64);      // Effect.setTime: steps the systems, then updates every renderer
//!     pub fn time(&self) -> f64;                  // the last time given to set_time (-inf before)
//!     pub fn unsupported(&self) -> Vec<String>;   // classes this player does not have (sorted)
//!     pub fn sprites(&self) -> &[Sprite];         // C_OP_RenderSprites / C_OP_RenderTrails in draw order
//!     pub fn models(&self) -> &[ModelDraw];       // C_OP_RenderModels in draw order
//!     pub fn lights(&self) -> &[ParticleLight];   // C_OP_RenderStandardLight / C_OP_RenderDeferredLight particles
//! }
//! ```
//! A [`Sprite`] holds what the SpriteRenderer constructor sets up once (layers, textures, gradients, the shader's
//! constant uniforms) and what its `update` sets every frame (layer UV transforms, size bounds, radius scale, the
//! base sequence and one [`SpriteInstance`] per particle, as the instanced attributes `iPos`, `iColor`, `iShape`
//! and `iDir`). A [`ModelDraw`] holds one [`ModelInstance`] per particle as ModelRenderer.update places them
//! (models are always treated as loaded: particles.js only starts updating a model renderer once its glTF has
//! arrived). Draw order (particles.js adds the meshes in this order, all with renderOrder 10): the systems in tree
//! order (a system, then its children), and within a system its renderers in definition order.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // the NaN-aware comparisons are the point: they match JS

use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::f64::consts::PI;

/// The game's particle systems step at the frame rate; a fixed step keeps every render the same.
pub const STEP: f64 = 1.0 / 60.0;
/// Sprite texture layers the shader takes.
pub const MAX_LAYERS: usize = 4;

/* ---------- the public side ---------- */

/// Effect definitions by path ("particles/environment/x.vpcf"), as the backend decompiled them to JSON.
pub trait EffectSource {
    fn def(&self, path: &str) -> Option<Value>;
}

/// A control point: position in game units (z up) and Source angles (pitch, yaw, roll in degrees).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ControlPoint {
    pub pos: [f64; 3],
    pub angles: [f64; 3],
}

/// seed: makes this copy's random numbers its own. prewarm: seconds already played when time is 0.
/// trail_width: widens the trails (a player-side match to the game).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectOptions {
    pub seed: u32,
    pub prewarm: f64,
    pub trail_width: f64,
}

impl Default for EffectOptions {
    fn default() -> Self {
        EffectOptions { seed: 1, prewarm: 20.0, trail_width: 1.0 }
    }
}

/// One texture layer of a sprite renderer (m_vecTexturesInput).
#[derive(Debug, Clone)]
pub struct SpriteLayer {
    /// m_hTexture (a .vtex path); None draws white.
    pub texture: Option<String>,
    /// m_TextureControls.m_bClampUVs: clamp-to-edge instead of repeat.
    pub clamp: bool,
    /// m_bReplaceTextureWithGradient: the 256 x 1 RGBA8 sRGB ramp that replaces the texture.
    pub gradient: Option<Vec<u8>>,
    /// CHANNELS / LAYER_BLEND / LAYER_EFFECT indices (uChannels, uLayerBlend, uLayerEffect).
    pub channels: i32,
    pub blend: i32,
    pub effect: i32,
    /// m_flTextureBlend (uLayerAmount).
    pub amount: f64,
    /// m_bRandomizeOffsets (uLayerRandom).
    pub random: bool,
    /// per frame: scale u, scale v, offset u, offset v (uLayerUv).
    pub uv: [f64; 4],
    /// per frame: radians (uLayerRot).
    pub rotation: f64,
    /// per frame: uLayerDistortion.
    pub distortion: f64,
    controls: LayerControls,
}

/// One particle of a sprite renderer, as SpriteRenderer.update writes its instanced attributes.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SpriteInstance {
    /// iPos: game units.
    pub pos: [f32; 3],
    /// iColor: gamma-space rgb, alpha (times m_flAlphaScale, clamped to 0..1).
    pub color: [f32; 4],
    /// iShape: radius, roll (radians), trail length, frac(id * 0.6180339).
    pub shape: [f32; 4],
    /// iDir: trails, from the head toward the tail (unit); zero for sprites.
    pub dir: [f32; 3],
}

/// A C_OP_RenderSprites or C_OP_RenderTrails renderer.
#[derive(Debug, Clone)]
pub struct Sprite {
    /// at most MAX_LAYERS (uLayerCount = layers.len()); unused slots are white with the shader's defaults.
    pub layers: Vec<SpriteLayer>,
    pub overbright: f64,
    /// 1 + m_flAddSelfAmount
    pub add_self: f64,
    pub self_illum: f64,
    pub diffuse: f64,
    /// m_bSaturateColorPreAlphaBlend (default on)
    pub saturate: bool,
    pub desat: f64,
    /// BLEND_ALPHA_FACTOR of m_nOutputBlendMode (the material blends ONE, ONE_MINUS_SRC_ALPHA)
    pub blend_alpha_factor: f64,
    pub color_scale: [f64; 3],
    /// 0 facing the camera, 1 flat (world z), 2 a trail ribbon
    pub orient: u32,
    /// m_flMinSize (also size_bounds[0])
    pub min_size: f64,
    pub trail: bool,
    /// three.js renderOrder of the mesh (transparent, no depth write, depth test, double sided)
    pub render_order: i32,
    /// per frame: in radii (uCenterOffset)
    pub center_offset: [f64; 2],
    /// per frame: uDepthBias
    pub depth_bias: f64,
    /// per frame: min, fade start, fade end, max (uSizeBounds)
    pub size_bounds: [f64; 4],
    /// per frame: uRadiusScale (times trail_width for trails)
    pub radius_scale: f64,
    /// the sequence of the base layer's sheet currently shown (0: the texture itself)
    pub seq: u32,
    pub instances: Vec<SpriteInstance>,
    ins: SpriteInputs,
    sys: usize,
}

/// One particle drawn as a model.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ModelInstance {
    pub pos: [f64; 3],
    /// radius * m_flRadiusScale
    pub scale: f64,
    /// three.js Euler (x, y, z) in order 'ZYX': roll, pitch, yaw (only yaw with m_bOrientZ)
    pub rotation: [f64; 3],
    pub color: [f64; 3],
    pub alpha: f64,
}

/// A C_OP_RenderModels renderer.
#[derive(Debug, Clone)]
pub struct ModelDraw {
    /// m_ModelList[0].m_model; without one nothing is drawn (and nothing updated)
    pub model: Option<String>,
    pub override_material: Option<String>,
    pub orient_z: bool,
    pub instances: Vec<ModelInstance>,
    radius_scale: FloatIn,
    sys: usize,
}

/// A particle of a light renderer (Effect.lights).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ParticleLight {
    pub pos: [f64; 3],
    pub color: [f64; 3],
    pub alpha: f64,
    /// particle radius * m_flRadiusMultiplier
    pub radius: f64,
    pub intensity: f64,
}

/* ---------- JS semantics ---------- */

fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a < b || (a == b && a.is_sign_negative()) {
        a
    } else {
        b
    }
}
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a > b || (a == b && a.is_sign_positive()) {
        a
    } else {
        b
    }
}
/// Math.min(Math.max(x, lo), hi)
fn clampj(x: f64, lo: f64, hi: f64) -> f64 {
    js_min(js_max(x, lo), hi)
}
/// Math.round: halves go up.
fn js_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}
/// Math.pow (JS differs from IEEE pow for 1 ** ±Infinity and NaN exponents).
fn js_pow(b: f64, e: f64) -> f64 {
    if e.is_nan() || (b.abs() == 1.0 && e.is_infinite()) { f64::NAN } else { b.powf(e) }
}
/// V8's Math.hypot (largest-value scaling, Kahan summation).
fn js_hypot(v: &[f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut max = 0.0f64;
    let mut nan = false;
    for &x in v {
        if x.is_nan() {
            nan = true;
        } else if x.abs() > max {
            max = x.abs();
        }
    }
    if max == f64::INFINITY {
        return f64::INFINITY;
    }
    if nan {
        return f64::NAN;
    }
    if max == 0.0 {
        return 0.0;
    }
    let (mut sum, mut comp) = (0.0f64, 0.0f64);
    for &x in v {
        let n = x.abs() / max;
        let summand = n * n - comp;
        let pre = sum + summand;
        comp = (pre - sum) - summand;
        sum = pre;
    }
    sum.sqrt() * max
}
/// ToInt32
fn to_i32(x: f64) -> i32 {
    if !x.is_finite() {
        return 0;
    }
    ((x.trunc() % 4294967296.0) as i64) as u32 as i32
}
/// Truthiness of a number.
fn tn(x: f64) -> bool {
    x != 0.0 && !x.is_nan()
}
/// `x || 1` for a number
fn or1(x: f64) -> f64 {
    if tn(x) { x } else { 1.0 }
}
/// Unary plus on a JSON value.
fn to_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => *b as i32 as f64,
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else if t == "Infinity" || t == "+Infinity" {
                f64::INFINITY
            } else if t == "-Infinity" {
                f64::NEG_INFINITY
            } else if t.chars().any(|c| c.is_ascii_alphabetic() && c != 'e' && c != 'E') {
                f64::NAN
            } else {
                t.parse().unwrap_or(f64::NAN)
            }
        }
        Value::Array(a) => match a.len() {
            0 => 0.0,
            1 => match &a[0] {
                Value::Null => 0.0,
                x @ (Value::Number(_) | Value::String(_) | Value::Bool(_)) => {
                    if matches!(x, Value::Bool(_)) { f64::NAN } else { to_number(x) }
                }
                _ => f64::NAN,
            },
            _ => f64::NAN,
        },
        Value::Object(_) => f64::NAN,
    }
}
/// An optional value as a number (undefined reads NaN).
fn onum(v: Option<&Value>) -> f64 {
    v.map(to_number).unwrap_or(f64::NAN)
}
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => tn(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}
/// `v.key` (undefined unless v is an object holding it)
fn get<'a>(v: Option<&'a Value>, k: &str) -> Option<&'a Value> {
    v.and_then(|v| v.as_object()).and_then(|o| o.get(k))
}
/// `v[i]` of an array
fn at(v: Option<&Value>, i: usize) -> Option<&Value> {
    v.and_then(|v| v.as_array()).and_then(|a| a.get(i))
}
/// Drops null (for `??` and `?.`).
fn nn(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !v.is_null())
}
/// `a || b` on values: a when truthy.
fn or<'a>(a: Option<&'a Value>, b: &'a Value) -> &'a Value {
    if truthy(a) { a.unwrap() } else { b }
}
fn s_eq(v: Option<&Value>, s: &str) -> bool {
    v.and_then(|v| v.as_str()) == Some(s)
}
fn string(v: Option<&Value>) -> Option<String> {
    v.and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_owned)
}
fn list(v: Option<&Value>) -> &[Value] {
    v.and_then(|v| v.as_array()).map(|a| a.as_slice()).unwrap_or(&[])
}

/// A plain value: a number, or a float input that is a literal (the full definitions spell most numbers that way).
fn field(v: Option<&Value>, d: f64) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(d),
        Some(Value::Bool(b)) => *b as i32 as f64,
        Some(Value::Object(o)) => {
            let ty = o.get("m_nType");
            if ty.is_none() || s_eq(ty, "PF_TYPE_LITERAL") {
                if let Some(Value::Number(n)) = o.get("m_flLiteralValue") {
                    return n.as_f64().unwrap_or(d);
                }
            }
            d
        }
        _ => d,
    }
}

/* ---------- fields ---------- */

const POS: f64 = 0.0;
const LIFE: usize = 1;
const PREV: f64 = 2.0;
const RADIUS: usize = 3;
const ROLL: usize = 4;
const ROLL_SPEED: usize = 5;
const COLOR: f64 = 6.0;
const ALPHA: usize = 7;
const CREATED: usize = 8;
const SEQ: usize = 9;
const TRAIL: usize = 10;
const ID: usize = 11;
const YAW: usize = 12;
const ALPHA2: usize = 16;
const PITCH: usize = 20;
const GLOW: f64 = 22.0;
const NS: usize = 48;

fn is_vector_field(f: f64) -> bool {
    [0.0, 2.0, 6.0, 15.0, 17.0, 21.0, 22.0, 30.0].contains(&f)
}
fn is_angle_field(f: f64) -> bool {
    [4.0, 5.0, 12.0, 20.0].contains(&f)
}
fn set_range(f: f64) -> (f64, f64) {
    if f == ALPHA as f64 || f == ALPHA2 as f64 {
        (0.0, 1.0)
    } else if f == RADIUS as f64 || f == TRAIL as f64 {
        (0.0, f64::INFINITY)
    } else {
        (f64::NEG_INFINITY, f64::INFINITY)
    }
}
/// The slot of a scalar field in the Float64Array(48).
fn slot(f: f64) -> Option<usize> {
    (f >= 0.0 && f < NS as f64 && f.fract() == 0.0).then_some(f as usize)
}
fn sget(s: &[f64; NS], f: f64) -> f64 {
    slot(f).map(|i| s[i]).unwrap_or(f64::NAN)
}
fn sset(s: &mut [f64; NS], f: f64, v: f64) {
    if let Some(i) = slot(f) {
        s[i] = v;
    }
}

/// `p.v`: the vector fields of a particle by field number (object keys: -0 is 0, NaN is NaN).
#[derive(Debug, Clone, Default)]
struct VMap(Vec<(f64, [f64; 3])>);

impl VMap {
    fn same(a: f64, b: f64) -> bool {
        a == b || (a.is_nan() && b.is_nan())
    }
    fn get(&self, k: f64) -> Option<[f64; 3]> {
        self.0.iter().find(|e| Self::same(e.0, k)).map(|e| e.1)
    }
    fn get_mut(&mut self, k: f64) -> Option<&mut [f64; 3]> {
        self.0.iter_mut().find(|e| Self::same(e.0, k)).map(|e| &mut e.1)
    }
    fn set(&mut self, k: f64, v: [f64; 3]) {
        match self.get_mut(k) {
            Some(e) => *e = v,
            None => self.0.push((if k == 0.0 { 0.0 } else { k }, v)),
        }
    }
    /// getVector: creates [0, 0, 0] when missing.
    fn vector(&mut self, k: f64) -> &mut [f64; 3] {
        if self.get(k).is_none() {
            self.set(k, [0.0; 3]);
        }
        self.get_mut(k).unwrap()
    }
}

#[derive(Debug, Clone)]
struct Particle {
    s: [f64; NS],
    v: VMap,
    init: [f64; NS],
    init_v: VMap,
    index: usize,
    dead: bool,
}

impl Particle {
    fn vec(&self, k: f64) -> [f64; 3] {
        self.v.get(k).unwrap_or([f64::NAN; 3])
    }
}

/* ---------- random numbers: seeded, so a frame looks the same on every render ---------- */

/// mulberry32, as particles.js `rng` (seeded with `seed >>> 0`).
#[derive(Debug, Clone)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Rng {
        Rng(seed)
    }
    pub fn float(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        (t ^ (t >> 14)) as f64 / 4294967296.0
    }
}

fn unit_ball(r: &mut Rng) -> [f64; 4] {
    loop {
        let x = r.float() * 2.0 - 1.0;
        let y = r.float() * 2.0 - 1.0;
        let z = r.float() * 2.0 - 1.0;
        let l = x * x + y * y + z * z;
        if l <= 1.0 && l > 1e-6 {
            return [x, y, z, l.sqrt()];
        }
    }
}

/* ---------- curves and mappings (AttributeMapping, PiecewiseCurve) ---------- */

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tangent {
    Lin,
    Free,
    Mirror,
    Sine,
    Flat,
    Spline,
}

fn tangent(v: Option<&Value>) -> Tangent {
    match v.and_then(|v| v.as_str()) {
        Some("CURVE_TANGENT_LINEAR") => Tangent::Lin,
        Some("CURVE_TANGENT_FREE") => Tangent::Free,
        Some("CURVE_TANGENT_MIRROR") => Tangent::Mirror,
        Some("CURVE_TANGENT_SINE") => Tangent::Sine,
        Some("CURVE_TANGENT_FLAT") => Tangent::Flat,
        _ => Tangent::Spline,
    }
}

/// A piecewise Hermite curve (makeCurve).
#[derive(Debug, Clone)]
pub struct Curve {
    x: Vec<f64>,
    y: Vec<f64>,
    si: Vec<f64>,
    so: Vec<f64>,
    looped: bool,
    dmin1: f64,
    dmax0: f64,
    dmax1: f64,
}

impl Curve {
    pub fn new(c: Option<&Value>, looped: bool) -> Curve {
        let keys = list(Some(or(get(c, "m_spline"), &Value::Null))).to_vec();
        let tangents = list(Some(or(get(c, "m_tangents"), &Value::Null))).to_vec();
        let tl = if tangents.is_empty() { keys.len() } else { tangents.len() };
        let n = keys.len().min(tl);
        let (mut x, mut y, mut si, mut so) = (vec![], vec![], vec![], vec![]);
        for i in 0..n {
            let k = Some(&keys[i]);
            let kx = onum(get(k, "x"));
            x.push(if i > 0 { js_max(kx, x[i - 1] + 1e-4) } else { kx });
            y.push(onum(get(k, "y")));
            let slope = |s: &str| if truthy(get(k, s)) { onum(get(k, s)) } else { 0.0 };
            si.push(slope("m_flSlopeIncoming"));
            so.push(slope("m_flSlopeOutgoing"));
        }
        if n > 0 {
            let last = n - 1;
            for i in 0..=last {
                let tg = tangents.get(i);
                let tin = tangent(get(tg, "m_nIncomingTangent"));
                let tout = tangent(get(tg, "m_nOutgoingTangent"));
                let (mut dx_p, mut dy_p, mut s_p, mut dx_n, mut dy_n, mut s_n, mut s_c) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
                if i > 0 {
                    dy_p = y[i] - y[i - 1];
                    dx_p = x[i] - x[i - 1];
                    s_p = dy_p / dx_p;
                }
                if i < last {
                    if i > 0 {
                        s_c = (y[i + 1] - y[i - 1]) / (x[i + 1] - x[i - 1]);
                    }
                    dy_n = y[i + 1] - y[i];
                    dx_n = x[i + 1] - x[i];
                    s_n = dy_n / dx_n;
                } else if i > 0 {
                    s_c = s_p;
                }
                if i == 0 {
                    s_c = s_n;
                }
                let (steep, shallow) = (1.60305, 0.0413377);
                si[i] = match tin {
                    Tangent::Lin => s_p,
                    Tangent::Spline => s_c,
                    Tangent::Free => si[i],
                    Tangent::Sine => (if dx_p == 0.0 { 1.0 } else { 1.0 / dx_p }) * (if dy_p <= 0.0 { -steep } else { -shallow }),
                    _ => 0.0,
                };
                so[i] = match tout {
                    Tangent::Lin => s_n,
                    Tangent::Spline => s_c,
                    Tangent::Free => so[i],
                    Tangent::Mirror => si[i],
                    Tangent::Sine => (if dx_n == 0.0 { 1.0 } else { 1.0 / dx_n }) * (if dy_n <= 0.0 { shallow } else { steep }),
                    _ => 0.0,
                };
                if tin == Tangent::Mirror {
                    si[i] = so[i];
                }
            }
        }
        let dmin = get(c, "m_vDomainMins").filter(|v| truthy(Some(v)));
        let dmax = get(c, "m_vDomainMaxs").filter(|v| truthy(Some(v)));
        Curve {
            x,
            y,
            si,
            so,
            looped,
            dmin1: dmin.map(|d| onum(at(Some(d), 1))).unwrap_or(f64::NEG_INFINITY),
            dmax0: dmax.map(|d| onum(at(Some(d), 0))).unwrap_or(1.0),
            dmax1: dmax.map(|d| onum(at(Some(d), 1))).unwrap_or(f64::INFINITY),
        }
    }

    pub fn eval(&self, mut v: f64) -> f64 {
        let n = self.x.len();
        if n < 2 {
            return 0.0;
        }
        let (x, y) = (&self.x, &self.y);
        if self.looped && self.dmax0 != 0.0 {
            v = ((((v / self.dmax0) % 1.0) + 1.0) % 1.0) * self.dmax0;
        }
        let (mut lo, mut hi) = (1usize, n - 1);
        while lo < hi {
            let m = (lo + hi) >> 1;
            if x[m] < v { lo = m + 1 } else { hi = m }
        }
        let (e, s) = (lo, lo - 1);
        let dx = x[e] - x[s];
        let mut t = v - x[s];
        if dx != 0.0 {
            t /= dx;
        }
        t = js_min(js_max(t, 0.0), 1.0);
        let t2 = t * t;
        let t3 = t2 * t;
        let r = (2.0 * t3 - 3.0 * t2 + 1.0) * y[s] + (t3 - 2.0 * t2 + t) * self.so[s] * dx + (-2.0 * t3 + 3.0 * t2) * y[e] + (t3 - t2) * self.si[e] * dx;
        js_min(js_max(r, self.dmin1), self.dmax1)
    }
}

#[derive(Debug, Clone, Copy)]
enum BiasKind {
    Exponential,
    Gain,
    Plain,
}

fn bias_kind(v: Option<&Value>) -> BiasKind {
    match v.and_then(|v| v.as_str()) {
        Some("PF_BIAS_TYPE_EXPONENTIAL") => BiasKind::Exponential,
        Some("PF_BIAS_TYPE_GAIN") => BiasKind::Gain,
        _ => BiasKind::Plain,
    }
}

fn bias_from(x: f64, param: f64, kind: BiasKind) -> f64 {
    if let BiasKind::Exponential = kind {
        let e = if param >= 0.0 { 1.0 - clampj(param, 0.0, 1.0) } else { 20.0 - clampj(param + 1.0, 0.0, 1.0) * 19.0 };
        if e <= 0.0 {
            return 1.0;
        }
        if x <= 0.0 {
            return 0.0;
        }
        if x >= 1.0 {
            return 1.0;
        }
        return js_pow(x, js_min(e, 20.0));
    }
    let b = clampj((param + 1.0) * 0.5, 0.0, 1.0);
    if b <= 0.0 {
        return 0.0;
    }
    if b >= 1.0 {
        return 1.0;
    }
    let bias = |v: f64, bb: f64| v / ((1.0 - v) * (1.0 / bb - 2.0) + 1.0);
    if let BiasKind::Gain = kind {
        return if x < 0.5 { bias(x + x, b) * 0.5 } else { 1.0 - bias(2.0 - x - x, b) * 0.5 };
    }
    bias(x, b)
}

#[derive(Debug, Clone)]
enum Mapping {
    Ident,
    Mult(f64),
    Remap { looped: bool, i0: f64, i1: f64, o0: f64, o1: f64, bias: Option<(f64, BiasKind)> },
    Curve(Box<Curve>),
    Round,
    Min(f64),
    Max(f64),
}

impl Mapping {
    fn new(d: &Value) -> Mapping {
        let d = Some(d);
        let looped = s_eq(get(d, "m_nInputMode"), "PF_INPUT_MODE_LOOPED");
        match get(d, "m_nMapType").and_then(|v| v.as_str()) {
            Some("PF_MAP_TYPE_MULT") => Mapping::Mult(field(get(d, "m_flMultFactor"), 1.0)),
            Some(t @ ("PF_MAP_TYPE_REMAP" | "PF_MAP_TYPE_REMAP_BIASED")) => Mapping::Remap {
                looped,
                i0: field(get(d, "m_flInput0"), 0.0),
                i1: field(get(d, "m_flInput1"), 1.0),
                o0: field(get(d, "m_flOutput0"), 0.0),
                o1: field(get(d, "m_flOutput1"), 1.0),
                bias: (t == "PF_MAP_TYPE_REMAP_BIASED").then(|| (field(get(d, "m_flBiasParameter"), 0.0), bias_kind(get(d, "m_nBiasType")))),
            },
            Some("PF_MAP_TYPE_CURVE") => Mapping::Curve(Box::new(Curve::new(get(d, "m_Curve"), looped))),
            Some("PF_MAP_TYPE_ROUND") => Mapping::Round,
            Some("PF_MAP_TYPE_MIN") => Mapping::Min(field(get(d, "m_flCompareValue"), 0.0)),
            Some("PF_MAP_TYPE_MAX") => Mapping::Max(field(get(d, "m_flCompareValue"), 0.0)),
            _ => Mapping::Ident,
        }
    }
    fn map(&self, mut v: f64) -> f64 {
        match self {
            Mapping::Ident => v,
            Mapping::Mult(k) => v * k,
            Mapping::Remap { looped, i0, i1, o0, o1, bias } => {
                let (i0, i1, o0, o1) = (*i0, *i1, *o0, *o1);
                if *looped && i1 != 0.0 {
                    v = i1 * ((((v / i1) % 1.0) + 1.0) % 1.0);
                }
                let mut f = if i1 - i0 == 0.0 { if i0 <= v { 1.0 } else { 0.0 } } else { (v - i0) / (i1 - i0) };
                if let Some((param, kind)) = bias {
                    f = bias_from(js_min(f, 1.0), *param, *kind);
                }
                let r = o0 + (o1 - o0) * f;
                js_min(js_max(r, js_min(o0, o1)), js_max(o0, o1))
            }
            Mapping::Curve(c) => c.eval(v),
            Mapping::Round => js_round(v),
            Mapping::Min(c) => js_min(v, *c),
            Mapping::Max(c) => js_max(v, *c),
        }
    }
}

/* ---------- control points ---------- */

/// three.js Matrix4 elements (column major).
type M4 = [f64; 16];

fn m4_set(r: [f64; 16]) -> M4 {
    // `set` takes rows
    let mut e = [0.0; 16];
    for row in 0..4 {
        for col in 0..4 {
            e[col * 4 + row] = r[row * 4 + col];
        }
    }
    e
}
fn m4_mul(a: &M4, b: &M4) -> M4 {
    let mut te = [0.0; 16];
    for row in 0..4 {
        for col in 0..4 {
            te[col * 4 + row] = a[row] * b[col * 4] + a[4 + row] * b[col * 4 + 1] + a[8 + row] * b[col * 4 + 2] + a[12 + row] * b[col * 4 + 3];
        }
    }
    te
}

/// Source's angles (pitch, yaw, roll in degrees) as a rotation matrix: RotZ(yaw) · RotY(pitch) · RotX(roll)
/// (three.js Matrix4 elements, column major; columns: forward, left, up).
pub fn angles_to_matrix(angles: [f64; 3]) -> [f64; 16] {
    let d = PI / 180.0;
    let [pitch, yaw, roll] = angles;
    let rz = |t: f64| {
        let (c, s) = (t.cos(), t.sin());
        m4_set([c, -s, 0.0, 0.0, s, c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0])
    };
    let ry = |t: f64| {
        let (c, s) = (t.cos(), t.sin());
        m4_set([c, 0.0, s, 0.0, 0.0, 1.0, 0.0, 0.0, -s, 0.0, c, 0.0, 0.0, 0.0, 0.0, 1.0])
    };
    let rx = |t: f64| {
        let (c, s) = (t.cos(), t.sin());
        m4_set([1.0, 0.0, 0.0, 0.0, 0.0, c, -s, 0.0, 0.0, s, c, 0.0, 0.0, 0.0, 0.0, 1.0])
    };
    m4_mul(&m4_mul(&rz(yaw * d), &ry(pitch * d)), &rx(roll * d))
}

fn rotate(e: &M4, v: [f64; 3]) -> [f64; 3] {
    [e[0] * v[0] + e[4] * v[1] + e[8] * v[2], e[1] * v[0] + e[5] * v[1] + e[9] * v[2], e[2] * v[0] + e[6] * v[1] + e[10] * v[2]]
}

#[derive(Debug, Clone)]
struct Cp {
    pos: [f64; 3],
    rot: M4,
}

/// What the systems of one effect share: its control points.
#[derive(Debug, Clone)]
struct Env {
    cps: Vec<(u32, Cp)>,
}

impl Env {
    fn find(&self, k: f64) -> Option<&Cp> {
        if !(k >= 0.0 && k <= u32::MAX as f64 && k.fract() == 0.0) {
            return None;
        }
        self.cps.iter().find(|c| c.0 as f64 == k).map(|c| &c.1)
    }
    /// `env.cps[i] || env.cps[0]`
    fn cp(&self, k: f64) -> &Cp {
        self.find(k).or_else(|| self.find(0.0)).unwrap()
    }
}

/// A raw control point index (`d.m_TransformInput?.m_nControlPoint ?? ...`) as the key it looks up.
fn raw_cp(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => match s.parse::<u32>() {
            Ok(n) if n.to_string() == *s => n as f64,
            _ => f64::NAN,
        },
        _ => f64::NAN,
    }
}

/* ---------- inputs ---------- */

/// What an input reads of its system.
#[derive(Debug, Clone)]
struct Cx {
    age: f64,
    rng: Rng,
    max: f64,
    count: usize,
}

/// A float input (CParticleFloatInput).
#[derive(Debug, Clone)]
enum FloatIn {
    Const(f64),
    Random { lo: f64, hi: f64, flip: bool, bias: Option<(f64, BiasKind)> },
    CollectionAge(Mapping),
    ParticleAge(Mapping),
    ParticleAgeNorm(Mapping),
    CpComponent { cp: f64, c: f64, map: Mapping },
    ParticleFloat { f: f64, map: Mapping },
    ParticleNumber(Mapping),
    ParticleNumberNorm(Mapping),
}

fn num(d: Option<&Value>, fallback: f64) -> FloatIn {
    let d = match d {
        None | Some(Value::Null) => return FloatIn::Const(fallback),
        Some(Value::Number(n)) => return FloatIn::Const(n.as_f64().unwrap_or(fallback)),
        Some(Value::Object(_)) => d,
        Some(Value::Array(_)) => return FloatIn::Const(fallback),
        _ => return FloatIn::Const(fallback),
    };
    let map = Mapping::new(d.unwrap());
    let ty = get(d, "m_nType");
    let lit = || field(get(d, "m_flLiteralValue"), fallback);
    let Some(ty) = ty else { return FloatIn::Const(lit()) };
    match ty.as_str() {
        Some("PF_TYPE_LITERAL") => FloatIn::Const(lit()),
        Some(t @ ("PF_TYPE_RANDOM_UNIFORM" | "PF_TYPE_RANDOM_BIASED")) => FloatIn::Random {
            lo: field(get(d, "m_flRandomMin"), 0.0),
            hi: field(get(d, "m_flRandomMax"), 1.0),
            flip: truthy(get(d, "m_bHasRandomSignFlip")),
            bias: (t == "PF_TYPE_RANDOM_BIASED").then(|| (field(get(d, "m_flBiasParameter"), 0.0), bias_kind(get(d, "m_nBiasType")))),
        },
        Some("PF_TYPE_COLLECTION_AGE" | "PF_TYPE_CONTROL_POINT_CHANGE_AGE") => FloatIn::CollectionAge(map),
        Some("PF_TYPE_ENDCAP_AGE") => FloatIn::Const(map.map(0.0)),
        Some("PF_TYPE_PARTICLE_AGE") => FloatIn::ParticleAge(map),
        Some("PF_TYPE_PARTICLE_AGE_NORMALIZED") => FloatIn::ParticleAgeNorm(map),
        Some("PF_TYPE_CONTROL_POINT_COMPONENT") => FloatIn::CpComponent {
            cp: field(get(d, "m_nControlPoint"), 0.0),
            c: clampj(field(get(d, "m_nVectorComponent"), 0.0), 0.0, 2.0),
            map,
        },
        Some("PF_TYPE_PARTICLE_FLOAT") => FloatIn::ParticleFloat { f: field(get(d, "m_nScalarAttribute"), RADIUS as f64), map },
        Some("PF_TYPE_PARTICLE_NUMBER") => FloatIn::ParticleNumber(map),
        Some("PF_TYPE_PARTICLE_NUMBER_NORMALIZED") => FloatIn::ParticleNumberNorm(map),
        Some("PF_TYPE_PARTICLE_DETAIL_LEVEL") => FloatIn::Const(field(get(d, "m_flLOD0"), 0.0)),
        _ => FloatIn::Const(map.map(lit())),
    }
}

impl FloatIn {
    fn eval(&self, cx: &mut Cx, env: &Env, p: Option<&Particle>) -> f64 {
        match self {
            FloatIn::Const(v) => *v,
            FloatIn::Random { lo, hi, flip, bias } => {
                let (lo, hi) = (*lo, *hi);
                let mut x = cx.rng.float();
                if let Some((param, kind)) = bias {
                    x = bias_from(js_min(1.0, x), *param, *kind);
                }
                let v = js_min(js_max(lo + (hi - lo) * x, js_min(lo, hi)), js_max(lo, hi));
                if *flip && cx.rng.float() < 0.5 { -v } else { v }
            }
            FloatIn::CollectionAge(m) => m.map(cx.age),
            FloatIn::ParticleAge(m) => m.map(p.map(|p| cx.age - p.s[CREATED]).unwrap_or(0.0)),
            FloatIn::ParticleAgeNorm(m) => m.map(match p {
                Some(p) if p.s[LIFE] > 0.0 => (cx.age - p.s[CREATED]) / p.s[LIFE],
                _ => 0.0,
            }),
            FloatIn::CpComponent { cp, c, map } => {
                let pos = env.cp(*cp).pos;
                map.map(slot(*c).filter(|&i| i < 3).map(|i| pos[i]).unwrap_or(f64::NAN))
            }
            FloatIn::ParticleFloat { f, map } => map.map(match p {
                Some(p) => {
                    let v = sget(&p.s, *f);
                    if is_angle_field(*f) { (v * 180.0) / PI } else { v }
                }
                None => 0.0,
            }),
            FloatIn::ParticleNumber(m) => m.map(p.map(|p| p.index as f64).unwrap_or(0.0)),
            FloatIn::ParticleNumberNorm(m) => m.map(p.map(|p| p.index as f64 / js_max(1.0, cx.max)).unwrap_or(0.0)),
        }
    }
}

fn vec_of(a: Option<&Value>, d: [f64; 3]) -> [f64; 3] {
    match a.and_then(|a| a.as_array()) {
        Some(a) if a.len() >= 3 => [to_number(&a[0]), to_number(&a[1]), to_number(&a[2])],
        _ => d,
    }
}

/// A vector input (CParticleCollectionVecInput).
#[derive(Debug, Clone)]
enum VecIn {
    Const([f64; 3]),
    CpValue { cp: f64, k: [f64; 3], lit: [f64; 3] },
    Components(Box<[FloatIn; 3]>),
    Random { lo: [f64; 3], hi: [f64; 3], off: Option<(f64, [f64; 3])> },
    ParticleVector(f64),
}

fn vec_in(d: Option<&Value>, fallback: [f64; 3]) -> VecIn {
    match d {
        None | Some(Value::Null) => return VecIn::Const(fallback),
        Some(Value::Array(_)) => return VecIn::Const(vec_of(d, fallback)),
        Some(Value::Object(_)) => {}
        _ => return VecIn::Const(fallback),
    }
    let lit = || vec_of(get(d, "m_vLiteralValue"), fallback);
    let Some(ty) = get(d, "m_nType") else { return VecIn::Const(lit()) };
    match ty.as_str() {
        Some("PVEC_TYPE_LITERAL") => VecIn::Const(lit()),
        Some("PVEC_TYPE_LITERAL_COLOR") => {
            let dflt = serde_json::json!([255, 255, 255]);
            let c = Some(or(get(d, "m_LiteralColor"), &dflt));
            VecIn::Const([onum(at(c, 0)) / 255.0, onum(at(c, 1)) / 255.0, onum(at(c, 2)) / 255.0])
        }
        Some("PVEC_TYPE_CP_VALUE") => VecIn::CpValue {
            cp: field(get(d, "m_nControlPoint"), 0.0),
            k: vec_of(get(d, "m_vCPValueScale"), [1.0; 3]),
            lit: lit(),
        },
        Some("PVEC_TYPE_FLOAT_COMPONENTS") => VecIn::Components(Box::new([
            num(get(d, "m_FloatComponentX"), 0.0),
            num(get(d, "m_FloatComponentY"), 0.0),
            num(get(d, "m_FloatComponentZ"), 0.0),
        ])),
        Some(t @ ("PVEC_TYPE_RANDOM_UNIFORM" | "PVEC_TYPE_RANDOM_UNIFORM_OFFSET")) => VecIn::Random {
            lo: vec_of(get(d, "m_vRandomMin"), [0.0; 3]),
            hi: vec_of(get(d, "m_vRandomMax"), [0.0; 3]),
            off: (t == "PVEC_TYPE_RANDOM_UNIFORM_OFFSET")
                .then(|| (field(get(d, "m_nVectorAttribute"), COLOR), vec_of(get(d, "m_vVectorAttributeScale"), [1.0; 3]))),
        },
        Some("PVEC_TYPE_PARTICLE_VECTOR") => VecIn::ParticleVector(field(get(d, "m_nVectorAttribute"), COLOR)),
        _ => VecIn::Const(lit()),
    }
}

impl VecIn {
    fn eval(&self, cx: &mut Cx, env: &Env, p: Option<&Particle>) -> [f64; 3] {
        match self {
            VecIn::Const(v) => *v,
            // a control point the game does not set reads as the input's literal value
            VecIn::CpValue { cp, k, lit } => match env.find(*cp) {
                None => *lit,
                Some(c) => [c.pos[0] * k[0], c.pos[1] * k[1], c.pos[2] * k[2]],
            },
            VecIn::Components(c) => {
                let x = c[0].eval(cx, env, p);
                let y = c[1].eval(cx, env, p);
                let z = c[2].eval(cx, env, p);
                [x, y, z]
            }
            VecIn::Random { lo, hi, off } => {
                let mut v = [0.0; 3];
                for i in 0..3 {
                    v[i] = lo[i] + (hi[i] - lo[i]) * cx.rng.float();
                }
                if let (Some((attr, sc)), Some(p)) = (off, p) {
                    let a = p.v.get(*attr).unwrap_or([0.0; 3]);
                    for i in 0..3 {
                        v[i] += a[i] * sc[i];
                    }
                }
                v
            }
            VecIn::ParticleVector(f) => p.and_then(|p| p.v.get(*f)).unwrap_or([0.0; 3]),
        }
    }
}

/* ---------- the noise behind C_OP_CurlNoiseForce ---------- */

fn hash3(x: f64, y: f64, z: f64) -> f64 {
    let h = to_i32(x).wrapping_mul(374761393).wrapping_add(to_i32(y).wrapping_mul(668265263)).wrapping_add(to_i32(z).wrapping_mul(2147483647)) as u32;
    let h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    (h ^ (h >> 16)) as f64 / 4294967296.0
}
fn value_noise(x: f64, y: f64, z: f64, k: f64) -> f64 {
    let (xi, yi, zi) = (x.floor(), y.floor(), z.floor());
    let (fx, fy, fz) = (x - xi, y - yi, z - zi);
    let s = |t: f64| t * t * (3.0 - 2.0 * t);
    let (u, v, w) = (s(fx), s(fy), s(fz));
    let h = |a: f64, b: f64, c: f64| hash3(a + k * 101.0, b, c) * 2.0 - 1.0;
    let l = |a: f64, b: f64, t: f64| a + (b - a) * t;
    l(
        l(l(h(xi, yi, zi), h(xi + 1.0, yi, zi), u), l(h(xi, yi + 1.0, zi), h(xi + 1.0, yi + 1.0, zi), u), v),
        l(l(h(xi, yi, zi + 1.0), h(xi + 1.0, yi, zi + 1.0), u), l(h(xi, yi + 1.0, zi + 1.0), h(xi + 1.0, yi + 1.0, zi + 1.0), u), v),
        w,
    )
}
fn curl3(x: f64, y: f64, z: f64) -> [f64; 3] {
    let e = 0.1;
    let o = |ax: usize, a: usize| if ax == a { e } else { 0.0 };
    let d = |k: f64, ax: usize| {
        (value_noise(x + o(ax, 0), y + o(ax, 1), z + o(ax, 2), k) - value_noise(x - o(ax, 0), y - o(ax, 1), z - o(ax, 2), k)) / (2.0 * e)
    };
    [d(2.0, 1) - d(1.0, 2), d(0.0, 2) - d(2.0, 0), d(1.0, 0) - d(0.0, 1)]
}

/* ---------- functions ---------- */

/// Whether an operator runs while the system is alive (the end cap, when it dies, is never played here).
fn runs_alive(op: &Value) -> bool {
    let o = Some(op);
    !s_eq(get(o, "m_nOpEndCapState"), "PARTICLE_ENDCAP_ENDCAP_ON") && !truthy(get(o, "m_bDisableOperator"))
}

#[derive(Debug, Clone, Copy)]
enum SetMethod {
    ScaleInitial,
    AddInitial,
    ScaleCurrent,
    AddCurrent,
    RampCurrent,
    Set,
}

fn set_method(v: Option<&Value>) -> SetMethod {
    match v.and_then(|v| v.as_str()) {
        Some("PARTICLE_SET_SCALE_INITIAL_VALUE") => SetMethod::ScaleInitial,
        Some("PARTICLE_SET_ADD_TO_INITIAL_VALUE") => SetMethod::AddInitial,
        Some("PARTICLE_SET_SCALE_CURRENT_VALUE") => SetMethod::ScaleCurrent,
        Some("PARTICLE_SET_ADD_TO_CURRENT_VALUE") => SetMethod::AddCurrent,
        Some("PARTICLE_SET_RAMP_CURRENT_VALUE") => SetMethod::RampCurrent,
        _ => SetMethod::Set,
    }
}

fn apply_set(m: SetMethod, value: f64, initial: f64, current: f64, dt: f64) -> f64 {
    match m {
        SetMethod::ScaleInitial => value * initial,
        SetMethod::AddInitial => value + initial,
        SetMethod::ScaleCurrent => value * current,
        SetMethod::AddCurrent => value + current,
        SetMethod::RampCurrent => current + value * dt,
        SetMethod::Set => value,
    }
}

fn class(d: &Value) -> Option<&str> {
    get(Some(d), "_class").and_then(|v| v.as_str())
}

#[derive(Debug, Clone)]
enum Emitter {
    Instant { count: FloatIn, start: FloatIn, done: bool },
    Continuous { rate: FloatIn, dur: FloatIn, start: FloatIn, acc: f64 },
}

fn make_emitter(d: &Value) -> Option<Emitter> {
    let o = Some(d);
    match class(d)? {
        "C_OP_InstantaneousEmitter" => Some(Emitter::Instant {
            count: num(get(o, "m_nParticlesToEmit"), 100.0),
            start: num(get(o, "m_flStartTime"), 0.0),
            done: false,
        }),
        "C_OP_ContinuousEmitter" => Some(Emitter::Continuous {
            rate: num(get(o, "m_flEmitRate"), 100.0),
            dur: num(get(o, "m_flEmissionDuration"), 0.0),
            start: num(get(o, "m_flStartTime"), 0.0),
            acc: 0.0,
        }),
        _ => None,
    }
}

impl Emitter {
    fn reset(&mut self) {
        match self {
            Emitter::Instant { done, .. } => *done = false,
            Emitter::Continuous { acc, .. } => *acc = 0.0,
        }
    }
    fn emit(&mut self, cx: &mut Cx, env: &Env, t0: f64, t1: f64, out: &mut Vec<f64>) {
        match self {
            Emitter::Instant { count, start, done } => {
                if *done {
                    return;
                }
                let at = start.eval(cx, env, None);
                if at > t1 {
                    return;
                }
                *done = true;
                let n = js_max(0.0, count.eval(cx, env, None).floor());
                let mut i = 0.0;
                // (capped: particles.js would never finish an infinite count)
                while i < n && i < 1e7 {
                    out.push(js_max(at, t0));
                    i += 1.0;
                }
            }
            Emitter::Continuous { rate, dur, start, acc } => {
                let st = start.eval(cx, env, None);
                let du = dur.eval(cx, env, None);
                let a = js_max(t0, st);
                let b = if du > 0.0 { js_min(t1, st + du) } else { t1 };
                if b <= a {
                    return;
                }
                let r = js_max(0.0, rate.eval(cx, env, None));
                let before = *acc;
                *acc += r * (b - a);
                let n = acc.floor() - before.floor();
                let mut i = 0.0;
                while i < n && i < 1e7 {
                    out.push(a + ((i + 1.0) / (n + 1.0)) * (b - a));
                    i += 1.0;
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
enum Init {
    Sphere { r_min: FloatIn, r_max: FloatIn, s_min: FloatIn, s_max: FloatIn, l_min: VecIn, l_max: VecIn, bias: VecIn, abs: [f64; 3], cp: f64, local: bool, exp: f64 },
    Box { lo: VecIn, hi: VecIn, cp: f64, local: bool },
    Float { out: f64, value: FloatIn, method: SetMethod, lo: f64, hi: f64 },
    Vec { out: f64, value: VecIn, method: SetMethod },
    PositionOffset { lo: VecIn, hi: VecIn, local: bool, prop: bool, cp: f64 },
    RandomSequence { lo: f64, hi: f64 },
    YawFlip { pct: f64 },
    RingWave { radius: FloatIn, thick: FloatIn, per_orbit: FloatIn, s_min: FloatIn, s_max: FloatIn, even: bool, xy_only: bool, cp: f64, orbit: f64 },
    VelocityRandom { lo: VecIn, hi: VecIn, s_min: FloatIn, s_max: FloatIn, cp: f64, ignore_dt: bool },
    LifeTime { lo: f64, hi: f64 },
    Radius { lo: f64, hi: f64 },
    Alpha { lo: f64, hi: f64 },
    Rotation { lo: f64, hi: f64, off: f64, f: f64 },
}

fn add_unsupported(set: &mut BTreeSet<String>, d: &Value) {
    set.insert(class(d).unwrap_or("undefined").to_owned());
}

fn transform_cp(o: Option<&Value>) -> Option<&Value> {
    nn(get(nn(get(o, "m_TransformInput")), "m_nControlPoint"))
}

fn make_initializer(d: &Value, unsupported: &mut BTreeSet<String>) -> Option<Init> {
    let o = Some(d);
    let g = |k: &str| get(o, k);
    Some(match class(d).unwrap_or("") {
        "C_INIT_CreateWithinSphereTransform" | "C_INIT_CreateWithinSphere" => Init::Sphere {
            r_min: num(g("m_fRadiusMin"), 0.0),
            r_max: num(g("m_fRadiusMax"), 0.0),
            s_min: num(g("m_fSpeedMin"), 0.0),
            s_max: num(g("m_fSpeedMax"), 0.0),
            l_min: vec_in(g("m_LocalCoordinateSystemSpeedMin"), [0.0; 3]),
            l_max: vec_in(g("m_LocalCoordinateSystemSpeedMax"), [0.0; 3]),
            bias: vec_in(g("m_vecDistanceBias"), [1.0; 3]),
            abs: vec_of(g("m_vecDistanceBiasAbs"), [0.0; 3]),
            cp: match transform_cp(o).or_else(|| nn(g("m_nControlPointNumber"))) {
                Some(v) => raw_cp(Some(v)),
                None => 0.0,
            },
            local: truthy(g("m_bLocalCoords")),
            exp: field(g("m_fSpeedRandExp"), 1.0),
        },
        "C_INIT_CreateWithinBox" => Init::Box {
            lo: vec_in(g("m_vecMin"), [0.0; 3]),
            hi: vec_in(g("m_vecMax"), [0.0; 3]),
            cp: field(g("m_nControlPointNumber"), 0.0),
            local: truthy(g("m_bLocalSpace")),
        },
        "C_INIT_InitFloat" => {
            let out = field(g("m_nOutputField"), RADIUS as f64);
            let value = num(g("m_InputValue"), 0.0);
            if is_vector_field(out) {
                return None;
            }
            let (lo, hi) = set_range(out);
            Init::Float { out, value, method: set_method(g("m_nSetMethod")), lo, hi }
        }
        "C_INIT_InitVec" => Init::Vec { out: field(g("m_nOutputField"), COLOR), value: vec_in(g("m_InputValue"), [0.0; 3]), method: set_method(g("m_nSetMethod")) },
        "C_INIT_PositionOffset" => Init::PositionOffset {
            lo: vec_in(g("m_OffsetMin"), [0.0; 3]),
            hi: vec_in(g("m_OffsetMax"), [0.0; 3]),
            local: truthy(g("m_bLocalCoords")),
            prop: truthy(g("m_bProportional")),
            cp: transform_cp(o).map(|v| raw_cp(Some(v))).unwrap_or(0.0),
        },
        "C_INIT_RandomSequence" => Init::RandomSequence { lo: field(g("m_nSequenceMin"), 0.0), hi: field(g("m_nSequenceMax"), 0.0) },
        "C_INIT_RandomYawFlip" => Init::YawFlip { pct: field(g("m_flPercent"), 0.5) },
        "C_INIT_RingWave" => Init::RingWave {
            radius: num(g("m_flInitialRadius"), 0.0),
            thick: num(g("m_flThickness"), 0.0),
            per_orbit: num(g("m_flParticlesPerOrbit"), -1.0),
            s_min: num(g("m_flInitialSpeedMin"), 0.0),
            s_max: num(g("m_flInitialSpeedMax"), 0.0),
            even: truthy(g("m_bEvenDistribution")),
            xy_only: g("m_bXYVelocityOnly") != Some(&Value::Bool(false)),
            cp: transform_cp(o).map(|v| raw_cp(Some(v))).unwrap_or(0.0),
            orbit: 0.0,
        },
        "C_INIT_VelocityRandom" => Init::VelocityRandom {
            lo: vec_in(g("m_LocalCoordinateSystemSpeedMin"), [0.0; 3]),
            hi: vec_in(g("m_LocalCoordinateSystemSpeedMax"), [0.0; 3]),
            s_min: num(g("m_fSpeedMin"), 0.0),
            s_max: num(g("m_fSpeedMax"), 0.0),
            cp: field(g("m_nControlPointNumber"), 0.0),
            ignore_dt: truthy(g("m_bIgnoreDT")),
        },
        "C_INIT_RandomLifeTime" => Init::LifeTime { lo: field(g("m_fLifetimeMin"), 0.0), hi: field(g("m_fLifetimeMax"), 0.0) },
        "C_INIT_RandomRadius" => Init::Radius { lo: field(g("m_flRadiusMin"), 1.0), hi: field(g("m_flRadiusMax"), 1.0) },
        "C_INIT_RandomAlpha" => Init::Alpha { lo: field(g("m_nAlphaMin"), 255.0), hi: field(g("m_nAlphaMax"), 255.0) },
        "C_INIT_RandomRotation" => Init::Rotation {
            lo: field(g("m_flDegreesMin"), 0.0),
            hi: field(g("m_flDegreesMax"), 360.0),
            off: field(g("m_flDegrees"), 0.0),
            f: field(g("m_nFieldOutput"), ROLL as f64),
        },
        _ => {
            add_unsupported(unsupported, d);
            return None;
        }
    })
}

fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

impl Init {
    fn reset(&mut self) {
        if let Init::RingWave { orbit, .. } = self {
            *orbit = 0.0;
        }
    }
    fn run(&mut self, cx: &mut Cx, env: &Env, p: &mut Particle) {
        match self {
            Init::Sphere { r_min, r_max, s_min, s_max, l_min, l_max, bias, abs, cp, local, exp } => {
                let [rx, ry, rz, frac] = unit_ball(&mut cx.rng);
                let mut r = [rx, ry, rz];
                for i in 0..3 {
                    if tn(abs[i]) {
                        r[i] = r[i].abs();
                    }
                }
                let b = bias.eval(cx, env, Some(p));
                let mut dir = [r[0] * b[0], r[1] * b[1], r[2] * b[2]];
                let l = or1(js_hypot(&dir));
                dir = dir.map(|x| x / l);
                let c = env.cp(*cp);
                if *local {
                    dir = rotate(&c.rot, dir);
                }
                let a0 = r_min.eval(cx, env, Some(p));
                let a1 = r_max.eval(cx, env, Some(p));
                let a2 = r_min.eval(cx, env, Some(p));
                let dist = a0 + (a1 - a2) * frac;
                let pos = [c.pos[0] + dir[0] * dist, c.pos[1] + dir[1] * dist, c.pos[2] + dir[2] * dist];
                let b0 = s_min.eval(cx, env, Some(p));
                let b1 = s_max.eval(cx, env, Some(p));
                let b2 = s_min.eval(cx, env, Some(p));
                let speed = b0 + (b1 - b2) * js_pow(cx.rng.float(), *exp);
                let lo = l_min.eval(cx, env, Some(p));
                let hi = l_max.eval(cx, env, Some(p));
                let mut ls = [0.0; 3];
                for i in 0..3 {
                    ls[i] = lo[i] + (hi[i] - lo[i]) * cx.rng.float();
                }
                let ls = rotate(&c.rot, ls);
                let vel = [dir[0] * speed + ls[0], dir[1] * speed + ls[1], dir[2] * speed + ls[2]];
                p.v.set(POS, pos);
                p.v.set(PREV, [pos[0] - vel[0] * STEP, pos[1] - vel[1] * STEP, pos[2] - vel[2] * STEP]);
            }
            Init::Box { lo, hi, cp, local } => {
                let a = lo.eval(cx, env, Some(p));
                let b = hi.eval(cx, env, Some(p));
                let mut off = [0.0; 3];
                for i in 0..3 {
                    off[i] = a[i] + (b[i] - a[i]) * cx.rng.float();
                }
                let c = env.cp(*cp);
                if *local {
                    off = rotate(&c.rot, off);
                }
                let pos = add3(c.pos, off);
                p.v.set(POS, pos);
                p.v.set(PREV, pos);
            }
            Init::Float { out, value, method, lo, hi } => {
                let mut v = value.eval(cx, env, Some(p));
                if is_angle_field(*out) {
                    v = (v * PI) / 180.0;
                }
                let cur = sget(&p.s, *out);
                sset(&mut p.s, *out, clampj(apply_set(*method, v, cur, cur, STEP), *lo, *hi));
            }
            Init::Vec { out, value, method } => {
                let v = value.eval(cx, env, Some(p));
                let cur = *p.v.vector(*out);
                p.v.set(*out, [0, 1, 2].map(|i| apply_set(*method, v[i], cur[i], cur[i], STEP)));
            }
            Init::PositionOffset { lo, hi, local, prop, cp } => {
                let a = lo.eval(cx, env, Some(p));
                let b = hi.eval(cx, env, Some(p));
                let mut off = [0.0; 3];
                for i in 0..3 {
                    off[i] = a[i] + (b[i] - a[i]) * cx.rng.float();
                }
                if *prop {
                    off = off.map(|x| x * p.s[RADIUS]);
                }
                if *local {
                    off = rotate(&env.cp(*cp).rot, off);
                }
                for f in [POS, PREV] {
                    let v = p.v.vector(f);
                    for i in 0..3 {
                        v[i] += off[i];
                    }
                }
            }
            Init::RandomSequence { lo, hi } => p.s[SEQ] = *lo + (cx.rng.float() * (*hi - *lo + 1.0)).floor(),
            Init::YawFlip { pct } => {
                if cx.rng.float() < *pct {
                    p.s[YAW] += PI;
                }
            }
            Init::RingWave { radius, thick, per_orbit, s_min, s_max, even, xy_only, cp, orbit } => {
                *orbit += 1.0;
                let t = unit_ball(&mut cx.rng);
                let th = thick.eval(cx, env, Some(p));
                let r = radius.eval(cx, env, Some(p));
                let po = per_orbit.eval(cx, env, None);
                let ang = if *even {
                    *orbit * ((PI * 2.0) / js_max(1.0, if po == -1.0 { cx.count as f64 } else { po }))
                } else {
                    *orbit * (cx.rng.float() * PI * 2.0)
                };
                let c = env.cp(*cp);
                let ring = rotate(&c.rot, [r * ang.cos() + t[0] * th, r * ang.sin() + t[1] * th, t[2] * th]);
                let pos = add3(c.pos, ring);
                let l = or1(js_hypot(&ring));
                let b0 = s_min.eval(cx, env, Some(p));
                let b1 = s_max.eval(cx, env, Some(p));
                let b2 = s_min.eval(cx, env, Some(p));
                let speed = b0 + (b1 - b2) * cx.rng.float();
                let mut prev = [0, 1, 2].map(|i| pos[i] - (ring[i] / l) * speed * STEP);
                if *xy_only {
                    prev[2] = pos[2];
                }
                p.v.set(POS, pos);
                p.v.set(PREV, prev);
            }
            Init::VelocityRandom { lo, hi, s_min, s_max, cp, ignore_dt } => {
                let a = lo.eval(cx, env, Some(p));
                let b = hi.eval(cx, env, Some(p));
                let mut r = [0.0; 3];
                for i in 0..3 {
                    r[i] = a[i] + (b[i] - a[i]) * cx.rng.float();
                }
                let mut v = rotate(&env.cp(*cp).rot, r);
                let s0 = s_min.eval(cx, env, Some(p));
                let s1 = s_max.eval(cx, env, Some(p));
                if tn(s0) || tn(s1) {
                    let [x, y, z, _] = unit_ball(&mut cx.rng);
                    let l = or1(js_hypot(&[x, y, z]));
                    let sp = s0 + (s1 - s0) * cx.rng.float();
                    v = [v[0] + (x / l) * sp, v[1] + (y / l) * sp, v[2] + (z / l) * sp];
                }
                let k = if *ignore_dt { 1.0 } else { STEP };
                let prev = p.v.vector(PREV);
                for i in 0..3 {
                    prev[i] -= v[i] * k;
                }
            }
            Init::LifeTime { lo, hi } => p.s[LIFE] = *lo + (*hi - *lo) * cx.rng.float(),
            Init::Radius { lo, hi } => p.s[RADIUS] = *lo + (*hi - *lo) * cx.rng.float(),
            Init::Alpha { lo, hi } => p.s[ALPHA] = (*lo + (*hi - *lo) * cx.rng.float()) / 255.0,
            Init::Rotation { lo, hi, off, f } => {
                let v = ((*off + *lo + (*hi - *lo) * cx.rng.float()) * PI) / 180.0;
                sset(&mut p.s, *f, v);
            }
        }
    }
}

#[derive(Debug, Clone)]
enum Op {
    Decay,
    Movement { gravity: VecIn, drag: FloatIn },
    SetFloat { out: f64, value: FloatIn, lerp: FloatIn, method: SetMethod, lo: f64, hi: f64, to_rad: bool },
    SetVec { out: f64, value: VecIn, lerp: FloatIn, method: SetMethod, clamp: bool },
    Ramp { f: f64, rate: f64, st: f64, et: f64 },
    InterpolateRadius { st: f64, et: f64, s0: FloatIn, s1: FloatIn, ease: bool, bias: f64 },
    ColorInterpolate { fade: [f64; 3], st: f64, et: f64, out: f64, ease: bool },
    Spin,
}

fn make_operator(d: &Value, unsupported: &mut BTreeSet<String>) -> Option<Op> {
    if !runs_alive(d) {
        return None;
    }
    let o = Some(d);
    let g = |k: &str| get(o, k);
    Some(match class(d).unwrap_or("") {
        "C_OP_Decay" => Op::Decay,
        "C_OP_BasicMovement" => Op::Movement { gravity: vec_in(g("m_Gravity"), [0.0; 3]), drag: num(g("m_fDrag"), 0.0) },
        "C_OP_SetFloat" => {
            let out = field(g("m_nOutputField"), RADIUS as f64);
            let value = num(g("m_InputValue"), 0.0);
            let lerp = num(g("m_Lerp"), 1.0);
            let method = set_method(g("m_nSetMethod"));
            if is_vector_field(out) {
                return None;
            }
            let (lo, hi) = set_range(out);
            let to_rad = is_angle_field(out) && !matches!(method, SetMethod::ScaleInitial | SetMethod::ScaleCurrent);
            Op::SetFloat { out, value, lerp, method, lo, hi, to_rad }
        }
        "C_OP_SetVec" => {
            let out = field(g("m_nOutputField"), COLOR);
            Op::SetVec { out, value: vec_in(g("m_InputValue"), [0.0; 3]), lerp: num(g("m_Lerp"), 1.0), method: set_method(g("m_nSetMethod")), clamp: out == COLOR || out == GLOW }
        }
        "C_OP_RampScalarLinearSimple" => Op::Ramp {
            f: field(g("m_nField"), ALPHA as f64),
            rate: field(g("m_Rate"), 0.0),
            st: field(g("m_flStartTime"), 0.0),
            et: field(g("m_flEndTime"), 1.0),
        },
        "C_OP_InterpolateRadius" => {
            let st = field(g("m_flStartTime"), 0.0);
            let et = field(g("m_flEndTime"), 1.0);
            let s0 = num(g("m_flStartScale"), 1.0);
            let s1 = num(g("m_flEndScale"), 1.0);
            let b = field(g("m_flBias"), 0.0);
            if et <= st {
                return None;
            }
            Op::InterpolateRadius { st, et, s0, s1, ease: truthy(g("m_bEaseInAndOut")), bias: if tn(b) { b } else { 0.5 } }
        }
        "C_OP_ColorInterpolate" => {
            let dflt = serde_json::json!([255, 255, 255]);
            let c = Some(or(g("m_ColorFade"), &dflt));
            let fade = [onum(at(c, 0)) / 255.0, onum(at(c, 1)) / 255.0, onum(at(c, 2)) / 255.0];
            let st = field(g("m_flFadeStartTime"), 0.0);
            let et = field(g("m_flFadeEndTime"), 1.0);
            if et == st {
                return None;
            }
            Op::ColorInterpolate { fade, st, et, out: field(g("m_nFieldOutput"), COLOR), ease: truthy(g("m_bEaseInOut")) }
        }
        "C_OP_SpinUpdate" => Op::Spin,
        // the control points of a map effect never move
        "C_OP_PositionLock" | "C_OP_EndCapTimedDecay" | "C_OP_LerpEndCapScalar" => return None,
        _ => {
            add_unsupported(unsupported, d);
            return None;
        }
    })
}

impl Op {
    fn run(&self, cx: &mut Cx, env: &Env, p: &mut Particle) {
        match self {
            Op::Decay => {
                if cx.age - p.s[CREATED] >= p.s[LIFE] {
                    p.dead = true;
                }
            }
            Op::Movement { .. } => {}
            Op::SetFloat { out, value, lerp, method, lo, hi, to_rad } => {
                let mut v = value.eval(cx, env, Some(p));
                if *to_rad {
                    v = (v * PI) / 180.0;
                }
                let cur = sget(&p.s, *out);
                let target = clampj(apply_set(*method, v, sget(&p.init, *out), cur, STEP), *lo, *hi);
                let l = clampj(lerp.eval(cx, env, Some(p)), 0.0, 1.0);
                sset(&mut p.s, *out, cur + (target - cur) * l);
            }
            Op::SetVec { out, value, lerp, method, clamp } => {
                let v = value.eval(cx, env, Some(p));
                let cur = *p.v.vector(*out);
                let init = p.init_v.get(*out).unwrap_or(cur);
                let l = clampj(lerp.eval(cx, env, Some(p)), 0.0, 1.0);
                let c = p.v.vector(*out);
                for i in 0..3 {
                    let mut t = apply_set(*method, v[i], init[i], c[i], STEP);
                    if *clamp {
                        t = clampj(t, 0.0, 1.0);
                    }
                    c[i] = c[i] + (t - c[i]) * l;
                }
            }
            Op::Ramp { f, rate, st, et } => {
                let age = cx.age - p.s[CREATED];
                if age >= *st && age <= *et {
                    let v = sget(&p.s, *f);
                    sset(&mut p.s, *f, v + rate * STEP);
                }
            }
            Op::InterpolateRadius { st, et, s0, s1, ease, bias } => {
                let life = p.s[LIFE];
                if !(life > 0.0) {
                    return;
                }
                let t = (cx.age - p.s[CREATED]) / life;
                let frac = STEP / life;
                if t < *st || t > *et + frac {
                    return;
                }
                let mut k = (t - st) / (et - st);
                if *ease {
                    k = k * k * (3.0 - 2.0 * k);
                } else if *bias != 0.5 {
                    k = k / ((1.0 - k) * (1.0 / bias - 2.0) + 1.0);
                }
                let a = s0.eval(cx, env, Some(p));
                let b = s1.eval(cx, env, Some(p));
                p.s[RADIUS] = p.init[RADIUS] * clampj(a + (b - a) * k, js_min(a, b), js_max(a, b));
            }
            Op::ColorInterpolate { fade, st, et, out, ease } => {
                let life = p.s[LIFE];
                if !(life > 0.0) {
                    return;
                }
                let mut k = clampj(((cx.age - p.s[CREATED]) / life - st) / (et - st), 0.0, 1.0);
                if *ease {
                    k = k * k * (3.0 - 2.0 * k);
                }
                let init = match p.init_v.get(*out) {
                    Some(v) => v,
                    None => *p.v.vector(*out),
                };
                let cur = p.v.vector(*out);
                for i in 0..3 {
                    cur[i] = init[i] + (fade[i] - init[i]) * k;
                }
            }
            Op::Spin => p.s[ROLL] += p.s[ROLL_SPEED] * STEP,
        }
    }
}

#[derive(Debug, Clone)]
enum Force {
    Curl { freq: VecIn, scale: VecIn, off: VecIn, rate: VecIn },
    Attract { comp: [f64; 3], amount: FloatIn, min_dist: FloatIn, falloff: f64, cp: f64 },
    LocalAccel { accel: VecIn, cp: f64 },
}

fn make_force(d: &Value, unsupported: &mut BTreeSet<String>) -> Option<Force> {
    if !runs_alive(d) {
        return None;
    }
    let o = Some(d);
    let g = |k: &str| get(o, k);
    Some(match class(d).unwrap_or("") {
        "C_OP_CurlNoiseForce" => Force::Curl {
            freq: vec_in(g("m_vecNoiseFreq"), [0.02; 3]),
            scale: vec_in(g("m_vecNoiseScale"), [1000.0; 3]),
            off: vec_in(g("m_vecOffset"), [0.0; 3]),
            rate: vec_in(g("m_vecOffsetRate"), [0.0; 3]),
        },
        "C_OP_AttractToControlPoint" => Force::Attract {
            comp: vec_of(g("m_vecComponentScale"), [1.0; 3]),
            amount: num(g("m_fForceAmount"), 100.0),
            min_dist: num(g("m_fMinimumDistance"), 0.0),
            falloff: field(g("m_fFalloffPower"), 2.0),
            cp: transform_cp(o).map(|v| raw_cp(Some(v))).unwrap_or(0.0),
        },
        "C_OP_LocalAccelerationForce" => Force::LocalAccel { accel: vec_in(g("m_vecAccel"), [0.0; 3]), cp: field(g("m_nCP"), 0.0) },
        _ => {
            add_unsupported(unsupported, d);
            return None;
        }
    })
}

impl Force {
    fn eval(&self, cx: &mut Cx, env: &Env, p: &Particle) -> [f64; 3] {
        match self {
            Force::Curl { freq, scale, off, rate } => {
                let f = freq.eval(cx, env, Some(p));
                let k = scale.eval(cx, env, Some(p));
                let o = off.eval(cx, env, Some(p));
                let r = rate.eval(cx, env, Some(p));
                let pos = p.vec(POS);
                let c = curl3(o[0] + cx.age * r[0] + pos[0] * f[0], o[1] + cx.age * r[1] + pos[1] * f[1], o[2] + cx.age * r[2] + pos[2] * f[2]);
                [c[0] * k[0], c[1] * k[1], c[2] * k[2]]
            }
            Force::Attract { comp, amount, min_dist, falloff, cp } => {
                let c = env.cp(*cp);
                let pos = p.vec(POS);
                let diff = [pos[0] - c.pos[0], pos[1] - c.pos[1], pos[2] - c.pos[2]];
                let mut dist = js_hypot(&diff);
                if dist < min_dist.eval(cx, env, Some(p)) {
                    dist = 1.0;
                }
                if dist <= 1e-6 {
                    return [0.0; 3];
                }
                let mag = (amount.eval(cx, env, Some(p)) / dist) * js_pow(dist, -falloff);
                let sc = rotate(&c.rot, *comp);
                [0, 1, 2].map(|i| -diff[i] * mag * sc[i])
            }
            Force::LocalAccel { accel, cp } => {
                let a = accel.eval(cx, env, None);
                rotate(&env.cp(*cp).rot, a)
            }
        }
    }
}

/* ---------- one particle system ---------- */

#[derive(Debug, Clone)]
struct Constants {
    radius: f64,
    life: f64,
    roll: f64,
    roll_speed: f64,
    seq: f64,
    color: [f64; 3],
    alpha: f64,
}

#[derive(Debug, Clone)]
struct System {
    serial: u32,
    seed: u32,
    cx: Cx,
    unsupported: BTreeSet<String>,
    constants: Constants,
    emitters: Vec<Emitter>,
    initializers: Vec<Init>,
    operators: Vec<Op>,
    forces: Vec<Force>,
    renderers: Vec<Value>,
    particles: Vec<Particle>,
    next_id: f64,
}

impl System {
    fn new(def: &Value, seed: u32, serial: u32) -> System {
        let d = Some(def);
        let mut unsupported = BTreeSet::new();
        let dflt = serde_json::json!([255, 255, 255, 255]);
        let cc = Some(or(get(d, "m_ConstantColor"), &dflt));
        let constants = Constants {
            radius: field(get(d, "m_flConstantRadius"), 5.0),
            life: field(get(d, "m_flConstantLifespan"), 1.0),
            roll: field(get(d, "m_flConstantRotation"), 0.0),
            roll_speed: field(get(d, "m_flConstantRotationSpeed"), 0.0),
            seq: field(get(d, "m_nConstantSequenceNumber"), 0.0),
            color: [onum(at(cc, 0)) / 255.0, onum(at(cc, 1)) / 255.0, onum(at(cc, 2)) / 255.0],
            alpha: nn(at(cc, 3)).map(to_number).unwrap_or(255.0) / 255.0,
        };
        let emitters = list(get(d, "m_Emitters")).iter().filter_map(make_emitter).collect();
        let initializers = list(get(d, "m_Initializers")).iter().filter(|x| runs_alive(x)).filter_map(|x| make_initializer(x, &mut unsupported)).collect();
        let operators = list(get(d, "m_Operators")).iter().filter_map(|x| make_operator(x, &mut unsupported)).collect();
        let forces = list(get(d, "m_ForceGenerators")).iter().filter_map(|x| make_force(x, &mut unsupported)).collect();
        let renderers = list(get(d, "m_Renderers")).iter().filter(|r| !truthy(get(Some(r), "m_bDisableOperator"))).cloned().collect();
        let mut s = System {
            serial,
            seed,
            cx: Cx { age: 0.0, rng: Rng(0), max: js_max(1.0, field(get(d, "m_nMaxParticles"), 1000.0)), count: 0 },
            unsupported,
            constants,
            emitters,
            initializers,
            operators,
            forces,
            renderers,
            particles: vec![],
            next_id: 0.0,
        };
        s.reset();
        s
    }

    fn reset(&mut self) {
        self.particles.clear();
        self.cx.age = 0.0;
        self.next_id = 0.0;
        let seed = (self.seed as i32).wrapping_mul(7919) as i64 + self.serial as i64 * 104729;
        self.cx.rng = Rng(seed.rem_euclid(1 << 32) as u32);
        for e in &mut self.emitters {
            e.reset();
        }
        for i in &mut self.initializers {
            i.reset();
        }
    }

    fn spawn(&mut self, at: f64, env: &Env) {
        if self.particles.len() as f64 >= self.cx.max {
            return;
        }
        let c = &self.constants;
        let mut s = [0.0; NS];
        s[RADIUS] = c.radius;
        s[LIFE] = c.life;
        s[ROLL] = c.roll;
        s[ROLL_SPEED] = c.roll_speed;
        s[SEQ] = c.seq;
        s[ALPHA] = c.alpha;
        s[ALPHA2] = 1.0;
        s[CREATED] = at;
        s[ID] = self.next_id;
        self.next_id += 1.0;
        s[TRAIL] = 0.1;
        let mut p = Particle { s, v: VMap::default(), init: [0.0; NS], init_v: VMap::default(), index: self.particles.len(), dead: false };
        p.v.set(COLOR, c.color);
        let cp0 = env.cp(0.0).pos;
        p.v.set(POS, cp0);
        p.v.set(PREV, cp0);
        // initializers read the creation time as the system's time
        let saved = self.cx.age;
        self.cx.age = at;
        self.cx.count = self.particles.len();
        for init in &mut self.initializers {
            init.run(&mut self.cx, env, &mut p);
        }
        self.cx.age = saved;
        p.init = p.s;
        p.init_v = p.v.clone();
        self.particles.push(p);
    }

    fn step(&mut self, dt: f64, env: &Env) {
        let t0 = self.cx.age;
        let t1 = t0 + dt;
        let mut births = vec![];
        for e in &mut self.emitters {
            e.emit(&mut self.cx, env, t0, t1, &mut births);
        }
        self.cx.age = t1;
        for at in births {
            self.spawn(at, env);
        }
        let System { cx, operators, forces, particles, .. } = self;
        cx.count = particles.len();
        for op in operators.iter() {
            if let Op::Movement { gravity, drag } = op {
                let g = gravity.eval(cx, env, None);
                let k = js_pow(1.0 - clampj(drag.eval(cx, env, None), 0.0, 0.999999), dt * 30.0);
                for p in particles.iter_mut() {
                    let mut f = [0.0; 3];
                    for fo in forces.iter() {
                        let v = fo.eval(cx, env, p);
                        f[0] += v[0];
                        f[1] += v[1];
                        f[2] += v[2];
                    }
                    let acc = add3(g, f);
                    let mut pos = p.vec(POS);
                    let mut prev = p.vec(PREV);
                    for i in 0..3 {
                        let step = (pos[i] - prev[i]) * k + acc[i] * dt * dt;
                        prev[i] = pos[i];
                        pos[i] += step;
                    }
                    p.v.set(POS, pos);
                    p.v.set(PREV, prev);
                }
            } else {
                for p in particles.iter_mut() {
                    op.run(cx, env, p);
                }
            }
        }
        particles.retain(|p| !p.dead);
        for (i, p) in particles.iter_mut().enumerate() {
            p.index = i;
        }
    }
}

/* ---------- drawing (the renderers' state) ---------- */

fn blend_alpha_factor(s: Option<&str>) -> Option<f64> {
    Some(match s? {
        "PARTICLE_OUTPUT_BLEND_MODE_ALPHA" => 1.0,
        "PARTICLE_OUTPUT_BLEND_MODE_ADD" => 0.0,
        "PARTICLE_OUTPUT_BLEND_MODE_BLEND_ADD" => -1.0,
        "PARTICLE_OUTPUT_BLEND_MODE_HALF_BLEND_ADD" => 0.5,
        "PARTICLE_OUTPUT_BLEND_MODE_NEG_HALF_BLEND_ADD" => -0.5,
        _ => return None,
    })
}
fn channels(s: Option<&str>) -> Option<i32> {
    Some(match s? {
        "SPRITECARD_TEXTURE_CHANNEL_MIX_RGB" => 0,
        "SPRITECARD_TEXTURE_CHANNEL_MIX_RGBA" => 1,
        "SPRITECARD_TEXTURE_CHANNEL_MIX_A" => 2,
        "SPRITECARD_TEXTURE_CHANNEL_MIX_RGB_A" => 3,
        "SPRITECARD_TEXTURE_CHANNEL_MIX_RGB_ALPHAMASK" => 4,
        "SPRITECARD_TEXTURE_CHANNEL_MIX_RGB_RGBMASK" => 5,
        "SPRITECARD_TEXTURE_CHANNEL_MIX_RGBA_RGBALPHA" => 6,
        "SPRITECARD_TEXTURE_CHANNEL_MIX_A_RGBALPHA" => 7,
        "SPRITECARD_TEXTURE_CHANNEL_MIX_RGB_A_RGBALPHA" => 8,
        _ => return None,
    })
}
fn layer_blend(s: Option<&str>) -> Option<i32> {
    Some(match s? {
        "SPRITECARD_TEXTURE_BLEND_MULTIPLY" => 0,
        "SPRITECARD_TEXTURE_BLEND_MOD2X" => 1,
        "SPRITECARD_TEXTURE_BLEND_REPLACE" => 2,
        "SPRITECARD_TEXTURE_BLEND_ADD" => 3,
        "SPRITECARD_TEXTURE_BLEND_SUBTRACT" => 4,
        "SPRITECARD_TEXTURE_BLEND_AVERAGE" => 5,
        "SPRITECARD_TEXTURE_BLEND_LUMINANCE" => 6,
        _ => return None,
    })
}
fn layer_effect(s: Option<&str>) -> Option<i32> {
    Some(match s? {
        "SPRITECARD_TEXTURE_ZOOM" => 1,
        "SPRITECARD_TEXTURE_1D_COLOR_LOOKUP" => 2,
        "SPRITECARD_TEXTURE_UVDISTORTION" => 3,
        "SPRITECARD_TEXTURE_UVDISTORTION_ZOOM" => 4,
        _ => return None,
    })
}

/// ToUint8 (a Uint8Array store: wraps, does not clamp)
fn to_u8(x: f64) -> u8 {
    if !x.is_finite() {
        return 0;
    }
    (x.trunc().rem_euclid(256.0)) as u8
}

/// A colour ramp (m_bReplaceTextureWithGradient) as a 256 x 1 sRGB RGBA8 texture.
pub fn gradient_texture(g: Option<&Value>) -> Vec<u8> {
    let mut stops: Vec<&Value> = list(Some(or(get(g, "m_Stops"), &Value::Null))).iter().collect();
    let pos = |s: &Value| onum(get(Some(s), "m_flPosition"));
    stops.sort_by(|a, b| {
        let d = pos(a) - pos(b);
        if d < 0.0 {
            std::cmp::Ordering::Less
        } else if d > 0.0 {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    let col = |s: &Value, j: usize| onum(at(get(Some(s), "m_Color"), j));
    let mut data = vec![0u8; 256 * 4];
    for i in 0..256 {
        let x = i as f64 / 255.0;
        let mut c = [255.0, 255.0, 255.0];
        if let (Some(first), Some(last)) = (stops.first(), stops.last()) {
            if x <= pos(first) {
                c = [0, 1, 2].map(|j| col(first, j));
            } else if x >= pos(last) {
                c = [0, 1, 2].map(|j| col(last, j));
            } else {
                for k in 0..stops.len() - 1 {
                    let (a, b) = (stops[k], stops[k + 1]);
                    if x >= pos(a) && x <= pos(b) {
                        let t = (x - pos(a)) / js_max(1e-6, pos(b) - pos(a));
                        c = [0, 1, 2].map(|j| col(a, j) + (col(b, j) - col(a, j)) * t);
                        break;
                    }
                }
            }
        }
        data[i * 4..i * 4 + 4].copy_from_slice(&[to_u8(c[0]), to_u8(c[1]), to_u8(c[2]), 255]);
    }
    data
}

/// Texture controls that change with the collection's age (scroll).
#[derive(Debug, Clone)]
struct LayerControls {
    scale_u: FloatIn,
    scale_v: FloatIn,
    off_u: FloatIn,
    off_v: FloatIn,
    rot: FloatIn,
    distortion: FloatIn,
}

#[derive(Debug, Clone)]
struct SpriteInputs {
    radius_scale: FloatIn,
    center_x: FloatIn,
    center_y: FloatIn,
    depth_bias: FloatIn,
    max_size: FloatIn,
    start_fade: FloatIn,
    end_fade: FloatIn,
    alpha_scale: FloatIn,
    trail_max: f64,
    trail_min: f64,
    trail_scale: f64,
    ignore_dt: bool,
    trail_width: f64,
    /// whether the base layer can show a sheet's sequence (a texture, not a gradient)
    seq_layer: bool,
}

impl Sprite {
    fn new(r: &Value, sys: usize, cx: &mut Cx, env: &Env, trail: bool, trail_width: f64) -> Sprite {
        let o = Some(r);
        let g = |k: &str| get(o, k);
        let dflt = serde_json::json!([{ "m_hTexture": if trail { "materials/particle/base_trail.vtex" } else { "materials/particle/base_sprite.vtex" } }]);
        let src = if truthy(g("m_vecTexturesInput")) { g("m_vecTexturesInput").unwrap() } else { &dflt };
        let enabled: Vec<&Value> = list(Some(src)).iter().filter(|l| get(Some(l), "m_bEnabled") != Some(&Value::Bool(false))).take(MAX_LAYERS).collect();
        // the base layer shows a sheet's sequence when it is a texture (not a gradient)
        let seq_layer = enabled.first().is_some_and(|l| !truthy(get(Some(l), "m_bReplaceTextureWithGradient")) && truthy(get(Some(l), "m_hTexture")));
        let layers: Vec<SpriteLayer> = enabled
            .into_iter()
            .map(|l| {
                let l = Some(l);
                let tc = get(l, "m_TextureControls");
                let c = |k: &str| get(tc, k);
                let gradient = truthy(get(l, "m_bReplaceTextureWithGradient")).then(|| gradient_texture(get(l, "m_Gradient")));
                SpriteLayer {
                    texture: string(get(l, "m_hTexture")),
                    clamp: truthy(c("m_bClampUVs")),
                    gradient,
                    channels: channels(get(l, "m_nTextureChannels").and_then(|v| v.as_str())).unwrap_or(1),
                    blend: layer_blend(get(l, "m_nTextureBlendMode").and_then(|v| v.as_str())).unwrap_or(0),
                    effect: layer_effect(get(l, "m_nTextureType").and_then(|v| v.as_str())).unwrap_or(0),
                    amount: field(get(l, "m_flTextureBlend"), 1.0),
                    random: truthy(c("m_bRandomizeOffsets")),
                    uv: [1.0, 1.0, 0.0, 0.0],
                    rotation: 0.0,
                    distortion: 0.5,
                    controls: LayerControls {
                        scale_u: num(c("m_flFinalTextureScaleU"), 1.0),
                        scale_v: num(c("m_flFinalTextureScaleV"), 1.0),
                        off_u: num(c("m_flFinalTextureOffsetU"), 0.0),
                        off_v: num(c("m_flFinalTextureOffsetV"), 0.0),
                        rot: num(c("m_flFinalTextureUVRotation"), 0.0),
                        distortion: num(c("m_flDistortion"), 0.5),
                    },
                }
            })
            .collect();
        let orient = if trail {
            2
        } else if s_eq(g("m_nOrientationType"), "PARTICLE_ORIENTATION_WORLD_Z_ALIGNED") {
            1
        } else {
            0
        };
        let color_scale = if truthy(g("m_vecColorScale")) { vec_in(g("m_vecColorScale"), [1.0; 3]).eval(cx, env, None) } else { [1.0; 3] };
        let blend = if truthy(g("m_nOutputBlendMode")) { g("m_nOutputBlendMode").and_then(|v| v.as_str()) } else { Some("PARTICLE_OUTPUT_BLEND_MODE_ALPHA") };
        let min_size = field(g("m_flMinSize"), 0.0);
        Sprite {
            layers,
            overbright: field(g("m_flOverbrightFactor"), 1.0),
            add_self: 1.0 + field(g("m_flAddSelfAmount"), 0.0),
            self_illum: field(g("m_flSelfIllumAmount"), 0.0),
            diffuse: field(g("m_flDiffuseAmount"), 1.0),
            saturate: g("m_bSaturateColorPreAlphaBlend") != Some(&Value::Bool(false)),
            desat: field(g("m_flDesaturation"), 0.0),
            blend_alpha_factor: blend_alpha_factor(blend).unwrap_or(1.0),
            color_scale,
            orient,
            min_size,
            trail,
            render_order: 10,
            center_offset: [0.0; 2],
            depth_bias: 0.0,
            size_bounds: [min_size, 1.0, 2.0, 5000.0],
            radius_scale: 1.0,
            seq: 0,
            instances: vec![],
            ins: SpriteInputs {
                radius_scale: num(g("m_flRadiusScale"), 1.0),
                center_y: num(g("m_flCenterYOffset"), 0.0),
                center_x: num(g("m_flCenterXOffset"), 0.0),
                depth_bias: num(g("m_flDepthBias"), 0.0),
                max_size: num(g("m_flMaxSize"), 5000.0),
                start_fade: num(g("m_flStartFadeSize"), if trail { 1000.0 } else { 1.0 }),
                end_fade: num(g("m_flEndFadeSize"), if trail { 2000.0 } else { 2.0 }),
                alpha_scale: num(g("m_flAlphaScale"), 1.0),
                trail_max: field(g("m_flMaxLength"), 2000.0),
                trail_min: field(g("m_flMinLength"), 0.0),
                trail_scale: field(g("m_flLengthScale"), 1.0),
                ignore_dt: truthy(g("m_bIgnoreDT")),
                trail_width,
                seq_layer,
            },
            sys,
        }
    }

    fn update(&mut self, sys: &mut System, env: &Env) {
        let cx = &mut sys.cx;
        for l in &mut self.layers {
            let c = &l.controls;
            let su = c.scale_u.eval(cx, env, None);
            let sv = c.scale_v.eval(cx, env, None);
            let ou = c.off_u.eval(cx, env, None);
            let ov = c.off_v.eval(cx, env, None);
            l.uv = [su, sv, ou, ov];
            l.rotation = (c.rot.eval(cx, env, None) * PI) / 180.0;
            l.distortion = c.distortion.eval(cx, env, None);
        }
        let ins = &self.ins;
        let cxo = ins.center_x.eval(cx, env, None);
        let cyo = ins.center_y.eval(cx, env, None);
        self.center_offset = [cxo, cyo];
        self.depth_bias = ins.depth_bias.eval(cx, env, None);
        let sf = ins.start_fade.eval(cx, env, None);
        let ef = ins.end_fade.eval(cx, env, None);
        let ms = ins.max_size.eval(cx, env, None);
        self.size_bounds = [self.size_bounds[0], sf, ef, ms];
        self.radius_scale = ins.radius_scale.eval(cx, env, None) * if self.trail { ins.trail_width } else { 1.0 };
        let alpha_scale = ins.alpha_scale.eval(cx, env, None);
        let ps = &sys.particles;
        // a sheet's sequence (the base texture): the icons of the powerups are sequences of one sheet
        if ins.seq_layer && !ps.is_empty() {
            let seq = js_max(0.0, js_round(ps[0].s[SEQ]));
            // NaN shows the texture itself, as sequence(ref, NaN) does
            self.seq = if seq.is_nan() { 0 } else { seq.min(u32::MAX as f64) as u32 };
        }
        self.instances.clear();
        for p in ps {
            let pos = p.vec(POS);
            let col = p.vec(COLOR);
            let mut len = 0.0;
            let mut dir = [0.0f32; 3];
            if self.trail {
                let prev = p.vec(PREV);
                let d = [prev[0] - pos[0], prev[1] - pos[1], prev[2] - pos[2]];
                let l = or1(js_hypot(&d));
                let speed = if ins.ignore_dt { l } else { l / STEP };
                len = clampj(speed * p.s[TRAIL] * ins.trail_scale, ins.trail_min, ins.trail_max);
                dir = [(d[0] / l) as f32, (d[1] / l) as f32, (d[2] / l) as f32];
            }
            self.instances.push(SpriteInstance {
                pos: pos.map(|x| x as f32),
                color: [col[0] as f32, col[1] as f32, col[2] as f32, clampj(p.s[ALPHA] * alpha_scale, 0.0, 1.0) as f32],
                shape: [p.s[RADIUS] as f32, p.s[ROLL] as f32, len as f32, ((p.s[ID] * 0.6180339) % 1.0) as f32],
                dir,
            });
        }
    }
}

impl ModelDraw {
    fn new(r: &Value, sys: usize) -> ModelDraw {
        let o = Some(r);
        ModelDraw {
            model: string(nn(get(nn(at(nn(get(o, "m_ModelList")), 0)), "m_model"))),
            override_material: string(get(o, "m_hOverrideMaterial")),
            orient_z: truthy(get(o, "m_bOrientZ")),
            instances: vec![],
            radius_scale: num(get(o, "m_flRadiusScale"), 1.0),
            sys,
        }
    }
    fn update(&mut self, sys: &mut System, env: &Env) {
        if self.model.is_none() {
            return;
        }
        let k = self.radius_scale.eval(&mut sys.cx, env, None);
        self.instances.clear();
        for p in &sys.particles {
            let c = p.vec(COLOR);
            // models are drawn in game axes: yaw about z, then pitch, then roll (with m_bOrientZ only the yaw)
            self.instances.push(ModelInstance {
                pos: p.vec(POS),
                scale: p.s[RADIUS] * k,
                rotation: [if self.orient_z { 0.0 } else { p.s[ROLL] }, if self.orient_z { 0.0 } else { p.s[PITCH] }, p.s[YAW]],
                color: c,
                alpha: p.s[ALPHA],
            });
        }
    }
}

#[derive(Debug, Clone)]
struct LightDef {
    sys: usize,
    mult: FloatIn,
    intensity: FloatIn,
}

#[derive(Debug, Clone, Copy)]
enum Rend {
    Sprite(usize),
    Model(usize),
    Light,
}

/* ---------- an effect: a system with its children ---------- */

/// A particle system with its children, played from its definitions.
#[derive(Debug, Clone)]
pub struct Effect {
    env: Env,
    prewarm: f64,
    /// the systems in tree order (a system, then its children): each steps on its own
    systems: Vec<System>,
    order: Vec<Rend>,
    sprites: Vec<Sprite>,
    models: Vec<ModelDraw>,
    light_defs: Vec<LightDef>,
    lights: Vec<ParticleLight>,
    unsupported: Vec<String>,
    time: f64,
}

struct Loader<'a> {
    src: &'a dyn EffectSource,
    cache: HashMap<String, Option<Value>>,
}

impl Loader<'_> {
    fn def(&mut self, path: &str) -> Option<Value> {
        if !self.cache.contains_key(path) {
            let d = self.src.def(path);
            self.cache.insert(path.to_owned(), d);
        }
        self.cache[path].clone()
    }
}

/// Builds a system and its children (loadEffectDef + the System constructor): children with m_bDisableChild are
/// left out, end cap children (m_bEndCap) are not played.
fn build(def: &Value, seed: u32, ld: &mut Loader, out: &mut Vec<System>, depth: usize) {
    let serial = out.len() as u32 + 1;
    out.push(System::new(def, seed, serial));
    if depth > 64 {
        return; // a loop of children (particles.js would wait on itself forever)
    }
    for c in list(get(Some(def), "m_Children")) {
        let c = Some(c);
        if truthy(get(c, "m_bDisableChild")) || truthy(get(c, "m_bEndCap")) {
            continue;
        }
        let Some(r) = get(c, "m_ChildRef").filter(|r| truthy(Some(r))).and_then(|r| r.as_str()) else { continue };
        if let Some(d) = ld.def(r) {
            build(&d, seed, ld, out, depth + 1);
        }
    }
}

impl Effect {
    /// None when the root definition is missing. `cps`: control point index -> point (game units, z up).
    pub fn new(src: &dyn EffectSource, root: &str, cps: &[(u32, ControlPoint)], opts: EffectOptions) -> Option<Effect> {
        let mut ld = Loader { src, cache: HashMap::new() };
        let def = ld.def(root)?;
        let mut list_cps: Vec<(u32, Cp)> = vec![];
        for (k, v) in cps {
            let cp = Cp { pos: v.pos, rot: angles_to_matrix(v.angles) };
            match list_cps.iter_mut().find(|c| c.0 == *k) {
                Some(c) => c.1 = cp,
                None => list_cps.push((*k, cp)),
            }
        }
        if !list_cps.iter().any(|c| c.0 == 0) {
            list_cps.push((0, Cp { pos: [0.0; 3], rot: m4_set([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]) }));
        }
        let env = Env { cps: list_cps };
        let mut systems = vec![];
        build(&def, opts.seed, &mut ld, &mut systems, 0);
        let (mut order, mut sprites, mut models, mut light_defs) = (vec![], vec![], vec![], vec![]);
        for (i, sys) in systems.iter_mut().enumerate() {
            for r in sys.renderers.clone() {
                match class(&r) {
                    Some(c @ ("C_OP_RenderSprites" | "C_OP_RenderTrails")) => {
                        order.push(Rend::Sprite(sprites.len()));
                        sprites.push(Sprite::new(&r, i, &mut sys.cx, &env, c == "C_OP_RenderTrails", opts.trail_width));
                    }
                    Some("C_OP_RenderModels") => {
                        order.push(Rend::Model(models.len()));
                        models.push(ModelDraw::new(&r, i));
                    }
                    Some("C_OP_RenderStandardLight" | "C_OP_RenderDeferredLight") => {
                        order.push(Rend::Light);
                        let o = Some(&r);
                        light_defs.push(LightDef { sys: i, mult: num(get(o, "m_flRadiusMultiplier"), 8.0), intensity: num(get(o, "m_flIntensity"), 1.0) });
                    }
                    _ => {}
                }
            }
        }
        let mut unsupported = BTreeSet::new();
        for s in &systems {
            unsupported.extend(s.unsupported.iter().cloned());
        }
        Some(Effect {
            env,
            prewarm: opts.prewarm,
            systems,
            order,
            sprites,
            models,
            light_defs,
            lights: vec![],
            unsupported: unsupported.into_iter().collect(),
            time: f64::NEG_INFINITY,
        })
    }

    /// Plays the effect to `time` seconds (the scene's clock), restarting when time goes back; then updates every
    /// renderer's state and the lights.
    pub fn set_time(&mut self, time: f64) {
        let t = time + self.prewarm;
        if !(t >= self.systems[0].cx.age - 1e-6) || self.time == f64::NEG_INFINITY {
            for s in &mut self.systems {
                s.reset();
            }
        }
        while self.systems[0].cx.age + STEP <= t + 1e-6 {
            for s in &mut self.systems {
                s.step(STEP, &self.env);
            }
        }
        self.time = time;
        for r in &self.order {
            match *r {
                Rend::Sprite(i) => {
                    let s = &mut self.sprites[i];
                    s.update(&mut self.systems[s.sys], &self.env);
                }
                Rend::Model(i) => {
                    let m = &mut self.models[i];
                    m.update(&mut self.systems[m.sys], &self.env);
                }
                Rend::Light => {}
            }
        }
        self.lights.clear();
        for l in &self.light_defs {
            let sys = &mut self.systems[l.sys];
            let mult = l.mult.eval(&mut sys.cx, &self.env, None);
            let intensity = l.intensity.eval(&mut sys.cx, &self.env, None);
            for p in &sys.particles {
                let c = p.vec(COLOR);
                self.lights.push(ParticleLight { pos: p.vec(POS), color: c, alpha: p.s[ALPHA], radius: p.s[RADIUS] * mult, intensity });
            }
        }
    }

    /// The last time given to set_time (-inf before the first).
    pub fn time(&self) -> f64 {
        self.time
    }
    /// Classes this player does not have (sorted).
    pub fn unsupported(&self) -> Vec<String> {
        self.unsupported.clone()
    }
    /// C_OP_RenderSprites and C_OP_RenderTrails, in draw order.
    pub fn sprites(&self) -> &[Sprite] {
        &self.sprites
    }
    /// C_OP_RenderModels, in draw order.
    pub fn models(&self) -> &[ModelDraw] {
        &self.models
    }
    /// The particles of the light renderers (C_OP_RenderStandardLight, C_OP_RenderDeferredLight).
    pub fn lights(&self) -> &[ParticleLight] {
        &self.lights
    }
    /// Every renderer's index into sprites() / models() in the order particles.js draws them (Ok sprite, Err model).
    pub fn draw_order(&self) -> Vec<Result<usize, usize>> {
        self.order
            .iter()
            .filter_map(|r| match *r {
                Rend::Sprite(i) => Some(Ok(i)),
                Rend::Model(i) => Some(Err(i)),
                Rend::Light => None,
            })
            .collect()
    }
}

#[cfg(test)]
#[allow(clippy::excessive_precision, clippy::type_complexity)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    /// Reference numbers below come from the real particles.js (run under Node with a stub of three.js).
    struct Dir(PathBuf);
    impl EffectSource for Dir {
        fn def(&self, path: &str) -> Option<Value> {
            let text = std::fs::read_to_string(self.0.join(format!("{path}.json"))).ok()?;
            serde_json::from_str(&text).ok()
        }
    }
    fn assets() -> Option<Dir> {
        let base = PathBuf::from(std::env::var("LOCALAPPDATA").ok()?).join("SkinShot Studio/deadlock/assets");
        base.join("particles/environment/powerup_spawner_ambient.vpcf.json").exists().then_some(Dir(base))
    }
    fn close(a: f64, b: f64) -> bool {
        (a.is_nan() && b.is_nan()) || a == b || (a - b).abs() <= 1e-6 * a.abs().max(b.abs()) + 1e-9
    }
    fn cp(pos: [f64; 3]) -> ControlPoint {
        ControlPoint { pos, angles: [0.0; 3] }
    }
    fn powerup_cps() -> Vec<(u32, ControlPoint)> {
        vec![(0, cp([1856.0, -1984.0, 0.0])), (1, cp([2.0, 9.0, 0.0])), (60, cp([218.0, 148.0, 65.0]))]
    }

    #[test]
    fn rng_matches_mulberry32() {
        let mut r = Rng::new(((101i32.wrapping_mul(7919)) as i64 + 104729) as u32);
        let want = [0.660075914580375, 0.23370027774944901, 0.6444997286889702, 0.35419463785365224, 0.48211818584240973, 0.2601973565761, 0.5855012903921306, 0.8186696127522737];
        for w in want {
            assert_eq!(r.float(), w);
        }
        let mut r = Rng::new(0xdeadbeef);
        for w in [0.9413696140982211, 0.26719574979506433, 0.772033357527107, 0.35816076025366783] {
            assert_eq!(r.float(), w);
        }
    }

    #[test]
    fn noise_matches() {
        assert_eq!(hash3(37.0, -5.0, 1234567.0), 0.4739637137390673);
        assert_eq!(hash3(-100000.0, 2.0, 3.0), 0.296714172931388);
        let c = curl3(37.25, -1.5, 12.75);
        let want = [-0.9796503979288379, -0.22223714958454807, 0.2267448527947127];
        for i in 0..3 {
            assert!(close(c[i], want[i]), "{c:?}");
        }
    }

    #[test]
    fn curve_evaluates() {
        let c = json!({
            "m_spline": [{ "x": 0, "y": 0, "m_flSlopeIncoming": 0, "m_flSlopeOutgoing": 2 }, { "x": 0.4, "y": 1, "m_flSlopeIncoming": 0, "m_flSlopeOutgoing": 0 }, { "x": 1, "y": 0.25, "m_flSlopeIncoming": -1, "m_flSlopeOutgoing": -1 }],
            "m_tangents": [{ "m_nIncomingTangent": "CURVE_TANGENT_SPLINE", "m_nOutgoingTangent": "CURVE_TANGENT_FREE" }, { "m_nIncomingTangent": "CURVE_TANGENT_LINEAR", "m_nOutgoingTangent": "CURVE_TANGENT_SINE" }, { "m_nIncomingTangent": "CURVE_TANGENT_MIRROR", "m_nOutgoingTangent": "CURVE_TANGENT_FLAT" }],
            "m_vDomainMins": [0, 0], "m_vDomainMaxs": [1, 0.9]
        });
        let input = [-0.5, 0.0, 0.1, 0.25, 0.4, 0.55, 0.8, 1.0, 1.7];
        let plain = [0.0, 0.0, 0.221875, 0.607421875, 0.9, 0.8886256140625, 0.44750649629629635, 0.25, 0.25];
        let looped = [0.9, 0.0, 0.2218750000000002, 0.607421875, 0.9, 0.8886256140625, 0.44750649629629635, 0.0, 0.6301672125000002];
        let (a, b) = (Curve::new(Some(&c), false), Curve::new(Some(&c), true));
        for i in 0..input.len() {
            assert!(close(a.eval(input[i]), plain[i]), "{} {}", input[i], a.eval(input[i]));
            assert!(close(b.eval(input[i]), looped[i]), "{} {}", input[i], b.eval(input[i]));
        }
    }

    #[test]
    fn field_and_inputs() {
        assert_eq!(field(Some(&json!(3)), 1.0), 3.0);
        assert_eq!(field(Some(&json!(true)), 1.0), 1.0);
        assert_eq!(field(Some(&json!({ "m_nType": "PF_TYPE_LITERAL", "m_flLiteralValue": 7.5 })), 1.0), 7.5);
        assert_eq!(field(Some(&json!({ "m_nType": "PF_TYPE_RANDOM_UNIFORM", "m_flLiteralValue": 7.5 })), 1.0), 1.0);
        assert_eq!(field(Some(&json!("4")), 1.0), 1.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(2.5), 3.0);
        assert!(js_max(f64::NAN, 1.0).is_nan());
    }

    /// The real map effects, when the Deadlock assets are on this machine.
    #[test]
    fn effects_match_particles_js() {
        let Some(src) = assets() else { return };
        let opts = EffectOptions { seed: 101, prewarm: 22.0, trail_width: 1.0 };
        let mut e = Effect::new(&src, "particles/environment/powerup_spawner_ambient.vpcf", &powerup_cps(), opts).unwrap();
        for t in [0.0, 0.5, 1.2, 3.0] {
            e.set_time(t);
        }
        assert!(e.unsupported().is_empty());
        let counts: Vec<usize> = e.sprites().iter().map(|s| s.instances.len()).collect();
        assert_eq!(counts, [1, 1, 2, 2, 1, 1, 23, 9]);
        let l = e.lights();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].pos, [1856.0, -1984.0, 50.0]);
        assert!(close(l[0].alpha, 0.5000000000000091) && l[0].radius == 160.0 && l[0].intensity == 1.0);
        let m = &e.models()[0].instances[0];
        assert!(close(m.pos[2], 70.8889281424034) && m.scale == 0.5 && close(m.rotation[2], 18.563566204606698));
        let s = &e.sprites();
        assert_eq!((s[4].seq, s[4].radius_scale), (9, 3.0));
        let i = s[6].instances[0];
        assert_eq!(i.pos, [1877.5509033203125, -1953.6646728515625, 230.10777282714844]);
        assert_eq!(i.shape, [0.0, 0.2156931310892105, 0.0, 0.6756613850593567]);
        let i = s[7].instances[0];
        assert_eq!(i.pos, [1959.834228515625, -1893.1341552734375, 9.463994026184082]);
        assert_eq!((i.color[3], i.shape[0], i.shape[1]), (0.006398642901331186, 46.05455017089844, 6.227561950683594));

        let opts = EffectOptions { seed: 7, prewarm: 30.0, trail_width: 1.0 };
        let cps = [(0, cp([1856.0, -1364.0, -7.0]))];
        let mut e = Effect::new(&src, "particles/environment/street_steam_02.vpcf", &cps, opts).unwrap();
        for t in [0.0, 0.5, 1.2, 3.0] {
            e.set_time(t);
        }
        let m = &e.models()[0].instances;
        assert_eq!(m.len(), 36);
        let want = [1917.9157838338067, -1375.1587591785938, 34.25500000000113];
        assert!((0..3).all(|k| close(m[0].pos[k], want[k])), "{:?}", m[0].pos);
        assert!(close(m[0].scale, 0.7215679494616208) && close(m[0].rotation[2], 3.5991315751452513));
        assert!(close(m[0].color[0], 0.998555918898107) && close(m[0].alpha, 0.011885236155520493));
        let s = &e.sprites()[0];
        assert_eq!((s.instances.len(), s.radius_scale), (7, 2.0));
        assert_eq!(s.instances[0].pos, [2009.76416015625, -1368.8741455078125, 42.68104934692383]);
        assert_eq!((s.instances[0].color[3], s.instances[0].shape[0], s.instances[0].shape[3]), (0.007423604838550091, 31.769933700561523, 0.3393898904323578));

        assert!(Effect::new(&src, "particles/environment/missing.vpcf", &cps, opts).is_none());
    }

    /// Every number of a full particles.js dump (HUSS_PARTICLES_DUMP: the dump.json of the Node comparison script).
    #[test]
    fn dump_matches_particles_js() {
        let (Some(src), Ok(path)) = (assets(), std::env::var("HUSS_PARTICLES_DUMP")) else { return };
        let dump: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let nums = |v: &Value| -> Vec<f64> { v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect() };
        let check = |what: &str, got: &[f64], want: &[f64]| {
            assert_eq!(got.len(), want.len(), "{what}: length");
            for (k, (a, b)) in got.iter().zip(want).enumerate() {
                assert!(close(*a, *b), "{what}[{k}]: {a} vs {b}");
            }
        };
        let runs: [(&str, &str, Vec<(u32, ControlPoint)>, EffectOptions); 3] = [
            ("powerup", "powerup_spawner_ambient", powerup_cps(), EffectOptions { seed: 101, prewarm: 22.0, trail_width: 1.0 }),
            ("steam", "street_steam_02", vec![(0, cp([1856.0, -1364.0, -7.0]))], EffectOptions { seed: 7, prewarm: 30.0, trail_width: 1.0 }),
            ("powerup_tw", "powerup_spawner_ambient", vec![(0, ControlPoint { pos: [100.0, 200.0, 30.0], angles: [10.0, 45.0, 5.0] })], EffectOptions { seed: 3, prewarm: 1.0, trail_width: 2.5 }),
        ];
        let mut values = 0usize;
        for (name, file, cps, opts) in runs {
            let d = &dump[name];
            let mut e = Effect::new(&src, &format!("particles/environment/{file}.vpcf"), &cps, opts).unwrap();
            let uns: Vec<String> = d["unsupported"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect();
            assert_eq!(e.unsupported(), uns);
            for (k, st) in d["statics"].as_array().unwrap().iter().enumerate() {
                let s = &e.sprites()[k];
                assert_eq!(s.layers.len() as f64, st["layers"].as_f64().unwrap());
                for (i, l) in s.layers.iter().enumerate() {
                    assert_eq!(l.texture.as_deref(), st["tex"][i].as_str());
                    assert_eq!(l.channels as f64, st["channels"][i].as_f64().unwrap());
                    assert_eq!(l.blend as f64, st["blend"][i].as_f64().unwrap());
                    assert_eq!(l.effect as f64, st["effect"][i].as_f64().unwrap());
                    assert_eq!(l.amount, st["amount"][i].as_f64().unwrap());
                    assert_eq!(l.random as i32 as f64, st["random"][i].as_f64().unwrap());
                    let g = st["grad"][i].as_array().map(|a| a.iter().map(|x| x.as_u64().unwrap() as u8).collect::<Vec<u8>>());
                    assert_eq!(l.gradient, g);
                }
                let sc = [s.overbright, s.add_self, s.self_illum, s.diffuse, s.saturate as i32 as f64, s.desat, s.blend_alpha_factor, s.orient as f64];
                let want = ["overbright", "addSelf", "selfIllum", "diffuse", "saturate", "desat", "baf", "orient"].map(|k| st[k].as_f64().unwrap());
                check(&format!("{name} statics {k}"), &sc, &want);
                check(&format!("{name} colorScale {k}"), &s.color_scale, &nums(&st["colorScale"]));
            }
            for f in d["frames"].as_array().unwrap() {
                let t = f["t"].as_f64().unwrap();
                e.set_time(t);
                let tag = format!("{name} t={t}");
                let sp = f["sprites"].as_array().unwrap();
                assert_eq!(sp.len(), e.sprites().len());
                for (k, (s, w)) in e.sprites().iter().zip(sp).enumerate() {
                    let tag = format!("{tag} sprite {k}");
                    assert_eq!(s.seq as f64, w["seq"].as_f64().unwrap(), "{tag} seq");
                    for (i, l) in s.layers.iter().enumerate() {
                        check(&format!("{tag} uv{i}"), &l.uv, &nums(&w["uv"][i]));
                        check(&format!("{tag} rot{i}"), &[l.rotation, l.distortion], &[w["rot"][i].as_f64().unwrap(), w["dist"][i].as_f64().unwrap()]);
                    }
                    check(&format!("{tag} center"), &s.center_offset, &nums(&w["center"]));
                    check(&format!("{tag} misc"), &[s.depth_bias, s.radius_scale], &[w["depthBias"].as_f64().unwrap(), w["radiusScale"].as_f64().unwrap()]);
                    check(&format!("{tag} size"), &s.size_bounds, &nums(&w["size"]));
                    let flat = |g: fn(&SpriteInstance) -> Vec<f32>| s.instances.iter().flat_map(g).map(|x| x as f64).collect::<Vec<f64>>();
                    check(&format!("{tag} pos"), &flat(|i| i.pos.to_vec()), &nums(&w["pos"]));
                    check(&format!("{tag} color"), &flat(|i| i.color.to_vec()), &nums(&w["color"]));
                    check(&format!("{tag} shape"), &flat(|i| i.shape.to_vec()), &nums(&w["shape"]));
                    check(&format!("{tag} dir"), &flat(|i| i.dir.to_vec()), &nums(&w["dir"]));
                    values += s.instances.len() * 14;
                }
                let md = f["models"].as_array().unwrap();
                assert_eq!(md.len(), e.models().len());
                for (k, (m, w)) in e.models().iter().zip(md).enumerate() {
                    let w = w.as_array().unwrap();
                    assert_eq!(m.instances.len(), w.len(), "{tag} model {k}");
                    for (i, w) in m.instances.iter().zip(w) {
                        let mut got = i.pos.to_vec();
                        got.push(i.scale);
                        got.extend(i.rotation);
                        got.extend(i.color);
                        got.push(i.alpha);
                        let mut want = nums(&w["pos"]);
                        want.push(w["scale"].as_f64().unwrap());
                        want.extend(nums(&w["rot"]));
                        want.extend(nums(&w["col"]));
                        want.push(w["alpha"].as_f64().unwrap_or(f64::NAN));
                        check(&format!("{tag} model {k}"), &got, &want);
                        values += 11;
                    }
                }
                let ld = f["lights"].as_array().unwrap();
                assert_eq!(ld.len(), e.lights().len());
                for (l, w) in e.lights().iter().zip(ld) {
                    let mut got = l.pos.to_vec();
                    got.extend(l.color);
                    got.extend([l.alpha, l.radius, l.intensity]);
                    let mut want = nums(&w["pos"]);
                    want.extend(nums(&w["color"]));
                    want.extend(["alpha", "radius", "intensity"].map(|k| w[k].as_f64().unwrap()));
                    check(&format!("{tag} light"), &got, &want);
                    values += 9;
                }
            }
        }
        eprintln!("particles.js dump: {values} values agree");
    }
}
