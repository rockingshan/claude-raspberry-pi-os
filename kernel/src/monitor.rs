//! Kernel monitor: a small shell inside the kernel, for when there is no disk to start the real one from.
use crate::{demos, display, task};
use core::arch::asm;
use core::sync::atomic::Ordering::*;

fn read_line(buf: &mut [u8]) -> usize {
    let mut n = 0;
    loop {
        let mut c = [0u8; 1];
        if crate::tty::read(&mut c) == 0 { continue; }
        if display::PAUSED.swap(false, AcqRel) { display::invalidate(); }
        match c[0] {
            b'\r' | b'\n' => { println!(); return n; }
            0x08 | 0x7F => if n > 0 { n -= 1; print!("\x08 \x08"); },
            0x20..=0x7E if n < buf.len() => { buf[n] = c[0]; n += 1; print!("{}", c[0] as char); }
            _ => {}
        }
    }
}

pub fn run() {
    let mut buf = [0u8; 128];
    loop {
        print!("\x1b[33mkernel>\x1b[0m ");
        let n = read_line(&mut buf);
        let line = core::str::from_utf8(&buf[..n]).unwrap_or("").trim();
        let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
        if !execute(cmd, rest.trim()) { return; }
    }
}

fn execute(cmd: &str, rest: &str) -> bool {
    match cmd {
        "" => {}
        "help" => println!("kernel monitor: mtest [ms], ps, mem, info, run <program> [args] [&], primes [limit] [cores], fractal [cores], crash null|udf|text, disk, mkfs, install, diskspeed, reboot, sh"),
        "mtest" => { let ok = demos::multitask(rest.parse().unwrap_or(2000)); println!("MTEST {}", if ok { "OK" } else { "FAIL" }); }
        "ps" => for t in task::list() {
            println!("{:>5}  {:<14} {:?} core {} ran on {:04b} {} ms", t.id, t.name, t.state, t.cpu, t.cpu_mask, t.ms);
        },
        "mem" => {
            let (u, t) = crate::heap::stats();
            let (f, all) = crate::frame::stats();
            println!("kernel heap {} KiB used of {} MiB; program pages {} free of {}", u / 1024, t >> 20, f, all);
        }
        "info" => crate::print_info(),
        "run" => {
            let (rest, bg) = match rest.strip_suffix('&') { Some(r) => (r.trim(), true), None => (rest, false) };
            let (name, args) = rest.split_once(' ').unwrap_or((rest, ""));
            match crate::files::builtin(name).ok_or("no such program").and_then(|i| crate::elf::spawn(name, i, args.as_bytes(), 0, Default::default())) {
                Ok(pid) if bg => println!("[{}] started", pid),
                Ok(pid) => {
                    crate::tty::set_foreground(pid, false);
                    println!("[{} exited: {}]", name, task::wait(pid).unwrap_or(-1));
                    crate::tty::set_foreground(0, false);
                }
                Err(e) => println!("{}: {}", name, e),
            }
        }
        "primes" => {
            let mut it = rest.split_whitespace();
            let limit = it.next().and_then(|x| x.parse().ok()).unwrap_or(5_000_000u64);
            let cores = it.next().and_then(|x| x.parse().ok()).unwrap_or(4u64).clamp(1, 16);
            let (n, ms) = demos::primes(limit, cores);
            println!("{} primes below {} in {} ms with {} task(s)", n, limit, ms, cores);
        }
        "fractal" => { let ms = demos::fractal(rest.parse().unwrap_or(4).clamp(1, 16)); crate::uart::serial(alloc::format!("fractal: {} ms\n", ms).as_bytes()); }
        "crash" => match rest {
            "null" => unsafe { let _ = core::ptr::read_volatile(core::ptr::null::<u64>()); },
            "udf" => unsafe { asm!("udf #0") },
            "text" => unsafe { core::ptr::write_volatile(0x80000 as *mut u64, 0) }, // kernel code is read-only, even for us
            _ => println!("crash null|udf|text"),
        },
        "disk" => match crate::sd::init() {
            Ok(c) => {
                println!("card: {} MiB, holds {}", c.sectors / 2048, crate::fs::describe().unwrap_or_else(|e| e.into()));
                match crate::fs::mount() { Ok(s) => println!("mounted: {}", s), Err(e) => println!("not mounted: {}", e) }
            }
            Err(e) => println!("no card: {}", e),
        },
        "mkfs" => {
            let what = crate::fs::describe();
            match (rest, what) {
                (_, Err(e)) => println!("no card: {}", e),
                ("erase", Ok(w)) => {
                    println!("erasing a card that holds {}", w);
                    match crate::fs::format() { Ok(()) => println!("MKFS OK, empty filesystem ready"), Err(e) => println!("mkfs: {}", e) }
                }
                (_, Ok(w)) => println!("the card holds {}. This destroys it. To go ahead: mkfs erase", w),
            }
        }
        "install" => match crate::files::install() { Ok(n) => println!("INSTALL OK, {} programs written to bin/", n), Err(e) => println!("install: {}", e) },
        "diskspeed" => {
            let d = alloc::vec![0x5Au8; 4 << 20];
            let t0 = crate::micros();
            let w = crate::fs::write_file("speed.tmp", &d);
            let t1 = crate::micros();
            let r = crate::fs::read_file("speed.tmp").map(|x| x == d);
            let t2 = crate::micros();
            let _ = crate::fs::remove("speed.tmp");
            println!("4 MiB: write {:?} {} KiB/s, read back identical {:?} {} KiB/s", w, 4096 * 1_000_000 / (t1 - t0), r, 4096 * 1_000_000 / (t2 - t1));
        }
        "reboot" => crate::files::reboot(),
        "sh" => return false,
        _ => println!("unknown command: {} (try help)", cmd),
    }
    true
}
