// ENV_COMMON + ENV_BLUR_FRAG: lens blur of the background from its depth (scatter-as-gather).
struct U {
    a: vec4<f32>, // xy texel, z near, w far
    b: vec4<f32>, // x focus, y k, z max radius, w taps
};
@group(0) @binding(0) var t_color: texture_2d<f32>;
@group(0) @binding(1) var t_depth: texture_depth_2d;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> u: U;

fn coc_at(uv: vec2<f32>) -> f32 {
    let dims = vec2<f32>(textureDimensions(t_depth));
    let p = vec2<i32>(clamp(uv * dims, vec2(0.0), dims - 1.0));
    // WebGPU depth is already 0..1 (WebGL's z*2-1 is folded into the linearisation)
    let z = textureLoad(t_depth, p, 0);
    let near = u.a.z;
    let far = u.a.w;
    let d = near * far / (far - z * (far - near));
    return min(u.b.z, u.b.y * abs(1.0 / u.b.x - 1.0 / d));
}

fn ign(p: vec2<f32>) -> f32 { return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715)))); }

@fragment
fn fs(i: FsOut) -> @location(0) vec4<f32> {
    let r0 = coc_at(i.uv);
    let center = textureSampleLevel(t_color, samp, i.uv, 0.0).rgb;
    if (r0 < 0.5) {
        return vec4(center, 1.0);
    }
    let taps = u.b.w;
    let rot = ign(i.pos.xy) * 6.2831853;
    var acc = center;
    var wsum = 1.0;
    for (var k = 0; k < 96; k++) {
        if (f32(k) >= taps) { break; }
        let fi = f32(k) + 0.5;
        let rr = sqrt(fi / taps) * r0;
        let a = fi * 2.39996323 + rot;
        let uv = i.uv + vec2(cos(a), sin(a)) * rr * u.a.xy;
        let w = clamp(coc_at(uv) - rr + 1.0, 0.0, 1.0);
        acc += min(textureSampleLevel(t_color, samp, uv, 0.0).rgb, vec3(32.0)) * w;
        wsum += w;
    }
    return vec4(acc / wsum, 1.0);
}
