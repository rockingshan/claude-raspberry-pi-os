//! MMU: identity map of the first 4 GiB with 4 KiB granule, 39-bit virtual addresses.
//!   RAM                      -> Normal, write-back cached (fast; atomics work)
//!   framebuffer              -> Normal, non-cacheable (the GPU reads it straight from DRAM)
//!   0xFC00_0000..4 GiB       -> Device-nGnRnE (peripherals, GIC, ARM-local)
//!   page 0 and >= 4 GiB      -> unmapped, so null and wild pointers fault instead of aliasing (rung 2)
//! Permissions: kernel code is read-only + executable, everything else is never executable, and nothing here is
//! reachable from EL0. UXN matters even with no EL0 access: without it a user program could still *execute* here.
//! 4..5 GiB belongs to the running user program (see vm.rs).
use core::arch::asm;

#[repr(C, align(4096))]
struct Table([u64; 512]);

static mut L1: Table = Table([0; 512]);
static mut L2: [Table; 4] = [const { Table([0; 512]) }; 4];
static mut L3_LOW: Table = Table([0; 512]); // first 2 MiB in 4 KiB pages (page 0 left out)

const VALID: u64 = 1;
const TABLE: u64 = 1 << 1;   // for L1/L2 entries pointing to a table; for L3 means "page"
const AF: u64 = 1 << 10;
const SH_INNER: u64 = 3 << 8;
const RO: u64 = 1 << 7;
const EL0: u64 = 1 << 6;
const NG: u64 = 1 << 11; // not global: belongs to one address space
const PXN: u64 = 1 << 53;
const UXN: u64 = 1 << 54;
const ATTR_DEVICE: u64 = 0 << 2;
const ATTR_NORMAL: u64 = 1 << 2;
const ATTR_NC: u64 = 2 << 2;
const MAIR: u64 = 0x00 | (0xFF << 8) | (0x44 << 16); // Device-nGnRnE, Normal WB RW-alloc, Normal NC

pub const PERIPH_START: u64 = 0xFC00_0000;
const MB2: u64 = 2 * 1024 * 1024;

pub fn init(fb_base: u64, fb_size: u64) {
    unsafe {
        let l1 = &mut *core::ptr::addr_of_mut!(L1);
        let l2 = &mut *core::ptr::addr_of_mut!(L2);
        let l3 = &mut *core::ptr::addr_of_mut!(L3_LOW);
        for gb in 0..4u64 {
            for i in 0..512u64 {
                let pa = gb << 30 | i * MB2;
                let attr = if pa >= PERIPH_START {
                    ATTR_DEVICE | PXN | UXN
                } else if pa + MB2 > fb_base && pa < fb_base + fb_size {
                    ATTR_NC | SH_INNER | PXN | UXN
                } else {
                    ATTR_NORMAL | SH_INNER | PXN | UXN
                };
                l2[gb as usize].0[i as usize] = pa | attr | AF | VALID; // 2 MiB block
            }
            l1.0[gb as usize] = l2[gb as usize].0.as_ptr() as u64 | TABLE | VALID;
        }
        extern "C" { static __text_end: u8; static __rodata_end: u8; }
        let text_end = core::ptr::addr_of!(__text_end) as u64;
        let ro_end = core::ptr::addr_of!(__rodata_end) as u64;
        for i in 1..512u64 {
            let pa = i * 4096;
            let perm = if pa >= 0x80000 && pa < text_end { RO | UXN }
                else if pa >= text_end && pa < ro_end { RO | PXN | UXN }
                else { PXN | UXN };
            l3.0[i as usize] = pa | perm | ATTR_NORMAL | SH_INNER | AF | TABLE | VALID;
        }
        l2[0].0[0] = l3.0.as_ptr() as u64 | TABLE | VALID;

    }
    enable_this_core();
}

/// Turn the MMU on for the calling core with the shared tables (core 0 after building them, then cores 1-3).
pub fn enable_this_core() {
    unsafe {
        let l1 = &*core::ptr::addr_of!(L1);
        let tcr: u64 = 25            // T0SZ: 39-bit VA
            | (1 << 8) | (1 << 10)   // inner/outer write-back write-allocate walks
            | (3 << 12)              // inner shareable
            | (0 << 14)              // 4 KiB granule
            | (1 << 23)              // EPD1: no TTBR1 walks
            | (2 << 32);             // IPS: 40-bit PA
        asm!(
            "msr mair_el1, {mair}",
            "msr tcr_el1, {tcr}",
            "msr ttbr0_el1, {ttbr}",
            "dsb ish",
            "tlbi vmalle1",
            "dsb ish",
            "isb",
            "mrs {t}, sctlr_el1",
            "orr {t}, {t}, #1",        // M: MMU on
            "orr {t}, {t}, #(1 << 2)", // C: data cache
            "orr {t}, {t}, #(1 << 12)",// I: instruction cache
            "msr sctlr_el1, {t}",
            "isb",
            mair = in(reg) MAIR, tcr = in(reg) tcr, ttbr = in(reg) l1.0.as_ptr() as u64, t = out(reg) _,
        );
    }
}

pub fn enabled() -> bool {
    let s: u64;
    unsafe { asm!("mrs {}, sctlr_el1", out(reg) s) };
    s & 1 == 1
}

/// Briefly map page 0 (normally unmapped as a null guard) to run `f`, e.g. to write the firmware spin table.
pub fn with_page0<F: FnOnce()>(f: F) {
    unsafe {
        let l3 = &mut *core::ptr::addr_of_mut!(L3_LOW);
        l3.0[0] = PXN | UXN | ATTR_NORMAL | SH_INNER | AF | TABLE | VALID;
        asm!("dsb ishst", "tlbi vmalle1is", "dsb ish", "isb");
        f();
        l3.0[0] = 0;
        asm!("dsb ishst", "tlbi vmalle1is", "dsb ish", "isb");
    }
}

pub fn kernel_l1() -> u64 { core::ptr::addr_of!(L1) as u64 }
pub fn kernel_l1_entry(i: usize) -> u64 { unsafe { (*core::ptr::addr_of!(L1)).0[i] } }

/// Level-3 flags for a user page: never executable by the kernel, never writable and executable at once.
pub fn user_page_flags(writable: bool, exec: bool) -> u64 {
    ATTR_NORMAL | SH_INNER | AF | NG | EL0 | PXN | TABLE | VALID
        | if writable { 0 } else { RO }
        | if exec && !writable { 0 } else { UXN }
}

/// Point this core at another address space and forget the old one's translations.
pub fn switch_to(l1: u64) {
    unsafe { asm!("dsb ishst", "msr ttbr0_el1, {}", "isb", "tlbi vmalle1", "dsb nsh", "isb", in(reg) l1) };
}

/// Push lines to DRAM and drop them from the cache (for memory shared with the GPU).
pub fn clean_invalidate(start: usize, len: usize) {
    let mut p = start & !63;
    unsafe {
        while p < start + len { asm!("dc civac, {}", in(reg) p); p += 64; }
        asm!("dsb sy");
    }
}

/// New code was written through the data cache: make every core's instruction cache see it.
/// (An emulator works without this. Real chips keep separate caches.)
pub fn sync_code(start: usize, len: usize) {
    let mut p = start & !63;
    unsafe {
        while p < start + len { asm!("dc cvau, {}", in(reg) p); p += 64; }
        asm!("dsb ish", "ic ialluis", "dsb ish", "isb");
    }
}
