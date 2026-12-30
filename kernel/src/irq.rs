//! GIC-400 interrupt controller + one ARM generic timer per core (EL1 physical timer, PPI 30).
use core::arch::asm;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicU64, Ordering::*};

const GICD: usize = 0xFF84_1000; // distributor
const GICC: usize = 0xFF84_2000; // CPU interface (each core sees its own)
const TIMER_PPI: u32 = 30;
pub const HZ: u64 = 100;

pub static TICKS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn wr(a: usize, v: u32) { unsafe { write_volatile(a as *mut u32, v) } }
fn rd(a: usize) -> u32 { unsafe { read_volatile(a as *const u32) } }
fn wr8(a: usize, v: u8) { unsafe { write_volatile(a as *mut u8, v) } }

/// Once, on core 0.
pub fn init() {
    wr(GICD, 0);
    let id = crate::uart::IRQ as usize;
    wr8(GICD + 0x400 + id, 0x80);                        // priority
    wr8(GICD + 0x800 + id, 1);                           // deliver to core 0
    wr(GICD + 0x100 + id / 32 * 4, 1 << (id % 32));      // enable
    wr(GICD, 1);
}

/// On every core: its own timer and CPU interface.
pub fn init_core() {
    wr(GICD + 0x100, 1 << TIMER_PPI);
    wr8(GICD + 0x400 + TIMER_PPI as usize, 0xA0);
    wr(GICC + 0x004, 0xF0);
    wr(GICC, 1);
    let (now, f) = crate::counter();
    unsafe {
        asm!("msr cntp_cval_el0, {}", in(reg) now + f / HZ);
        asm!("msr cntp_ctl_el0, {}", in(reg) 1u64);
        asm!("msr daifclr, #2");
    }
}

pub fn handle() {
    let iar = rd(GICC + 0x00C);
    let id = iar & 0x3FF;
    if id >= 1020 { return; } // spurious
    if id == TIMER_PPI {
        let (now, f) = crate::counter();
        let mut next: u64;
        unsafe { asm!("mrs {}, cntp_cval_el0", out(reg) next) };
        next += f / HZ;
        if next <= now { next = now + f / HZ; }
        unsafe { asm!("msr cntp_cval_el0, {}", "isb", in(reg) next) };
        TICKS[crate::task::cpu_id()].fetch_add(1, Relaxed);
        wr(GICC + 0x010, iar); // acknowledge first: switching tasks may keep us away for a while
        crate::task::tick();
        return;
    }
    if id == crate::uart::IRQ { crate::uart::on_irq(); } else { println!("[irq] unexpected interrupt {}", id); }
    wr(GICC + 0x010, iar);
}
