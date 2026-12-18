// FRAME_FRAG: whole-frame finishes on pictures with a scene (halation, streaks, leak, tape, bars).
struct U {
    res: vec4<f32>,  // xy resolution, z seed
    a: vec4<f32>,    // x halation, y halation norm, z streak, w leak
    b: vec4<f32>,    // x bars, y scan
};
@group(0) @binding(0) var t_frame: texture_2d<f32>;
@group(0) @binding(1) var t_hal: texture_2d<f32>;
@group(0) @binding(2) var t_streak: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var<uniform> u: U;

fn tex(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> { return textureSampleLevel(t, samp, uv, 0.0); }
fn screen(a: vec3<f32>, b: vec3<f32>) -> vec3<f32> { return 1.0 - (1.0 - a) * (1.0 - clamp(b, vec3(0.0), vec3(1.0))); }

@fragment
fn fs(i: FsOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    // 1.2.7's vUv counted from the bottom
    let gl_uv = vec2(uv.x, 1.0 - uv.y);
    let res = u.res.xy;
    let scan = u.b.y;
    var c: vec3<f32>;
    if (scan > 0.0) {
        let wob = (hash12(vec2(floor(gl_uv.y * res.y / 2.0), u.res.z)) - 0.5) * scan * 2.0 / res.x;
        let o = vec2(scan * 3.0 / res.x, 0.0);
        c = vec3(tex(t_frame, uv + o + vec2(wob, 0.0)).r, tex(t_frame, uv + vec2(wob, 0.0)).g, tex(t_frame, uv - o + vec2(wob, 0.0)).b);
    } else {
        c = tex(t_frame, uv).rgb;
    }
    let hal = tex(t_hal, uv).rgb;
    let streak = tex(t_streak, uv).rgb;
    if (u.a.x > 0.0) { c = screen(c, hal * u.a.y * vec3(1.0, 0.36, 0.16) * u.a.x * 3.0); }
    if (u.a.z > 0.0) { c = screen(c, streak * vec3(0.35, 0.62, 1.25) * u.a.z * 3.5); }
    let leak = u.a.w;
    if (leak > 0.0) {
        let p = (gl_uv - vec2(1.08, 0.78)) * vec2(res.x / res.y * 0.62, 1.0);
        let a = exp(-dot(p, p) * 3.2) * leak;
        let tint = mix(vec3(1.0, 0.42, 0.12), vec3(1.0, 0.25, 0.55), clamp(1.0 - gl_uv.y * 1.2, 0.0, 1.0));
        c = screen(c, tint * a);
    }
    if (scan > 0.0) {
        let fy = res.y - i.pos.y;
        c *= 1.0 - scan * 0.18 * (0.5 + 0.5 * sin(fy * 3.14159265));
    }
    let aspect = res.x / res.y;
    let bars = u.b.x;
    if (bars > 0.0 && aspect > 1.2 && aspect < 2.39) {
        let bar = (1.0 - aspect / 2.39) * 0.5 * bars;
        if (gl_uv.y < bar || gl_uv.y > 1.0 - bar) { c = vec3(0.0); }
    }
    return vec4(c, 1.0);
}
