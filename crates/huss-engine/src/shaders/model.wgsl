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
    game: vec4<f32>,           // game-shaded parts: x shine band gain (1 = the game's), y edge light
};

struct ModelInfo {
    flags: vec4<f32>,          // x: 1 = skin on the GPU, 0 = positions are already posed; y: toon (cel shaded, outlined)
};

struct Part {
    color: vec4<f32>,          // material colour (linear)
    flags: vec4<f32>,          // x alpha test cutoff (0 none), y normal map, z ORM map, w vertex colours
    pbr: vec4<f32>,            // x uPbr, y rim scale, z double sided, w blended (keeps its alpha)
    extra: vec4<f32>,          // x drawn this many units nearer the camera (anime eyes over the fringe), y lit flat, z outlined, w role (huss_core Role)
    game: vec4<f32>,           // x the ZZZ shader that draws it (0 none, 1 standard, 2 face), y light map, z material map, w normal map
};

@group(0) @binding(0) var<uniform> f: Frame;
@group(0) @binding(1) var key_map: texture_depth_2d;
@group(0) @binding(2) var sky_map: texture_depth_2d;
@group(0) @binding(3) var shadow_samp: sampler_comparison;
@group(0) @binding(4) var dfg_lut: texture_2d<f32>;
@group(0) @binding(5) var env_map: texture_cube<f32>;
@group(0) @binding(6) var clamp_samp: sampler;
// the character's own depth from the camera (a prepass), for the rim light
@group(0) @binding(7) var rim_depth: texture_depth_2d;

@group(1) @binding(0) var<storage, read> bones: array<mat4x4<f32>>;
@group(1) @binding(1) var<uniform> model: ModelInfo;

@group(2) @binding(0) var<uniform> part: Part;
@group(2) @binding(1) var map_tex: texture_2d<f32>;
@group(2) @binding(2) var normal_tex: texture_2d<f32>;
@group(2) @binding(3) var orm_tex: texture_2d<f32>;
@group(2) @binding(4) var tex_samp: sampler;
// ZZZ: the game's own material (huss_core GameMaterial): its light map (the face's shadow map), material map and values
@group(2) @binding(5) var light_tex: texture_2d<f32>;
@group(2) @binding(6) var mat_tex: texture_2d<f32>;
struct Game {
    v: array<vec4<f32>, 60>,
};
@group(2) @binding(7) var<uniform> gm: Game;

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
    @location(6) face: vec2<f32>,          // ZZZ faces: the key light's side of the face, -1..1 (0 in front)
    @location(7) face_fwd: vec2<f32>,      // ZZZ faces: where the face looks on the ground (x, z)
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
    if (part.extra.x > 0.0) {
        // only where it faces the camera, so a far eye in a side view stays behind the nose
        let n = normalize((f.view * vec4(s.nor, 0.0)).xyz);
        let facing = clamp(dot(n, normalize(-mv.xyz)), 0.0, 1.0);
        let d = length(mv.xyz);
        let pull = part.extra.x * facing * facing;
        o.clip = f.proj * vec4(mv.xyz * max(d - pull, d * 0.5) / max(d, 1e-4), 1.0);
    }
    o.view_pos = -mv.xyz;
    o.normal = (f.view * vec4(s.nor, 0.0)).xyz;
    o.uv = v.uv;
    o.color = v.color;
    // transformNormalByInverseViewMatrix(transformedNormal) = the normalised world normal
    let wn = normalize(s.nor);
    o.key_coord = shadow_coord(f.key_shadow, s.pos, wn, f.key_color.w);
    o.sky_coord = shadow_coord(f.sky_shadow, s.pos, wn, f.sky_color.w);
    o.face = vec2(0.0);
    o.face_fwd = vec2(0.0, 1.0);
    if (part.game.x > 1.5) {
        o.face = vec2(face_side(), 0.0);
        o.face_fwd = face_forward();
    }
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
    // (the irises and eye layers in skowt.cc's look sample a mip sharper, as its viewer does)
    let eye_bias = select(0.0, SK_BIAS, f.game.z > 0.5 && ((part.extra.w > 1.5 && part.extra.w < 2.5) || part.extra.w > 6.5));
    var diffuse = part.color * textureSampleBias(map_tex, tex_samp, i.uv, eye_bias);
    if (part.flags.w > 0.5) {
        diffuse *= i.color;
    }
    if (part.flags.x > 0.0 && diffuse.a < part.flags.x) {
        discard;
    }
    // the face's overlay layers, unlit and untested as the game draws them. Eyelid shadow: the game's
    // Blend DstColor OneMinusSrcAlpha = under * (colour + 1 - alpha), here as colour + 1 - alpha times under.
    // Highlights: Blend One DstColor = colour + under * under.
    let role = part.extra.w;
    if (role > 4.5 && role < 5.5 && f.game.z > 0.5) {
        // skowt.cc draws the brows depth-tested with the face, so the fringe hides them (no brows through the hair)
        discard;
    }
    if (role > 2.5 && role < 3.5) {
        return vec4(diffuse.rgb + 1.0 - diffuse.a, 1.0);
    }
    if (role > 3.5 && role < 4.5) {
        return vec4(diffuse.rgb * f.look.y, 1.0);
    }
    if (role > 1.5 && role < 2.5 && f.game.z > 0.5) {
        // skowt.cc draws the irises in the eye layer pass: the face texture unlit, times the colour table's
        // last entry (grey 153, doubled), over the face
        return vec4(diffuse.rgb * f.look.y * 1.2, 1.0);
    }
    if (role > 6.5) {
        // the game's eye layers: colour and opacity from its eye colour table (in the vertex colours) times the texture
        // skowt.cc draws no dark lid shadow on Belle (rows 1 and 2 of the table, brown at 60% and 40%): the eye
        // white stays clean up to the lashes and the iris top keeps its painted stripes
        let dark_lid = f.game.z > 0.5 && i.color.r < 0.2 && i.color.a > 0.3 && i.color.a < 0.7;
        return vec4(diffuse.rgb * f.look.y * select(1.0, 2.0, f.game.z > 0.5), select(diffuse.a, 0.0, dark_lid));
    }
    if (role > 5.5) {
        // the game shades it from a colour table the mods don't carry: a cool shade in its place
        return vec4(diffuse.rgb * EYE_SHADOW + 1.0 - diffuse.a, 1.0);
    }
    if (part.game.x > 0.5) {
        let tex = textureSample(map_tex, tex_samp, i.uv);
        var c: vec3<f32>;
        if (part.game.x > 1.5) {
            c = game_face(tex, i);
        } else {
            c = game_standard(tex, i, front);
        }
        return vec4(c * f.look.y, select(1.0, diffuse.a, part.pbr.w > 0.5));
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
    if (model.flags.y > 0.5) {
        outgoing = toon(diffuse.rgb, normal, i);
    }
    let edge = 1.0 - saturate(dot(cine_n, v));
    outgoing += part.pbr.y * f.rim_a_color.rgb * pow(edge, f.rim_a_color.w) * smoothstep(-0.25, 0.75, dot(cine_n, f.rim_a_dir.xyz));
    outgoing += part.pbr.y * f.rim_b_color.rgb * pow(edge, f.rim_b_color.w) * smoothstep(-0.25, 0.75, dot(cine_n, f.rim_b_dir.xyz));

    // opaque_fragment: opaque materials write alpha 1
    var a = select(1.0, diffuse.a, part.pbr.w > 0.5);
    if (role > 4.5 && role < 5.5) {
        // brows and lashes over the fringe: the game draws that hair at least 20% opaque there
        a = diffuse.a * SEE_THROUGH;
    }
    return vec4(outgoing, a);
}

const SEE_THROUGH: f32 = 0.8;
const EYE_SHADOW: vec3<f32> = vec3(0.42, 0.40, 0.52);

// The eye white's depth pushed to the back where it is in view, so the irises behind it draw there and only there.
struct PushBack {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fs_push_back(i: VOut) -> PushBack {
    let d = part.color * textureSample(map_tex, tex_samp, i.uv);
    if (part.flags.x > 0.0 && d.a < part.flags.x) {
        discard;
    }
    return PushBack(vec4(0.0), 1.0);
}

// Depth only (colour writes are off): puts the eye white's depth back.
@fragment
fn fs_depth(i: VOut) -> @location(0) vec4<f32> {
    let d = part.color * textureSample(map_tex, tex_samp, i.uv);
    if (part.flags.x > 0.0 && d.a < part.flags.x) {
        discard;
    }
    return vec4(0.0);
}

// ------------------------------------------------------------------ toon (anime games: ZZZ)
// The game's look: the texture as painted where the key light reaches, a tinted (warm, slightly purple) copy of it
// in shadow, with a short soft step between; cast shadows join the shadow side. Faces are lit flat, as the game
// keeps them. Tints from the game's post defaults (_PostFrontTint, _PostShadowTint and a shadow colour).

const TOON_FRONT: vec3<f32> = vec3(1.0, 0.985, 0.95);
const TOON_SHADOW: vec3<f32> = vec3(0.80, 0.68, 0.76);

fn toon(albedo: vec3<f32>, normal: vec3<f32>, i: VOut) -> vec3<f32> {
    let base = albedo * f.look.y;
    if (part.extra.y > 0.5) {
        return base * TOON_FRONT;
    }
    var lit = smoothstep(-0.05, 0.08, dot(normal, f.key_dir.xyz));
    if (f.key_dir.w > 0.5) {
        let s = get_shadow(key_map, f.shadow.z, f.shadow.x, i.key_coord, i.clip.xy);
        lit *= smoothstep(0.25, 0.75, s);
    }
    // the shadow side still feels the fill and the sky a little
    let fill = 0.12 * saturate(dot(normal, f.fill_dir.xyz));
    return mix(base * TOON_SHADOW * (1.0 + fill), base * TOON_FRONT, lit);
}

// ------------------------------------------------------------------ ZZZ: the game's own shading
// Ported from the game's character shaders (NapAvatarStandard for body and hair, NapAvatarStandardFace): the light
// map's red picks one of five material slots, each with its own shadow colours; the light falls off in seven narrow
// bands (lit, front, sss, shallow, shallow fade, shadow, shadow fade); the face takes its shadow line from a shadow
// map. The game's global tints and per-scene light values are not in its files; they are white / neutral here.
// gm.v: 0 _Color; 1 SpecIntensity, Metallic, Glossiness, BumpScale; 2 SkinMatId, HairMatId, NoseLineHoriDisp,
// NoseLineLkDnDisp; 3 ShadowColorFadeByZ, root bone + 1; per slot s at 4 + 6s: [Shallow.rgb, AlbedoSmoothness]
// [Shadow.rgb, ToonSpecular] [Specular.rgb, SpecularRange] [RimGlowLightColor.rgb, HighlightShape]
// [OutlineColor.rgba] [ShapeSoftness, ModelSize, 0, 0].

const ZZZ_UNITS: f32 = 75.0;   // Huss units per game metre (huss_zzz::mesh::ZZZ_SCALE)

fn gslot(s: i32, k: i32) -> vec4<f32> {
    return gm.v[4 + 6 * s + k];
}

// The material slot the light map's red picks: 0 (red 0.8 and up) .. 4 (below 0.2).
fn game_slot(r: f32) -> i32 {
    return i32(max(4.0 - floor(r * 5.0), 0.0));
}

// _ShadowColorFadeByZ: near the camera a shade colour turns to its own hue at full strength.
fn fade_by_z(c: vec3<f32>, near: f32, on: f32) -> vec3<f32> {
    let c2 = c + vec3(0.000061);
    let n = saturate(c2 / ((c2.r + c2.g + c2.b) * 0.33333));
    let k = on * (1.0 - near);
    return c2 * (1.0 - k) + n * k;
}

// The game's seven light bands from the shading term s (-1 shade .. 1 lit), sm = _AlbedoSmoothness.
struct Bands {
    w0: f32, w1: f32, w2: f32, w3: f32, w4: f32, w5: f32, w6: f32,
};

fn game_bands(s: f32, sm: f32) -> Bands {
    let k = 2.0 - 3.0 * sm;
    let a = (3.0 * s + 3.0) / k;
    let b = (3.0 * s - 1.5 * sm + 1.0) / k;
    let c = (3.0 * s - 4.5 * sm - 1.0) / k;
    let ism = 1.0 / max(sm, 0.00001);
    let x = (s + 0.3333) * ism + 0.5;
    let y = (s - 0.3333) * ism + 0.5;
    let z = (s - 0.3333) * ism - 0.5;
    var o: Bands;
    o.w0 = saturate(1.0 - a);
    o.w1 = saturate(min(a, 1.0 - x));
    o.w2 = saturate(min(1.0 - b, x));
    o.w3 = saturate(min(b, 1.0 - y));
    o.w4 = saturate(min(y, 1.0 - z));
    o.w5 = saturate(min(1.0 - c, z));
    o.w6 = saturate(c);
    return o;
}

// The key light as the game's main avatar light (colour only: Huss's key strength 1 is the game's 1).
fn game_light() -> vec3<f32> {
    return f.key_color.rgb * RECIPROCAL_PI;
}

// The character's ambient, added on the albedo after the toon light. The game keeps two per character, set by
// the scene (both 0.05 grey on its black canvas): one for skin, one for the rest. Huss's ambient light is the
// rest's; skin takes an eighth of it (as the game's own scenes have it: the skin stays as painted).
fn game_ambient(skin: bool) -> vec3<f32> {
    return f.ambient.rgb * RECIPROCAL_PI * select(1.0, 0.125, skin);
}

// How much of the key light reaches it (the cast shadow), 1 = all.
fn game_cast(i: VOut) -> f32 {
    if (f.key_dir.w > 0.5) {
        return get_shadow(key_map, f.shadow.z, f.shadow.x, i.key_coord, i.clip.xy);
    }
    return 1.0;
}

// The light the bands give: lit parts the light's colour, shade parts the slot's shallow and shadow colours.
fn game_band_light(bd: Bands, x: f32, v7x: f32, shallow_c: vec3<f32>, shadow_c: vec3<f32>, light: vec3<f32>) -> vec3<f32> {
    let lit = saturate(2.0 * x - 1.0);
    let shd = saturate(1.0 - 2.0 * x);
    let pen = saturate(min(2.0 - 2.0 * x, 2.0 * x));
    let shallow_fade = bd.w2 + shd * (1.0 - bd.w0 - bd.w1 - bd.w2);
    let shallow = (lit + pen) * bd.w3;
    let sss = (bd.w5 + bd.w6) * pen + (lit + pen) * bd.w4;
    let front = bd.w5 * lit;
    let full = bd.w6 * lit;
    let fade = bd.w0 * v7x;
    let shadow = bd.w0 * (1.0 - v7x) + bd.w1;
    let light_n = light * min(1.0 / max(max(light.r, light.g), max(light.b, 0.00001)), 1.0);
    return light * (front + sss + full) + light_n * (shallow_c * (shallow + shallow_fade) + shadow_c * (shadow + fade));
}

// The game's albedo shaping on non-skin: colours deepen (raised to a power) toward the shade side.
fn game_shape_albedo(albedo: vec3<f32>, ndl: f32, nl2: f32, use_map_n: bool) -> vec3<f32> {
    let lum = dot(albedo, vec3(0.29, 0.6, 0.11));
    if (use_map_n) {
        return pow(max(albedo, vec3(0.0)), vec3(1.0 + 0.4 * lum)) * (1.05 - 0.05 * lum);
    }
    let e1 = 1.4375 + 0.2875 * lum;
    var t = saturate(1.0 - 3.0 * (nl2 - ndl));
    t = min(2.0 * t * sqrt(t), 1.0);
    let sndl = saturate(ndl);
    let k = ((ndl * 0.5 + 0.5) * t - sndl) * 0.5 + sndl;
    let maxc = max(albedo.r, max(albedo.g, albedo.b));
    let base = select(albedo, albedo / maxc, maxc > 1.0);
    let p = pow(max(base, vec3(0.0)), vec3(mix(e1, 1.0, k)));
    let m = albedo + (p - albedo) * 0.5;
    return mix(m, p, saturate(nl2));
}


// ------------------------------------------------------------------ ZZZ as skowt.cc's viewer draws it
// A port of the viewer's own body, hair and face programs (GLSL, captured from the page) with the values its
// material recipe feeds them. The light is white and fixed in the world; there is no ambient term (the shallow and
// shadow colours are the shade); colours of the material are raised to 2.2 as the viewer does.

const SK_SHADOW_BAND: f32 = 0.25;
const SK_SPEC_SCALE: f32 = 3.0;
const SK_BIAS: f32 = -1.0;

fn sk_c(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3(0.0)), vec3(2.2));
}

// GLSL smoothstep for a < b
fn sk_step(a: f32, b: f32, x: f32) -> f32 {
    let t = saturate((x - a) / (b - a));
    return t * t * (3.0 - 2.0 * t);
}

fn sk_slot(uv: vec2<f32>) -> i32 {
    if (part.game.y < 0.5) {
        return 0;
    }
    let d = vec2<f32>(textureDimensions(light_tex));
    let px = vec2<i32>(clamp(fract(uv) * d, vec2(0.0), d - 1.0));
    return game_slot(textureLoad(light_tex, px, 0).r);
}

fn skowt_standard(i: VOut, front: bool) -> vec3<f32> {
    let uv = i.uv;
    let diff = textureSampleBias(map_tex, tex_samp, uv, SK_BIAS).rgb;
    let nm = select(vec4(0.5, 0.5, 0.5, 1.0), textureSampleBias(normal_tex, tex_samp, uv, SK_BIAS), part.game.w > 0.5);
    let mm = select(vec4(1.0, 0.0, 0.0, 1.0), textureSampleBias(light_tex, tex_samp, uv, SK_BIAS), part.game.y > 0.5);
    let am = select(vec4(1.0, 0.5, 0.0, 1.0), textureSampleBias(mat_tex, tex_samp, uv, SK_BIAS), part.game.z > 0.5);
    let id = sk_slot(uv);

    // the normal map on the screen-derivative frame; the green runs the other way
    let face = select(-1.0, 1.0, front);
    var ng = normalize(i.normal);
    if (part.pbr.z > 0.5) {
        ng *= face;
    }
    var n = ng;
    if (part.game.w > 0.5) {
        var tbn = tangent_frame(-i.view_pos, ng, uv);
        if (part.pbr.z > 0.5) {
            tbn[0] *= face;
            tbn[1] *= face;
        }
        let xy = (nm.rg * 2.0 - 1.0) * vec2(1.0, -1.0) * gm.v[1].w;
        let nz = sqrt(max(1.0 - dot(xy, xy), 0.0));
        n = normalize(tbn * vec3(xy, nz));
    }
    let N = view_to_world(n);
    let ngw = view_to_world(ng);
    let L = view_to_world(f.key_dir.xyz);
    let V = view_to_world(normalize(i.view_pos));
    let H = normalize(L + V);
    let ndl = dot(N, L);
    let light = f.key_color.rgb * RECIPROCAL_PI;

    // half lambert, moved by the map's shadow bias and the ao, into lit, the shallow tone, then the deep one
    let lerp_pos = gm.v[39].x;
    let x = (ndl * 0.5 + 0.5) + (nm.b - 0.5) - (1.0 - am.r) * 0.5;
    let w = max(gslot(id, 0).w, 0.002);
    var lit = sk_step(lerp_pos - w, lerp_pos + w, x);
    lit = mix(lit, min(lit, game_cast(i)), clamp(gm.v[GM_EXTRA + id].y, 0.0, 1.0));
    let deep = 1.0 - sk_step(lerp_pos - SK_SHADOW_BAND - w, lerp_pos - SK_SHADOW_BAND + w, x);
    var shade = mix(sk_c(gslot(id, 0).rgb), sk_c(gslot(id, 1).rgb), deep);
    shade = mix(shade, vec3(1.0), lit);

    let base = diff * (1.0 - mm.g * gm.v[1].y);
    var col = base * shade * light;

    // toon specular: a blinn lobe as tight as the gloss, cut to a band; hair draws its shape in the gloss channel
    let gloss = mm.b;
    let sl3 = gslot(id, 3);
    let ts = max(gslot(id, 1).w, 0.005);
    let spec_c = sk_c(gslot(id, 2).rgb);
    let spec_col = mix(spec_c, spec_c * diff * 2.0, mm.g);
    var spec: f32;
    if (sl3.w > 0.5) {
        let soft = gslot(id, 5).x;
        let fresnel_scale = gm.v[GM_RIMSH + id].w;
        let facing = dot(N, V) * fresnel_scale - (1.0 - gm.v[GM_EXTRA + id].x);
        spec = sk_step(0.0, max(soft, 0.005), facing) * sk_step(0.5 - ts, 0.5 + ts, gloss * 2.5) * mix(0.25, 1.0, lit);
    } else {
        let lobe = pow(max(dot(N, H), 0.0), exp2(gloss * 9.0 + 2.0));
        spec = sk_step(0.5 - ts, 0.5 + ts, lobe * gslot(id, 2).w) * gloss * mix(0.2, 1.0, lit);
    }
    col += spec_col * spec * gm.v[1].x * SK_SPEC_SCALE * light;
    col += sk_rim(i, n, diff, lit, id, light);
    return col;
}

const GM_EXTRA: i32 = 55;
const GM_RIMSH: i32 = 50;

// the rim: where the depth a few pixels out along the normal drops away (the silhouette and inner edges), brighter
// on the light's side. Depths are the character's own, from the prepass.
fn rim_dist(p: vec2<i32>) -> f32 {
    let d = textureDimensions(rim_depth);
    let q = clamp(p, vec2(0), vec2<i32>(d) - 1);
    let z = textureLoad(rim_depth, q, 0);
    return f.proj[3][2] / (z + f.proj[2][2]);
}

fn sk_rim(i: VOut, n: vec3<f32>, diff: vec3<f32>, lit: f32, id: i32, light: vec3<f32>) -> vec3<f32> {
    let dims = vec2<f32>(textureDimensions(rim_depth));
    let o2 = select(vec2(0.0), normalize(n.xy), length(n.xy) > 1e-4);
    // the screen's y runs down in the texture
    let off = vec2(o2.x, -o2.y) * (3.0 * (dims.y / 1080.0));
    let here = vec2<i32>(floor(i.clip.xy));
    let gap = rim_dist(here + vec2<i32>(round(off))) - rim_dist(here);
    let edge = sk_step(0.03 * ZZZ_UNITS, 0.06 * ZZZ_UNITS, gap) * sk_step(0.0, 0.3, 1.0 - abs(n.z));
    let lv = f.key_dir.xy;
    let toward = saturate(dot(o2, select(vec2(0.0), normalize(lv), length(lv) > 1e-4)) * 0.5 + 0.5);
    let rim = mix(vec3(1.0), diff, 0.5) * mix(sk_c(gm.v[GM_RIMSH + id].rgb) * 0.3, sk_c(gslot(id, 3).rgb), toward * lit) * light;
    return rim * edge * 0.35;
}

fn skowt_face(i: VOut) -> vec3<f32> {
    let uv = i.uv;
    let diff = textureSampleBias(map_tex, tex_samp, uv, SK_BIAS).rgb;
    let v6z = 0.9 - 0.2 * f32(u32(round(i.color.b * 255.0)) & 3u);
    let id = select(select(0, 1, v6z < 0.8), 2, v6z < 0.6);
    let side = i.face.x;
    let a = abs(side);
    let right = side > 0.0;
    let fm = textureSampleBias(light_tex, tex_samp, uv, 0.0);
    let fm_m = textureSampleBias(light_tex, tex_samp, vec2(1.0 - uv.x, uv.y), 0.0);
    let sdf = select(fm.r, fm_m.r, right) + (fm.g - 0.5);
    let w = 0.02;
    let lit_sdf = sk_step(a - w, a + w, sdf);
    var n = normalize(i.normal);
    n = view_to_world(n);
    let L = view_to_world(f.key_dir.xyz);
    let wn = max(gslot(id, 0).w, 0.002);
    let lerp_pos = gm.v[39].x;
    let lit_n = sk_step(lerp_pos - wn, lerp_pos + wn, dot(n, L) * 0.5 + 0.5);
    var lit = mix(lit_n, lit_sdf, fm.a);
    lit = min(lit, game_cast(i));
    let light = f.key_color.rgb * RECIPROCAL_PI;
    var col = diff * mix(sk_c(gslot(id, 0).rgb), vec3(1.0), lit) * light;
    // the nose line, once the face turns far enough from the viewer
    let V = view_to_world(normalize(i.view_pos));
    let vh = normalize(vec2(V.x, V.z) + vec2(0.00001, 0.0));
    let turned = 1.0 - sk_step(gm.v[2].z - 0.1, gm.v[2].z, dot(vh, i.face_fwd));
    col = mix(col, diff * sk_c(gslot(0, 4).rgb) * 0.4, fm.b * turned);
    return col;
}

// the face's forward on the ground (x, z), from the root bone
fn face_forward() -> vec2<f32> {
    var fwd = vec3(0.0, 0.0, 1.0);
    let root = i32(gm.v[3].y) - 1;
    if (root >= 0 && model.flags.x > 0.5) {
        fwd = (bones[root] * vec4(fwd, 0.0)).xyz;
    }
    return normalize(vec2(fwd.x, fwd.z) + vec2(0.00001, 0.0));
}

// NapAvatarStandard (body, hair, clothes)
fn game_standard(tex: vec4<f32>, i: VOut, front: bool) -> vec3<f32> {
    if (f.game.z > 0.5) {
        return skowt_standard(i, front);
    }
    let p1 = gm.v[1];
    var albedo = tex.rgb * gm.v[0].rgb;
    let lm = select(vec4(1.0, 0.0, 0.0, 1.0), textureSample(light_tex, tex_samp, i.uv), part.game.y > 0.5);
    let mm = select(vec4(1.0, 0.5, 0.0, 1.0), textureSample(mat_tex, tex_samp, i.uv), part.game.z > 0.5);
    let nm = select(vec4(0.5, 0.5, 0.5, 1.0), textureSample(normal_tex, tex_samp, i.uv), part.game.w > 0.5);
    let slot = game_slot(lm.r);
    let metal = saturate(lm.g) * p1.y;
    var spec_mask = saturate(lm.b);
    let gloss_m = saturate(mm.g);

    // the normal: the vertex's, bent by the normal map (red-green: tangent-space xy; blue: a darkening bias)
    let face = select(-1.0, 1.0, front);
    var vn = normalize(i.normal);
    if (part.pbr.z > 0.5) {
        vn *= face;
    }
    var n = vn;
    // the mods' textures run top-down against the game's (bottom-up), so the map's green points the other way
    let nxy = (saturate(nm.xy) * 2.0 - 1.004) * vec2(1.0, -1.0) * p1.w;
    let bias = saturate(nm.z) * 2.0 - 1.0;
    if (part.game.w > 0.5) {
        var tbn = tangent_frame(-i.view_pos, vn, i.uv);
        if (part.pbr.z > 0.5) {
            tbn[0] *= face;
            tbn[1] *= face;
        }
        let nz = sqrt(1.0 - min(dot(nxy, nxy), 1.0));
        n = normalize(tbn * vec3(nxy, nz));
    }
    // world space (y up), as the game's terms want
    let nw = view_to_world(n);
    let lw = view_to_world(f.key_dir.xyz);
    let ndl = dot(nw, lw);
    // vertex colour: alpha softens the shading toward the bottom of a form; blue bit 5 marks the normal-map look
    let bits = u32(round(i.color.b * 255.0));
    let use_map_n = ((bits >> 5u) & 1u) != 0u;
    let v7y = select(i.color.a, 0.0, use_map_n);
    let shaped = (ndl + 1.0) * saturate(nw.y - 0.5 * min(3.0 * lw.y, 1.0) + 1.5) - 1.0;
    let s = mix(ndl, shaped, v7y) + 2.0 * bias;

    let sl0 = gslot(slot, 0);
    let sl1 = gslot(slot, 1);
    let sl2 = gslot(slot, 2);
    let sl3 = gslot(slot, 3);
    let sl5 = gslot(slot, 5);
    let near = min(length(i.view_pos) / ZZZ_UNITS * 0.43725, 1.0);
    let shallow_c = fade_by_z(sl0.rgb, near, gm.v[3].x);
    let shadow_c = fade_by_z(sl1.rgb, near, gm.v[3].x);
    let light = game_light();
    let x = game_cast(i);
    let bd = game_bands(s, sl0.w);
    let toon = game_band_light(bd, x, 1.0, shallow_c, shadow_c, light);

    // albedo shaping (not on skin)
    let skin = f32(slot) == gm.v[2].x;
    if (!skin) {
        let nsel = select(view_to_world(vn), nw, use_map_n);
        albedo = game_shape_albedo(albedo, ndl, dot(lw, nsel), use_map_n);
    }

    // the toon specular
    let diff_c = albedo * 0.96 * (1.0 - metal);
    let f0 = mix(vec3(0.04), albedo, metal);
    let rough = pow2(1.0 - gloss_m * p1.z);
    let v = normalize(i.view_pos);
    let h = normalize(f.key_dir.xyz + v);
    let shape = sl3.w > 0.5;
    // a shine above the game's (gain over 1): the whole band the mask paints, flat, in the slot's shine colour
    let band = select(0.0, saturate(spec_mask * 12.0) * max(f.game.x - 1.0, 0.0) * 0.1, sl3.w > 0.5);
    if (shape) {
        let t = saturate(s * 1.5 - 0.5);
        let q = spec_mask - (1.0 - t * t * saturate(dot(n, h)));
        spec_mask = saturate(q / max(sl5.x, 0.00001));
    }
    let r14 = sl2.rgb * spec_mask * p1.x * f0;
    let range = sl2.w;
    let nl_r = saturate(dot(n, f.key_dir.xyz) * range * 0.75 + 0.25);
    let nh_r = saturate(dot(n, h) * range * 0.75 + 0.25);
    let lh_r = saturate(dot(f.key_dir.xyz, h) * range * 0.75 + 0.25);
    let lh2 = max(lh_r * lh_r, 0.1);
    var sp: f32;
    if (shape) {
        sp = min(0.166663 / lh2, 1.0) * nl_r * 100.0;
    } else {
        let d = pow2(nh_r * nh_r * (rough * rough - 1.0) + 1.00001);
        var g = rough * rough / (lh2 * d * (4.0 * rough + 2.0));
        g = saturate(g - gloss_m * p1.z) * nl_r / max(rough, 0.00001);
        sp = saturate(g * sl1.w * sl5.y * 10.0) * 100.0;
    }
    let spec = r14 * sp * toon + sl2.rgb * band * light;
    // the edge light: a thin line where the surface turns away, in the slot's rim colour
    let edge = smoothstep(0.32, 0.12, abs(dot(vn, v))) * f.game.y;
    let rim = sl3.rgb * light * edge;
    // emission: the texture in the slot's emission colour, where the material map's blue paints it (only
    // materials with `_Emission` on; colours go well over 1, which the bloom takes)
    let em = gm.v[34 + slot];
    let glow = tex.rgb * em.rgb * saturate(mm.b) * em.w;
    return diff_c * toon + albedo * game_ambient(skin) + spec + max(spec - 1.0, vec3(0.0)) + rim + glow;
}

// The key light's side of the face, as the game measures it: across the character's own facing (its root),
// with a high light counted a little toward the front; -1..1, 0 straight in front, +-1 behind.
fn face_side() -> f32 {
    var fwd = vec3(0.0, 0.0, 1.0);
    // the side the shadow map's bright half is for (checked against a side light: shade away from it)
    var lat = vec3(-1.0, 0.0, 0.0);
    let root = i32(gm.v[3].y) - 1;
    if (root >= 0 && model.flags.x > 0.5) {
        fwd = (bones[root] * vec4(fwd, 0.0)).xyz;
        lat = (bones[root] * vec4(lat, 0.0)).xyz;
    }
    let f2 = normalize(vec2(fwd.x, fwd.z) + vec2(0.00001, 0.0));
    let l2 = normalize(vec2(lat.x, lat.z) + vec2(0.0, 0.00001));
    let lw = view_to_world(f.key_dir.xyz);
    // the game's root frame has x up: a light from above is counted a little toward the front
    var h = vec2(lw.x, lw.z) + select(0.5 * abs(lw.y), 0.0, f.game.z > 0.5) * f2;
    h = normalize(h + vec2(0.0, 0.00001));
    return atan2(dot(h, l2), dot(h, f2)) * RECIPROCAL_PI;
}

// The game's colour darkening for lines (outlines, the nose line): value lowered by how bright and grey it is.
fn line_tone(c: vec3<f32>, lit: f32) -> vec3<f32> {
    // rgb -> hsv as the game does it
    var p: vec4<f32>;
    if (c.g >= c.b) {
        p = vec4(c.g, c.b, 0.0, -0.333333);
    } else {
        p = vec4(c.b, c.g, -1.0, 0.666667);
    }
    var q: vec4<f32>;
    if (c.r >= p.x) {
        q = vec4(c.r, p.y, p.z, p.x);
    } else {
        q = vec4(p.x, p.y, p.w, c.r);
    }
    let d = q.x - min(q.w, q.y);
    let hue = abs(q.z + (q.w - q.y) / (6.0 * d + 0.0001));
    let sat_ = d / (q.x + 0.0001);
    let v = q.x * (0.8 - 0.2 * (q.x - sat_ + 1.0)) * lit;
    let k = saturate(abs(fract(vec3(hue) + vec3(1.0, 0.666667, 0.333333)) * 6.0 - 3.0) - 1.0);
    return v * mix(vec3(1.0), k, sat_);
}

// NapAvatarStandardFace: its shade line from the face shadow map (red: when each point goes into shade as the
// light swings round; alpha: how much the map rules there), the rest as the body's bands.
fn game_face(tex: vec4<f32>, i: VOut) -> vec3<f32> {
    if (f.game.z > 0.5) {
        return skowt_face(i);
    }
    var albedo = tex.rgb * gm.v[0].rgb;
    let bits = u32(round(i.color.b * 255.0));
    let by_map = (bits & 16u) != 0u;
    let v6z = 0.9 - 0.2 * f32(bits & 3u);
    // the face's slot: 1..3 by the vertex colour
    let slot = select(select(0, 1, v6z < 0.8), 2, v6z < 0.6);
    let side = i.face.x;
    let a = abs(side);
    let uvf = vec2(select(i.uv.x, 1.0 - i.uv.x, side > 0.0), i.uv.y);
    let mf = textureSample(light_tex, tex_samp, uvf);
    let mu = textureSample(light_tex, tex_samp, i.uv);
    // where the map does not rule, a per-vertex threshold (kept in the vertex colour's green by huss_zzz)
    let vert = select(i.color.g, 1.0 - i.color.g, side > 0.0);
    let sdf = select(vert, mf.r, by_map);
    let g = select(mu.g, mf.g, mf.g > 0.4 && mf.g < 0.95);
    let aw = select(1.0, mf.a, by_map);

    let sl0 = gslot(slot, 0);
    let sl1 = gslot(slot, 1);
    let sm = sl0.w;
    let w = max(mix(sm, 0.025, saturate((g - 0.5) * 2.5)) * f32(g <= 0.95) * f32(g >= 0.4), 0.00001);
    let t0 = (1.2 * sdf - 0.6) / (4.0 * w + 1.0) + 0.6;
    let t1 = t0 - w;
    let t2 = t0 - 2.0 * w;
    let full_m = saturate(8.0 * (t2 - a));
    let front_m = min(saturate((t1 - a) / w), saturate(8.0 * (a - t2 + 0.125)));
    let sss_m = min(saturate((a - t2) / w), saturate((t0 - a) / w));
    let shadow_m = saturate((a - t1) / w);

    let near = min(length(i.view_pos) / ZZZ_UNITS * 0.43725, 1.0);
    let shallow_c = fade_by_z(sl0.rgb, near, gm.v[3].x);
    let shadow_c = fade_by_z(sl1.rgb, near, gm.v[3].x);
    let light = game_light();
    let light_n = light * min(1.0 / max(max(light.r, light.g), max(light.b, 0.00001)), 1.0);

    // the normal way (where the map does not rule): the body's bands from the vertex normal
    let nw = view_to_world(normalize(i.normal));
    let lw = view_to_world(f.key_dir.xyz);
    let ndl = dot(nw, lw);
    let s = (ndl + 1.0) * saturate(nw.y - 0.5 * min(3.0 * lw.y, 1.0) + 1.5) - 1.0;
    let by_normal = game_band_light(game_bands(s, sm), 1.0, 1.0, shallow_c, shadow_c, light);
    let by_sdf = light * (full_m + front_m + sss_m) + light_n * shadow_c * shadow_m;
    let toon = mix(by_normal, by_sdf, aw);

    // the nose line: the face texture's alpha marks it, drawn in a darkened outline colour
    let oc = gslot(2, 4).rgb;
    albedo *= mix(oc * line_tone(albedo, 1.0), vec3(1.0), tex.a);
    let skin = v6z > 0.85 && i.color.a < 0.5;
    if (!skin) {
        albedo = game_shape_albedo(albedo, ndl, ndl, false);
    }
    return albedo * 0.96 * toon + albedo * game_ambient(skin);
}

// The outline: the mesh pushed out along its normals by a share of its distance (so about the same width on
// screen near or far), back faces only, in a dark version of its own colour.
const OUTLINE_WIDTH: f32 = 0.0011;

struct OOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) normal: vec3<f32>,        // view space
    @location(2) color: vec4<f32>,
};

@vertex
fn vs_outline(v: VIn) -> OOut {
    let s = skin(v);
    var o: OOut;
    let mv = f.view * vec4(s.pos, 1.0);
    let n = normalize((f.view * vec4(s.nor, 0.0)).xyz);
    // the game keeps each vertex's outline width in its colour's red (128 = as drawn, 0 = none)
    var w = OUTLINE_WIDTH * length(mv.xyz) * part.extra.z * v.color.r * 2.0;
    if (part.game.x > 0.5) {
        // the material's own width (`_Outline` x `_OutlineWidth`). No `_MaxOutlineZOffset` push: it would read the
        // vertex blue as a weight, but the game keeps bit flags there (see game_standard / game_face)
        w *= gm.v[3].z;
        if (f.game.z > 0.5) {
            // skowt: about 0.9 px at 1080 tall, whatever the distance or lens
            w = 0.9 * 2.0 * max(mv.z * -1.0, 0.01) / (f.proj[1][1] * 1080.0) * part.extra.z * clamp(v.color.r * 2.0, 0.0, 1.0) * gm.v[3].z;
        }
    }
    o.clip = f.proj * vec4(mv.xyz + n * w, 1.0);
    o.uv = v.uv;
    o.normal = n;
    o.color = v.color;
    return o;
}

@fragment
fn fs_outline(i: OOut) -> @location(0) vec4<f32> {
    let d = part.color * textureSample(map_tex, tex_samp, i.uv);
    if (part.extra.z < 0.5 || (part.flags.x > 0.0 && d.a < part.flags.x)) {
        discard;
    }
    if (part.game.x > 0.5) {
        // the game's outline: the colour it rings (metal taken out, by the slot's outline alpha), toned down, darker
        // away from the light, times the slot's outline colour and the light
        var slot = 2;
        var metal = 0.0;
        if (part.game.x < 1.5) {
            let lm = select(vec4(1.0, 0.0, 0.0, 1.0), textureSample(light_tex, tex_samp, i.uv), part.game.y > 0.5);
            slot = game_slot(lm.r);
            metal = saturate(lm.g) * gm.v[1].y;
        } else {
            let v6z = 0.9 - 0.2 * f32(u32(round(i.color.b * 255.0)) & 3u);
            slot = select(select(0, 1, v6z < 0.8), 2, v6z < 0.6);
        }
        let oc = gslot(slot, 4);
        if (f.game.z > 0.5) {
            // skowt: the colour squared, times the slot's outline colour, a fifth as bright
            return vec4(d.rgb * d.rgb * sk_c(oc.rgb) * 0.2 * f.look.y, 1.0);
        }
        let albedo = saturate(mix(vec3(1.0), d.rgb * gm.v[0].rgb * (1.0 - metal), oc.a));
        let lw = view_to_world(f.key_dir.xyz);
        let lit = 0.7 + 0.3 * saturate((dot(view_to_world(normalize(i.normal)), lw) - 0.28) * 10.0);
        let light = game_light();
        let light_n = light / max(max(light.r, max(light.g, light.b)), 1.0);
        return vec4(line_tone(albedo, lit) * oc.rgb * gm.v[0].rgb * light_n * f.look.y, 1.0);
    }
    // darker and a little richer than the colour it rings
    let c = d.rgb * d.rgb * 0.35 * f.look.y;
    return vec4(c, 1.0);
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
