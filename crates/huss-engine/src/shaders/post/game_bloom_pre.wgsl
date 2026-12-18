// GAME_BLOOM_PRE_FRAG: Deadlock's CBloomLayer threshold (for the scene background, wave 2).
struct U { p: vec4<f32> }; // x exposure, y threshold, z width
@group(0) @binding(0) var t_src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> u: U;

@fragment
fn fs(i: FsOut) -> @location(0) vec4<f32> {
    let c = min(textureSampleLevel(t_src, samp, i.uv, 0.0).rgb, vec3(64.0));
    let lum = dot(c * u.p.x, vec3(0.2126, 0.7152, 0.0722));
    return vec4(c * smoothstep(u.p.y - u.p.z, u.p.y + u.p.z, lum), 1.0);
}
