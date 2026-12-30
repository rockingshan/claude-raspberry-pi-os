#![no_std]
#![no_main]

#[macro_use]
mod uart;
mod boot;
mod demos;
mod display;
mod elf;
mod exceptions;
mod fb;
mod files;
mod fractal;
mod frame;
mod fs;
mod heap;
mod irq;
mod mailbox;
mod mmu;
mod monitor;
mod pipe;
mod sd;
mod smp;
mod sync;
mod syscall;
mod task;
mod term;
mod tty;
mod vm;

extern crate alloc;

use core::arch::asm;

pub const LANE_COLORS: [u32; 4] = [0xF2B035, 0x5FB7FF, 0x7FD07F, 0xE07AD0];

pub fn counter() -> (u64, u64) {
    let (cnt, frq): (u64, u64);
    unsafe {
        asm!("isb; mrs {}, cntpct_el0", out(reg) cnt);
        asm!("mrs {}, cntfrq_el0", out(reg) frq);
    }
    (cnt, frq.max(1))
}
static mut T0: u64 = 0;
/// Microseconds since the kernel started.
pub fn micros() -> u64 { let (c, f) = counter(); (c - unsafe { T0 }) * 1_000_000 / f }

pub fn print_info() {
    let (midr, el): (u64, u64);
    unsafe { asm!("mrs {}, midr_el1", out(reg) midr); asm!("mrs {}, CurrentEL", out(reg) el) };
    println!("  cpu     {} (MIDR {:#x}), kernel in EL{}", if (midr >> 4) & 0xFFF == 0xD08 { "Cortex-A72" } else { "?" }, midr, (el >> 2) & 3);
    println!("  timer   {} Hz, {} scheduler ticks per second per core", counter().1, irq::HZ);
}

#[no_mangle]
pub extern "C" fn kernel_main(_dtb: usize) -> ! {
    unsafe { T0 = counter().0 };
    uart::init();
    exceptions::init();
    let screen = fb::init(1920, 1080);
    match fb::get() { Some(f) => mmu::init(f.base as u64, (f.pitch * f.height) as u64), None => mmu::init(0, 0) }
    heap::init(); // needs the MMU: its lock is an atomic
    task::init_cpu();
    println!("\n\x1b[1mpikernel\x1b[0m  Rust, bare metal, Raspberry Pi 4");
    if let Err(e) = screen { klog!("no screen: {}", e); }
    if let Some(f) = fb::get() {
        f.fill(0, 0, f.width, f.height, f.bg);
        f.fill(0, f.height - fb::LANES_H, f.width, fb::LANES_H, 0x0C1014);
        f.header("");
        klog!("screen     {}x{}", f.width, f.height);
    }
    klog!("memory     MMU and caches on, kernel code read-only, {} MiB for programs", frame::stats().1 * 4 / 1024);
    irq::init();
    uart::enable_irq();
    let n = smp::start_secondaries();
    klog!("cores      {} of 4 online, each with its own scheduler timer", n);
    task::spawn("display", display::run);
    task::spawn("init", init);
    irq::init_core();
    task::idle_loop()
}

/// First task: everything that can sleep happens here. Ends up starting the shell from the disk.
fn init() {
    klog!("scheduler  running, {} tasks", task::counts().1);
    let mut disk = false;
    match sd::init() {
        Ok(c) => {
            klog!("sd card    \"{}\" {} MiB, 4-bit bus at {} kHz ({})", core::str::from_utf8(&c.name).unwrap_or("?").trim_end(), c.sectors / 2048, c.khz, c.on);
            match fs::mount() {
                Ok(d) => { klog!("disk       {}", d); disk = true; }
                Err(e) => klog!("disk       {}; the card holds {}", e, fs::describe().unwrap_or("something unreadable".into())),
            }
        }
        Err(e) => klog!("sd card    {}", e),
    }
    println!("BOOT OK");
    loop {
        if disk {
            match files::spawn("bin/sh", b"", 0, Default::default()) {
                Ok(pid) => { let r = task::wait(pid); tty::set_foreground(0, false); println!("[shell ended: {}]", r.unwrap_or(-1)); }
                Err(e) => println!("bin/sh: {}", e),
            }
        }
        monitor::run();
        disk = true;
    }
}

pub fn fmt_into<'a>(buf: &'a mut [u8], args: core::fmt::Arguments) -> &'a str {
    struct W<'b> { b: &'b mut [u8], n: usize }
    impl core::fmt::Write for W<'_> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            for &c in s.as_bytes() { if self.n < self.b.len() { self.b[self.n] = c; self.n += 1; } }
            Ok(())
        }
    }
    let mut w = W { b: buf, n: 0 };
    let _ = core::fmt::write(&mut w, args);
    let n = w.n;
    core::str::from_utf8(&buf[..n]).unwrap_or("")
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    unsafe { asm!("msr daifset, #2") };
    uart::emergency();
    println!("\n*** KERNEL PANIC on core {}: {}", task::cpu_id(), info);
    display::emergency_flush();
    loop { unsafe { asm!("wfe") } }
}
