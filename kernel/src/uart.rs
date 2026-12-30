//! PL011 UART0 at GPIO14/15 (needs `dtoverlay=disable-bt` in config.txt on the Pi 4).
//! Output goes through a ring buffer that the UART interrupt drains, so printing never holds interrupts off for
//! the ~87 us a byte takes on the wire. Input arrives by interrupt and is handed to `tty`.
use crate::sync::Mutex;
use core::fmt;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicBool, Ordering};

pub const PERIPHERAL_BASE: usize = 0xFE00_0000; // BCM2711 "low peripheral" mode
const GPIO: usize = PERIPHERAL_BASE + 0x20_0000;
const UART0: usize = PERIPHERAL_BASE + 0x20_1000;
pub const IRQ: u32 = 32 + 121; // GIC SPI 121

const DR: usize = 0x00;
const FR: usize = 0x18;
const IBRD: usize = 0x24;
const FBRD: usize = 0x28;
const LCRH: usize = 0x2C;
const CR: usize = 0x30;
const IFLS: usize = 0x34;
const IMSC: usize = 0x38;
const ICR: usize = 0x44;
const FR_TXFF: u32 = 1 << 5;
const FR_RXFE: u32 = 1 << 4;
const FR_BUSY: u32 = 1 << 3;
const INT_RX: u32 = 1 << 4;
const INT_TX: u32 = 1 << 5;
const INT_RT: u32 = 1 << 6; // receive timeout: a few bytes are waiting below the FIFO trigger level

fn rd(addr: usize) -> u32 { unsafe { read_volatile(addr as *const u32) } }
fn wr(addr: usize, v: u32) { unsafe { write_volatile(addr as *mut u32, v) } }

const RING: usize = 64 * 1024;
struct Tx { buf: [u8; RING], head: usize, len: usize }
static TX: Mutex<Tx> = Mutex::new(Tx { buf: [0; RING], head: 0, len: 0 });
static BUFFERED: AtomicBool = AtomicBool::new(false);

impl Tx {
    /// Move bytes from the ring into the FIFO until one is full or the other empty.
    fn kick(&mut self) {
        while self.len > 0 && rd(UART0 + FR) & FR_TXFF == 0 {
            wr(UART0 + DR, self.buf[self.head] as u32);
            self.head = (self.head + 1) % RING;
            self.len -= 1;
        }
        wr(UART0 + IMSC, INT_RX | INT_RT | if self.len > 0 { INT_TX } else { 0 });
    }
    fn push(&mut self, c: u8) {
        while self.len == RING { self.kick(); }
        self.buf[(self.head + self.len) % RING] = c;
        self.len += 1;
    }
}

pub fn init() {
    wr(UART0 + CR, 0);
    while rd(UART0 + FR) & FR_BUSY != 0 {}
    // GPIO14/15 -> ALT0 (TXD0/RXD0), no pulls
    let mut sel = rd(GPIO + 0x04);
    sel &= !((7 << 12) | (7 << 15));
    sel |= (4 << 12) | (4 << 15);
    wr(GPIO + 0x04, sel);
    let mut pull = rd(GPIO + 0xE4);
    pull &= !(0xF << 28);
    wr(GPIO + 0xE4, pull);
    wr(UART0 + ICR, 0x7FF);
    // UART clock 48 MHz: 48e6 / (16 * 115200) = 26.0417 -> IBRD 26, FBRD round(0.0417*64) = 3
    wr(UART0 + IBRD, 26);
    wr(UART0 + FBRD, 3);
    wr(UART0 + LCRH, (3 << 5) | (1 << 4)); // 8N1, FIFOs on
    wr(UART0 + IFLS, 0);                   // interrupt when RX is 1/8 full, TX 1/8 left
    wr(UART0 + CR, (1 << 9) | (1 << 8) | 1); // RXE, TXE, UARTEN
}

/// From here on output is buffered and input comes in by interrupt.
pub fn enable_irq() {
    BUFFERED.store(true, Ordering::Release);
    wr(UART0 + IMSC, INT_RX | INT_RT);
}

/// UART interrupt (core 0).
pub fn on_irq() {
    let mut got = false;
    while let Some(c) = getc() { crate::tty::input(c); got = true; }
    wr(UART0 + ICR, INT_RX | INT_RT | INT_TX);
    TX.lock().kick();
    if got { crate::tty::wake(); }
}

fn putc_polled(c: u8) {
    while rd(UART0 + FR) & FR_TXFF != 0 {}
    wr(UART0 + DR, c as u32);
}

fn getc() -> Option<u8> {
    if rd(UART0 + FR) & FR_RXFE != 0 { None } else { Some(rd(UART0 + DR) as u8) }
}

/// Bytes still queued for the wire (user programs wait here instead of spinning in the kernel).
pub fn backlog() -> usize { TX.lock().len }

/// Raw bytes to the serial line only ("\n" becomes "\r\n").
pub fn serial(s: &[u8]) {
    if BUFFERED.load(Ordering::Acquire) {
        let mut t = TX.lock();
        for &b in s {
            if b == b'\n' { t.push(b'\r'); }
            t.push(b);
        }
        t.kick();
    } else {
        for &b in s {
            if b == b'\n' { putc_polled(b'\r'); }
            putc_polled(b);
        }
    }
}

/// Crash path: stop buffering, flush what is queued, print by polling from now on.
pub fn emergency() {
    unsafe { TX.force_unlock(); PRINT_LOCK.force_unlock(); }
    if BUFFERED.swap(false, Ordering::AcqRel) {
        let mut t = TX.lock();
        while t.len > 0 { t.kick(); }
        wr(UART0 + IMSC, 0);
    }
}

static PRINT_LOCK: Mutex<()> = Mutex::new(());

struct Out;
impl fmt::Write for Out {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        serial(s.as_bytes());
        crate::term::write(s.as_bytes());
        Ok(())
    }
}

/// Console output (serial + HDMI) as one uninterrupted piece.
pub fn write_bytes(s: &[u8]) {
    let _g = PRINT_LOCK.lock();
    serial(s);
    crate::term::write(s);
}

/// The locks are atomics, which never succeed on the real chip while the MMU is off (Ep 27, rung 4).
pub fn _print(args: fmt::Arguments) {
    use core::fmt::Write;
    if crate::mmu::enabled() {
        let _g = PRINT_LOCK.lock();
        let _ = Out.write_fmt(args);
    } else {
        struct Early;
        impl fmt::Write for Early { fn write_str(&mut self, s: &str) -> fmt::Result { serial(s.as_bytes()); Ok(()) } }
        let _ = Early.write_fmt(args);
    }
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => {{ $crate::uart::_print(format_args!($($arg)*)); }};
}
#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($arg:tt)*) => {{ $crate::uart::_print(format_args!("{}\n", format_args!($($arg)*))); }};
}
/// Kernel log line with a timestamp, like dmesg.
#[macro_export]
macro_rules! klog {
    ($($arg:tt)*) => {{
        let us = $crate::micros();
        $crate::uart::_print(format_args!("\x1b[32m[{:>4}.{:03}]\x1b[0m {}\n", us / 1_000_000, us / 1000 % 1000, format_args!($($arg)*)));
    }};
}
