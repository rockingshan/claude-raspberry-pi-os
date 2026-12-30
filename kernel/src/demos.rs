//! Kernel-side demos: the multitasking proof, primes, fractal.
use crate::{display, fractal, task};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};

pub const N: usize = 8;
static COUNT: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
static CORES: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
static SLOT: AtomicUsize = AtomicUsize::new(0);
static STOP: AtomicBool = AtomicBool::new(false);

/// Never yields, never sleeps: only the timer interrupt can take the core away.
fn hog() {
    let me = SLOT.fetch_add(1, AcqRel);
    while !STOP.load(Relaxed) {
        for _ in 0..1000 { core::hint::spin_loop(); }
        COUNT[me].fetch_add(1, Relaxed);
        CORES[me].fetch_or(1 << task::cpu_id(), Relaxed);
    }
}

pub fn multitask(ms: u64) -> bool {
    for i in 0..N { COUNT[i].store(0, Release); CORES[i].store(0, Release); }
    SLOT.store(0, Release);
    STOP.store(false, Release);
    println!("{} tasks that never give up the CPU, 4 cores, {} ms:", N, ms);
    let pids: Vec<usize> = (0..N).map(|i| task::spawn(&alloc::format!("hog{}", i), hog)).collect();
    task::sleep_ms(ms);
    STOP.store(true, Release);
    for p in &pids { task::wait(*p); }
    let c: Vec<u64> = COUNT.iter().map(|c| c.load(Acquire)).collect();
    let max = *c.iter().max().unwrap();
    for i in 0..N {
        let bar: alloc::string::String = (0..c[i] * 40 / max.max(1)).map(|_| '#').collect();
        println!("  hog{}  {:>8} loops  cores {:04b}  \x1b[3{}m{}\x1b[0m", i, c[i], CORES[i].load(Acquire), 1 + i % 6, bar);
    }
    let min = *c.iter().min().unwrap();
    println!("  slowest got {}% of the fastest", min * 100 / max.max(1));
    min > 0 && min * 100 / max.max(1) >= 50
}

static LIMIT: AtomicU64 = AtomicU64::new(0);
static NEXT: AtomicU64 = AtomicU64::new(0);
static FOUND: AtomicU64 = AtomicU64::new(0);

fn is_prime(n: u64) -> bool {
    if n < 2 { return false; }
    if n % 2 == 0 { return n == 2; }
    let mut d = 3;
    while d * d <= n { if n % d == 0 { return false; } d += 2; }
    true
}
fn prime_worker() {
    let limit = LIMIT.load(Acquire);
    loop {
        let lo = NEXT.fetch_add(50_000, AcqRel);
        if lo >= limit { break; }
        FOUND.fetch_add((lo..(lo + 50_000).min(limit)).filter(|&x| is_prime(x)).count() as u64, AcqRel);
    }
}

fn run_workers(name: &str, f: fn(), n: u64) -> u64 {
    let t0 = crate::micros();
    let pids: Vec<usize> = (0..n).map(|_| task::spawn(name, f)).collect();
    for p in pids { task::wait(p); }
    (crate::micros() - t0) / 1000
}

pub fn primes(limit: u64, workers: u64) -> (u64, u64) {
    LIMIT.store(limit, Release);
    NEXT.store(0, Release);
    FOUND.store(0, Release);
    let ms = run_workers("primes", prime_worker, workers);
    (FOUND.load(Acquire), ms)
}

pub fn fractal(workers: u64) -> u64 {
    display::PAUSED.store(true, Release);
    task::sleep_ms(50);
    fractal::reset();
    run_workers("fractal", || fractal::work(&fractal::default_view()), workers)
}
