//! Where the face's pieces sit: cargo run -p huss-zzz --example faceparts -- <model.fbx>
fn main() {
    let p = std::env::args().nth(1).unwrap();
    let rig = huss_zzz::gamerig::load_fbx(std::path::Path::new(&p)).unwrap();
    let m = rig.meshes.iter().find(|m| m.name.ends_with("_Face")).unwrap();
    // triangles by uv band (rows of 0.1 in v, columns of 0.25 in u): count, mean position
    let mut cells: std::collections::BTreeMap<(i32, i32), (usize, [f32; 3])> = Default::default();
    for t in m.indices.chunks_exact(3) {
        let uv = t.iter().fold([0f32; 2], |a, &i| [a[0] + m.uvs[i as usize][0] / 3.0, a[1] + m.uvs[i as usize][1] / 3.0]);
        let pos = t.iter().fold([0f32; 3], |a, &i| { let q = m.positions[i as usize]; [a[0] + q[0] / 3.0, a[1] + q[1] / 3.0, a[2] + q[2] / 3.0] });
        let e = cells.entry(((uv[1] * 10.0).floor() as i32, (uv[0] * 4.0).floor() as i32)).or_insert((0, [0.0; 3]));
        e.0 += 1;
        for k in 0..3 { e.1[k] += pos[k]; }
    }
    for ((v, u), (n, s)) in cells {
        println!("v {:.1}-{:.1} u {:.2}-{:.2}: {:4} tris at ({:.1}, {:.1}, {:.1})", v as f32 / 10.0, (v + 1) as f32 / 10.0, u as f32 / 4.0, (u + 1) as f32 / 4.0, n, s[0] / n as f32, s[1] / n as f32, s[2] / n as f32);
    }
}
