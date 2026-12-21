//! Lists an FBX's blend shapes: cargo run -p huss-zzz --example shapes -- <file.fbx>
fn main() {
    let p = std::env::args().nth(1).unwrap();
    let root = huss_zzz::fbx::parse(&std::fs::read(&p).unwrap()).unwrap();
    let obj = root.child("Objects").unwrap();
    let mut names = Vec::new();
    for n in &obj.children {
        let kind = n.props.get(2).map(|x| x.str()).unwrap_or("");
        if n.name == "Deformer" && kind == "BlendShapeChannel" {
            names.push(n.props[1].str().split('\0').next().unwrap_or("").to_string());
        }
        if n.name == "Geometry" && kind == "Shape" {
            let idx = n.arr("Indexes").map(|p| p.ints().len()).unwrap_or(0);
            print!("[{} {}v] ", n.props[1].str().split('\0').next().unwrap_or(""), idx);
        }
    }
    println!();
    println!("channels: {}", names.join(", "));
}
