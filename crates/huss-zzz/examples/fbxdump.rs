//! Prints what an FBX holds: cargo run -p huss-zzz --example fbxdump -- <file.fbx>
fn main() {
    let p = std::env::args().nth(1).expect("fbx path");
    let root = huss_zzz::fbx::parse(&std::fs::read(&p).unwrap()).unwrap();
    for n in &root.children {
        println!("top {} ({} children)", n.name, n.children.len());
    }
    let s = huss_zzz::fbx::scene(&root).unwrap();
    println!("unit {}", s.unit);
    let name = |id: i64| s.models.iter().find(|m| m.id == id).map(|m| m.name.clone()).unwrap_or_default();
    for m in s.models.iter().take(std::env::var("FBX_ALL").map_or(8, |_| usize::MAX)) {
        println!("model {:30} {:10} parent {:20} t {:?} r {:?} pre {:?} s {:?}", m.name, m.kind, m.parent.map(name).unwrap_or_default(), m.t, m.r, m.pre, m.s);
    }
    for g in &s.geometries {
        println!(
            "geom under {:22} points {:5} polys {:5} corners {:5} clusters {:3} p0 {:?} n0 {:?} uv0 {:?}",
            g.model.map(name).unwrap_or_default(), g.points.len(), g.polys.len(), g.normals.len(), g.clusters.len(), g.points.first(), g.normals.first(), g.uvs.first()
        );
        let mut mats: std::collections::BTreeMap<i64, (usize, [f64; 4])> = Default::default();
        let mut corner = 0;
        for (pi, p) in g.polys.iter().enumerate() {
            let e = mats.entry(g.materials[pi]).or_insert((0, [9.0, 9.0, -9.0, -9.0]));
            e.0 += 1;
            for _ in p {
                let uv = g.uvs[corner];
                corner += 1;
                e.1 = [e.1[0].min(uv[0]), e.1[1].min(uv[1]), e.1[2].max(uv[0]), e.1[3].max(uv[1])];
            }
        }
        if !g.colors.is_empty() {
            let mut h = [0usize; 9];
            for c in &g.colors { h[((c[0] * 8.0).round() as usize).min(8)] += 1; }
            println!("   colour r in eighths: {h:?}  first {:?}", g.colors[0]);
        }
        for (m, (n, b)) in &mats {
            println!("   material {m}: {n} polys, uv box {:.2?}", b);
        }
        if let Some(c) = g.clusters.first() {
            println!("   cluster {} idx {} link {:?}", name(c.bone), c.indexes.len(), &c.link);
        }
    }
}

#[allow(dead_code)]
fn _unused() {}
