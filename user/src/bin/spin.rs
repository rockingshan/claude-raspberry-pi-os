#![no_std]
#![no_main]
use user::*;
entry!(main);

/// Burns CPU and never gives it back. Arguments: seconds (default: forever).
fn main(args: &str) -> i32 {
    let end = args.trim().parse::<u64>().map(|s| uptime_ms() + s * 1000).unwrap_or(u64::MAX);
    let mut x = 1u64;
    loop {
        for _ in 0..10_000_000 { x = core::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1)); }
        if uptime_ms() > end { return 0; }
    }
}
