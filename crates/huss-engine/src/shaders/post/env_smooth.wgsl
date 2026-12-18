// ENV_COMMON + ENV_SMOOTH_FRAG: 12 taps that smooth the first pass's sampling noise.
struct U {
    a: vec4<f32>, // xy texel, z near, w far
    b: vec4<f32>, // x focus, y k, z max radius
};
@group(0) @binding(0) var t_color: texture_2d<f32>;
@group(0) @binding(1) var t_depth: texture_depth_2d;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> u: U;

fn coc_at(uv: vec2<f32>) -> f32 {
    let dims = vec2<f32>(textureDimensions(t_depth));
    let p = vec2<i32>(clamp(uv * dims, vec2(0.0), dims - 1.0));
    let z = textureLoad(t_depth, p, 0);
    let near = u.a.z;
    let far = u.a.w;
    let d = near * far / (far - z * (far - near));
    return min(u.b.z, u.b.y * abs(1.0 / u.b.x - 1.0 / d));
}

fn ign(p: vec2<f32>) -> f32 { return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715)))); }

@fragment
fn fs(i: FsOut) -> @location(0) vec4<f32> {
    let r = min(coc_at(i.uv) * 0.22, 3.0);
    var acc = textureSampleLevel(t_color, samp, i.uv, 0.0).rgb;
    if (r < 0.3) {
        return vec4(acc, 1.0);
    }
    let rot = ign(i.pos.yx + 7.0) * 6.2831853;
    for (var k = 0; k < 12; k++) {
        let a = f32(k) * 0.5235988 + rot;
        let rr = select(r * 0.5, r, k % 2 == 0);
        acc += textureSampleLevel(t_color, samp, i.uv + vec2(cos(a), sin(a)) * rr * u.a.xy, 0.0).rgb;
    }
    return vec4(acc / 13.0, 1.0);
}
