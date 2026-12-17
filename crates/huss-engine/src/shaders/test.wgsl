struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) col: vec3<f32>,
};

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
    var p = array<vec2<f32>, 3>(vec2(0.0, 0.6), vec2(-0.52, -0.4), vec2(0.52, -0.4));
    var c = array<vec3<f32>, 3>(vec3(0.94, 0.51, 0.61), vec3(0.45, 0.36, 0.95), vec3(0.98, 0.78, 0.42));
    var o: Out;
    o.pos = vec4(p[i], 0.0, 1.0);
    o.col = c[i];
    return o;
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    return vec4(i.col, 1.0);
}
