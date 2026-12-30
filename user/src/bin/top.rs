#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

use alloc::{format, string::String, vec::Vec};
/// Live view of every program. q quits.
fn main(args: &str) -> i32 {
    let rounds: u32 = args.trim().parse().unwrap_or(u32::MAX);
    let mut old: Vec<(usize, u64)> = Vec::new();
    let mut t0 = uptime_ms();
    raw_mode(true);
    print!("\x1b[2J\x1b[?25l");
    let mut k = [0u8; 16];
    'all: for round in 0..rounds {
        for _ in 0..if round == 0 { 4 } else { 14 } { sleep_ms(50); let n = poll_keys(&mut k); if k[..n].iter().any(|&c| c == b'q' || c == 3) { break 'all; } }
        let now = uptime_ms();
        let dt = (now - t0).max(1);
        t0 = now;
        let text = ps();
        let mut rows: Vec<(u64, Vec<&str>)> = Vec::new();
        let mut new = Vec::new();
        for l in text.lines() {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 6 { continue; }
            let (id, ms): (usize, u64) = (f[0].parse().unwrap_or(0), f[f.len() - 1].parse().unwrap_or(0));
            if id == 0 { continue; }
            let before = old.iter().find(|o| o.0 == id).map(|o| o.1).unwrap_or(if round == 0 { ms } else { 0 });
            new.push((id, ms));
            rows.push(((ms.saturating_sub(before) * 1000 / dt).min(1000), f));
        }
        old = new;
        rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1[0].len().cmp(&b.1[0].len())).then(a.1[0].cmp(b.1[0])));
        let used: u64 = rows.iter().map(|r| r.0).sum();
        let mem = sysinfo();
        let mut o = format!("\x1b[H\x1b[30;46m{:<156}\x1b[0m\x1b[K\n", format!("  top    {} programs    CPU {}.{:01}% of 400%    uptime {} s    {}    q quits", rows.len(), used / 10, used % 10, now / 1000, mem.lines().next().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ")));
        o += "\x1b[1m    pid  program         kind     state      core      cpu\x1b[0m\x1b[K\n";
        for (p, f) in rows.iter().take(29) {
            let bar = (*p as usize * 60).div_ceil(1000);
            let c = if *p > 600 { "\x1b[31m" } else if *p > 200 { "\x1b[33m" } else { "\x1b[32m" };
            o += &format!("{:>7}  {:<15} {:<8} {:<10} {:>4} {:>6}.{}%  {}{}\x1b[0m\x1b[K\n", f[0], f[1], f[2], f[3], f[4], p / 10, p % 10, c, "#".repeat(bar));
        }
        o += "\x1b[J";
        write(o.as_bytes());
    }
    print!("\x1b[?25h\x1b[0m\x1b[2J\x1b[H");
    raw_mode(false);
    let _ = String::new();
    0
}
