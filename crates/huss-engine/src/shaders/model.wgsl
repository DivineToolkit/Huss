// M1 character shader: the colour texture with a simple version of 1.2.7's painted lighting
// (mix of the unlit texture and a lit result by "relight", plus a soft edge light).
// The full light/look pipeline replaces this in M3.

struct Globals {
    view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    eye: vec4<f32>,
    // xyz: direction to the key light (world), w: key strength
    key: vec4<f32>,
    // xyz: direction to the fill light, w: fill strength
    fill: vec4<f32>,
    // x: ambient, y: relight, z: rim strength, w: rim power
    look: vec4<f32>,
};

struct PartParams {
    // x: alpha cutoff (0 = opaque), y: 1 if textured
    p: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;
@group(1) @binding(2) var<uniform> part: PartParams;

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(1) nor: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) nor: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

@vertex
fn vs(v: VIn) -> VOut {
    var o: VOut;
    o.clip = g.view_proj * vec4(v.pos, 1.0);
    o.world = v.pos;
    o.nor = v.nor;
    o.uv = v.uv;
    return o;
}

fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(max(c, vec3(0.0)), vec3(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3(0.0031308));
}

@fragment
fn fs(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let texel = textureSample(tex, samp, i.uv);
    if (part.p.x > 0.0 && texel.a < part.p.x) {
        discard;
    }
    var n = normalize(i.nor);
    if (!front) {
        n = -n;
    }
    let v = normalize(g.eye.xyz - i.world);
    let albedo = texel.rgb;
    let diffuse = g.look.x + g.key.w * max(dot(n, g.key.xyz), 0.0) + g.fill.w * max(dot(n, g.fill.xyz), 0.0);
    var col = mix(albedo, albedo * diffuse, g.look.y);
    let edge = 1.0 - clamp(dot(n, v), 0.0, 1.0);
    col += vec3(g.look.z * pow(edge, g.look.w)) * smoothstep(-0.25, 0.75, dot(n, -g.key.xyz));
    return vec4(srgb_encode(col), 1.0);
}
