//! Kernel heap: a sorted, coalescing free-list allocator (ported unchanged from the Ep 7 x86 kernel) over a
//! fixed 64 MiB region of identity-mapped RAM. Ep 7 grew the heap by mapping new frames; here it is fixed.
use crate::sync::Mutex;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr::null_mut;

pub const HEAP_START: usize = 0x1000_0000; // 256 MiB: above the kernel, below the GPU's memory and the DTB
pub const HEAP_SIZE: usize = 64 * 1024 * 1024;
const MIN_BLOCK: usize = 16;

#[repr(C)]
struct Node {
    size: usize,
    next: *mut Node,
}

struct Heap {
    head: *mut Node, // free blocks sorted by address
    mapped: u64,     // bytes of heap currently backed by frames
    used: usize,
}

unsafe impl Send for Heap {}

static HEAP: Mutex<Heap> = Mutex::new(Heap { head: null_mut(), mapped: 0, used: 0 });

fn round_up(v: usize, a: usize) -> usize {
    (v + a - 1) & !(a - 1)
}

impl Heap {
    /// Insert a free block, merging with its neighbours.
    unsafe fn add_free(&mut self, addr: usize, size: usize) {
        let mut prev: *mut Node = null_mut();
        let mut cur = self.head;
        while !cur.is_null() && (cur as usize) < addr {
            prev = cur;
            cur = (*cur).next;
        }
        let node = addr as *mut Node;
        node.write(Node { size, next: cur });
        if prev.is_null() {
            self.head = node;
        } else {
            (*prev).next = node;
        }
        if !cur.is_null() && addr + size == cur as usize {
            (*node).size += (*cur).size;
            (*node).next = (*cur).next;
        }
        if !prev.is_null() && prev as usize + (*prev).size == addr {
            (*prev).size += (*node).size;
            (*prev).next = (*node).next;
        }
    }

    unsafe fn alloc(&mut self, size: usize, align: usize) -> *mut u8 {
        let mut prev: *mut Node = null_mut();
        let mut cur = self.head;
        while !cur.is_null() {
            let caddr = cur as usize;
            let csize = (*cur).size;
            let next = (*cur).next;
            let start = round_up(caddr, align);
            if start + size <= caddr + csize {
                // All sizes/addresses are multiples of MIN_BLOCK, so the
                // leftovers on either side are empty or big enough for a Node.
                if prev.is_null() {
                    self.head = next;
                } else {
                    (*prev).next = next;
                }
                if start > caddr {
                    self.add_free(caddr, start - caddr);
                }
                let end = start + size;
                if caddr + csize > end {
                    self.add_free(end, caddr + csize - end);
                }
                self.used += size;
                return start as *mut u8;
            }
            prev = cur;
            cur = next;
        }
        null_mut()
    }

}

pub struct KernelAllocator;

unsafe impl GlobalAlloc for KernelAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let size = round_up(layout.size().max(MIN_BLOCK), MIN_BLOCK);
        let align = layout.align().max(MIN_BLOCK);
        HEAP.lock().alloc(size, align)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let size = round_up(layout.size().max(MIN_BLOCK), MIN_BLOCK);
        let mut h = HEAP.lock();
        h.used -= size;
        h.add_free(ptr as usize, size);
    }
}

#[global_allocator]
static ALLOCATOR: KernelAllocator = KernelAllocator;

/// Only after the MMU is on (the lock is an atomic).
pub fn init() {
    let mut h = HEAP.lock();
    unsafe { h.add_free(HEAP_START, HEAP_SIZE) };
    h.mapped = HEAP_SIZE as u64;
}

/// (bytes in use, bytes total)
pub fn stats() -> (usize, usize) {
    let h = HEAP.lock();
    (h.used, h.mapped as usize)
}
