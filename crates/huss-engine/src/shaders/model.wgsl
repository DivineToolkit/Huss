// The character: three.js r187 MeshStandardMaterial (physically correct lights, GGX, DFG LUT
// multi-scattering, PCF shadows, derivative TBN normal maps, aoMap, PMREM env) with 1.2.7's
// painted patch (character.js makePaintedMaterial) before opaque_fragment.
// Everything is lit in view space, like three.js.

const PI: f32 = 3.141592653589793;
const PI2: f32 = 6.283185307179586;
const RECIPROCAL_PI: f32 = 0.3183098861837907;
const EPSILON: f32 = 1e-6;

// One render sample (dynamic offset). Directions are view space, pointing at the light.
struct Frame {
    view: mat4x4<f32>,
    proj: mat4x4<f32>,
    key_shadow: mat4x4<f32>,   // world -> key shadow clip (0..1 depth)
    sky_shadow: mat4x4<f32>,
    key_dir: vec4<f32>,        // w: key casts a shadow
    key_color: vec4<f32>,      // colour * intensity; w: key normal bias
    fill_dir: vec4<f32>,
    fill_color: vec4<f32>,
    sky_dir: vec4<f32>,        // w: sky light on (it always casts a shadow)
    sky_color: vec4<f32>,      // w: sky normal bias
    ambient: vec4<f32>,        // colour * intensity
    shadow: vec4<f32>,         // x key bias, y sky bias, z key map size, w sky map size
    rim_a_color: vec4<f32>,    // w: power
    rim_a_dir: vec4<f32>,
    rim_b_color: vec4<f32>,
    rim_b_dir: vec4<f32>,
    look: vec4<f32>,           // x relight, y texture gain, z roughness, w env map max lod (0 = no env map)
    ground: vec4<f32>,         // x opacity, y ground height, z centre x, w centre z
    ground2: vec4<f32>,        // x half size, y env intensity
};

struct ModelInfo {
    flags: vec4<f32>,          // x: 1 = skin on the GPU, 0 = positions are already posed
};

struct Part {
    color: vec4<f32>,          // material colour (linear)
    flags: vec4<f32>,          // x alpha test cutoff (0 none), y normal map, z ORM map, w vertex colours
    pbr: vec4<f32>,            // x uPbr, y rim scale, z double sided, w blended (keeps its alpha)
};

@group(0) @binding(0) var<uniform> f: Frame;
@group(0) @binding(1) var key_map: texture_depth_2d;
@group(0) @binding(2) var sky_map: texture_depth_2d;
@group(0) @binding(3) var shadow_samp: sampler_comparison;
@group(0) @binding(4) var dfg_lut: texture_2d<f32>;
@group(0) @binding(5) var env_map: texture_cube<f32>;
@group(0) @binding(6) var clamp_samp: sampler;

@group(1) @binding(0) var<storage, read> bones: array<mat4x4<f32>>;
@group(1) @binding(1) var<uniform> model: ModelInfo;

@group(2) @binding(0) var<uniform> part: Part;
@group(2) @binding(1) var map_tex: texture_2d<f32>;
@group(2) @binding(2) var normal_tex: texture_2d<f32>;
@group(2) @binding(3) var orm_tex: texture_2d<f32>;
@group(2) @binding(4) var tex_samp: sampler;

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(1) nor: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) joints: vec4<u32>,
    @location(5) weights: vec4<f32>,
};

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) view_pos: vec3<f32>,      // vViewPosition = -mvPosition
    @location(1) normal: vec3<f32>,        // view space
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) key_coord: vec4<f32>,
    @location(5) sky_coord: vec4<f32>,
};

struct Skinned {
    pos: vec3<f32>,
    nor: vec3<f32>,
};

// three.js skinning_vertex / skinnormal_vertex: weights are used as they are (not renormalised).
fn skin(v: VIn) -> Skinned {
    var s: Skinned;
    if (model.flags.x < 0.5) {
        s.pos = v.pos;
        s.nor = v.nor;
        return s;
    }
    let m = bones[v.joints.x] * v.weights.x + bones[v.joints.y] * v.weights.y
          + bones[v.joints.z] * v.weights.z + bones[v.joints.w] * v.weights.w;
    s.pos = (m * vec4(v.pos, 1.0)).xyz;
    s.nor = (m * vec4(v.nor, 0.0)).xyz;
    return s;
}

// three's shadowmap_vertex: world position pushed along the world normal, into the light's clip space
fn shadow_coord(m: mat4x4<f32>, world: vec3<f32>, world_n: vec3<f32>, normal_bias: f32) -> vec4<f32> {
    return m * vec4(world + world_n * normal_bias, 1.0);
}

@vertex
fn vs_scene(v: VIn) -> VOut {
    let s = skin(v);
    var o: VOut;
    let mv = f.view * vec4(s.pos, 1.0);
    o.clip = f.proj * mv;
    o.view_pos = -mv.xyz;
    o.normal = (f.view * vec4(s.nor, 0.0)).xyz;
    o.uv = v.uv;
    o.color = v.color;
    // transformNormalByInverseViewMatrix(transformedNormal) = the normalised world normal
    let wn = normalize(s.nor);
    o.key_coord = shadow_coord(f.key_shadow, s.pos, wn, f.key_color.w);
    o.sky_coord = shadow_coord(f.sky_shadow, s.pos, wn, f.sky_color.w);
    return o;
}

// ------------------------------------------------------------------ shadows (three r187 PCF)

fn ign(p: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715))));
}

fn vogel(i: i32, n: i32, phi: f32) -> vec2<f32> {
    let r = sqrt((f32(i) + 0.5) / f32(n));
    let theta = f32(i) * 2.399963229728653 + phi;
    return vec2(cos(theta), sin(theta)) * r;
}

fn get_shadow(map: texture_depth_2d, size: f32, bias: f32, coord_in: vec4<f32>, frag: vec2<f32>) -> f32 {
    var c = coord_in.xyz / coord_in.w;
    // clip -> texture (WebGPU: v grows downward); depth is already 0..1
    var uv = vec2(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    let z = c.z + bias;
    let in_frustum = uv.x >= 0.0 && uv.x <= 1.0 && uv.y >= 0.0 && uv.y <= 1.0 && z <= 1.0;
    let radius = vec2(1.0 / size);
    let phi = ign(frag) * PI2;
    var s = 0.0;
    for (var i = 0; i < 5; i++) {
        s += textureSampleCompareLevel(map, shadow_samp, uv + vogel(i, 5, phi) * radius, z);
    }
    return select(1.0, s * 0.2, in_frustum);
}

// ------------------------------------------------------------------ BRDF (lights_physical_pars_fragment)

fn pow2(x: f32) -> f32 { return x * x; }

fn F_Schlick(f0: vec3<f32>, f90: f32, dotVH: f32) -> vec3<f32> {
    let fresnel = exp2((-5.55473 * dotVH - 6.98316) * dotVH);
    return f0 * (1.0 - fresnel) + (f90 * fresnel);
}

fn V_GGX_SmithCorrelated(alpha: f32, dotNL: f32, dotNV: f32) -> f32 {
    let a2 = pow2(alpha);
    let gv = dotNL * sqrt(a2 + (1.0 - a2) * pow2(dotNV));
    let gl = dotNV * sqrt(a2 + (1.0 - a2) * pow2(dotNL));
    return 0.5 / max(gv + gl, EPSILON);
}

fn D_GGX(alpha: f32, dotNH: f32) -> f32 {
    let a2 = pow2(alpha);
    let denom = pow2(dotNH) * (a2 - 1.0) + 1.0;
    return RECIPROCAL_PI * a2 / pow2(denom);
}

struct Mat {
    diffuse_contribution: vec3<f32>,
    diffuse_color: vec3<f32>,
    specular_color: vec3<f32>,
    specular_blended: vec3<f32>,
    roughness: f32,
    metalness: f32,
    dfg: vec2<f32>,
    msc: vec3<f32>,
};

fn BRDF_GGX(l: vec3<f32>, v: vec3<f32>, n: vec3<f32>, m: Mat) -> vec3<f32> {
    let roughness = max(m.roughness, 0.045);
    let alpha = pow2(roughness);
    let h = normalize(l + v);
    let dotNL = saturate(dot(n, l));
    let dotNV = saturate(dot(n, v));
    let dotNH = saturate(dot(n, h));
    let dotVH = saturate(dot(v, h));
    let F = F_Schlick(m.specular_blended, 1.0, dotVH);
    return F * (V_GGX_SmithCorrelated(alpha, dotNL, dotNV) * D_GGX(alpha, dotNH));
}

struct Reflected {
    direct_diffuse: vec3<f32>,
    direct_specular: vec3<f32>,
    indirect_diffuse: vec3<f32>,
    indirect_specular: vec3<f32>,
};

fn RE_Direct(dir: vec3<f32>, color: vec3<f32>, n: vec3<f32>, v: vec3<f32>, m: Mat, r: ptr<function, Reflected>) {
    let dotNL = saturate(dot(n, dir));
    let irradiance = dotNL * color;
    (*r).direct_specular += irradiance * BRDF_GGX(dir, v, n, m) * m.msc;
    let h = normalize(dir + v);
    let dotVH = saturate(dot(v, h));
    let F = F_Schlick(m.specular_color, 1.0, dotVH);
    (*r).direct_diffuse += irradiance * (RECIPROCAL_PI * m.diffuse_contribution) * (1.0 - F);
}

struct Scatter {
    single: vec3<f32>,
    multi: vec3<f32>,
};

fn multiscattering(fab: vec2<f32>, specular: vec3<f32>, f90: f32) -> Scatter {
    let FssEss = specular * fab.x + f90 * fab.y;
    let Ess = fab.x + fab.y;
    let Ems = 1.0 - Ess;
    let Favg = specular + (1.0 - specular) * 0.047619;
    let Fms = FssEss * Favg / (1.0 - Ems * Favg);
    var s: Scatter;
    s.single = FssEss;
    s.multi = Fms * Ems;
    return s;
}

fn view_to_world(d: vec3<f32>) -> vec3<f32> {
    // (vec4(d, 0) * viewMatrix).xyz: the transpose of the view rotation
    return normalize((vec4(d, 0.0) * f.view).xyz);
}

fn env_lod(lod: f32, d: vec3<f32>) -> vec3<f32> {
    return textureSampleLevel(env_map, clamp_samp, d, lod).rgb;
}

fn roughness_to_mip(roughness: f32) -> f32 {
    let r = clamp(roughness, 0.0, 1.0);
    return f.look.w * r * (2.0 - r);
}

fn computeSpecularOcclusion(dotNV: f32, ao: f32, roughness: f32) -> f32 {
    return saturate(pow(dotNV + ao, exp2(-16.0 * roughness - 1.0)) - 1.0 + ao);
}

// ------------------------------------------------------------------ fragment

// three's getTangentFrame. WebGPU's dpdy runs down the screen (WebGL's up), so it is negated
// to keep the frame's handedness.
fn tangent_frame(eye_pos: vec3<f32>, surf_norm: vec3<f32>, uv: vec2<f32>) -> mat3x3<f32> {
    let q0 = dpdx(eye_pos);
    let q1 = -dpdy(eye_pos);
    let st0 = dpdx(uv);
    let st1 = -dpdy(uv);
    let N = surf_norm;
    let q1perp = cross(q1, N);
    let q0perp = cross(N, q0);
    let T = q1perp * st0.x + q0perp * st1.x;
    let B = q1perp * st0.y + q0perp * st1.y;
    let det = max(dot(T, T), dot(B, B));
    let scale = select(inverseSqrt(det), 0.0, det == 0.0);
    return mat3x3(T * scale, B * scale, N);
}

@fragment
fn fs_scene(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // map_fragment, color_fragment, alphatest_fragment
    var diffuse = part.color * textureSample(map_tex, tex_samp, i.uv);
    if (part.flags.w > 0.5) {
        diffuse *= i.color;
    }
    if (part.flags.x > 0.0 && diffuse.a < part.flags.x) {
        discard;
    }
    let orm = textureSample(orm_tex, tex_samp, i.uv);
    let has_orm = part.flags.z > 0.5;
    let roughness_factor = f.look.z * select(1.0, orm.g, has_orm);
    let metalness_factor = select(0.0, orm.b, has_orm);

    // normal_fragment_begin / normal_fragment_maps
    let face = select(-1.0, 1.0, front);
    let double_sided = part.pbr.z > 0.5;
    var normal = normalize(i.normal);
    if (double_sided) {
        normal *= face;
    }
    let non_perturbed = normal;
    let map_n = textureSample(normal_tex, tex_samp, i.uv).xyz * 2.0 - 1.0;
    if (part.flags.y > 0.5) {
        var tbn = tangent_frame(-i.view_pos, normal, i.uv);
        if (double_sided) {
            tbn[0] *= face;
            tbn[1] *= face;
        }
        normal = normalize(tbn * map_n);
    }

    // lights_physical_fragment
    var m: Mat;
    m.diffuse_color = diffuse.rgb;
    m.diffuse_contribution = diffuse.rgb * (1.0 - metalness_factor);
    m.metalness = metalness_factor;
    let dxy = max(abs(dpdx(non_perturbed)), abs(dpdy(non_perturbed)));
    let geometry_roughness = max(max(dxy.x, dxy.y), dxy.z);
    m.roughness = min(max(roughness_factor, 0.045) + geometry_roughness, 1.0);
    m.specular_color = vec3(0.04);
    m.specular_blended = mix(m.specular_color, diffuse.rgb, metalness_factor);

    // lights_fragment_begin
    let v = normalize(i.view_pos);
    let dotNVms = saturate(dot(normal, v));
    m.dfg = textureSampleLevel(dfg_lut, clamp_samp, vec2(m.roughness, dotNVms), 0.0).rg;
    let EssMs = m.dfg.x + m.dfg.y;
    m.msc = 1.0 + m.specular_blended * (1.0 / EssMs - 1.0);

    var r: Reflected;
    r.direct_diffuse = vec3(0.0);
    r.direct_specular = vec3(0.0);
    r.indirect_diffuse = vec3(0.0);
    r.indirect_specular = vec3(0.0);

    // directional lights: key (shadowed), fill, sky (shadowed)
    var key_col = f.key_color.rgb;
    if (f.key_dir.w > 0.5) {
        key_col *= get_shadow(key_map, f.shadow.z, f.shadow.x, i.key_coord, i.clip.xy);
    }
    RE_Direct(f.key_dir.xyz, key_col, normal, v, m, &r);
    RE_Direct(f.fill_dir.xyz, f.fill_color.rgb, normal, v, m, &r);
    if (f.sky_dir.w > 0.5) {
        let sky_col = f.sky_color.rgb * get_shadow(sky_map, f.shadow.w, f.shadow.y, i.sky_coord, i.clip.xy);
        RE_Direct(f.sky_dir.xyz, sky_col, normal, v, m, &r);
    }

    // indirect: ambient light (+ the room environment's irradiance and reflections)
    let irradiance = f.ambient.rgb;
    var ibl_irradiance = vec3(0.0);
    var radiance = vec3(0.0);
    let env_on = f.look.w > 0.0;
    if (env_on) {
        let env_i = f.ground2.y;
        ibl_irradiance = PI * env_lod(f.look.w, view_to_world(normal)) * env_i;
        var reflect_vec = reflect(-v, normal);
        reflect_vec = normalize(mix(reflect_vec, normal, pow2(pow2(m.roughness))));
        radiance = env_lod(roughness_to_mip(m.roughness), view_to_world(reflect_vec)) * env_i;
    }
    // RE_IndirectDiffuse_Physical
    let sd = multiscattering(m.dfg, m.specular_color, 1.0);
    r.indirect_diffuse += irradiance * (RECIPROCAL_PI * m.diffuse_contribution) * (1.0 - sd.single - sd.multi);
    // RE_IndirectSpecular_Physical
    let sm = multiscattering(m.dfg, m.diffuse_color, 1.0);
    let single = mix(sd.single, sm.single, m.metalness);
    let multi = mix(sd.multi, sm.multi, m.metalness);
    let total_dielectric = sd.single + sd.multi;
    let cos_irr = ibl_irradiance * RECIPROCAL_PI;
    r.indirect_specular += radiance * single + multi * cos_irr;
    r.indirect_diffuse += m.diffuse_contribution * (1.0 - total_dielectric) * cos_irr;

    // aomap_fragment (the ORM's red channel)
    if (has_orm) {
        let ao = orm.r;
        r.indirect_diffuse *= ao;
        if (env_on) {
            r.indirect_specular *= computeSpecularOcclusion(saturate(dot(normal, v)), ao, m.roughness);
        }
    }

    var outgoing = r.direct_diffuse + r.indirect_diffuse + r.direct_specular + r.indirect_specular;

    // 1.2.7's painted patch
    let cine_n = normalize(normal);
    outgoing = mix(diffuse.rgb * f.look.y, outgoing, max(f.look.x, part.pbr.x));
    let edge = 1.0 - saturate(dot(cine_n, v));
    outgoing += part.pbr.y * f.rim_a_color.rgb * pow(edge, f.rim_a_color.w) * smoothstep(-0.25, 0.75, dot(cine_n, f.rim_a_dir.xyz));
    outgoing += part.pbr.y * f.rim_b_color.rgb * pow(edge, f.rim_b_color.w) * smoothstep(-0.25, 0.75, dot(cine_n, f.rim_b_dir.xyz));

    // opaque_fragment: opaque materials write alpha 1
    let a = select(1.0, diffuse.a, part.pbr.w > 0.5);
    return vec4(outgoing, a);
}

// ------------------------------------------------------------------ shadow maps (depth only)

struct SOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color_a: f32,
};

@vertex
fn vs_shadow_key(v: VIn) -> SOut {
    let s = skin(v);
    var o: SOut;
    o.clip = f.key_shadow * vec4(s.pos, 1.0);
    o.uv = v.uv;
    o.color_a = v.color.a;
    return o;
}

@vertex
fn vs_shadow_sky(v: VIn) -> SOut {
    let s = skin(v);
    var o: SOut;
    o.clip = f.sky_shadow * vec4(s.pos, 1.0);
    o.uv = v.uv;
    o.color_a = v.color.a;
    return o;
}

// three's depth material keeps the alpha test (map + cutoff)
@fragment
fn fs_shadow(i: SOut) {
    if (part.flags.x > 0.0) {
        var a = part.color.a * textureSample(map_tex, tex_samp, i.uv).a;
        if (part.flags.w > 0.5) {
            a *= i.color_a;
        }
        if (a < part.flags.x) {
            discard;
        }
    }
}

// ------------------------------------------------------------------ ground: ShadowMaterial plane

struct GOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) key_coord: vec4<f32>,
    @location(1) sky_coord: vec4<f32>,
};

@vertex
fn vs_ground(@builtin(vertex_index) vi: u32) -> GOut {
    // two triangles facing up (+Y), counter-clockwise from above
    var corners = array<vec2<f32>, 6>(vec2(-1.0, 1.0), vec2(1.0, 1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0), vec2(1.0, -1.0), vec2(-1.0, -1.0));
    let c = corners[vi] * f.ground2.x;
    let world = vec3(f.ground.z + c.x, f.ground.y, f.ground.w + c.y);
    var o: GOut;
    o.clip = f.proj * f.view * vec4(world, 1.0);
    let n = vec3(0.0, 1.0, 0.0);
    o.key_coord = shadow_coord(f.key_shadow, world, n, f.key_color.w);
    o.sky_coord = shadow_coord(f.sky_shadow, world, n, f.sky_color.w);
    return o;
}

@fragment
fn fs_ground(i: GOut) -> @location(0) vec4<f32> {
    if (f.ground2.z > 0.5) {
        // On a map: the share of this sample's light that the character blocks. Each light counts by how
        // much it lights a flat floor (its height above the horizon), so sky light from the horizon,
        // which throws endless streaks, adds almost nothing.
        let lum = vec3(0.2126, 0.7152, 0.0722);
        var total = 0.0;
        var lit = 0.0;
        if (f.key_dir.w > 0.5) {
            let wk = dot(f.key_color.rgb, lum) * max(view_to_world(f.key_dir.xyz).y, 0.0);
            total += wk;
            lit += wk * get_shadow(key_map, f.shadow.z, f.shadow.x, i.key_coord, i.clip.xy);
        }
        if (f.sky_dir.w > 0.5) {
            let ws = dot(f.sky_color.rgb, lum) * max(view_to_world(f.sky_dir.xyz).y, 0.0);
            total += ws;
            lit += ws * get_shadow(sky_map, f.shadow.w, f.shadow.y, i.sky_coord, i.clip.xy);
        }
        let shade = select(0.0, 1.0 - lit / total, total > 1e-6);
        return vec4(0.0, 0.0, 0.0, f.ground.x * shade);
    }
    // getShadowMask: every shadow-casting directional light
    var mask = 1.0;
    if (f.key_dir.w > 0.5) {
        mask *= get_shadow(key_map, f.shadow.z, f.shadow.x, i.key_coord, i.clip.xy);
    }
    if (f.sky_dir.w > 0.5) {
        mask *= get_shadow(sky_map, f.shadow.w, f.shadow.y, i.sky_coord, i.clip.xy);
    }
    return vec4(0.0, 0.0, 0.0, f.ground.x * (1.0 - mask));
}
