// FINAL_FRAG: lens softness, detail, glow, exposure + white balance, tone curve, colour grade,
// film grain, outline and outer glow, then the background (scene layer, wave 2), the preview
// backdrop or straight alpha for export.

struct U {
    res: vec4<f32>,            // xy resolution, z output (1 preview, 2 export), w seed
    a: vec4<f32>,              // x bloom, y soft norm, z exposure, w tone
    b: vec4<f32>,              // x contrast, y saturation, z grain, w grain size
    wb: vec4<f32>,             // xyz white balance, w chromatic aberration
    c: vec4<f32>,              // x sharpen, y clarity, z mist, w fade
    d: vec4<f32>,              // x bleach, y outline (px), z glow, w glow gamma
    shadow_tint: vec4<f32>,
    highlight_tint: vec4<f32>,
    outline_color: vec4<f32>,
    glow_color: vec4<f32>,
    backdrop: vec4<f32>,       // xyz colour, w checker
    env: vec4<f32>,            // x env on, y vignette, z wrap, w env glow
    env_bloom: vec4<f32>,      // x game bloom strength
    env_bloom_w: vec4<f32>,
    scene: vec4<f32>,          // x scene contrast, y scene saturation
    scene_shadow: vec4<f32>,
    scene_high: vec4<f32>,
};

@group(0) @binding(0) var t_comp: texture_2d<f32>;
@group(0) @binding(1) var t_bloom: texture_2d<f32>;
@group(0) @binding(2) var t_soft: texture_2d<f32>;
@group(0) @binding(3) var t_mist: texture_2d<f32>;
@group(0) @binding(4) var t_env: texture_2d<f32>;
@group(0) @binding(5) var t_env_soft: texture_2d<f32>;
@group(0) @binding(6) var t_env_b1: texture_2d<f32>;
@group(0) @binding(7) var t_env_b2: texture_2d<f32>;
@group(0) @binding(8) var t_env_b3: texture_2d<f32>;
@group(0) @binding(9) var t_env_b4: texture_2d<f32>;
@group(0) @binding(10) var samp: sampler;
@group(0) @binding(11) var<uniform> u: U;

fn tex(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(t, samp, uv, 0.0);
}

fn luma(c: vec3<f32>) -> f32 { return dot(c, vec3(0.2126, 0.7152, 0.0722)); }

fn soft_noise(p: vec2<f32>) -> f32 {
    let seed = u.res.w;
    let i = floor(p);
    var f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash12(i + seed), hash12(i + vec2(1.0, 0.0) + seed), f.x),
               mix(hash12(i + vec2(0.0, 1.0) + seed), hash12(i + vec2(1.0, 1.0) + seed), f.x), f.y);
}

fn tone_neutral(color_in: vec3<f32>) -> vec3<f32> {
    let start_compression = 0.76;
    let desaturation = 0.15;
    var color = color_in;
    let x = min(color.r, min(color.g, color.b));
    let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
    color -= offset;
    let peak = max(color.r, max(color.g, color.b));
    if (peak < start_compression) {
        return color;
    }
    let d = 1.0 - start_compression;
    let new_peak = 1.0 - d * d / (peak + d - start_compression);
    color *= new_peak / peak;
    let g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return mix(color, vec3(new_peak), g);
}

fn tone_aces(x_in: vec3<f32>) -> vec3<f32> {
    let x = x_in * 0.6;
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3(0.0), vec3(1.0));
}

fn tone_agx(v_in: vec3<f32>) -> vec3<f32> {
    // GLSL mat3(...) takes columns: the same nine numbers in the same order make the same matrix here
    let in_m = mat3x3<f32>(
        vec3(0.842479062253094, 0.0423282422610123, 0.0423756549057051),
        vec3(0.0784335999999992, 0.878468636469772, 0.0784336),
        vec3(0.0792237451477643, 0.0791661274605434, 0.879142973793104));
    let out_m = mat3x3<f32>(
        vec3(1.19687900512017, -0.0528968517574562, -0.0529716355144438),
        vec3(-0.0980208811401368, 1.15190312990417, -0.0980434501171241),
        vec3(-0.0990297440797205, -0.0989611768448433, 1.15107367264116));
    var val = in_m * v_in;
    val = clamp(log2(max(val, vec3(1e-10))), vec3(-12.47393), vec3(4.026069));
    val = (val + 12.47393) / 16.5;
    let x2 = val * val;
    let x4 = x2 * x2;
    val = 15.5 * x4 * x2 - 40.14 * x4 * val + 31.96 * x4 - 6.868 * x2 * val + 0.4298 * x2 + 0.1191 * val - 0.00232;
    val = out_m * val;
    return pow(clamp(val, vec3(0.0), vec3(1.0)), vec3(2.2));
}

// Deadlock's own curve (basepostprocess_deadlock.vpost), as TonemapColor in Source 2 Viewer.
fn tone_valve(x_in: vec3<f32>) -> vec3<f32> {
    let x = min(x_in * 1.8650, vec3(15.9956));
    let n = x * (0.3538 * x + 0.3258 * 0.2528);
    let d = x * (0.3538 * x + 0.3258) + 0.6966 * 0.7819;
    return clamp(n / d * 1.048330, vec3(0.0), vec3(1.0));
}

fn tone(c: vec3<f32>) -> vec3<f32> {
    let t = i32(u.a.w);
    if (t == 4) { return tone_valve(c); }
    if (t == 1) { return tone_aces(c); }
    if (t == 2) { return tone_agx(c); }
    if (t == 3) { return clamp(c, vec3(0.0), vec3(1.0)); }
    return clamp(tone_neutral(c), vec3(0.0), vec3(1.0));
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    // GLSL pow of a negative base is undefined; tone() already clamps to 0..1
    return mix(12.92 * c, 1.055 * pow(max(c, vec3(0.0)), vec3(1.0 / 2.4)) - 0.055, step(vec3(0.0031308), c));
}

// colour grade + film finish of a tone-mapped colour
fn grade(mapped: vec3<f32>, uv: vec2<f32>, frag: vec2<f32>) -> vec3<f32> {
    var g = to_srgb(mapped);
    g = (g - 0.5) * u.b.x * u.scene.x + 0.5;
    let l = luma(g);
    g = mix(vec3(l), g, u.b.y * u.scene.y);
    let lc = clamp(l, 0.0, 1.0);
    let bleach = u.d.x;
    if (bleach > 0.0) {
        let ov = mix(2.0 * g * lc, 1.0 - 2.0 * (1.0 - g) * (1.0 - lc), step(0.45, lc));
        g = mix(g, clamp(ov, vec3(0.0), vec3(1.0)), bleach);
    }
    g += (u.shadow_tint.rgb + u.scene_shadow.rgb) * (1.0 - lc) * (1.0 - lc) + (u.highlight_tint.rgb + u.scene_high.rgb) * lc * lc;
    g = mix(g, 0.06 + g * 0.9, u.c.w);
    let grain = soft_noise(uv * u.res.xy / u.b.w) * 0.65 + hash12(frag + u.res.w * 91.7) * 0.35 - 0.5;
    g += grain * u.b.z * (1.0 - 0.55 * abs(2.0 * lc - 1.0));
    return clamp(g, vec3(0.0), vec3(1.0));
}

@fragment
fn fs(i: FsOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let frag = i.pos.xy;
    let px = 1.0 / u.res.xy;
    let c = tex(t_comp, uv);
    var col = c.rgb; // premultiplied
    let ca = u.wb.w;
    if (ca > 0.0) {
        let d = uv - 0.5;
        let off = d * (0.25 + dot(d, d)) * ca;
        col = vec3(tex(t_comp, uv + off).r, c.g, tex(t_comp, uv - off).b);
    }
    // detail: sharpening and local contrast on the true surface colour, so edges get no halo
    let sharpen = u.c.x;
    let clarity = u.c.y;
    // the taps are read outside the branch (WGSL wants uniform control flow for sampling)
    let n = tex(t_comp, uv + vec2(px.x, 0.0)) + tex(t_comp, uv - vec2(px.x, 0.0))
          + tex(t_comp, uv + vec2(0.0, px.y)) + tex(t_comp, uv - vec2(0.0, px.y));
    let soft = tex(t_soft, uv) * u.a.y;
    if (c.a > 0.002 && (sharpen > 0.0 || clarity > 0.0)) {
        var surf = col / c.a;
        if (sharpen > 0.0 && n.a > 0.01) {
            surf += (surf - n.rgb / n.a) * sharpen;
        }
        if (clarity > 0.0 && soft.a > 0.05) {
            surf += (surf - soft.rgb / soft.a) * clarity;
        }
        col = max(surf, vec3(0.0)) * c.a;
    }
    // soft focus: a gently blurred copy over the sharp picture
    let mist = u.c.z;
    let m = tex(t_mist, uv);
    let env_on = u.env.x > 0.5;
    if (mist > 0.0) {
        let blurred = select(vec3(0.0), m.rgb / m.a, m.a > 0.01);
        col = mix(col, blurred * c.a, mist) + m.rgb * (1.0 - c.a) * mist * select(1.0, 0.3, env_on);
    }
    col += tex(t_bloom, uv).rgb * u.a.x;
    let exposure = u.a.z;
    let wb = u.wb.rgb;
    col *= exposure * wb;

    // light that spills past the silhouette (glow, soft focus) gets its own coverage
    var mapped = tone(col);
    let cover = clamp(max(c.a, max(mapped.r, max(mapped.g, mapped.b))), 0.0, 1.0);
    mapped = select(vec3(0.0), tone(col / cover), cover > 1e-4);

    let g = grade(mapped, uv, frag);

    var pm = g * cover;
    var alpha = cover;
    let outline = u.d.y;
    if (outline > 0.0) {
        var dil = 0.0;
        for (var k = 0; k < 24; k++) {
            let a = f32(k) * 0.2617994;
            let o = vec2(cos(a), sin(a)) * outline * px;
            dil = max(dil, tex(t_comp, uv + o).a);
            if (k % 2 == 0) {
                dil = max(dil, tex(t_comp, uv + o * 0.5).a);
            }
        }
        pm += u.outline_color.rgb * dil * (1.0 - alpha);
        alpha += dil * (1.0 - alpha);
    }
    let glow = u.d.z;
    if (glow > 0.0) {
        let spread = clamp(soft.a, 0.0, 1.0);
        let ga = clamp(pow(spread, u.d.w) * glow * 1.6, 0.0, 1.0);
        pm += u.glow_color.rgb * ga * (1.0 - alpha);
        alpha += ga * (1.0 - alpha);
    }

    // the scene background (filled in by the environment layer, wave 2)
    let wide = tex(t_env_soft, uv).rgb;
    let env_base = tex(t_env, uv).rgb;
    let eb = tex(t_env_b1, uv).rgb * u.env_bloom_w.x + tex(t_env_b2, uv).rgb * u.env_bloom_w.y
           + tex(t_env_b3, uv).rgb * u.env_bloom_w.z + tex(t_env_b4, uv).rgb * u.env_bloom_w.w;
    if (env_on) {
        let env_glow = u.env.w;
        var env_lin = env_base + max(wide - 0.55, vec3(0.0)) * env_glow;
        if (u.env_bloom.x > 0.0) {
            env_lin += eb * u.env_bloom.x;
        }
        let env = grade(tone(env_lin * exposure * wb), uv, frag);
        var pic = pm + env * (1.0 - alpha);
        pic += grade(tone(max(wide - 0.55, vec3(0.0)) * env_glow * 0.5 * exposure * wb), uv, frag) * alpha * (1.0 - pic);
        let wrap = u.env.z;
        if (wrap > 0.0) {
            let inside = clamp(alpha - m.a, 0.0, 1.0);
            let around = grade(tone(wide * exposure * wb), uv, frag);
            pic += around * inside * wrap * (1.0 - pic);
        }
        // darker toward the corners, as a real lens gives
        let edge = length((uv - 0.5) * vec2(1.05, 1.0)) * 2.0;
        return vec4(pic * (1.0 - u.env.y * smoothstep(0.5, 1.45, edge)), 1.0);
    }
    if (u.res.z > 1.5) {
        // export: straight alpha
        return vec4(select(vec3(0.0), pm / alpha, alpha > 1e-4), alpha);
    }
    // preview over the backdrop (WebGL counted gl_FragCoord from the bottom; the checker is the same either way)
    let ch = (floor(frag.x / 14.0) + floor(frag.y / 14.0)) % 2.0;
    // w: 0 flat colour, 1 checker, 2 grey gradient (light top, dark bottom)
    let grad = mix(u.backdrop.rgb * 1.0, u.backdrop.rgb * 0.18, smoothstep(0.0, 1.0, uv.y));
    let flat = select(u.backdrop.rgb, grad, u.backdrop.w > 1.5);
    let bd = mix(flat, mix(vec3(0.14), vec3(0.2), ch), select(0.0, 1.0, abs(u.backdrop.w - 1.0) < 0.5));
    return vec4(bd * (1.0 - alpha) + pm + (hash12(frag * 1.37 + 5.3) - 0.5) / 255.0, 1.0);
}
