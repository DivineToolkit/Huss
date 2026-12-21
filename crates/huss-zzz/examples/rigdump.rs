//! Prints the auto-rig's bones for a mod: cargo run -p huss-zzz --example rigdump -- <mod>
fn main() {
    let p = std::env::args().nth(1).unwrap();
    let prep = huss_zzz::prepare(std::path::Path::new(&p)).unwrap();
    let (m, _) = prep.load(0).unwrap();
    let mut world = vec![[0f32; 3]; m.bones.len()];
    let mut kids = vec![0; m.bones.len()];
    for (i, b) in m.bones.iter().enumerate() {
        let pp = if b.parent >= 0 { world[b.parent as usize] } else { [0.0; 3] };
        world[i] = [pp[0] + b.t[0], pp[1] + b.t[1], pp[2] + b.t[2]];
        if b.parent >= 0 { kids[b.parent as usize] += 1; }
    }
    // weight per bone
    let mut w = vec![0f32; m.bones.len()];
    for (j, ww) in m.joints.iter().zip(&m.weights) { for k in 0..4 { w[j[k] as usize] += ww[k]; } }
    for (i, b) in m.bones.iter().enumerate() {
        println!("{i:3} {:14} parent {:3} kids {:2} W {:7.0} at ({:6.1},{:6.1},{:6.1})", b.name, b.parent, kids[i], w[i], world[i][0], world[i][1], world[i][2]);
    }
}
