//! Where a rig's branches and meshes sit in each of Huss's poses: which top branch (under the root) each mesh's
//! bones hang from, and per pose the world box of each mesh skinned on the clip's first frame (after Huss's clip
//! rules: weapon in use, parked out of sight).
//! cargo run -p huss-zzz --example rigpose --release -- <rig dir>
use std::collections::{BTreeMap, HashMap};

type M = [f64; 16];
fn mul(a: &M, b: &M) -> M {
    let mut o = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            o[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    o
}
fn trs(t: [f32; 3], q: [f32; 4], s: [f32; 3]) -> M {
    let [x, y, z, w] = q.map(f64::from);
    let r = [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w), 2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w), 2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y)];
    let mut m = [0.0; 16];
    for c in 0..3 {
        for rr in 0..3 {
            m[c * 4 + rr] = r[c * 3 + rr] * s[c] as f64;
        }
    }
    m[12] = t[0] as f64;
    m[13] = t[1] as f64;
    m[14] = t[2] as f64;
    m[15] = 1.0;
    m
}
fn inv(m: &M) -> M {
    // affine inverse
    let a = |r: usize, c: usize| m[c * 4 + r];
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0)) + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    let mut i = [0.0; 16];
    let d = if det.abs() < 1e-12 { 1.0 } else { det };
    let s = |i: &mut M, r: usize, c: usize, v: f64| i[c * 4 + r] = v / d;
    s(&mut i, 0, 0, a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1));
    s(&mut i, 0, 1, a(0, 2) * a(2, 1) - a(0, 1) * a(2, 2));
    s(&mut i, 0, 2, a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1));
    s(&mut i, 1, 0, a(1, 2) * a(2, 0) - a(1, 0) * a(2, 2));
    s(&mut i, 1, 1, a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0));
    s(&mut i, 1, 2, a(0, 2) * a(1, 0) - a(0, 0) * a(1, 2));
    s(&mut i, 2, 0, a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    s(&mut i, 2, 1, a(0, 1) * a(2, 0) - a(0, 0) * a(2, 1));
    s(&mut i, 2, 2, a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0));
    i[15] = 1.0;
    for r in 0..3 {
        i[12 + r] = -(0..3).map(|k| i[k * 4 + r] * m[12 + k]).sum::<f64>();
    }
    i
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dir = std::path::Path::new(&a[0]);
    let rig = huss_zzz::gamerig::load_dir(dir).unwrap();
    let (all, _) = huss_zzz::gamerig::load_clips(dir, &rig);
    let set = huss_zzz::gamerig::main_set(all);
    let n = rig.bones.len();
    // top branch of each bone (the child of a root it hangs under)
    let top = |mut b: usize| -> usize {
        loop {
            let p = rig.bones[b].parent;
            if p < 0 || rig.bones[p as usize].parent < 0 {
                return b;
            }
            b = p as usize;
        }
    };
    let world = |clip: Option<&huss_core::anim::Clip>, t: f32| -> Vec<M> {
        let mut w: Vec<M> = Vec::with_capacity(n);
        for b in &rig.bones {
            let s = clip.and_then(|c| c.track_of(b.hash).map(|k| c.sample(k, t))).unwrap_or_default();
            let l = trs(s.t.unwrap_or(b.t), s.r.unwrap_or(b.r), s.s.unwrap_or(b.s));
            let m = match usize::try_from(b.parent).ok().and_then(|p| w.get(p)) {
                Some(pw) => mul(pw, &l),
                None => l,
            };
            w.push(m);
        }
        w
    };
    // a replay table folder too: how many of each comp's bones (its own list) the rig has
    if let Some(t) = a.get(1) {
        let t = std::path::Path::new(t);
        let tj: serde_json::Value = serde_json::from_slice(&std::fs::read(t.join("table.json")).unwrap()).unwrap();
        for c in tj["comps"].as_array().unwrap() {
            let name = c["name"].as_str().unwrap();
            let b = std::fs::read(t.join("bin").join(format!("{name}_bones.bin"))).unwrap_or_default();
            let hs: Vec<u32> = b.chunks_exact(52).map(|x| u32::from_le_bytes(x[..4].try_into().unwrap())).collect();
            let found: Vec<&str> = hs.iter().filter_map(|h| rig.paths.get(h).map(|&i| rig.bones[i].name.as_str())).collect();
            println!("comp {name:50} bones {:3} in rig {:3}  e.g. {:?}", hs.len(), found.len(), &found[..found.len().min(4)]);
        }
    }
    let bind = world(None, 0.0);
    let binv: Vec<M> = bind.iter().map(inv).collect();
    for m in &rig.meshes {
        let mut tops: BTreeMap<String, f32> = BTreeMap::new();
        for s in &m.skin {
            for &(b, w) in s {
                *tops.entry(rig.bones[top(b as usize)].name.clone()).or_default() += w;
            }
        }
        let tot: f32 = tops.values().sum::<f32>().max(1e-6);
        let list: Vec<String> = tops.iter().filter(|x| *x.1 / tot > 0.02).map(|(k, v)| format!("{k} {:.0}%", v / tot * 100.0)).collect();
        println!("mesh {:40} verts {:6} palette {:4} scale {:.2} at t({:.3},{:.3},{:.3}) diag({:.2},{:.2},{:.2})  {}", m.name, m.positions.len(), m.palette.len(), m.scale, m.at[12], m.at[13], m.at[14], m.at[0], m.at[5], m.at[10], list.join(", "));
    }
    let mut poses: Vec<(String, Option<&huss_core::anim::Clip>)> = vec![("bind".into(), None)];
    poses.extend(set.iter().map(|c| (c.name.clone(), Some(c))));
    for (name, clip) in poses {
        let w = world(clip, 0.0);
        println!("== {name}");
        if let Some(c) = clip {
            let mut keyed: BTreeMap<String, (usize, usize)> = BTreeMap::new();
            for (i, b) in rig.bones.iter().enumerate() {
                let e = keyed.entry(rig.bones[top(i)].name.clone()).or_default();
                e.1 += 1;
                if c.track_of(b.hash).is_some() {
                    e.0 += 1;
                }
            }
            println!("  keyed branches: {}", keyed.iter().map(|(k, v)| format!("{k} {}/{}", v.0, v.1)).collect::<Vec<_>>().join(", "));
        }
        let mut boxes: HashMap<String, ([f64; 3], [f64; 3])> = HashMap::new();
        for m in &rig.meshes {
            let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
            for (v, s) in m.skin.iter().enumerate() {
                let p = m.positions[v].map(f64::from);
                let mut q = [0.0; 3];
                for &(b, wt) in s {
                    let k = mul(&w[b as usize], &binv[b as usize]);
                    for r in 0..3 {
                        q[r] += wt as f64 * (k[r] * p[0] + k[4 + r] * p[1] + k[8 + r] * p[2] + k[12 + r]);
                    }
                }
                for r in 0..3 {
                    lo[r] = lo[r].min(q[r]);
                    hi[r] = hi[r].max(q[r]);
                }
            }
            boxes.insert(m.name.clone(), (lo, hi));
            println!("  {:40} x {:7.1}..{:7.1} y {:7.1}..{:7.1} z {:7.1}..{:7.1}", m.name, lo[0], hi[0], lo[1], hi[1], lo[2], hi[2]);
        }
    }
}
