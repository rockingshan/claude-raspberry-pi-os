//! Runtime for user programs: system calls, printing, a heap, the entry point.
#![no_std]
extern crate alloc;

pub mod rc;
use alloc::{string::String, vec::Vec};
use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::cell::UnsafeCell;
use core::fmt;

#[inline]
pub fn syscall(n: u64, a: u64, b: u64, c: u64, d: u64) -> i64 {
    let r: i64;
    unsafe { asm!("svc #0", in("x8") n, inlateout("x0") a as i64 => r, in("x1") b, in("x2") c, in("x3") d, options(nostack)) };
    r
}

pub fn write(s: &[u8]) -> i64 { syscall(1, s.as_ptr() as u64, s.len() as u64, 0, 0) }
/// Wait for keyboard input; returns how many bytes arrived.
pub fn read(b: &mut [u8]) -> usize { syscall(2, b.as_mut_ptr() as u64, b.len() as u64, 0, 0).max(0) as usize }
pub fn exit(code: i32) -> ! { syscall(3, code as u64, 0, 0, 0); loop {} }
pub fn getpid() -> usize { syscall(4, 0, 0, 0, 0) as usize }
pub fn uptime_ms() -> u64 { syscall(5, 0, 0, 0, 0) as u64 }
pub fn yield_now() { syscall(6, 0, 0, 0, 0); }
pub fn getcpu() -> usize { syscall(7, 0, 0, 0, 0) as usize }
pub fn sleep_ms(ms: u64) { syscall(8, ms, 0, 0, 0); }
pub fn raw_mode(on: bool) { syscall(10, on as u64, 0, 0, 0); }
pub fn wait(pid: usize) -> i32 { syscall(11, pid as u64, 0, 0, 0) as i32 }
pub fn kill(pid: usize) -> bool { syscall(12, pid as u64, 0, 0, 0) == 0 }
pub fn foreground(pid: usize) { syscall(14, pid as u64, 0, 0, 0); }

fn text_call(n: u64) -> String {
    let mut v = alloc::vec![0u8; 8192];
    let k = syscall(n, v.as_mut_ptr() as u64, v.len() as u64, 0, 0).max(0) as usize;
    v.truncate(k);
    String::from_utf8_lossy(&v).into_owned()
}
pub fn ps() -> String { text_call(13) }
pub fn sysinfo() -> String { text_call(15) }

/// Collects one formatted message so it reaches the kernel as a single write.
pub struct Out(pub Vec<u8>);
impl fmt::Write for Out { fn write_str(&mut self, s: &str) -> fmt::Result { self.0.extend_from_slice(s.as_bytes()); Ok(()) } }

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => {{ let mut o = $crate::Out(Default::default()); let _ = core::fmt::Write::write_fmt(&mut o, format_args!($($arg)*)); $crate::write(&o.0); }};
}
#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($arg:tt)*) => {{ $crate::print!("{}\n", format_args!($($arg)*)); }};
}

/// Messages that must reach the person, even when the output goes into a pipe.
#[macro_export]
macro_rules! eprintln {
    ($($arg:tt)*) => {{ let mut o = $crate::Out(Default::default()); let _ = core::fmt::Write::write_fmt(&mut o, format_args!($($arg)*)); o.0.push(b'\n'); $crate::syscall(35, o.0.as_ptr() as u64, o.0.len() as u64, 0, 0); }};
}

/// `entry!(main)` with `fn main(args: &str) -> i32`.
#[macro_export]
macro_rules! entry {
    ($f:path) => {
        #[no_mangle]
        pub extern "C" fn _start(p: *const u8, n: usize) -> ! {
            let args = unsafe { core::str::from_utf8(core::slice::from_raw_parts(p, n)).unwrap_or("") };
            $crate::exit($f(args))
        }
    };
}

#[panic_handler]
fn panic(i: &core::panic::PanicInfo) -> ! { eprintln!("program panicked: {}", i); exit(101) }

// Heap: size classes (powers of two) with free lists; memory comes from the kernel in 64 KiB steps.
struct Heap { free: [usize; 32], at: usize, end: usize }
struct Alloc(UnsafeCell<Heap>);
unsafe impl Sync for Alloc {} // programs are single-threaded
#[global_allocator]
static A: Alloc = Alloc(UnsafeCell::new(Heap { free: [0; 32], at: 0, end: 0 }));

fn class(l: &Layout) -> usize { l.size().max(l.align()).max(16).next_power_of_two().trailing_zeros() as usize }

unsafe impl GlobalAlloc for Alloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let h = &mut *self.0.get();
        let k = class(&l);
        if k >= 32 { return core::ptr::null_mut(); }
        if h.free[k] != 0 {
            let p = h.free[k];
            h.free[k] = *(p as *const usize);
            return p as *mut u8;
        }
        let size = 1usize << k;
        let mut p = (h.at + size.min(4096) - 1) & !(size.min(4096) - 1);
        if p + size > h.end {
            let r = syscall(9, (size + 65536) as u64, 0, 0, 0);
            if r < 0 { return core::ptr::null_mut(); }
            if r as usize != h.end { h.at = r as usize; p = h.at; } else { p = (h.at + size.min(4096) - 1) & !(size.min(4096) - 1); }
            h.end = r as usize + (size + 65536 + 4095) / 4096 * 4096;
        }
        h.at = p + size;
        p as *mut u8
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let h = &mut *self.0.get();
        let k = class(&l);
        *(p as *mut usize) = h.free[k];
        h.free[k] = p as usize;
    }
}

// ---- files and programs ----
fn path_call(n: u64, p: &str, a: *const u8, b: usize) -> i64 { syscall(n, p.as_ptr() as u64, p.len() as u64, a as u64, b as u64) }
/// Start a program from the disk.
pub fn spawn(path: &str, args: &str) -> Result<usize, i64> { ok(path_call(20, path, args.as_ptr(), args.len())) }
pub fn read_file(path: &str) -> Result<Vec<u8>, i64> {
    let mut v = alloc::vec![0u8; 16384];
    loop {
        let n = ok(path_call(21, path, v.as_mut_ptr(), v.len()))?;
        if n <= v.len() { v.truncate(n); return Ok(v); }
        v.resize(n, 0);
    }
}
/// Replace the whole file. After this returns Ok, the data is on the card; if it doesn't, the old file is intact.
pub fn write_file(path: &str, d: &[u8]) -> Result<(), i64> { ok(path_call(22, path, d.as_ptr(), d.len())).map(|_| ()) }
pub fn remove(path: &str) -> Result<(), i64> { ok(path_call(23, path, core::ptr::null(), 0)).map(|_| ()) }
/// (size, name) of every file, sorted by name.
pub fn list() -> Vec<(usize, String)> {
    let mut v = alloc::vec![0u8; 32768];
    let n = syscall(24, v.as_mut_ptr() as u64, v.len() as u64, 0, 0).max(0) as usize;
    v.truncate(n);
    String::from_utf8_lossy(&v).lines().filter_map(|l| { let (s, n) = l.split_once(' ')?; Some((s.parse().ok()?, String::from(n))) }).collect()
}
pub fn disk_info() -> String { text_call(25) }
pub fn reboot() { syscall(26, 0, 0, 0, 0); }
fn ok(r: i64) -> Result<usize, i64> { if r < 0 { Err(r) } else { Ok(r as usize) } }
pub fn why(e: i64) -> &'static str {
    match e { -2 => "no such file", -5 => "the file is damaged", -7 => "too many arguments", -8 => "not a program", -12 => "out of memory", -19 => "no disk", -22 => "bad name", -27 => "too large", -28 => "disk is full", _ => "error" }
}

// ---- pipes and jobs (the shell uses these) ----
pub fn pipe() -> Result<usize, i64> { ok(syscall(30, 0, 0, 0, 0)) }
/// input/output: a pipe, or 0 for the caller's own. group: 0 = the caller's, 1 = a new one, else that group.
pub fn spawn_io(path: &str, args: &str, input: usize, output: usize, group: usize) -> Result<usize, i64> {
    let b = [path.as_ptr() as u64, path.len() as u64, args.as_ptr() as u64, args.len() as u64, input as u64, output as u64, group as u64];
    ok(syscall(31, b.as_ptr() as u64, 0, 0, 0))
}
pub fn pipe_read(id: usize, b: &mut [u8]) -> usize { syscall(32, id as u64, b.as_mut_ptr() as u64, b.len() as u64, 0).max(0) as usize }
pub fn pipe_fill(id: usize, d: &[u8]) -> bool { syscall(33, id as u64, d.as_ptr() as u64, d.len() as u64, 0) == 0 }
pub fn pipe_close_write(id: usize) { syscall(34, id as u64, 1, 0, 0); }
pub fn pipe_close(id: usize) { syscall(34, id as u64, 3, 0, 0); }
pub const STOPPED: i64 = -1000;
pub fn wait_or_stop(pid: usize) -> i64 { syscall(36, pid as u64, 0, 0, 0) }
/// None while it still runs.
pub fn try_wait(pid: usize) -> Option<i64> { match syscall(37, pid as u64, 0, 0, 0) { -11 => None, r => Some(r) } }
pub fn cont(group: usize) -> bool { syscall(38, group as u64, 0, 0, 0) > 0 }
pub fn kill_group(group: usize) -> bool { syscall(39, group as u64, 0, 0, 0) > 0 }
pub fn foreground_job(group: usize, stoppable: bool) { syscall(14, group as u64, stoppable as u64, 0, 0); }
/// Keys already typed, without waiting.
pub fn poll_keys(b: &mut [u8]) -> usize { syscall(41, b.as_mut_ptr() as u64, b.len() as u64, 0, 0).max(0) as usize }

// ---- for the small tools ----
/// The shell separates arguments with 0x1F when one of them contains spaces.
pub fn split_args(a: &str) -> Vec<&str> { if a.contains('\x1f') { a.split('\x1f').collect() } else { a.split_whitespace().collect() } }
/// Everything from the named files, or from standard input if there are none.
pub fn slurp(tool: &str, files: &[&str]) -> Option<Vec<u8>> {
    let mut v = Vec::new();
    if files.is_empty() {
        let mut b = [0u8; 256];
        loop {
            let n = read(&mut b);
            // typing at a terminal: Ctrl-D ends the input
            if let Some(d) = b[..n].iter().position(|&c| c == 4) { v.extend_from_slice(&b[..d]); break; }
            if n == 0 { break; }
            v.extend_from_slice(&b[..n]);
        }
    }
    for f in files { match read_file(f) { Ok(d) => v.extend(d), Err(e) => { eprintln!("{}: {}: {}", tool, f, why(e)); return None; } } }
    Some(v)
}
pub fn write_all(d: &[u8]) { for c in d.chunks(8192) { write(c); } }
pub fn lines(d: &[u8]) -> Vec<&[u8]> { let mut l: Vec<&[u8]> = d.split(|&b| b == b'\n').collect(); if l.last().is_some_and(|x| x.is_empty()) { l.pop(); } l }
