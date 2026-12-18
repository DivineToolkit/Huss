// ACCUM_FRAG: one sample, cleaned of NaN/Inf and clamped, added into the accumulation (additive blend).
struct U { max_v: vec4<f32> };
@group(0) @binding(0) var t_src: texture_2d<f32>;
@group(0) @binding(1) var<uniform> u: U;

fn bad(x: f32) -> bool {
    // NaN fails every comparison; Inf is beyond the largest float
    return !(x == x) || abs(x) > 3.4e38;
}

@fragment
fn fs(i: FsOut) -> @location(0) vec4<f32> {
    var c = textureLoad(t_src, vec2<i32>(i.pos.xy), 0);
    if (bad(c.r) || bad(c.g) || bad(c.b) || bad(c.a)) {
        c = vec4(0.0);
    }
    return clamp(c, vec4(0.0), vec4(u.max_v.x));
}
