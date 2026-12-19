// The minimap: the map seen straight from above, painted flat (no light, no fog), then toned and shaded by height
// (env/topview.rs). Its own programs and uniforms: the picture's background shares nothing with it but the meshes.

struct Top {
    // x, z of the middle of the view, half its size (map units)
    view: vec4<f32>,
    // the lowest and highest height drawn, and the cut: what stands above it never hides a floor
    range: vec4<f32>,
    // tone: black point, white point, gamma, shade of the relief
    tone: vec4<f32>,
    // samples across one output pixel, relief radius unit (samples), cut on
    opts: vec4<f32>,
};
@group(0) @binding(0) var<uniform> t: Top;

// ---------------------------------------------------------------- the map, painted

struct Mat {
    color: vec4<f32>,
    p: vec4<f32>,
    glow: vec4<f32>,
    p2: vec4<f32>,
};
@group(0) @binding(1) var s_map: sampler;
@group(1) @binding(0) var<uniform> m: Mat;
@group(1) @binding(1) var t_albedo: texture_2d<f32>;

// 1: the material is a floor by its name (kept in the picture's alpha for the framing), 0 not, -1 see-through
override surface: f32 = 0.0;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) y: f32,
};

fn place(p: vec3<f32>, uv: vec2<f32>, color: vec4<f32>) -> Out {
    var o: Out;
    // x runs right to left and z bottom to top, as on the in-game minimap (ground.rs spot_from_minimap)
    o.pos = vec4((t.view.x - p.x) / t.view.z, (p.z - t.view.y) / t.view.z, 0.5, 1.0);
    o.uv = uv;
    o.color = color;
    o.y = p.y;
    return o;
}

@vertex
fn vs_plain(@location(0) pos: vec3<f32>, @location(1) uv: vec2<f32>) -> Out {
    return place(pos, uv, vec4(1.0));
}

@vertex
fn vs_lit(@location(0) pos: vec3<f32>, @location(2) uv: vec2<f32>, @location(4) color: vec4<f32>) -> Out {
    return place(pos, uv, color);
}

struct Painted {
    @location(0) color: vec4<f32>,
    @location(1) height: f32,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fs_paint(i: Out) -> Painted {
    let c = textureSample(t_albedo, s_map, i.uv);
    let alpha = c.a * m.color.a;
    if (i.y < t.range.x || i.y > t.range.y || alpha < m.p.x) {
        discard;
    }
    var col = m.color.rgb * pow(c.rgb, vec3(2.2));
    if (m.p.y > 0.5) {
        col *= pow(max(i.color.rgb, vec3(0.0)), vec3(2.2));
    }
    var o: Painted;
    o.color = vec4(pow(clamp(col, vec3(0.0), vec3(1.0)), vec3(1.0 / 2.2)), select(0.5 + 0.5 * surface, alpha, surface < 0.0));
    o.height = i.y;
    // the highest surface up to the cut wins, then whatever is above it: roofs and ceilings never hide a floor
    if (i.y <= t.range.z) {
        o.depth = 0.5 * (t.range.z - i.y) / (t.range.z - t.range.x);
    } else {
        o.depth = 0.5 + 0.5 * (t.range.y - i.y) / (t.range.y - t.range.z);
    }
    // decals lie on what they are painted on
    if (surface < 0.0) {
        o.depth -= 0.00002;
    }
    return o;
}

// ---------------------------------------------------------------- the minimap picture

@group(1) @binding(0) var t_color: texture_2d<f32>;
@group(1) @binding(1) var t_height: texture_2d<f32>;

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    var p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    return vec4(p[i], 0.0, 1.0);
}

const NOTHING: f32 = -1e8;

fn height_at(at: vec2<i32>) -> f32 {
    let top = vec2<i32>(textureDimensions(t_height)) - 1;
    return textureLoad(t_height, clamp(at, vec2(0), top), 0).r;
}

// How much taller things stand around a spot: the ground next to a wall or a kerb lies in its shade.
fn relief(at: vec2<i32>, y: f32) -> f32 {
    var dirs = array<vec2<f32>, 8>(vec2(1.0, 0.0), vec2(0.7, 0.7), vec2(0.0, 1.0), vec2(-0.7, 0.7), vec2(-1.0, 0.0), vec2(-0.7, -0.7), vec2(0.0, -1.0), vec2(0.7, -0.7));
    var reach = array<f32, 3>(2.0, 5.0, 9.0);
    var sum = 0.0;
    for (var r = 0; r < 3; r++) {
        for (var d = 0; d < 8; d++) {
            let h = height_at(at + vec2<i32>(round(dirs[d] * reach[r] * t.opts.y)));
            sum += clamp((min(h, t.range.z + 200.0) - y - 20.0) / 250.0, 0.0, 1.0);
        }
    }
    return clamp(sum / 15.0, 0.0, 1.0);
}

fn toned(c: vec3<f32>) -> vec3<f32> {
    let l = dot(c, vec3(0.2126, 0.7152, 0.0722));
    var v = 0.82 * pow(clamp((l - t.tone.x) / (t.tone.y - t.tone.x), 0.0, 4.0), t.tone.z);
    if (v > 0.8) {
        v = 0.8 + 0.16 * (1.0 - exp(-(v - 0.8) / 0.16));
    }
    let col = c * v / max(l, 0.004);
    // flat, glaring colours (untextured water) are held back
    let chroma = max(max(col.r, col.g), col.b) - min(min(col.r, col.g), col.b);
    return vec3(v) + (col - v) * min(1.0, 0.5 / max(chroma, 1e-3));
}

@fragment
fn fs_compose(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let n = i32(t.opts.x);
    let base = vec2<i32>(pos.xy) * n;
    var sum = vec3(0.0);
    var cover = 0.0;
    for (var k = 0; k < n * n; k++) {
        let at = base + vec2(k % n, k / n);
        let y = height_at(at);
        if (y < NOTHING) {
            continue;
        }
        let c = textureLoad(t_color, at, 0).rgb;
        var col: vec3<f32>;
        if (t.opts.z > 0.5 && y > t.range.z) {
            // a building seen from above: a quiet block, lighter the taller it is
            let l = dot(c, vec3(0.2126, 0.7152, 0.0722));
            col = vec3(0.135, 0.135, 0.146) + 0.08 * clamp((y - t.range.z) / 2500.0, 0.0, 1.0) + 0.09 * (l - 0.3);
        } else {
            col = toned(c);
        }
        sum += clamp(col * (1.0 - t.tone.w * relief(at, y)), vec3(0.0), vec3(1.0));
        cover += 1.0;
    }
    if (cover == 0.0) {
        return vec4(0.0);
    }
    return vec4(sum / cover, cover / f32(n * n));
}
