// UP_FRAG: 9-tap tent upsample, added onto the level above (additive blend).
struct U { texel: vec4<f32> };
@group(0) @binding(0) var t_src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> u: U;

fn T(uv: vec2<f32>, x: f32, y: f32) -> vec4<f32> {
    return textureSampleLevel(t_src, samp, uv + u.texel.xy * vec2(x, y), 0.0);
}

@fragment
fn fs(i: FsOut) -> @location(0) vec4<f32> {
    let v = i.uv;
    return (T(v, 0., 0.) * 4.0 + (T(v, 0., 1.) + T(v, -1., 0.) + T(v, 1., 0.) + T(v, 0., -1.)) * 2.0
        + (T(v, -1., 1.) + T(v, 1., 1.) + T(v, -1., -1.) + T(v, 1., -1.))) / 16.0;
}
