//! Dumps compiled Source 2 resources read through the native loader.
//! cargo run -p huss-deadlock --example resprobe -- <skin.vpk> <file_c> <outdir>     blocks + KV3 blocks as JSON
//! cargo run -p huss-deadlock --example resprobe -- <skin.vpk> list <substring>       files in the skin vpk
use huss_deadlock::{game, resource::Resource, vpkfs};
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let vpk = Path::new(&a[1]);
    if a[2] == "list" {
        let p = vpkfs::Package::open(vpk).unwrap();
        let mut v: Vec<_> = p.paths().filter(|x| x.contains(&a[3])).cloned().collect();
        v.sort();
        for x in v {
            println!("{x}");
        }
        return;
    }
    let citadel = game::find_game().expect("no game");
    let l = vpkfs::Loader::new(vpk, citadel).unwrap();
    let t = std::time::Instant::now();
    let bytes = l.read(&a[2]).expect("file not found");
    let r = Resource::parse(bytes).unwrap();
    println!("read in {:?}, {} bytes, version {}", t.elapsed(), r.data.len(), r.version);
    let out = Path::new(&a[3]);
    std::fs::create_dir_all(out).unwrap();
    let stem = a[2].rsplit('/').next().unwrap().to_string();
    for b in &r.blocks {
        let k = String::from_utf8_lossy(&b.kind).to_string();
        print!("  {k} @{} size {}", b.offset, b.size);
        let bytes = r.bytes_of(b);
        if bytes.len() >= 4 && (bytes[1..4] == *b"3VK" || bytes[..4] == *b"<!--") {
            let t = std::time::Instant::now();
            match huss_deadlock::bkv3::parse(bytes) {
                Ok(kv) => {
                    let f = out.join(format!("{stem}.{k}.json"));
                    std::fs::write(&f, serde_json::to_string_pretty(&kv.to_json()).unwrap()).unwrap();
                    print!("  kv3 v{} ok {:?}", bytes[3], t.elapsed());
                }
                Err(e) => print!("  kv3 ERR {e}"),
            }
        }
        println!();
    }
    for d in r.special_deps() {
        println!("  dep {:?}", d);
    }
    for d in r.ext_refs().iter().take(40) {
        println!("  ref {:016x} {}", d.0, d.1);
    }
}
