//! Whose hashes each mod's inis name, by the asset index (library::match_agent), and whether the earlier rule (any
//! two hashes, the index walked in its own order) named someone else:
//!   cargo run --release -p huss-zzz --example agentmatch -- <mod>...
//! Prints per ini: the agent now, the agent the earlier rule gives (`old`), and `CHANGED` when they differ.
use huss_zzz::library;

fn all(a: &library::Agent) -> Vec<&str> {
    a.components.iter().flat_map(|c| [Some(&c.ib), c.position_vb.as_ref(), c.blend_vb.as_ref(), c.texcoord_vb.as_ref(), c.draw_vb.as_ref()].into_iter().flatten()).map(|s| s.as_str()).filter(|s| !s.is_empty()).collect()
}

/// The earlier rule: score every agent on all its hashes (index buffers 3, vertex buffers 1), at least 2 to count.
fn old_rule(hashes: &[String]) -> Option<&'static str> {
    let mut best: Option<(i32, &str, &library::Agent)> = None;
    let mut agents: Vec<(&String, &library::Agent)> = library::index().agents.iter().collect();
    agents.sort_by(|a, b| a.0.cmp(b.0));
    for (name, a) in agents {
        let ibs: Vec<&str> = a.components.iter().map(|c| c.ib.as_str()).collect();
        let mut score = 0;
        for h in all(a) {
            if hashes.iter().any(|w| w.eq_ignore_ascii_case(h)) {
                score += if ibs.contains(&h) { 3 } else { 1 };
            }
        }
        let wins_tie = |n: &str, b: &library::Agent| match (n.starts_with(name.as_str()), name.starts_with(n)) {
            (true, false) => true,
            (false, true) => false,
            _ => (all(a).len(), name.as_str()) < (all(b).len(), n),
        };
        if score >= 2 && best.is_none_or(|(s, n, b)| score > s || (score == s && wins_tie(n, b))) {
            best = Some((score, name.as_str(), a));
        }
    }
    best.map(|(_, n, _)| n)
}

fn main() {
    let (mut inis, mut changed) = (0, 0);
    for m in std::env::args().skip(1) {
        let Ok(src) = huss_zzz::source::Source::open(std::path::Path::new(&m)) else {
            println!("== {m}: open failed");
            continue;
        };
        for f in src.files().iter().filter(|f| f.to_lowercase().ends_with(".ini")) {
            let Ok(b) = src.read(f) else { continue };
            let text = String::from_utf8_lossy(&b).to_lowercase();
            let hashes: Vec<String> = text.lines().filter_map(|l| l.trim().strip_prefix("hash")).filter_map(|r| r.trim_start().strip_prefix('=')).map(|h| h.trim().to_string()).collect();
            if hashes.is_empty() {
                continue;
            }
            inis += 1;
            let now = library::match_agent(&hashes).map(|x| x.0);
            let old = old_rule(&hashes);
            if now != old {
                changed += 1;
            }
            println!("{}\t{m}\t{f}\tnow {:?}\told {:?}", if now != old { "CHANGED" } else { "same" }, now, old);
        }
    }
    println!("inis {inis}, changed {changed}");
}
