//! Multicore: wake cores 1-3 from the firmware's spin table; each joins the scheduler.
//! The slots (0xE0, 0xE8, 0xF0) live in page 0, which our MMU keeps unmapped as a null-pointer guard, and the
//! waiting cores run with their caches off, so core 0 must clean each slot out of its cache to DRAM.
use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};

pub static ONLINE: [AtomicBool; 4] = [const { AtomicBool::new(false) }; 4];
pub static SWITCHES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
pub static LOAD: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4]; // per mille, smoothed

pub fn start_secondaries() -> usize {
    extern "C" { fn secondary_entry(); }
    let entry = secondary_entry as *const () as usize as u64;
    ONLINE[0].store(true, Release);
    crate::mmu::with_page0(|| unsafe {
        for core in 1..4u64 {
            let slot = (0xD8 + core * 8) as *mut u64;
            core::ptr::write_volatile(slot, entry);
            asm!("dc civac, {}", in(reg) slot);
        }
        asm!("dsb sy", "sev");
    });
    let (c0, f) = crate::counter();
    while crate::counter().0 - c0 < f && !(1..4).all(|c| ONLINE[c].load(Acquire)) {}
    (0..4).filter(|&c| ONLINE[c].load(Acquire)).count()
}

#[no_mangle]
extern "C" fn secondary_main(core: usize) -> ! {
    crate::exceptions::init();
    crate::mmu::enable_this_core(); // from here on this core is cache-coherent with core 0
    crate::task::init_cpu();
    ONLINE[core].store(true, Release);
    crate::irq::init_core();
    crate::task::idle_loop()
}
