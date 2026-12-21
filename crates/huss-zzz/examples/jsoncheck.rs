//! Compares a rig built from the FBX alone with one whose meshes come from AnimeStudio's JSON dumps:
//! cargo run -p huss-zzz --example jsoncheck -- <model.fbx> <mesh.json>...
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fbx = std::path::Path::new(&a[0]);
    let extra: Vec<_> = a[1..].iter().map(|p| huss_zzz::gamerig::read_mesh_json(&std::fs::read(p).unwrap()).unwrap()).collect();
    let r0 = huss_zzz::gamerig::load_fbx(fbx).unwrap();
    let r1 = huss_zzz::gamerig::load_rig(fbx, &extra).unwrap();
    let mut worst = 0f32;
    for (b0, b1) in r0.bones.iter().zip(&r1.bones) {
        let d = (0..3).map(|k| (b0.t[k] - b1.t[k]).abs()).fold(0f32, f32::max).max((0..4).map(|k| (b0.r[k] - b1.r[k]).abs().min((b0.r[k] + b1.r[k]).abs())).fold(0f32, f32::max));
        if d > worst { worst = d; }
        if d > 1e-3 { println!("bone {} differs by {d}: t {:?} vs {:?}", b0.name, b0.t, b1.t); }
    }
    println!("bones {} vs {}, worst bone diff {worst}", r0.bones.len(), r1.bones.len());
    for m1 in &r1.meshes {
        let Some(m0) = r0.meshes.iter().find(|m| m.name == m1.name) else { println!("{}: only in JSON rig, {} verts", m1.name, m1.positions.len()); continue };
        let near = |p: [f32; 3]| m0.positions.iter().map(|q| (0..3).map(|k| (p[k] - q[k]).abs()).fold(0f32, f32::max)).fold(f32::MAX, f32::min);
        let pd = m1.positions.iter().step_by(17).map(|&p| near(p)).fold(0f32, f32::max);
        // winding: compare the first triangle's normal with its vertices' normals
        let t = &m1.indices[0..3];
        let (p0, p1, p2) = (m1.positions[t[0] as usize], m1.positions[t[1] as usize], m1.positions[t[2] as usize]);
        let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
        let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let vn = m1.normals[t[0] as usize];
        let t0 = &m0.indices[0..3];
        let (q0, q1, q2) = (m0.positions[t0[0] as usize], m0.positions[t0[1] as usize], m0.positions[t0[2] as usize]);
        let f1 = [q1[0] - q0[0], q1[1] - q0[1], q1[2] - q0[2]];
        let f2 = [q2[0] - q0[0], q2[1] - q0[1], q2[2] - q0[2]];
        let n0 = [f1[1] * f2[2] - f1[2] * f2[1], f1[2] * f2[0] - f1[0] * f2[2], f1[0] * f2[1] - f1[1] * f2[0]];
        let vn0 = m0.normals[t0[0] as usize];
        println!(
            "{}: verts {} vs {}, tris {} vs {}, worst position gap {pd:.5}, winding json {:.2} fbx {:.2}, shapes {} vs {}, skin0 {:?} vs nearest",
            m1.name, m1.positions.len(), m0.positions.len(), m1.indices.len() / 3, m0.indices.len() / 3,
            n[0] * vn[0] + n[1] * vn[1] + n[2] * vn[2], n0[0] * vn0[0] + n0[1] * vn0[1] + n0[2] * vn0[2],
            m1.shapes.len(), m0.shapes.len(), m1.skin[0]
        );
        let agree = |m: &huss_zzz::gamerig::RigMesh| -> f32 {
            let (mut pos, mut all) = (0f32, 0f32);
            for t in m.indices.chunks_exact(3) {
                let (p0, p1, p2) = (m.positions[t[0] as usize], m.positions[t[1] as usize], m.positions[t[2] as usize]);
                let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
                let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
                let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                let vn = m.normals[t[0] as usize];
                let d = n[0] * vn[0] + n[1] * vn[1] + n[2] * vn[2];
                if d.abs() > 1e-9 { all += 1.0; if d > 0.0 { pos += 1.0; } }
            }
            pos / all.max(1.0)
        };
        println!("   triangles facing their normals: json {:.3} fbx {:.3}", agree(m1), agree(m0));
        let s1: f32 = m1.shapes.iter().flat_map(|s| s.1.iter()).map(|x| x.1.iter().map(|v| v.abs()).sum::<f32>()).sum();
        let s0: f32 = m0.shapes.iter().flat_map(|s| s.1.iter()).map(|x| x.1.iter().map(|v| v.abs()).sum::<f32>()).sum();
        println!("   shape motion total {s1:.2} vs {s0:.2}; uv0 {:?} colour0 {:?}", m1.uvs[0], m1.colors[0]);
    }
}
