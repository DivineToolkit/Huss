// The background scene (1.2.7 env.js + bakedlight.js): League maps (MAP_FRAG), the mood sky (SKY_FRAG), studio
// backdrops (STUDIO_FRAG), Deadlock maps lit by the game's baked light (lightmaps, probe grid, reflections, sky)
// or, without it, by the mood's sun and sky (MeshStandardMaterial + HemisphereLight + FogExp2).

struct View {
    view: mat4x4<f32>,
    proj: mat4x4<f32>,
    // inverse of proj * view without the camera's position: clip -> world direction (the sky)
    inv_vp: mat4x4<f32>,
    // the map's placement around the character (env.js place)
    model: mat4x4<f32>,
    // xyz camera position, w: 1 = neutral (minimap: no tint, fog or haze)
    cam: vec4<f32>,
    // x: sun disc on (0 for the light probe), y: draw the sky
    opts: vec4<f32>,
};

const VOLS: i32 = 16;
const PTS: i32 = 8;
const SOURCE_UNIT: f32 = 0.0254;

struct World {
    tint: vec4<f32>,        // rgb tint * bright, w saturation
    fog: vec4<f32>,         // rgb fog colour, w density (League haze)
    sun_dir: vec4<f32>,
    sun_haze: vec4<f32>,
    sky_top: vec4<f32>,     // w: sky yaw
    sky_low: vec4<f32>,     // w: clouds
    sun_color: vec4<f32>,   // w: sun glow
    cloud: vec4<f32>,       // w: cloud shade
    moon_dir: vec4<f32>,    // w: moon size (radians)
    moon_color: vec4<f32>,  // w: moon glow
    sun_disc: vec4<f32>,
    wall_top: vec4<f32>,
    wall_low: vec4<f32>,
    haze: vec4<f32>,        // w: smoke
    floor: vec4<f32>,
    pool: vec4<f32>,        // w: pool size
    ring: vec4<f32>,        // w: ring radius
    lit_sun: vec4<f32>,     // Deadlock without baked light: sun colour * intensity
    lit_sky: vec4<f32>,     // hemisphere sky colour * intensity
    lit_ground: vec4<f32>,  // hemisphere ground colour * intensity
    fog2: vec4<f32>,        // FogExp2 on Deadlock maps: rgb, w density (0 off)
    file_from_world: mat4x4<f32>, // world -> the map file's axes (metres; game y, z, x)
    file_rot: mat4x4<f32>,        // its rotation only
    lm_moon_dir: vec4<f32>,       // toward the sky light, game axes
    lm_moon_color: vec4<f32>,
    lm_moon_channel: vec4<f32>,
    lm: vec4<f32>,                // gain, flip dc, has probe shadows, volume count
    pt: vec4<f32>,                // x: point light count
    pt_pos: array<vec4<f32>, 8>,  // game units, w range
    pt_color: array<vec4<f32>, 8>,
    vol_to_local: array<mat4x4<f32>, 16>,
    vol_scale: array<vec4<f32>, 16>,
    vol_offset: array<vec4<f32>, 16>,
    vol_bmin: array<vec4<f32>, 16>,
    vol_bmax: array<vec4<f32>, 16>,
    vol_inv_edge: array<vec4<f32>, 16>,
    vol_extend: array<vec4<f32>, 16>,
    env_to_local: mat4x4<f32>,
    env_to_world: mat4x4<f32>,
    env_box_min: vec4<f32>,       // w: has reflections
    env_box_max: vec4<f32>,       // w: last mip
    env_sh: vec4<f32>,
    game_sky: vec4<f32>,          // rgb scale, w on
};

struct Mat {
    color: vec4<f32>,   // base colour (linear) and opacity
    p: vec4<f32>,       // cutoff (-1 none), vertex colours, glow, rough map
    glow: vec4<f32>,    // tint, scale
    p2: vec4<f32>,      // glow albedo factor, roughness, metalness, studio floor
};

@group(0) @binding(0) var<uniform> v: View;
@group(0) @binding(1) var<uniform> w: World;
@group(0) @binding(2) var s_repeat: sampler;
@group(0) @binding(3) var s_clamp: sampler;
@group(0) @binding(4) var t_dc: texture_2d<f32>;
@group(0) @binding(5) var t_lum: texture_2d<f32>;
@group(0) @binding(6) var t_shadows: texture_2d<f32>;
@group(0) @binding(7) var t_probe: texture_3d<f32>;
@group(0) @binding(8) var t_probe_shadow: texture_3d<f32>;
@group(0) @binding(9) var t_sky: texture_2d<f32>;
@group(0) @binding(10) var t_env: texture_2d<f32>;

@group(1) @binding(0) var<uniform> m: Mat;
@group(1) @binding(1) var t_albedo: texture_2d<f32>;
@group(1) @binding(2) var t_glow: texture_2d<f32>;
@group(1) @binding(3) var t_orm: texture_2d<f32>;

const PI: f32 = 3.14159265;

fn neutral() -> bool { return v.cam.w > 0.5; }

// ---------------------------------------------------------------- noise (SKY_FRAG / STUDIO_FRAG)

fn hash(p0: vec2<f32>) -> f32 {
    var p = fract(p0 * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}
fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    var f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), f.x), mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), f.x), f.y);
}
fn fbm(p0: vec2<f32>) -> f32 {
    var a = 0.5;
    var s = 0.0;
    var p = p0;
    for (var i = 0; i < 5; i++) {
        s += a * noise(p);
        p = p * 2.03 + 17.1;
        a *= 0.5;
    }
    return s;
}

// ---------------------------------------------------------------- full-screen sky

struct SkyOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) clip: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) i: u32) -> SkyOut {
    var p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    var o: SkyOut;
    o.pos = vec4(p[i], 1.0, 1.0);
    o.clip = p[i];
    return o;
}

fn sky_dir(clip: vec2<f32>) -> vec3<f32> {
    let h = v.inv_vp * vec4(clip, 1.0, 1.0);
    return normalize(h.xyz / h.w);
}

@fragment
fn fs_sky(i: SkyOut) -> @location(0) vec4<f32> {
    let d = sky_dir(i.clip);
    var col = mix(w.sky_low.rgb, w.sky_top.rgb, pow(clamp(d.y * 2.2 + 0.04, 0.0, 1.0), 0.6));
    // brighter and warmer toward the sun
    let to_sun = max(dot(d, w.sun_dir.xyz), 0.0);
    let glow = w.sun_color.w;
    col += w.sun_color.rgb * (pow(to_sun, 3.0) * 0.1 + pow(to_sun, 9.0) * 0.2 + pow(to_sun, 60.0) * 0.55) * glow;
    // soft clouds: a flat layer high above, thinning toward the horizon
    let clouds = w.sky_low.w;
    let shade = w.cloud.w;
    if (clouds > 0.0 && d.y > 0.0) {
        let cy = cos(w.sky_top.w);
        let sy = sin(w.sky_top.w);
        let p = vec2(cy * d.x + sy * d.z, -sy * d.x + cy * d.z) / (d.y + 0.14) * 1.15;
        let c = fbm(p + 3.7) * 0.65 + fbm(p * 0.37 - 8.1) * 0.55;
        let low = 1.25 - clouds * 0.7;
        let cover = smoothstep(low, low + 0.3, c * 1.75) * smoothstep(0.0, 0.14, d.y);
        let belly = smoothstep(low + 0.05, low + 0.55, c * 1.75);
        let cloud = w.cloud.rgb * (0.74 - 0.5 * shade * belly + (0.4 + 0.5 * glow) * pow(to_sun, 3.0));
        col = mix(col, cloud, cover * (0.8 + 0.18 * shade));
    }
    col += w.sun_color.rgb * smoothstep(0.99955, 0.9999, dot(d, w.sun_dir.xyz)) * w.sun_disc.x * v.opts.x;
    let size = w.moon_dir.w;
    if (size > 0.0) {
        let ang = acos(clamp(dot(d, w.moon_dir.xyz), -1.0, 1.0));
        let disc = 1.0 - smoothstep(size * 0.985, size * 1.015, ang);
        let halo = exp(-max(ang - size, 0.0) / (size * 0.55)) * w.moon_color.w;
        col = mix(col + w.moon_color.rgb * halo, w.moon_color.rgb, disc);
    }
    return vec4(col, 1.0);
}

// the map's own sky (env_sky), a panorama in the game's light units (bakedlight.js loadSky)
fn panorama_uv(d0: vec3<f32>) -> vec2<f32> {
    let d = normalize(d0);
    return vec2(0.25 - atan2(d.y, d.x) / 6.2831853, 0.5 - asin(clamp(d.z, -1.0, 1.0)) / PI);
}

@fragment
fn fs_game_sky(i: SkyOut) -> @location(0) vec4<f32> {
    let d = sky_dir(i.clip);
    let f = (w.file_rot * vec4(d, 0.0)).xyz;
    let g = vec3(f.z, f.x, f.y);
    return vec4(textureSampleLevel(t_sky, s_repeat, panorama_uv(g), 0.0).rgb * w.game_sky.rgb, 1.0);
}

// ---------------------------------------------------------------- League maps and studios (pos + uv)

struct PlainOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) toward: vec3<f32>,
    @location(2) dist: f32,
    @location(3) obj: vec3<f32>,
};

@vertex
fn vs_plain(@location(0) pos: vec3<f32>, @location(1) uv: vec2<f32>) -> PlainOut {
    let world = v.model * vec4(pos, 1.0);
    let mv = v.view * world;
    var o: PlainOut;
    o.pos = v.proj * mv;
    o.uv = uv;
    o.toward = world.xyz - v.cam.xyz;
    o.dist = -mv.z;
    o.obj = pos;
    return o;
}

@fragment
fn fs_map(i: PlainOut) -> @location(0) vec4<f32> {
    let c = textureSample(t_albedo, s_repeat, i.uv);
    if (c.a < m.p.x) {
        discard;
    }
    var col = pow(c.rgb, vec3(2.2));
    if (neutral()) {
        return vec4(col, 1.0);
    }
    let l = dot(col, vec3(0.2126, 0.7152, 0.0722));
    col = mix(vec3(l), col, w.tint.w) * w.tint.rgb;
    // haze: the air between here and there, glowing where it lies toward the sun
    let to_sun = max(dot(normalize(i.toward), w.sun_dir.xyz), 0.0);
    let air = 1.0 - exp(-i.dist * w.fog.w);
    col = mix(col, w.fog.rgb + w.sun_haze.rgb * pow(to_sun, 5.0), air);
    col += w.sun_haze.rgb * pow(to_sun, 14.0) * air * 0.6;
    return vec4(col, 1.0);
}

const STUDIO_RADIUS: f32 = 1500.0;
const STUDIO_HEIGHT: f32 = 2200.0;

@fragment
fn fs_studio(i: PlainOut) -> @location(0) vec4<f32> {
    let p = i.obj;
    let r = length(p.xz);
    var col: vec3<f32>;
    let ang = atan2(p.z, p.x);
    let sp = vec2(ang * 4.0, p.y * 0.0042);
    let smoke = fbm(sp) * 0.65 + fbm(sp * 2.7 + 3.1) * 0.35;
    if (i.uv.x > 0.5) {
        let grain = 0.82 + 0.36 * fbm(p.xz * 0.012) - 0.08 * noise(p.xz * 0.2);
        col = w.floor.rgb * grain * (0.25 + 0.55 * exp(-pow(r / 700.0, 2.0)));
        col += w.pool.rgb * (0.55 * exp(-pow(r / (w.pool.w * 0.55), 2.0)) + 0.18 * exp(-pow(r / w.pool.w, 2.0)));
        let ring = exp(-pow((r - w.ring.w) / 2.6, 2.0)) + 0.32 * exp(-pow((r - w.ring.w) / 16.0, 2.0)) + 0.12 * exp(-pow((r - w.ring.w) / 55.0, 2.0));
        col += w.ring.rgb * ring;
        col = mix(col, w.wall_low.rgb * 0.6, smoothstep(450.0, STUDIO_RADIUS * 0.92, r));
    } else {
        let h = clamp(p.y / STUDIO_HEIGHT, 0.0, 1.0);
        col = mix(w.wall_low.rgb * 0.6, w.wall_top.rgb, smoothstep(0.0, 0.35, h));
        let haze = mix(vec3(dot(w.haze.rgb, vec3(0.2126, 0.7152, 0.0722))), w.haze.rgb, 0.72);
        let band = exp(-pow((p.y - 60.0) / 260.0, 2.0));
        let sm = w.haze.w;
        col += haze * band * 0.34 * (0.45 + sm * (smoke - 0.35) * 2.2);
        col += haze * 0.05 * sm * smoothstep(0.4, 0.85, smoke) * (1.0 - h);
    }
    var tint = w.tint.rgb;
    if (neutral()) {
        tint = vec3(1.0);
    }
    col *= mix(vec3(1.0), tint, 0.35);
    return vec4(max(col, vec3(0.0)), 1.0);
}

// ---------------------------------------------------------------- Deadlock maps (pos, normal, uv, lightmap uv, colour)

struct LitOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) lm_uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) world: vec3<f32>,
    @location(4) normal: vec3<f32>,
    @location(5) dist: f32,
};

@vertex
fn vs_lit(
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) lm_uv: vec2<f32>,
    @location(4) color: vec4<f32>,
) -> LitOut {
    let world = v.model * vec4(pos, 1.0);
    let mv = v.view * world;
    var o: LitOut;
    o.pos = v.proj * mv;
    o.uv = uv;
    o.lm_uv = lm_uv;
    o.color = color;
    o.world = world.xyz;
    o.normal = (v.model * vec4(normal, 0.0)).xyz;
    o.dist = -mv.z;
    return o;
}

struct Surface {
    albedo: vec3<f32>,
    alpha: f32,
    rough: f32,
    metal: f32,
    glow: vec3<f32>,
};

fn surface(i: LitOut) -> Surface {
    let tex = textureSample(t_albedo, s_repeat, i.uv);
    let orm = textureSample(t_orm, s_repeat, i.uv);
    let glow_mask = textureSample(t_glow, s_repeat, i.uv).r;
    var s: Surface;
    s.albedo = m.color.rgb * pow(tex.rgb, vec3(2.2));
    s.alpha = m.color.a * tex.a;
    if (m.p.y > 0.5) {
        // the game's vertex colours are stored as sRGB
        s.albedo *= pow(max(i.color.rgb, vec3(0.0)), vec3(2.2));
    }
    s.rough = m.p2.y;
    s.metal = m.p2.z;
    if (m.p.w > 0.5) {
        s.rough *= orm.g;
        s.metal *= orm.b;
    }
    // the glow (self illumination) of a game material (bakedlight.js glowOf)
    s.glow = vec3(0.0);
    if (m.p.z > 0.5) {
        s.glow = m.glow.rgb * glow_mask * m.glow.w * mix(vec3(1.0), s.albedo, m.p2.x);
    }
    return s;
}

// also on the minimap: 1.2.7 drew it with the scene's FogExp2 still set (only League's own fog was turned off there)
fn fog2(col: vec3<f32>, dist: f32) -> vec3<f32> {
    if (w.fog2.w <= 0.0) {
        return col;
    }
    let f = 1.0 - exp(-w.fog2.w * w.fog2.w * dist * dist);
    return mix(col, w.fog2.rgb, clamp(f, 0.0, 1.0));
}

// --- the game's light (bakedlight.js gameLight, Source 2 Viewer lighting.slang)

fn game_axes(f: vec3<f32>) -> vec3<f32> { return vec3(f.z, f.x, f.y); }

fn lightmap_sh(lm_uv: vec2<f32>, n: vec3<f32>) -> vec3<f32> {
    let uv_dc = vec2(lm_uv.x, mix(lm_uv.y, 1.0 - lm_uv.y, w.lm.y));
    let dc = textureSampleLevel(t_dc, s_clamp, uv_dc, 0.0).rgb;
    let packed = textureSampleLevel(t_lum, s_clamp, lm_uv, 0.0).rgb * 2.0 - 1.0;
    let dir = vec3(-packed.z, -packed.x, packed.y) * 1.7320508;
    let linear_term = (0.886227 * dc + 1.023328 * dot(dir, n) * dc) / PI;
    let ratio = length(dir);
    let axis = dir / max(1e-5, ratio);
    let zonal = dc * ratio * (0.08 + 0.6 * ratio) * 0.25 * sqrt(5.0 / (16.0 * PI));
    let c = dot(axis, n);
    return max(vec3(0.0), linear_term + zonal * (3.0 * c * c - 1.0)) * w.lm.x;
}

struct ProbeHit {
    light: vec3<f32>,
    shadow: vec4<f32>,
    ok: bool,
};

fn probe_irradiance(p: vec3<f32>, n: vec3<f32>) -> ProbeHit {
    var sum = vec3(0.0);
    var shadow = vec4(0.0);
    var coverage = 0.0;
    let faces = mix(vec3(0.0, 1.0, 2.0) / 6.0, vec3(3.0, 4.0, 5.0) / 6.0, step(n, vec3(0.0)));
    let n2 = n * n;
    let count = i32(w.lm.w);
    for (var k = 0; k < VOLS; k++) {
        if (k >= count || coverage > 0.99) {
            break;
        }
        let l = (w.vol_to_local[k] * vec4(p, 1.0)).xyz;
        let ext = w.vol_extend[k].xyz;
        let inv = w.vol_inv_edge[k].xyz;
        let from_min = clamp((l + ext) * inv, vec3(0.0), vec3(1.0));
        let from_max = clamp((1.0 - l + ext) * inv, vec3(0.0), vec3(1.0));
        let wt = smoothstep(0.0, 1.0, min(min(min(from_min.x, from_min.y), from_min.z), min(min(from_max.x, from_max.y), from_max.z))) * (1.0 - coverage);
        if (wt <= 0.0) {
            continue;
        }
        var c = l;
        c.z /= 6.0;
        c = clamp(c, w.vol_bmin[k].xyz, w.vol_bmax[k].xyz);
        c.z *= 6.0;
        c = c * w.vol_scale[k].xyz + w.vol_offset[k].xyz;
        c.z /= 6.0;
        sum += (textureSampleLevel(t_probe, s_clamp, c + vec3(0.0, 0.0, faces.x), 0.0).rgb * n2.x
            + textureSampleLevel(t_probe, s_clamp, c + vec3(0.0, 0.0, faces.y), 0.0).rgb * n2.y
            + textureSampleLevel(t_probe, s_clamp, c + vec3(0.0, 0.0, faces.z), 0.0).rgb * n2.z) * wt;
        if (w.lm.z > 0.5) {
            shadow += textureSampleLevel(t_probe_shadow, s_clamp, clamp(l, vec3(0.0), vec3(1.0)) * w.vol_scale[k].xyz + w.vol_offset[k].xyz, 0.0) * wt;
        }
        coverage += wt;
    }
    var h: ProbeHit;
    h.ok = coverage > 0.0;
    h.light = sum / max(coverage, 1e-6);
    h.shadow = shadow / max(coverage, 1e-6);
    return h;
}

fn point_lights(p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    var sum = vec3(0.0);
    let count = i32(w.pt.x);
    for (var k = 0; k < PTS; k++) {
        if (k >= count) {
            break;
        }
        let d = w.pt_pos[k].xyz - p;
        let dist = length(d);
        let fall = clamp(1.0 - dist / w.pt_pos[k].w, 0.0, 1.0);
        sum += w.pt_color[k].rgb * max(dot(n, d / max(dist, 1e-3)), 0.0) * fall;
    }
    return sum;
}

fn file_normal(i: LitOut) -> vec3<f32> {
    return normalize((w.file_rot * vec4(normalize(i.normal), 0.0)).xyz);
}
fn game_pos(world: vec3<f32>) -> vec3<f32> {
    return game_axes((w.file_from_world * vec4(world, 1.0)).xyz) / SOURCE_UNIT;
}

// --- reflections (bakedlight.js gameReflection, Source 2 Viewer envmap.slang)

fn cubemap_box(local_pos: vec3<f32>, local_r: vec3<f32>) -> vec3<f32> {
    let a = (w.env_box_min.xyz - local_pos) / local_r;
    let b = (w.env_box_max.xyz - local_pos) / local_r;
    let far = max(a, b);
    return local_pos + local_r * abs(min(min(far.x, far.y), far.z));
}
fn env_brdf(f0: vec3<f32>, rough: f32, nov: f32) -> vec3<f32> {
    let r = rough * vec4(-1.0, -0.0275, -0.572, 0.022) + vec4(1.0, 0.0425, 1.04, -0.04);
    let a004 = min(r.x * r.x, exp2(-9.28 * nov)) * r.x + r.y;
    let ab = vec2(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + ab.y;
}
fn game_reflection(i: LitOut, n: vec3<f32>, albedo: vec3<f32>, rough: f32, metal: f32, baked: vec3<f32>, lightmapped: bool) -> vec3<f32> {
    if (w.env_box_min.w < 0.5) {
        return vec3(0.0);
    }
    let p = game_pos(i.world);
    let vv = normalize(game_axes((w.file_rot * vec4(v.cam.xyz - i.world, 0.0)).xyz));
    let r_ = reflect(-vv, n);
    let r2 = rough * rough;
    let smooth1 = clamp(1.0 - r2, 0.0, 1.0);
    let dominant = normalize(mix(n, r_, smooth1 * (sqrt(smooth1) + r2)));
    let local_pos = (w.env_to_local * vec4(p, 1.0)).xyz;
    let to_local = mat3x3<f32>(w.env_to_local[0].xyz, w.env_to_local[1].xyz, w.env_to_local[2].xyz);
    let to_world = mat3x3<f32>(w.env_to_world[0].xyz, w.env_to_world[1].xyz, w.env_to_world[2].xyz);
    let local_r = to_local * r_;
    let hit = cubemap_box(local_pos, local_r);
    let coords = to_world * normalize(mix(normalize(hit), to_local * n, sqrt(rough)));
    var env = textureSampleLevel(t_env, s_repeat, panorama_uv(coords), rough * w.env_box_max.w).rgb;
    var env_luma = dot(vec4(n, 1.0), w.env_sh);
    if (lightmapped) {
        let from_lm = mix(clamp(-2.0 + 10.0 * rough, 0.0, 1.0), 0.0, metal);
        let lm = lightmap_sh(i.lm_uv, dominant);
        env = mix(env, lm, from_lm);
        env_luma = mix(env_luma, dot(lm, vec3(0.2126, 0.7152, 0.0722)), from_lm);
    }
    let ceiling = mix(1.0, 3.0, clamp((rough - 0.4) / 0.6, 0.0, 1.0));
    var norm = 1.0;
    if (env_luma > 0.0) {
        norm = min(dot(baked, vec3(0.2126, 0.7152, 0.0722)) / env_luma, ceiling);
    }
    let f0 = mix(vec3(0.04), albedo, metal);
    return env * norm * env_brdf(f0, rough, max(dot(n, vv), 0.0));
}

fn baked_color(i: LitOut, lightmapped: bool) -> vec4<f32> {
    let s = surface(i);
    if (m.p.x >= 0.0 && s.alpha < m.p.x) {
        discard;
    }
    let n = normalize(game_axes(file_normal(i)));
    var light: vec3<f32>;
    var moon_visible = 1.0;
    if (lightmapped) {
        light = lightmap_sh(i.lm_uv, n);
        moon_visible = clamp(1.0 - dot(textureSampleLevel(t_shadows, s_clamp, i.lm_uv, 0.0), w.lm_moon_channel), 0.0, 1.0);
        moon_visible *= moon_visible;
    } else {
        let h = probe_irradiance(game_pos(i.world), n);
        if (!h.ok) {
            // not covered by a probe volume: drawn as it is painted
            return vec4(fog2(s.albedo + s.glow, i.dist), s.alpha);
        }
        light = h.light * w.lm.x;
        if (w.lm.z > 0.5) {
            let vis = clamp(1.0 - dot(h.shadow, w.lm_moon_channel), 0.0, 1.0);
            moon_visible = vis * vis;
        }
    }
    let at = game_pos(i.world);
    let baked = light;
    let total = light + w.lm_moon_color.rgb * max(dot(n, w.lm_moon_dir.xyz), 0.0) * moon_visible + point_lights(at, n);
    var col = s.albedo * total;
    let rough = clamp(s.rough, 0.02, 1.0);
    col = col * (1.0 - s.metal) + game_reflection(i, n, s.albedo, rough, s.metal, baked, lightmapped) * s.alpha;
    col += s.glow;
    return vec4(fog2(col, i.dist), s.alpha);
}

@fragment
fn fs_lightmap(i: LitOut) -> @location(0) vec4<f32> {
    return baked_color(i, true);
}

@fragment
fn fs_probes(i: LitOut) -> @location(0) vec4<f32> {
    return baked_color(i, false);
}

// See-through glass the game draws by refraction (cosmic_veil): clear glass, a little darkened.
@fragment
fn fs_veil(i: LitOut) -> @location(0) vec4<f32> {
    return vec4(0.0, 0.0, 0.0, 0.18);
}

// Deadlock without baked light: MeshStandardMaterial under the mood's sun and a hemisphere light, FogExp2.
fn d_ggx(nh: f32, a: f32) -> f32 {
    let a2 = a * a;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d);
}

@fragment
fn fs_lit(i: LitOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let s = surface(i);
    if (m.p.x >= 0.0 && s.alpha < m.p.x) {
        discard;
    }
    var n = normalize(i.normal);
    if (!front) {
        n = -n;
    }
    let vv = normalize(v.cam.xyz - i.world);
    let l = normalize(w.sun_dir.xyz);
    let nl = max(dot(n, l), 0.0);
    let diffuse = s.albedo * (1.0 - s.metal);
    let rough = clamp(s.rough, 0.0525, 1.0);
    let hh = normalize(l + vv);
    let f0 = mix(vec3(0.04), s.albedo, s.metal);
    let vh = max(dot(vv, hh), 0.0);
    let fres = f0 + (1.0 - f0) * pow(1.0 - vh, 5.0);
    let a = rough * rough;
    let nv = max(dot(n, vv), 1e-4);
    let k = a * 0.5;
    let vis = 0.5 / max(nl * (nv * (1.0 - k) + k) + nv * (nl * (1.0 - k) + k), 1e-5);
    let spec = fres * vis * d_ggx(max(dot(n, hh), 0.0), a);
    let irr_sun = w.lit_sun.rgb * nl;
    let hemi = mix(w.lit_ground.rgb, w.lit_sky.rgb, 0.5 * n.y + 0.5);
    var col = irr_sun * (diffuse / PI + spec) + hemi * diffuse / PI;
    col += s.glow;
    return vec4(fog2(col, i.dist), s.alpha);
}

// A pickup's crystal (1.2.7 pickups.js crystalMaterial, rejuv_pyramid_crystal): cut stone in flat facets lit by the
// light around it and its own pickup light, with the map's reflections; premultiplied, drawn with the see-through
// things. m.color: ambient rgb, alpha; m.p: key light rgb, gain; m.glow: key light position (game units).
@fragment
fn fs_crystal(i: LitOut) -> @location(0) vec4<f32> {
    let ambient = m.color.rgb;
    let alpha = m.color.a;
    let key = m.p.rgb;
    let gain = m.p.w;
    var fnn = normalize(cross(dpdx(i.world), dpdy(i.world)));
    if (dot(fnn, i.normal) < 0.0) {
        fnn = -fnn;
    }
    let n = normalize(game_axes((w.file_rot * vec4(fnn, 0.0)).xyz));
    let vv = normalize(game_axes((w.file_rot * vec4(v.cam.xyz - i.world, 0.0)).xyz));
    let p = game_pos(i.world);
    let nov = clamp(dot(n, vv), 0.0, 1.0);
    let r_ = reflect(-vv, n);
    var env = vec3(0.0);
    if (w.env_box_min.w > 0.5) {
        let lp = (w.env_to_local * vec4(p, 1.0)).xyz;
        let to_local = mat3x3<f32>(w.env_to_local[0].xyz, w.env_to_local[1].xyz, w.env_to_local[2].xyz);
        let to_world = mat3x3<f32>(w.env_to_world[0].xyz, w.env_to_world[1].xyz, w.env_to_world[2].xyz);
        let hit = cubemap_box(lp, to_local * r_);
        env = textureSampleLevel(t_env, s_repeat, panorama_uv(to_world * normalize(hit)), 0.15 * w.env_box_max.w).rgb;
    }
    let edge = 1.0 - nov;
    let to_key = m.glow.xyz - p;
    let dk = length(to_key);
    let l = to_key / max(dk, 1e-3);
    let h = normalize(l + vv);
    let spec = key * pow(max(dot(n, h), 0.0), 60.0) * 0.5;
    let wrap = pow(dot(n, l) * 0.5 + 0.5, 2.0);
    let up = n.z * 0.5 + 0.5;
    let facet = 0.2 + 2.2 * pow(up, 2.5);
    let stone = vec3(0.16, 0.20, 0.32);
    let body = stone * ambient * facet * gain + vec3(0.55, 0.6, 0.7) * key * 0.12 * wrap;
    let refl = 0.12 + 0.88 * pow(edge, 3.0);
    let rim = vec3(0.7, 0.78, 1.0) * smoothstep(0.7, 0.95, edge) * ambient * 1.2 * gain;
    let cover = mix(0.94, 1.0, pow(edge, 2.0)) * alpha;
    return vec4((body + env * refl * gain + rim) * cover + spec * alpha, cover);
}
