// Particle sprites and trails (1.2.7 particles.js SPRITE_VERT / SPRITE_FRAG) and the pickups' name labels.
// Appended to env.wgsl (View, World, samplers); one instance per particle; premultiplied output
// (ONE, ONE_MINUS_SRC_ALPHA, the destination's alpha kept).

struct Spr {
    // game units -> the map's scene units (the map's root times GAME_TO_FILE)
    m_game: mat4x4<f32>,
    uv: array<vec4<f32>, 4>,   // per layer: scale u, scale v, offset u, offset v
    lp: array<vec4<f32>, 4>,   // per layer: rotation (radians), random, distortion, amount
    li: array<vec4<f32>, 4>,   // per layer: channels, blend, effect, clamp
    a: vec4<f32>,              // orient, depth bias, radius scale, layer count
    b: vec4<f32>,              // centre offset x, y (radii), aspect (labels), -
    size: vec4<f32>,           // min, fade start, fade end, max (radii per unit of distance)
    c: vec4<f32>,              // overbright, add self, self illum, diffuse
    d: vec4<f32>,              // saturate, desaturation, blend alpha factor, -
    color_scale: vec4<f32>,
    light: vec4<f32>,          // the light where the effect stands (m_flDiffuseAmount)
};

@group(2) @binding(0) var<uniform> sp: Spr;
@group(2) @binding(1) var sp_t0: texture_2d<f32>;
@group(2) @binding(2) var sp_t1: texture_2d<f32>;
@group(2) @binding(3) var sp_t2: texture_2d<f32>;
@group(2) @binding(4) var sp_t3: texture_2d<f32>;

struct SprOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv0: vec2<f32>,
    @location(1) uv1: vec2<f32>,
    @location(2) uv2: vec2<f32>,
    @location(3) uv3: vec2<f32>,
    @location(4) color: vec4<f32>,
};

fn sp_layer_uv(uv: vec2<f32>, i: i32, rnd: f32) -> vec2<f32> {
    var c = uv - 0.5;
    let r = sp.lp[i].x;
    let cs = cos(r);
    let sn = sin(r);
    c = vec2(cs * c.x - sn * c.y, sn * c.x + cs * c.y);
    let off = sp.uv[i].zw + sp.lp[i].y * vec2(fract(rnd * 13.37), fract(rnd * 71.13));
    return c * sp.uv[i].xy + 0.5 + off;
}

@vertex
fn vs_sprite(
    @builtin(vertex_index) vi: u32,
    @location(0) i_pos: vec3<f32>,
    @location(1) i_color: vec4<f32>,
    @location(2) i_shape: vec4<f32>,
    @location(3) i_dir: vec3<f32>,
) -> SprOut {
    var corners = array<vec2<f32>, 6>(vec2(-1.0, 1.0), vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(1.0, 1.0), vec2(-1.0, -1.0), vec2(1.0, -1.0));
    let corner = corners[vi % 6u];
    let model = v.model * sp.m_game;
    let unit_scale = length(model[0].xyz);
    let center = (model * vec4(i_pos, 1.0)).xyz;
    let to_cam = v.cam.xyz - center;
    let dist = length(to_cam);
    var radius = i_shape.x * sp.a.z * unit_scale;
    var color = i_color;
    let fade_start = sp.size.y * dist;
    if (radius > fade_start) {
        color.a *= select(1.0 - (radius - fade_start) / max(1e-6, dist * (sp.size.z - sp.size.y)), 0.0, radius > sp.size.z * dist);
    }
    radius = min(max(radius, sp.size.x * dist), sp.size.w * dist);
    let cam_right = vec3(v.view[0][0], v.view[1][0], v.view[2][0]);
    let cam_up = vec3(v.view[0][1], v.view[1][1], v.view[2][1]);
    let m3 = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
    var world: vec3<f32>;
    var uv = vec2(corner.x * 0.5 + 0.5, 0.5 - corner.y * 0.5);
    if (sp.a.x > 1.5) {
        // a trail: a ribbon from the head along its direction, turned about its own axis to face the camera
        let along = normalize(m3 * i_dir);
        let side = normalize(cross(along, normalize(to_cam)));
        let len = i_shape.z * unit_scale;
        world = center + side * corner.x * radius + along * (0.5 - corner.y * 0.5) * len;
    } else {
        var right = cam_right;
        var up = cam_up;
        if (sp.a.x > 0.5) {
            right = normalize(m3 * vec3(1.0, 0.0, 0.0));
            up = normalize(m3 * vec3(0.0, 1.0, 0.0));
        }
        let r = i_shape.y;
        let cs = cos(r);
        let sn = sin(r);
        let rr = cs * right + sn * up;
        let uu = -sn * right + cs * up;
        let k = corner + sp.b.xy;
        world = center + (rr * k.x * sp.b.z + uu * k.y) * radius;
    }
    var o: SprOut;
    o.uv0 = sp_layer_uv(uv, 0, i_shape.w);
    o.uv1 = sp_layer_uv(uv, 1, i_shape.w + 0.31);
    o.uv2 = sp_layer_uv(uv, 2, i_shape.w + 0.62);
    o.uv3 = sp_layer_uv(uv, 3, i_shape.w + 0.93);
    o.color = color;
    var clip = v.proj * v.view * vec4(world, 1.0);
    if (sp.a.y != 0.0) {
        let cam_dir = -vec3(v.view[0][2], v.view[1][2], v.view[2][2]);
        let biased = v.proj * v.view * vec4(world - cam_dir * sp.a.y * unit_scale, 1.0);
        // three.js clip z runs -w..w, here 0..w: the same rule on the remapped depth
        clip.z = max(clip.w * (biased.z / biased.w), min(0.001, clip.z));
    }
    o.pos = clip;
    return o;
}

fn sp_srgb(c: vec4<f32>) -> vec4<f32> {
    return vec4(select(pow((c.rgb + 0.055) / 1.055, vec3(2.4)), c.rgb / 12.92, c.rgb < vec3(0.04045)), c.a);
}
fn sp_tex(t: texture_2d<f32>, uv: vec2<f32>, clamp_uv: bool) -> vec4<f32> {
    // the pictures are sRGB (three.js decodes them as it samples)
    return sp_srgb(select(textureSample(t, s_repeat, uv), textureSample(t, s_clamp, uv), clamp_uv));
}
fn sp_sample(i: i32, uv: vec2<f32>) -> vec4<f32> {
    let a = sp_tex(sp_t0, uv, sp.li[0].w > 0.5);
    let b = sp_tex(sp_t1, uv, sp.li[1].w > 0.5);
    let c = sp_tex(sp_t2, uv, sp.li[2].w > 0.5);
    let d = sp_tex(sp_t3, uv, sp.li[3].w > 0.5);
    if (i == 0) { return a; }
    if (i == 1) { return b; }
    if (i == 2) { return c; }
    return d;
}
fn sp_luma(c: vec3<f32>) -> f32 { return dot(c, vec3(0.299, 0.587, 0.114)); }
fn sp_gamma(c: vec3<f32>) -> vec3<f32> { return pow(max(c, vec3(0.0)), vec3(1.0 / 2.2)); }
fn sp_mask(accum: vec4<f32>, layer: vec4<f32>, mode: i32, sub: f32) -> vec4<f32> {
    if (mode == 0) { return vec4(layer.rgb, mix(accum.a, 0.0, sub)); }
    if (mode == 2) { return vec4(mix(accum.rgb, vec3(0.0), sub), layer.a); }
    if (mode == 3) { return vec4(layer.rgb, accum.a * layer.a); }
    if (mode == 4) { return vec4(mix(accum.rgb, layer.rgb, layer.a), accum.a); }
    if (mode == 5) { return vec4(mix(accum.rgb, layer.rgb, sp_luma(layer.rgb)), accum.a); }
    if (mode == 6) { return vec4(layer.rgb, sp_luma(layer.rgb)); }
    if (mode == 7) { return vec4(mix(accum.rgb, vec3(0.0), sub), sp_luma(layer.rgb)); }
    if (mode == 8) { return vec4(accum.rgb, accum.a * sp_luma(layer.rgb)); }
    return layer;
}
fn sp_blend(accum: vec4<f32>, m: vec4<f32>, mode: i32) -> vec4<f32> {
    if (mode == 1) { return accum * m * 2.0; }
    if (mode == 2) { return m; }
    if (mode == 3) { return accum + m; }
    if (mode == 4) { return accum - m; }
    if (mode == 5) { return (accum + m) * 0.5; }
    if (mode == 6) { return vec4(accum.rgb * sp_luma(m.rgb), m.a); }
    return accum * m;
}

@fragment
fn fs_sprite(i: SprOut) -> @location(0) vec4<f32> {
    var uvs = array<vec2<f32>, 4>(i.uv0, i.uv1, i.uv2, i.uv3);
    // every layer sampled up front (sampling stays in uniform control flow)
    var first = array<vec4<f32>, 4>(sp_sample(0, uvs[0]), sp_sample(1, uvs[1]), sp_sample(2, uvs[2]), sp_sample(3, uvs[3]));
    var accum = vec4(1.0);
    var prev = 0;
    let count = i32(sp.a.w);
    for (var k = 0; k < 4; k++) {
        if (k >= count) {
            break;
        }
        var layer = first[k];
        let effect = i32(sp.li[k].z);
        if (effect == 3 || effect == 4) {
            // a distortion layer re-samples the layer beneath it, pushed by its red and green
            let off = (sp_gamma(layer.rgb).xy - 0.5) * 2.0;
            let uv = uvs[prev] - off * (sp.lp[k].z * 0.125 * layer.a);
            var t = sp_tex(sp_t0, uv, sp.li[0].w > 0.5);
            if (prev == 1) { t = sp_tex(sp_t1, uv, sp.li[1].w > 0.5); }
            if (prev == 2) { t = sp_tex(sp_t2, uv, sp.li[2].w > 0.5); }
            layer = t;
        }
        prev = k;
        let mode = i32(sp.li[k].y);
        let sub = select(0.0, 1.0, mode == 4);
        let masked = sp_mask(accum, layer, i32(sp.li[k].x), sub);
        let blended = sp_blend(accum, masked, mode);
        accum = max(mix(accum, blended, sp.lp[k].w), vec4(0.0));
    }
    var color = pow(max(i.color.rgb, vec3(0.0)), vec3(2.2)) * sp.color_scale.rgb * accum.rgb;
    color = mix(color, vec3(sp_luma(color)), sp.d.y);
    let alpha = accum.a * i.color.a;
    var base = color * sp.c.z + color * sp.light.rgb * sp.c.w;
    if (sp.d.x > 0.5) {
        base = clamp(base, vec3(0.0), vec3(1.0));
    }
    let shaded = sp.c.x * base * sp.c.y;
    let out = vec4(shaded * alpha, alpha * sp.d.z);
    if (out.a <= 0.0 && max(out.r, max(out.g, out.b)) <= 0.0) {
        discard;
    }
    return out;
}
