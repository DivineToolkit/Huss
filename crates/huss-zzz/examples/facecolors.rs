//! Face triangles grouped by vertex colour: cargo run -p huss-zzz --example facecolors -- <model.fbx>
fn main() {
    let p = std::env::args().nth(1).unwrap();
    let rig = huss_zzz::gamerig::load_fbx(std::path::Path::new(&p)).unwrap();
    let m = rig.meshes.iter().find(|m| m.name.ends_with("_Face")).unwrap();
    let mut g: std::collections::BTreeMap<[u8; 4], (usize, [f32; 4], usize, [f32; 3])> = Default::default();
    for t in m.indices.chunks_exact(3) {
        let c0 = m.colors[t[0] as usize]; let c = [if c0[1] == 255 && c0[2] == 16 { 0 } else { c0[0] }, c0[1], c0[2], c0[3]];
        let e = g.entry(c).or_insert((0, [9.0, 9.0, -9.0, -9.0], 0, [0.0; 3]));
        e.0 += 1;
        let mut eye = false;
        for &i in t {
            let uv = m.uvs[i as usize];
            e.1 = [e.1[0].min(uv[0]), e.1[1].min(uv[1]), e.1[2].max(uv[0]), e.1[3].max(uv[1])];
            let q = m.positions[i as usize];
            for k in 0..3 { e.3[k] += q[k] / 3.0; }
            if let Some(&(b, w)) = m.skin[i as usize].first() { if w > 0.5 && rig.bones[b as usize].name.to_lowercase().ends_with("_eye") { eye = true; } }
        }
        if eye { e.2 += 1; }
    }
    for (c, (n, b, eye, s)) in g {
        println!("colour {:?}: {:4} tris uv [{:.2} {:.2} - {:.2} {:.2}] on eye bone {:4} mean ({:.1} {:.1} {:.1})", c, n, b[0], b[1], b[2], b[3], eye, s[0]/n as f32, s[1]/n as f32, s[2]/n as f32);
    }
}
