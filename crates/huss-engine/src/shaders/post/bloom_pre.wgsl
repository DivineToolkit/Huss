// BLOOM_PRE_FRAG: soft-knee threshold.
struct U { threshold: vec4<f32> };
@group(0) @binding(0) var t_src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> u: U;

@fragment
fn fs(i: FsOut) -> @location(0) vec4<f32> {
    let th = u.threshold.x;
    let c = min(textureSampleLevel(t_src, samp, i.uv, 0.0).rgb, vec3(64.0));
    let br = max(c.r, max(c.g, c.b));
    let knee = 0.5 * th + 1e-3;
    var soft = clamp(br - th + knee, 0.0, 2.0 * knee);
    soft = soft * soft / (4.0 * knee);
    return vec4(c * max(soft, br - th) / max(br, 1e-4), 1.0);
}
