//! Pulls an agent's rig out of the local game install, as Huss does on first open:
//! cargo run -p huss-zzz --example extractagent --release -- <Agent>
fn main() {
    let a = std::env::args().nth(1).unwrap();
    println!("game: {:?}", huss_zzz::extract::game_blocks());
    let t = std::time::Instant::now();
    let last = std::cell::RefCell::new(String::new());
    let r = huss_zzz::extract::extract(&a, &|s| {
        let k = s.split(" · ").take(2).collect::<Vec<_>>().join(" · ");
        if *last.borrow() != k {
            println!("{:6.1}s {s}", t.elapsed().as_secs_f32());
            *last.borrow_mut() = k;
        }
    });
    println!("{:?} in {:.0}s", r, t.elapsed().as_secs_f32());
}
