//! Physical page frames for user programs: a free list threaded through the free pages themselves.
use crate::sync::Mutex;

pub const PAGE: u64 = 4096;
const START: u64 = 0x1400_0000; // right after the kernel heap
const END: u64 = 0x2E00_0000;   // below the device tree and the GPU's memory

struct Pool { next: u64, list: u64, free: usize }
static POOL: Mutex<Pool> = Mutex::new(Pool { next: START, list: 0, free: ((END - START) / PAGE) as usize });

/// A zeroed 4 KiB page.
pub fn alloc() -> Option<u64> {
    let f = {
        let mut p = POOL.lock();
        let f = if p.list != 0 {
            let f = p.list;
            p.list = unsafe { *(f as *const u64) };
            f
        } else if p.next < END {
            p.next += PAGE;
            p.next - PAGE
        } else {
            return None;
        };
        p.free -= 1;
        f
    };
    unsafe { core::ptr::write_bytes(f as *mut u8, 0, PAGE as usize) };
    Some(f)
}

pub fn free(f: u64) {
    let mut p = POOL.lock();
    unsafe { *(f as *mut u64) = p.list };
    p.list = f;
    p.free += 1;
}

/// (free, total) pages
pub fn stats() -> (usize, usize) { (POOL.lock().free, ((END - START) / PAGE) as usize) }
