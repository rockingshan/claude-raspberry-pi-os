//! VideoCore mailbox (property channel 8): how the ARM asks the GPU firmware for things,
//! e.g. a framebuffer. The message buffer must be 16-byte aligned.
use core::ptr::{read_volatile, write_volatile};

const MBOX: usize = crate::uart::PERIPHERAL_BASE + 0xB880;
const READ: usize = MBOX + 0x00;
const STATUS: usize = MBOX + 0x18;
const WRITE: usize = MBOX + 0x20;
const FULL: u32 = 0x8000_0000;
const EMPTY: u32 = 0x4000_0000;
pub const CH_PROP: u32 = 8;

#[repr(C, align(64))]
pub struct Message(pub [u32; 64]);

/// Send `msg` and wait for the reply in place. Returns true when the firmware reports success.
pub fn call(msg: &mut Message, ch: u32) -> bool {
    let addr = msg.0.as_ptr() as usize as u32;
    crate::mmu::clean_invalidate(addr as usize, 256); // the GPU reads and writes DRAM, not our cache
    unsafe {
        core::arch::asm!("dsb sy");
        while read_volatile(STATUS as *const u32) & FULL != 0 {}
        write_volatile(WRITE as *mut u32, (addr & !0xF) | (ch & 0xF));
        loop {
            while read_volatile(STATUS as *const u32) & EMPTY != 0 {}
            let r = read_volatile(READ as *const u32);
            if r == (addr & !0xF) | (ch & 0xF) {
                crate::mmu::clean_invalidate(addr as usize, 256);
                return read_volatile(&msg.0[1]) == 0x8000_0000;
            }
        }
    }
}

/// One property tag with up to 4 words in and out.
pub fn property(tag: u32, args: &[u32]) -> Option<[u32; 4]> {
    let mut m = Message([0; 64]);
    m.0[0] = 10 * 4;
    m.0[2] = tag;
    m.0[3] = 16;
    m.0[5..5 + args.len()].copy_from_slice(args);
    if !call(&mut m, CH_PROP) || m.0[4] & 0x8000_0000 == 0 { return None; }
    Some([m.0[5], m.0[6], m.0[7], m.0[8]])
}
