// STREAK_FRAG: one horizontal smear step.
struct U { p: vec4<f32> }; // xy texel, z step
@group(0) @binding(0) var t_src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> u: U;

@fragment
fn fs(i: FsOut) -> @location(0) vec4<f32> {
    var acc = vec3(0.0);
    var ws = 0.0;
    for (var k = -7; k <= 7; k++) {
        let w = exp(-abs(f32(k)) * 0.32);
        acc += textureSampleLevel(t_src, samp, i.uv + vec2(f32(k) * u.p.z * u.p.x, 0.0), 0.0).rgb * w;
        ws += w;
    }
    return vec4(acc / ws, 1.0);
}
