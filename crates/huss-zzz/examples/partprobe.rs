//! Per part of a ZZZ mod: its box and the bones it hangs on most: cargo run -p huss-zzz --example partprobe -- <path> [model]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let prep = huss_zzz::prepare(std::path::Path::new(&a[1])).unwrap();
    let i: usize = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    let l = prep.load_look(i, None, &Default::default()).unwrap();
    let m = &l.model;
    println!("verts {} indices {} max index {:?} images {:?} bones {}", m.positions.len(), m.indices.len(), m.indices.iter().max(), m.images.iter().map(|i| (i.width, i.height)).collect::<Vec<_>>(), m.bones.len());
    println!("bad positions {}", m.positions.iter().filter(|p| p.iter().any(|x| !x.is_finite() || x.abs() > 1e5)).count());
    for p in &m.parts {
        let mut vs: Vec<u32> = m.indices[p.start_index as usize..(p.start_index + p.index_count) as usize].to_vec();
        vs.sort();
        vs.dedup();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let mut bones: std::collections::HashMap<u16, f32> = Default::default();
        for &v in &vs {
            let q = m.positions[v as usize];
            for k in 0..3 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
            if let (Some(j), Some(w)) = (m.joints.get(v as usize), m.weights.get(v as usize)) {
                for t in 0..4 {
                    *bones.entry(j[t]).or_default() += w[t];
                }
            }
        }
        let mut bs: Vec<_> = bones.into_iter().collect();
        bs.sort_by(|a, b| b.1.total_cmp(&a.1));
        let names: Vec<String> = bs.iter().take(3).map(|(b, w)| format!("{}:{:.0}", m.bones.get(*b as usize).map_or("?", |x| x.name.as_str()), w)).collect();
        println!("{:24} v {:6} vis {} box {:?} {:?} bones {:?}", p.name, vs.len(), p.visible, lo.map(|x| x.round()), hi.map(|x| x.round()), names);
    }
}
