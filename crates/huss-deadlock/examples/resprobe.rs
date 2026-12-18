//! Dumps compiled Source 2 resources read through the native loader.
//! cargo run -p huss-deadlock --example resprobe -- <skin.vpk> <file_c> <outdir>     blocks + KV3 blocks as JSON
//! cargo run -p huss-deadlock --example resprobe -- <skin.vpk> list <substring>       files in the skin vpk
//! cargo run -p huss-deadlock --example resprobe -- survey                              special features of every game hero model
use huss_deadlock::{game, resource::Resource, vpkfs};
#[allow(unused_imports)]
use huss_deadlock::*;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let vpk = Path::new(&a[1]);
    if a[1] == "survey" {
            // survey: which hero models use the features the native reader has had to special-case
            let citadel = game::find_game().expect("no game");
            let pak = citadel.join("pak01_dir.vpk");
            let l = huss_deadlock::vpkfs::Loader::new(&pak, citadel).unwrap();
            let re = regex::Regex::new(r"(?i)^models/heroes(?:_[a-z]+)?/([^/]+)/([^/]+)\.vmdl_c$").unwrap();
            let mut list: Vec<String> = l.skin.paths().filter(|x| re.is_match(x)).cloned().collect();
            list.sort();
            for vmdl in list {
                let r = huss_deadlock::resource::Resource::parse(l.read(&vmdl).unwrap()).unwrap();
                let d = r.kv("DATA").unwrap();
                let groups: Vec<String> = d.at("m_refAnimGroups").strings();
                let incl: Vec<String> = d.at("m_refAnimIncludeModels").strings().into_iter().filter(|s| !s.is_empty()).collect();
                let refm = d.at("m_refMeshes").strings().into_iter().filter(|s| !s.is_empty()).count();
                let sk = d.at("m_modelSkeleton");
                let flags = sk.at("m_nFlag").ints();
                let parents = sk.at("m_nParent").ints();
                let cloth = (0..flags.len()).filter(|&i| parents.get(i).is_none_or(|&p| p < 0) && flags[i] & 0x400008 == 0x400008).count();
                let sec = d.at("m_secondaryAnimations").len();
                let g2 = d.at("m_animGraph2Refs").len();
                let kvt = d.at("m_modelInfo").at("m_keyValueText").str();
                let ag1 = kvt.contains("anim_graph_resource");
                println!("{vmdl}: groups {groups:?} include {incl:?} refMeshes {refm} clothRoots {cloth} secondary {sec} graph2 {g2} ag1 {ag1}");
            }
                return;
    }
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
        } else {
            std::fs::write(out.join(format!("{stem}.{k}.bin")), bytes).unwrap();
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
