// RESOLVE_FRAG: the average of the accumulated samples (premultiplied colour + coverage).
struct U { inv_count: vec4<f32> };
@group(0) @binding(0) var t_accum: texture_2d<f32>;
@group(0) @binding(1) var<uniform> u: U;

@fragment
fn fs(i: FsOut) -> @location(0) vec4<f32> {
    return textureLoad(t_accum, vec2<i32>(i.pos.xy), 0) * u.inv_count.x;
}
