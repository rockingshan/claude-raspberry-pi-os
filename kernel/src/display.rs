//! The display task: copies changed console cells to HDMI, and draws the header and one status lane per core.
use crate::fb::{self, CH, CW};
use crate::sync::Mutex;
use crate::term::{Cell, COLS, ROWS, TERM};
use crate::{smp, task};
use core::sync::atomic::{AtomicBool, Ordering::*};

const PALETTE: [u32; 16] = [
    0x101418, 0xFF6B6B, 0x7FD07F, 0xF2B035, 0x5FB7FF, 0xE07AD0, 0x5FD7D7, 0xE6E6E6,
    0x5A6672, 0xFF9C9C, 0xB6F2B6, 0xFFD479, 0x9CD2FF, 0xF2A8E6, 0xA8F0F0, 0xFFFFFF,
];
const NEVER: Cell = Cell { ch: 0, fg: 0, bg: 0 };
static SHOWN: Mutex<[[Cell; COLS]; ROWS]> = Mutex::new([[NEVER; COLS]; ROWS]);
/// Set while a full-screen graphics demo owns the console area.
pub static PAUSED: AtomicBool = AtomicBool::new(false);

/// Repaint everything on the next pass.
pub fn invalidate() { *SHOWN.lock() = [[NEVER; COLS]; ROWS]; }

fn flush() {
    let Some(fb) = fb::get() else { return };
    let (crow, ccol, con) = { let t = TERM.lock(); (t.row, t.col.min(COLS - 1), t.cursor) };
    for r in 0..ROWS {
        let mut line = TERM.lock().cells[r]; // copy one row, then draw it with interrupts on
        if con && r == crow { let c = &mut line[ccol]; core::mem::swap(&mut c.fg, &mut c.bg); }
        let mut old = SHOWN.lock()[r];
        if old == line { continue; }
        for c in 0..COLS {
            if old[c] != line[c] {
                let k = line[c];
                fb.glyph(fb::LEFT + c * CW, fb::TOP_PX + r * CH, k.ch, PALETTE[k.fg as usize & 15], PALETTE[k.bg as usize & 15], 1);
                old[c] = k;
            }
        }
        SHOWN.lock()[r] = old;
    }
}

pub fn run() {
    let mut n = 0u64;
    loop {
        if !PAUSED.load(Acquire) { flush(); }
        if n % 5 == 0 { status(); }
        n += 1;
        task::sleep_ms(20);
    }
}

fn status() {
    let Some(fb) = fb::get() else { return };
    let us = crate::micros();
    let (running, total) = task::counts();
    let mut buf = [b' '; 64];
    let s = crate::fmt_into(&mut buf, format_args!("tasks {:>3} ({:>2} running)   uptime {:>5}.{} s", total, running, us / 1_000_000, us / 100_000 % 10));
    fb.text(fb.width - 24 - s.len() * CW, 40, s, 0x7FD07F, 0x1B2430, 1);
    for core in 0..4 {
        let y = fb.height - fb::LANES_H + 12 + core * 40;
        let c = crate::LANE_COLORS[core];
        let bg = 0x0C1014;
        let (name, pid, user) = task::on_cpu(core);
        let load = smp::LOAD[core].load(Relaxed) as usize / 10;
        let mut buf = [b' '; 96];
        let s = crate::fmt_into(&mut buf, format_args!("core {}  {:<16.16} pid {:<5} {}  {:>3}%  switches {:<9}", core, name, pid,
            if user { "USER  " } else { "kernel" }, load, smp::SWITCHES[core].load(Relaxed)));
        fb.fill(16, y, 10, 28, c);
        fb.text(36, y + 2, s, if user { c } else { 0xE6E6E6 }, bg, 1);
        let bx = 36 + 72 * CW;
        let w = fb.width - bx - 24;
        let full = w * load.min(100) / 100;
        fb.fill(bx, y + 6, full, 16, c);
        fb.fill(bx + full, y + 6, w - full, 16, 0x1B2430);
    }
}

/// Crash path: draw the console now, from whatever context we are in.
pub fn emergency_flush() {
    unsafe { TERM.force_unlock(); SHOWN.force_unlock(); }
    flush();
}
