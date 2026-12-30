//! System calls: `svc #0` from EL0. x8 = number, x0..x4 = arguments, result in x0 (negative = error).
//! Every pointer from a program is checked before the kernel touches it.
use crate::exceptions::Frame;
use crate::{task, tty, uart, vm};

pub const E2BIG: i64 = -7;
pub const EAGAIN: i64 = -11;
pub const ENOENT: i64 = -2;
pub const EINTR: i64 = -4;
pub const EIO: i64 = -5;
pub const ENOEXEC: i64 = -8;
pub const ENOMEM: i64 = -12;
pub const EFAULT: i64 = -14;
pub const ENODEV: i64 = -19;
pub const ENOSPC: i64 = -28;
pub const EFBIG: i64 = -27;
pub const EINVAL: i64 = -22;
pub const ENOSYS: i64 = -38;

pub fn handle(f: &mut Frame) {
    let (a, b, c) = (f.x[0], f.x[1], f.x[2]);
    let r = match f.x[8] {
        1 => write(a, b, false),
        2 => read(a, b),
        35 => write(a, b, true),
        41 => { let mut k = [0u8; 64]; let n = tty::try_read(&mut k[..b.min(64) as usize]); if vm::copy_out(a, &k[..n]) { n as i64 } else { EFAULT } }
        3 => task::exit(a as i32),
        4 => task::current_id() as i64,
        5 => (crate::micros() / 1000) as i64,
        6 => { task::yield_now(); 0 }
        7 => task::cpu_id() as i64,
        8 => { task::sleep_ms(a.min(3_600_000)); 0 }
        9 => match task::my_aspace().unwrap().grow_heap(a) { Ok(p) => p as i64, Err(_) => ENOMEM },
        10 => { tty::set_raw(task::current_id(), a != 0); 0 }
        11 => task::wait(a as usize).map(|v| v as i64 & 0xFFFF_FFFF).unwrap_or(EINVAL),
        12 => if task::kill(a as usize) { 0 } else { ENOENT },
        13 => tasks(a, b),
        14 => { tty::set_foreground(a as usize, b != 0); 0 }
        15 => sysinfo(a, b),
        n => crate::files::syscall(n, [a, b, c, f.x[3]]),
    };
    f.x[0] = r as u64;
}

fn write(ptr: u64, len: u64, console: bool) -> i64 {
    let Some(s) = vm::copy_in(ptr, len.min(16384)) else { return EFAULT };
    if !console {
        if let Some(p) = task::my_io().0.output {
            if p.write(&s) { return s.len() as i64; }
            drop((p, s));
            if task::killed() { return EINTR; }
            task::exit(141); // nobody reads this any more, like SIGPIPE
        }
    }
    while uart::backlog() > 32 * 1024 && !task::killed() { task::sleep_ms(10); } // let the wire catch up
    uart::write_bytes(&s);
    s.len() as i64
}

fn read(ptr: u64, len: u64) -> i64 {
    let mut b = [0u8; 256];
    let n = len.min(256) as usize;
    if !vm::user_ok(ptr, n as u64, true) { return EFAULT; }
    if let Some(p) = task::my_io().0.input { let k = p.read(&mut b[..n]); vm::copy_out(ptr, &b[..k]); return k as i64; }
    match tty::read(&mut b[..n]) { 0 => EINTR, k => { vm::copy_out(ptr, &b[..k]); k as i64 } }
}

/// Text table of all tasks, for `ps`.
fn tasks(ptr: u64, cap: u64) -> i64 {
    use core::fmt::Write;
    let mut s = alloc::string::String::new();
    for t in task::list() {
        let cores: alloc::string::String = (0..4).filter(|c| t.cpu_mask & (1 << c) != 0).map(|c| (b'0' + c as u8) as char).collect();
        let _ = writeln!(s, "{:>5}  {:<14} {:<7} {:<9} {:>4}  {:<6} {:>9}", t.id, t.name, if t.user { "user" } else { "kernel" },
            match t.state { _ if t.stop => "stopped", task::State::Ready => "ready", task::State::Running => "running", task::State::Sleeping => "sleeping", task::State::Blocked => "waiting", _ => "dead" },
            t.cpu, cores, t.ms);
    }
    let n = s.len().min(cap as usize);
    if vm::copy_out(ptr, &s.as_bytes()[..n]) { n as i64 } else { EFAULT }
}

fn sysinfo(ptr: u64, cap: u64) -> i64 {
    let (hu, ht) = crate::heap::stats();
    let (ff, ft) = crate::frame::stats();
    let s = alloc::format!("program memory  {} of {} MiB free\nkernel heap     {} KiB used of {} MiB\ncores online    {}\nuptime          {} ms\n",
        ff * 4 / 1024, ft * 4 / 1024, hu / 1024, ht >> 20, crate::smp::ONLINE.iter().filter(|o| o.load(core::sync::atomic::Ordering::Relaxed)).count(), crate::micros() / 1000);
    let n = s.len().min(cap as usize);
    if vm::copy_out(ptr, &s.as_bytes()[..n]) { n as i64 } else { EFAULT }
}
