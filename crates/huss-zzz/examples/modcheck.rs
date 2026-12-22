//! Lists the models Huss finds in a ZZZ mod and tries to load each: cargo run -p huss-zzz --example modcheck -- <path>
fn main() {
    let p = std::env::args().nth(1).expect("path");
    let prep = match huss_zzz::prepare(std::path::Path::new(&p)) { Ok(x) => x, Err(e) => { println!("prepare: {e}"); return } };
    for (i, m) in prep.models.iter().enumerate() {
        match prep.load(i) {
            Ok((model, w)) => println!("{i} {} -> {} parts, warnings {:?}", m.label, model.parts.len(), w),
            Err(e) => println!("{i} {} -> ERROR {e}", m.label),
        }
    }
}
