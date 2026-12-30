#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

/// Without arguments: start waves of workers that write, verify and crash at the same time, then check everything.
fn main(args: &str) -> i32 {
    if let Some((id, rounds)) = args.split_once(' ') { return worker(id, rounds.parse().unwrap_or(1)); }
    let (waves, n) = (3, 12);
    let mut bad = 0;
    for w in 1..=waves {
        let t = uptime_ms();
        let pids: alloc::vec::Vec<(usize, i32)> = (0..n).filter_map(|i| match i % 4 {
            3 => spawn("bin/crash", ["kernel", "stack", "null"][i / 4]).ok().map(|p| (p, 139)),
            _ => spawn("bin/stress", &alloc::format!("{} 4", i)).ok().map(|p| (p, 0)),
        }).collect();
        if pids.len() != n { println!("only {} of {} started", pids.len(), n); bad += 1; }
        for (p, want) in pids { let r = wait(p); if r != want { println!("pid {} ended with {}, expected {}", p, r, want); bad += 1; } }
        println!("wave {}/{}: {} programs, {} ms", w, waves, n, uptime_ms() - t);
    }
    for (_, f) in list() { if f.starts_with("tmp/") { let _ = remove(&f); } }
    println!("STRESS {}", if bad == 0 { "OK" } else { "FAILED" });
    bad
}

fn worker(id: &str, rounds: usize) -> i32 {
    let name = alloc::format!("tmp/{}", id);
    let mut x = getpid() as u32 | 1;
    for _ in 0..rounds {
        let data: alloc::vec::Vec<u8> = (0..20_000 + x as usize % 9000).map(|_| { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x as u8 }).collect();
        if let Err(e) = write_file(&name, &data) { println!("{}: write {}", name, why(e)); return 1; }
        match read_file(&name) { Ok(d) if d == data => {} Ok(_) => { println!("{}: WRONG DATA", name); return 2; } Err(e) => { println!("{}: read {}", name, why(e)); return 3; } }
    }
    0
}
