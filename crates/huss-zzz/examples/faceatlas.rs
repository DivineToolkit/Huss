//! Dumps a face atlas and its triangles for study:
//! cargo run -p huss-zzz --example faceatlas -- <model.fbx> <FaceDiffuse.dds> <out dir>
//! Writes atlas.rgba (raw RGBA8, size in atlas.txt) and tris.txt: one line per triangle with
//! component id, three uvs, mean position, and how far Fac_Eye_Close moves it.
use std::io::Write;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let rig = huss_zzz::gamerig::load_fbx(std::path::Path::new(&a[0])).unwrap();
    let img = huss_zzz::dds::decode(&std::fs::read(&a[1]).unwrap(), true).unwrap();
    let out = std::path::Path::new(&a[2]);
    std::fs::create_dir_all(out).unwrap();
    std::fs::write(out.join("atlas.rgba"), &img.rgba).unwrap();
    std::fs::write(out.join("atlas.txt"), format!("{} {}", img.width, img.height)).unwrap();
    let m = rig.meshes.iter().find(|m| m.name.ends_with("_Face")).unwrap();
    // connected components over shared vertices
    let n = m.positions.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut Vec<usize>, x: usize) -> usize {
        let mut r = x;
        while p[r] != r {
            r = p[r];
        }
        let mut c = x;
        while p[c] != r {
            let nx = p[c];
            p[c] = r;
            c = nx;
        }
        r
    }
    // join vertices at the same position too (uv seams split them)
    let mut at: std::collections::HashMap<[u32; 3], usize> = Default::default();
    for v in 0..n {
        let k = m.positions[v].map(|x| (x * 1000.0).round().to_bits());
        if let Some(&o) = at.get(&k) {
            let (ra, rb) = (find(&mut parent, v), find(&mut parent, o));
            parent[ra] = rb;
        } else {
            at.insert(k, v);
        }
    }
    for t in m.indices.chunks_exact(3) {
        for e in [(t[0], t[1]), (t[1], t[2])] {
            let (ra, rb) = (find(&mut parent, e.0 as usize), find(&mut parent, e.1 as usize));
            parent[ra] = rb;
        }
    }
    let mut close = vec![0f32; n];
    for (name, moves) in &m.shapes {
        if name == "Fac_Eye_Close" {
            for &(v, d) in moves {
                close[v as usize] = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            }
        }
    }
    let mut bones: std::collections::BTreeMap<String, usize> = Default::default();
    for sk in &m.skin {
        for &(b, w) in sk {
            if w > 0.01 {
                *bones.entry(rig.bones[b as usize].name.clone()).or_default() += 1;
            }
        }
    }
    println!("face bones: {bones:?}");
    let mut f = std::fs::File::create(out.join("tris.txt")).unwrap();
    for t in m.indices.chunks_exact(3) {
        let c = find(&mut parent, t[0] as usize);
        let uv: Vec<String> = t.iter().map(|&i| format!("{} {}", m.uvs[i as usize][0], m.uvs[i as usize][1])).collect();
        let p = t.iter().fold([0f32; 3], |a, &i| {
            let q = m.positions[i as usize];
            [a[0] + q[0] / 3.0, a[1] + q[1] / 3.0, a[2] + q[2] / 3.0]
        });
        let mv = t.iter().map(|&i| close[i as usize]).fold(0f32, f32::max);
        writeln!(f, "{c} {} {} {} {} {mv}", uv.join(" "), p[0], p[1], p[2]).unwrap();
    }
}
