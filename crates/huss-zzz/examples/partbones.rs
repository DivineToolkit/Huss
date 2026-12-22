//! Each part of a ZZZ mod: bounds and the bones its vertices use: cargo run -p huss-zzz --example partbones -- <mod>
fn main() {
    let p = std::env::args().nth(1).expect("path");
    let prep = huss_zzz::prepare(std::path::Path::new(&p)).unwrap();
    let (m, _) = prep.load(0).unwrap();
    for part in &m.parts {
        let (s, c) = (part.start_vertex as usize, part.vertex_count as usize);
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        let mut used = std::collections::BTreeMap::<u16, usize>::new();
        for v in s..s + c {
            for k in 0..3 { lo[k] = lo[k].min(m.positions[v][k]); hi[k] = hi[k].max(m.positions[v][k]); }
            *used.entry(m.joints[v][0]).or_default() += 1;
        }
        let mut top: Vec<_> = used.into_iter().collect();
        top.sort_by(|a, b| b.1.cmp(&a.1));
        let names: Vec<String> = top.iter().take(5).map(|(b, n)| format!("{}x{n}", m.bones[*b as usize].name)).collect();
        println!("{} v{}+{} lo {:?} hi {:?} {:?}", part.name, s, c, lo.map(|x| x.round()), hi.map(|x| x.round()), names);
    }
}
