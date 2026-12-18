// FRAME_BRIGHT_FRAG
struct U { lo: vec4<f32> };
@group(0) @binding(0) var t_src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> u: U;

@fragment
fn fs(i: FsOut) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(t_src, samp, i.uv, 0.0).rgb;
    let l = dot(c, vec3(0.2126, 0.7152, 0.0722));
    return vec4(c * smoothstep(u.lo.x, 1.0, l), 1.0);
}
