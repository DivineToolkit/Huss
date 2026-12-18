// Valve's layered world surfaces on Deadlock maps (1.2.7 gamesurfaces.js: FRAG_COMMON, BLEND_FRAG, SIMPLE_FRAG,
// PARALLAX_FRAG, SURFACE_VERT_*), lit by the map's baked light like bakedlight.js gameMaterial with GAME_SURFACE.
// Appended to env.wgsl and cut by `//#if NAME` / `//#else` / `//#endif` (env/surface.rs): LM or PROBES (the light),
// BLEND / SIMPLE / PARALLAX (the program), LAYER2, LAYER3, UVO (UV overlay), WO (world overlay).
// Its own textures are group 2 (group 1 is an empty group); the slot and parameter layout is
// huss-deadlock/src/surfaces.rs.

struct Surf {
    p: array<vec4<f32>, 64>,
};

@group(2) @binding(0) var<uniform> sf: Surf;
@group(2) @binding(1) var g_t0: texture_2d<f32>;
@group(2) @binding(2) var g_t1: texture_2d<f32>;
@group(2) @binding(3) var g_t2: texture_2d<f32>;
@group(2) @binding(4) var g_t3: texture_2d<f32>;
@group(2) @binding(5) var g_t4: texture_2d<f32>;
@group(2) @binding(6) var g_t5: texture_2d<f32>;
@group(2) @binding(7) var g_t6: texture_2d<f32>;
@group(2) @binding(8) var g_t7: texture_2d<f32>;
@group(2) @binding(9) var g_t8: texture_2d<f32>;
@group(2) @binding(10) var g_t9: texture_2d<f32>;
@group(2) @binding(11) var g_t10: texture_2d<f32>;
@group(2) @binding(12) var g_t11: texture_2d<f32>;

struct SurfOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) lm_uv: vec2<f32>,
    @location(2) uv1: vec2<f32>,
    @location(3) world: vec3<f32>,
    @location(4) normal: vec3<f32>,
    @location(5) dist: f32,
    @location(6) gblend: vec4<f32>,
    @location(7) paint: vec3<f32>,
    @location(8) wt: vec4<f32>,
};

fn g_srgb(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3(2.4)), c / 12.92, c < vec3(0.04045));
}

@vertex
fn vs_surface(
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) lm_uv: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) uv1: vec2<f32>,
    @location(6) gblend: vec4<f32>,
    @location(7) tangent: vec4<f32>,
) -> SurfOut {
    let world = v.model * vec4(pos, 1.0);
    let mv = v.view * world;
    var o: SurfOut;
    o.pos = v.proj * mv;
    o.uv = uv;
    o.lm_uv = lm_uv;
    o.uv1 = uv1;
    o.world = world.xyz;
    o.normal = (v.model * vec4(normal, 0.0)).xyz;
    o.dist = -mv.z;
    o.gblend = gblend;
    // the paint fades toward white by its alpha, times the draw call tint (environment_vertex)
    o.paint = sf.p[61].rgb * mix(vec3(1.0), g_srgb(color.rgb), color.a);
    o.wt = vec4((v.model * vec4(tangent.xyz, 0.0)).xyz, tangent.w);
    return o;
}

// ---- FRAG_COMMON

struct GS {
    albedo: vec3<f32>,
    illum: vec3<f32>,
    rough: f32,
    metal: f32,
    // the normal the light falls on, in the file axes (0: the surface's own)
    nfile: vec3<f32>,
};

fn g_sat(x: f32) -> f32 { return clamp(x, 0.0, 1.0); }
fn g_luma(c: vec3<f32>) -> f32 { return dot(c, vec3(0.2125, 0.7154, 0.0721)); }
fn g_uv_xform(t: vec2<f32>, srt: vec4<f32>) -> vec2<f32> {
    let s = srt.x;
    let o = t + srt.zw / select(s, 1.0, s == 0.0);
    let r = radians(srt.y);
    return s * vec2(cos(r) * o.x - sin(r) * o.y, sin(r) * o.x + cos(r) * o.y);
}
fn g_cb(v0: f32, c: vec2<f32>) -> f32 { return g_sat(((v0 - 0.5) + c.y) * c.x + 0.5); }
fn g_game_pos(i: SurfOut) -> vec3<f32> {
    let f = (w.file_from_world * vec4(i.world, 1.0)).xyz;
    return vec3(f.z, f.x, f.y) / SOURCE_UNIT;
}
fn g_file_normal(i: SurfOut) -> vec3<f32> {
    return normalize((w.file_rot * vec4(normalize(i.normal), 0.0)).xyz);
}
fn g_game_normal(i: SurfOut) -> vec3<f32> {
    let f = g_file_normal(i);
    return normalize(vec3(f.z, f.x, f.y));
}
fn g_major(n: vec3<f32>) -> vec3<i32> {
    let a = abs(n);
    if (a.x > a.y && a.x > a.z) { return vec3(0, 1, 2); }
    if (a.y > a.z) { return vec3(1, 2, 0); }
    return vec3(2, 0, 1);
}
fn g_minor(n: vec3<f32>) -> vec3<i32> {
    let a = abs(n);
    if (a.x < a.y && a.x < a.z) { return vec3(0, 1, 2); }
    if (a.y < a.z) { return vec3(1, 2, 0); }
    return vec3(2, 0, 1);
}
fn g_planar(p: vec3<f32>, axis: vec3<i32>) -> vec2<f32> {
    var q = vec2(p[axis.y], p[axis.z]);
    if (axis.x == 1) {
        q = q.yx;
    }
    return vec2(q.x, -q.y);
}
fn g_overlay_factor(o: vec3<f32>, dc: f32, bc: f32) -> vec3<f32> {
    let s = o * 2.0 - 1.0;
    let brighten = (vec3(1.0) - pow(max(vec3(1.0) - max(vec3(0.0), s), vec3(1e-9)), vec3(bc))) * bc;
    let darken = (pow(max(vec3(1.0) + min(vec3(0.0), s), vec3(1e-9)), vec3(dc)) - vec3(1.0)) * dc;
    return max(vec3(0.0), brighten + darken + vec3(1.0));
}
fn g_tint_mask_mode(mode: i32, m: f32) -> f32 {
    if (mode == 0) { return 1.0; }
    if (mode == 2) { return 1.0 - m; }
    return m;
}
fn g_mat(at: i32) -> mat4x4<f32> {
    return mat4x4<f32>(sf.p[at], sf.p[at + 1], sf.p[at + 2], sf.p[at + 3]);
}

//#if BLEND
struct GLayer {
    a: vec3<f32>,
    r: f32,
    m: f32,
    t: f32,
    s: f32,
};

// SampleLayer: albedo corrected and tinted (by its tint mask), the vertex paint, roughness, metalness, glow
fn g_layer(color: vec4<f32>, nr: vec4<f32>, pk: vec4<f32>, b: i32, paint: vec3<f32>) -> GLayer {
    let rcb = sf.p[b + 9].xy;
    let tcb = sf.p[b + 9].zw;
    let mcb = sf.p[b + 10].xy;
    let flags = sf.p[b + 12];
    var l: GLayer;
    l.t = g_cb(color.a, tcb);
    l.r = g_cb(nr.a, rcb);
    l.m = g_cb(pk.g, mcb);
    l.s = pk.r * sf.p[b + 10].z;
    let corrected = (g_mat(b) * vec4(g_srgb(color.rgb), 1.0)).rgb;
    let tinted = (g_mat(b + 4) * vec4(corrected, 1.0)).rgb;
    let albedo = mix(corrected, tinted, select(1.0, l.t, flags.x > 0.5));
    var vc = 0.0;
    if (flags.z > 0.5) {
        vc = select(1.0, l.t, flags.y > 0.5) * flags.w;
    }
    l.a = mix(albedo, albedo * paint, vc);
    return l;
}
fn g_reveal_threshold(reveal0: f32, invert: bool, offset: f32, softness: f32) -> f32 {
    let reveal = select(reveal0, 1.0 - reveal0, invert);
    let half1 = offset * 0.5;
    let mid = 0.5 + half1;
    let remapped = select(g_sat((reveal - 0.5) * 2.0) * (0.5 - half1) + mid, g_sat(reveal * 2.0) * mid, reveal < 0.5);
    return g_sat(clamp(remapped, 1e-4, 0.9999)) * (1.0 - 2.0 * softness) + softness;
}
fn g_border_amount(blend: f32, threshold: f32, width: vec2<f32>, softness: vec2<f32>, amount: vec3<f32>) -> vec3<f32> {
    let below = blend < threshold;
    let es = select(softness.y, softness.x, below);
    let outer = select(min(0.9999, threshold + width.y), max(1e-4, threshold - width.x), below);
    let inner = select(min(0.9999, threshold + 0.5 * width.y), max(1e-4, threshold - 0.5 * width.x), below);
    return amount * smoothstep(mix(inner, outer, es), mix(inner, threshold, es), blend);
}
fn g_border_tint(a: vec3<f32>, tint: vec4<f32>, amount: f32, mode: i32) -> vec3<f32> {
    let wt = amount * tint.a;
    let c = select(g_srgb(tint.rgb), tint.rgb, mode == 1);
    if (mode == 0) { return a * mix(vec3(1.0), c, wt); }
    if (mode == 1) { return a * mix(vec3(1.0), c * 1.9921569, wt); }
    if (mode == 2) { return mix(a, c, wt); }
    return a;
}
fn g_layer_weight(blend: f32, threshold: f32, softness: f32) -> f32 {
    if (blend >= 1.0) { return 1.0; }
    return smoothstep(-softness, softness, blend - threshold);
}
fn g_layer_uv(i: SurfOut, t: vec2<f32>, b: i32) -> vec2<f32> {
    let bi = sf.p[b + 10].w;
    if (bi > 0.0) {
        return g_planar(g_game_pos(i), g_major(g_game_normal(i))) / bi;
    }
    return g_uv_xform(t, sf.p[b + 8]);
}
//#if WO
fn g_biplanar(p: vec3<f32>, n: vec3<f32>, tiling: f32) -> vec4<f32> {
    let major = g_major(n);
    let minor = g_minor(n);
    let median = vec3<i32>(3) - minor - major;
    let inv = 1.0 / select(tiling, 1.0, tiling == 0.0);
    let a = textureSample(g_t11, s_repeat, g_planar(p, major) * inv);
    let b = textureSample(g_t11, s_repeat, g_planar(p, median) * inv);
    let an = abs(n);
    var wv = clamp((vec2(an[major.x], an[median.x]) - 0.5773) * 2.3657441, vec2(0.0), vec2(1.0));
    wv /= max(wv.x + wv.y, 1e-5);
    return mix(a, b, wv.y);
}
//#endif

fn game_surface(i: SurfOut) -> GS {
    let t = i.uv;
    let uv_1 = g_layer_uv(i, t, 0);
    var l1 = g_layer(textureSample(g_t0, s_repeat, uv_1), textureSample(g_t1, s_repeat, uv_1), textureSample(g_t2, s_repeat, uv_1), 0, i.paint);
    let il1 = l1.a * l1.s * sf.p[11].rgb;
    var res = l1;
    var illum = il1;
    var w2 = 0.0;
//#if LAYER2
    var blend2 = i.gblend.x;
    var blend3 = 0.0;
//#if LAYER3
    blend3 = i.gblend.y;
    blend2 = select(0.0, blend2, blend3 < 1.0);
    blend3 = select(0.0, blend3, blend3 > 1e-5);
//#endif
    blend2 = select(0.0, blend2, blend2 > 1e-5);
//#if UVO
    let ouv = g_uv_xform(select(t, i.uv1, sf.p[55].z > 0.5), sf.p[54]);
    var ro = textureSample(g_t10, s_repeat, ouv).r;
    ro = select(ro, 1.0 - ro, sf.p[55].w > 0.5);
    blend2 = g_sat(blend2 + ro * sf.p[56].w);
//#endif
    let uv_2 = g_layer_uv(i, t, 16);
    var l2 = g_layer(textureSample(g_t3, s_repeat, uv_2), textureSample(g_t1, s_repeat, uv_2), textureSample(g_t4, s_repeat, uv_2), 16, i.paint);
    let il2 = l2.a * l2.s * sf.p[27].rgb;
    let th2 = g_reveal_threshold(textureSample(g_t5, s_repeat, g_uv_xform(select(t, i.uv1, sf.p[30].w > 0.5), sf.p[29])).r, sf.p[30].z > 0.5, sf.p[30].x, sf.p[30].y);
    if (sf.p[50].y > 0.5 && blend2 > 0.0) {
        let am = g_border_amount(blend2, th2, sf.p[31].xy, sf.p[31].zw, vec3(sf.p[49].xy, 0.0));
        let mode = i32(sf.p[50].x);
        l1.a = g_border_tint(l1.a, sf.p[48], am.x, mode);
        l1.r = mix(l1.r, sf.p[50].z, sf.p[50].w * am.x);
        l2.a = g_border_tint(l2.a, sf.p[48], am.y, mode);
        l2.r = mix(l2.r, sf.p[50].z, sf.p[50].w * am.y);
    }
//#if LAYER3
    let uv_3 = g_layer_uv(i, t, 32);
    var l3 = g_layer(textureSample(g_t6, s_repeat, uv_3), textureSample(g_t1, s_repeat, uv_3), textureSample(g_t7, s_repeat, uv_3), 32, i.paint);
    let il3 = l3.a * l3.s * sf.p[43].rgb;
    let th3 = g_reveal_threshold(textureSample(g_t8, s_repeat, g_uv_xform(select(t, i.uv1, sf.p[46].w > 0.5), sf.p[45])).r, sf.p[46].z > 0.5, sf.p[46].x, sf.p[46].y);
    if (sf.p[53].y > 0.5 && blend3 > 0.0) {
        let am = g_border_amount(blend3, th3, sf.p[47].xy, sf.p[47].zw, sf.p[52].xyz);
        let mode = i32(sf.p[53].x);
        l1.a = g_border_tint(l1.a, sf.p[51], am.x, mode);
        l2.a = g_border_tint(l2.a, sf.p[51], am.y, mode);
        l3.a = g_border_tint(l3.a, sf.p[51], am.z, mode);
    }
//#endif
//#if WO
    {
        let f = g_overlay_factor(g_srgb(g_biplanar(g_game_pos(i), g_game_normal(i), sf.p[58].x).rgb), sf.p[58].z, sf.p[58].y);
        l1.a = mix(l1.a, l1.a * f, g_tint_mask_mode(i32(sf.p[60].x), l1.t) * sf.p[59].x);
        l2.a = mix(l2.a, l2.a * f, g_tint_mask_mode(i32(sf.p[60].y), l2.t) * sf.p[59].y);
//#if LAYER3
        l3.a = mix(l3.a, l3.a * f, g_tint_mask_mode(i32(sf.p[60].z), l3.t) * sf.p[59].z);
//#endif
    }
//#endif
//#if UVO
    {
        let f = g_overlay_factor(g_srgb(textureSample(g_t9, s_repeat, ouv).rgb), sf.p[55].x, sf.p[55].y);
        l1.a = mix(l1.a, l1.a * f, g_tint_mask_mode(i32(sf.p[57].x), l1.t) * sf.p[56].x);
        l2.a = mix(l2.a, l2.a * f, g_tint_mask_mode(i32(sf.p[57].y), l2.t) * sf.p[56].y);
//#if LAYER3
        l3.a = mix(l3.a, l3.a * f, g_tint_mask_mode(i32(sf.p[57].z), l3.t) * sf.p[56].z);
//#endif
    }
//#endif
    res = l1;
    illum = il1;
    w2 = g_layer_weight(blend2, th2, sf.p[30].y);
    res.a = mix(res.a, l2.a, w2);
    res.r = mix(res.r, l2.r, w2);
    res.m = mix(res.m, l2.m, w2);
    illum = mix(illum, il2, w2);
//#if LAYER3
    let w3 = g_layer_weight(blend3, th3, sf.p[46].y);
    res.a = mix(res.a, l3.a, w3);
    res.r = mix(res.r, l3.r, w3);
    res.m = mix(res.m, l3.m, w3);
    illum = mix(illum, il3, w3);
//#endif
//#endif
    var o: GS;
    o.albedo = res.a;
    o.illum = illum;
    o.rough = res.r;
    o.metal = res.m;
    o.nfile = vec3(0.0);
    // the light falls on the first layer's normal map (fading out where another layer covers it)
    if (sf.p[10].w <= 0.0) {
        var nt = textureSample(g_t1, s_repeat, uv_1).rgb * 2.0 - 1.0;
        nt = vec3(nt.xy * sf.p[11].w, nt.z);
        let n = normalize(i.normal);
        let tt = normalize(i.wt.xyz - n * dot(i.wt.xyz, n));
        let bb = cross(n, tt) * select(1.0, -1.0, i.wt.w < 0.0);
        var nw = normalize(tt * nt.x + bb * nt.y + n * max(nt.z, 1e-3));
//#if LAYER2
        nw = normalize(mix(nw, n, w2));
//#endif
        o.nfile = normalize((w.file_rot * vec4(nw, 0.0)).xyz);
    }
    return o;
}
//#endif

//#if SIMPLE
fn game_surface(i: SurfOut) -> GS {
    let c = textureSample(g_t0, s_repeat, i.uv);
    let cl = g_srgb(c.rgb);
    var o: GS;
    o.albedo = mix(cl, cl * i.paint, c.a);
    o.illum = o.albedo * i.gblend.z;
    o.metal = i.gblend.y;
    o.rough = i.gblend.x;
    o.nfile = vec3(0.0);
    return o;
}
//#endif

//#if PARALLAX
fn g_layer_albedo(c: vec3<f32>, at: i32, vcs: f32, paint: vec3<f32>) -> vec3<f32> {
    let k = (g_mat(at) * vec4(c, 1.0)).rgb;
    return mix(k, k * paint, vcs);
}
fn game_surface(i: SurfOut) -> GS {
    let t = i.uv;
    let n = normalize(i.normal);
    let vv = normalize(v.cam.xyz - i.world);
    let tt = normalize(i.wt.xyz - n * dot(i.wt.xyz, n));
    let bb = cross(n, tt) * select(1.0, -1.0, i.wt.w < 0.0);
    let inv_depth = 1.0 / max(dot(vv, n), 1e-3);
    // the tangent frame of the second UV set, from its derivatives (GetDerivedMapping)
    let dpx = dpdx(i.world);
    let dpy = dpdy(i.world);
    let sx = dpx - n * dot(dpx, n);
    let sy = dpy - n * dot(dpy, n);
    let hand = select(1.0, -1.0, dot(dpy, cross(n, dpx)) < 0.0);
    let tdx = dpdx(i.uv1);
    let tdy = dpdy(i.uv1);
    let area = dot(tdx, vec2(tdy.y, -tdy.x));
    let wind = select(1.0, -1.0, area < 0.0);
    let proj = vec2(tdy.y, -tdx.y) * wind;
    var t2 = sx * proj.x + sy * proj.y;
    if (abs(area) > 0.0) {
        t2 = normalize(t2);
    }
    let b2 = cross(n, t2) * (wind * hand);
    let vts = vec2(dot(vv, tt), dot(vv, bb));
    var vts2 = vec2(dot(vv, t2), dot(vv, b2));
    let p2 = sf.p[13];
    let p3 = sf.p[14];
    let pro = sf.p[15];
    let d2 = (p2.x / 1024.0) * inv_depth;
    let d3 = (p3.x / 1024.0) * inv_depth;
    let dro = (pro.x / 1024.0) * inv_depth;
    var uv2: vec2<f32>;
    var uv3: vec2<f32>;
    var uvro: vec2<f32>;
    if (p2.w > 0.5) {
        vts2 = clamp(vts2, -vec2(p2.y), vec2(p2.y));
        uv2 = i.uv1 - vts2 * d2;
    } else {
        uv2 = t - clamp(vts, -vec2(p2.y), vec2(p2.y)) * d2;
    }
    if (p3.w > 0.5) {
        vts2 = clamp(vts2, -vec2(p3.y), vec2(p3.y));
        uv3 = i.uv1 - vts2 * d3;
    } else {
        uv3 = t - clamp(vts, -vec2(p3.y), vec2(p3.y)) * d3;
    }
    if (pro.z > 0.5) {
        uvro = i.uv1 - clamp(vts2, -vec2(pro.y), vec2(pro.y)) * dro;
    } else {
        uvro = t - max(min(vts, vec2(p3.y)), -vec2(pro.y)) * dro;
    }
    let c1 = textureSample(g_t0, s_repeat, t);
    let c2 = textureSample(g_t3, s_repeat, uv2);
    let c3 = textureSample(g_t5, s_repeat, uv3);
    let m1 = textureSample(g_t2, s_repeat, t).r;
    let m2 = textureSample(g_t4, s_repeat, uv2).r;
    let vcs = sf.p[12];
    let a1 = g_layer_albedo(g_srgb(c1.rgb), 0, vcs.x, i.paint);
    let a2 = g_layer_albedo(g_srgb(c2.rgb), 4, vcs.y, i.paint);
    let a3 = g_layer_albedo(g_srgb(c3.rgb), 8, vcs.z, i.paint);
    var albedo = mix(mix(a3, a2, m2), a1, m1);
    let behind1 = 1.0 - m1;
    let behind2 = 1.0 - m2;
    let vis3 = behind1 * behind2;
    let et2 = exp2(p2.z) * sf.p[16].rgb;
    let et3 = exp2(p3.z) * sf.p[17].rgb;
    let e2 = p2.z * c2.a * behind1 * g_luma(et2);
    let e3 = p3.z * c3.a * behind2 * g_luma(et3);
    albedo = mix(albedo, et2 * albedo, (1.0 - vis3) * g_sat(e2));
    albedo = mix(albedo, et3 * albedo, vis3 * g_sat(e3));
    let self_illum = mix(behind1 * e2, e3, vis3);
    var o: GS;
    o.albedo = albedo;
    o.illum = albedo * self_illum * sf.p[17].w;
    let reflective = step(textureSample(g_t6, s_repeat, uvro).r, 0.5);
    let r1 = mix(1.0, textureSample(g_t1, s_repeat, t).a, reflective);
    o.rough = mix(r1, 1.0, behind1 * pro.w);
    o.metal = 0.0;
    o.nfile = vec3(0.0);
    return o;
}
//#endif

// ---- the baked light on the surface (bakedlight.js gameLight / gameReflection with the surface's normal)

fn s_reflection(i: SurfOut, n: vec3<f32>, albedo: vec3<f32>, rough: f32, metal: f32, baked: vec3<f32>) -> vec3<f32> {
    if (w.env_box_min.w < 0.5) {
        return vec3(0.0);
    }
    let p = g_game_pos(i);
    let vv = normalize(game_axes((w.file_rot * vec4(v.cam.xyz - i.world, 0.0)).xyz));
    let r_ = reflect(-vv, n);
    let r2 = rough * rough;
    let smooth1 = clamp(1.0 - r2, 0.0, 1.0);
    let dominant = normalize(mix(n, r_, smooth1 * (sqrt(smooth1) + r2)));
    let local_pos = (w.env_to_local * vec4(p, 1.0)).xyz;
    let to_local = mat3x3<f32>(w.env_to_local[0].xyz, w.env_to_local[1].xyz, w.env_to_local[2].xyz);
    let to_world = mat3x3<f32>(w.env_to_world[0].xyz, w.env_to_world[1].xyz, w.env_to_world[2].xyz);
    let hit = cubemap_box(local_pos, to_local * r_);
    let coords = to_world * normalize(mix(normalize(hit), to_local * n, sqrt(rough)));
    var env = textureSampleLevel(t_env, s_repeat, panorama_uv(coords), rough * w.env_box_max.w).rgb;
    var env_luma = dot(vec4(n, 1.0), w.env_sh);
//#if LM
    let from_lm = mix(clamp(-2.0 + 10.0 * rough, 0.0, 1.0), 0.0, metal);
    let lm = lightmap_sh(i.lm_uv, dominant);
    env = mix(env, lm, from_lm);
    env_luma = mix(env_luma, dot(lm, vec3(0.2126, 0.7152, 0.0722)), from_lm);
//#endif
    let ceiling = mix(1.0, 3.0, clamp((rough - 0.4) / 0.6, 0.0, 1.0));
    var norm = 1.0;
    if (env_luma > 0.0) {
        norm = min(dot(baked, vec3(0.2126, 0.7152, 0.0722)) / env_luma, ceiling);
    }
    let f0 = mix(vec3(0.04), albedo, metal);
    return env * norm * env_brdf(f0, rough, max(dot(n, vv), 0.0));
}

@fragment
fn fs_surface(i: SurfOut) -> @location(0) vec4<f32> {
    let s = game_surface(i);
    let alpha = sf.p[62].y;
    if (sf.p[62].x >= 0.0 && alpha < sf.p[62].x) {
        discard;
    }
    var nf = g_file_normal(i);
    if (dot(s.nfile, s.nfile) > 0.25) {
        nf = s.nfile;
    }
    let n = normalize(game_axes(nf));
    var light: vec3<f32>;
    var moon_visible = 1.0;
//#if LM
    light = lightmap_sh(i.lm_uv, n);
    moon_visible = clamp(1.0 - dot(textureSampleLevel(t_shadows, s_clamp, i.lm_uv, 0.0), w.lm_moon_channel), 0.0, 1.0);
    moon_visible *= moon_visible;
//#else
    let h = probe_irradiance(g_game_pos(i), n);
    if (!h.ok) {
        // not covered by a probe volume: gameLight() is 1
        return vec4(fog2(s.albedo + s.illum, i.dist), alpha);
    }
    light = h.light * w.lm.x;
    if (w.lm.z > 0.5) {
        let vis = clamp(1.0 - dot(h.shadow, w.lm_moon_channel), 0.0, 1.0);
        moon_visible = vis * vis;
    }
//#endif
    let total = light + w.lm_moon_color.rgb * max(dot(n, w.lm_moon_dir.xyz), 0.0) * moon_visible + point_lights(g_game_pos(i), n);
    var col = s.albedo * total + s.illum;
    let rough = clamp(s.rough, 0.02, 1.0);
    col = col * (1.0 - s.metal) + s_reflection(i, n, s.albedo, rough, s.metal, light) * alpha;
    return vec4(fog2(col, i.dist), alpha);
}
