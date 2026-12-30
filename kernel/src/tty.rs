//! Keyboard input (today: the serial line). The UART interrupt fills a queue; readers sleep until it has bytes.
//! Ctrl-C kills the foreground program, unless that program asked for raw mode (the editor does).
use crate::sync::Mutex;
use crate::task;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};

const N: usize = 1024;
struct Ring { buf: [u8; N], head: usize, len: usize }
static RX: Mutex<Ring> = Mutex::new(Ring { buf: [0; N], head: 0, len: 0 });
static FOREGROUND: AtomicUsize = AtomicUsize::new(0);
static STOPPABLE: AtomicBool = AtomicBool::new(false);
static RAW_OWNER: AtomicUsize = AtomicUsize::new(0);
pub static DROPPED: AtomicUsize = AtomicUsize::new(0);
const CHAN: usize = 1;

/// Interrupt context: one byte arrived.
pub fn input(c: u8) {
    let fg = FOREGROUND.load(Acquire);
    if c == 3 && fg != 0 && RAW_OWNER.load(Acquire) == 0 {
        task::signal_group(fg, task::Signal::Kill);
        return;
    }
    if c == 26 && fg != 0 && STOPPABLE.load(Acquire) && RAW_OWNER.load(Acquire) == 0 {
        task::signal_group(fg, task::Signal::Stop);
        return;
    }
    let mut r = RX.lock();
    if r.len < N {
        let at = (r.head + r.len) % N;
        r.buf[at] = c;
        r.len += 1;
    } else {
        DROPPED.fetch_add(1, Relaxed);
    }
}

pub fn wake() { task::wake(CHAN); }

/// Sleep until there is input, then take up to `out.len()` bytes. 0 means the caller was killed.
pub fn read(out: &mut [u8]) -> usize {
    task::block_until(CHAN, |_| {
        let mut r = RX.lock();
        if r.len == 0 { return None; }
        let n = r.len.min(out.len());
        for o in &mut out[..n] {
            *o = r.buf[r.head];
            r.head = (r.head + 1) % N;
        }
        r.len -= n;
        Some(n)
    }).unwrap_or(0)
}

/// Take input that is already there, without waiting.
pub fn try_read(out: &mut [u8]) -> usize {
    let mut r = RX.lock();
    let n = r.len.min(out.len());
    for o in &mut out[..n] { *o = r.buf[r.head]; r.head = (r.head + 1) % N; }
    r.len -= n;
    n
}

/// The group Ctrl-C and Ctrl-Z go to; 0 = nobody, the shell gets them as keys.
pub fn set_foreground(group: usize, stoppable: bool) { STOPPABLE.store(stoppable, Release); FOREGROUND.store(group, Release); }

pub fn set_raw(pid: usize, on: bool) {
    if on { RAW_OWNER.store(pid, Release); } else { let _ = RAW_OWNER.compare_exchange(pid, 0, AcqRel, Relaxed); }
}

/// A process ended: give the terminal back if it had it.
pub fn process_gone(pid: usize) {
    set_raw(pid, false);
}
