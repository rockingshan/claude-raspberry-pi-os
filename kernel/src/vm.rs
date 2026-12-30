//! One address space per user program.
//!   0 .. 4 GiB     the kernel's identity map, shared by everyone, EL1 only
//!   4 .. 5 GiB     the program: code, data, heap, stack; private pages
//! Each program has its own level-1 table: four shared kernel entries plus its own user entry.
use crate::frame::{self, PAGE};
use crate::mmu;
use alloc::vec::Vec;
use core::arch::asm;

pub const USER_BASE: u64 = 0x1_0000_0000;
pub const USER_END: u64 = 0x1_4000_0000;
pub const HEAP_BASE: u64 = 0x1_1000_0000;
pub const HEAP_MAX: u64 = 64 * 1024 * 1024;
pub const STACK_TOP: u64 = USER_END;
pub const STACK_PAGES: u64 = 64; // everything below is unmapped, so a stack overflow faults
const ADDR: u64 = 0x0000_FFFF_FFFF_F000;

pub struct AddressSpace {
    pub l1: u64,
    pub heap_end: u64,
    frames: Vec<u64>, // every page this program owns, tables included
}

impl AddressSpace {
    pub fn new() -> Option<Self> {
        let l1 = frame::alloc()?;
        for i in 0..4 { unsafe { *(l1 as *mut u64).add(i) = mmu::kernel_l1_entry(i) }; }
        Some(AddressSpace { l1, heap_end: HEAP_BASE, frames: alloc::vec![l1] })
    }

    unsafe fn table(&mut self, e: *mut u64) -> Option<*mut u64> {
        if *e & 1 == 0 {
            let f = frame::alloc()?;
            self.frames.push(f);
            *e = f | 3;
        }
        Some((*e & ADDR) as *mut u64)
    }

    /// Map a fresh zeroed page. Returns its physical address, which the kernel can write to directly.
    pub fn map_new(&mut self, virt: u64, writable: bool, exec: bool) -> Result<u64, &'static str> {
        if virt % PAGE != 0 || virt < USER_BASE || virt >= USER_END { return Err("address outside the user range"); }
        unsafe {
            let l1 = self.l1 as *mut u64;
            let l2 = self.table(l1.add((virt >> 30) as usize & 511)).ok_or("out of memory")?;
            let l3 = self.table(l2.add((virt >> 21) as usize & 511)).ok_or("out of memory")?;
            let e = l3.add((virt >> 12) as usize & 511);
            if *e & 1 != 0 { return Err("segments overlap"); }
            let f = frame::alloc().ok_or("out of memory")?;
            self.frames.push(f);
            *e = f | mmu::user_page_flags(writable, exec);
            asm!("dsb ishst", "isb");
            Ok(f)
        }
    }

    /// Grow the heap by whole pages; returns the old end.
    pub fn grow_heap(&mut self, bytes: u64) -> Result<u64, &'static str> {
        let old = self.heap_end;
        let new = old + bytes.checked_add(PAGE - 1).ok_or("too big")? / PAGE * PAGE;
        if new > HEAP_BASE + HEAP_MAX { return Err("heap limit"); }
        while self.heap_end < new {
            self.map_new(self.heap_end, true, false)?;
            self.heap_end += PAGE;
        }
        Ok(old)
    }
}

impl Drop for AddressSpace {
    fn drop(&mut self) { for &f in &self.frames { frame::free(f); } }
}

/// May the current program itself read (or write) all of [ptr, ptr+len)? Asks the MMU with the AT instruction,
/// which checks an address exactly as if the program had touched it.
pub fn user_ok(ptr: u64, len: u64, write: bool) -> bool {
    if len == 0 { return true; } // nothing will be touched; Rust's empty slices have made-up pointers
    let Some(end) = ptr.checked_add(len) else { return false };
    if ptr < USER_BASE || end > USER_END { return false; }
    let mut p = ptr & !(PAGE - 1);
    while p < end {
        let par: u64;
        let irq = crate::sync::irq_save();
        unsafe {
            if write { asm!("at s1e0w, {}", in(reg) p) } else { asm!("at s1e0r, {}", in(reg) p) }
            asm!("isb", "mrs {}, par_el1", out(reg) par);
        }
        crate::sync::irq_restore(irq);
        if par & 1 != 0 { return false; }
        p += PAGE;
    }
    true
}

pub fn copy_in(ptr: u64, len: u64) -> Option<Vec<u8>> {
    if !user_ok(ptr, len, false) { return None; }
    let mut v = Vec::new();
    v.try_reserve_exact(len as usize).ok()?; // a program must not be able to exhaust the kernel heap and panic it
    v.resize(len as usize, 0);
    unsafe { core::ptr::copy_nonoverlapping(ptr as *const u8, v.as_mut_ptr(), len as usize) };
    Some(v)
}

pub fn copy_out(ptr: u64, data: &[u8]) -> bool {
    if !user_ok(ptr, data.len() as u64, true) { return false; }
    unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), ptr as *mut u8, data.len()) };
    true
}
