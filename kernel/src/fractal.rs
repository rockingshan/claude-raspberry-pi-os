//! Finale: the Mandelbrot set drawn live by all four cores. Rows are handed out one at a time, so the cores
//! share the work dynamically; each row is tinted in the colour of the core that computed it.
//! Fixed-point math (Q36 in i64): this target uses soft-float, so f64 would be emulated and slow.
use core::sync::atomic::{AtomicU64, Ordering::*};

const FRAC: u32 = 36;
const ONE: i64 = 1 << FRAC;
const BAND: usize = 12;

static NEXT_ROW: AtomicU64 = AtomicU64::new(0);
pub static ROWS_BY: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

pub struct View { pub cx: i64, pub cy: i64, pub span: i64, pub max_iter: u32 }

/// Default view: "seahorse valley", deep enough that every core has real work to do.
pub fn default_view() -> View {
    View { cx: fx(-0.743_643_887), cy: fx(0.131_825_904), span: fx(0.012), max_iter: 1500 }
}

const fn fx(v: f64) -> i64 { (v * (1u64 << FRAC) as f64) as i64 }

fn mul(a: i64, b: i64) -> i64 { ((a as i128 * b as i128) >> FRAC) as i64 }

fn iterations(cr: i64, ci: i64, max: u32) -> u32 {
    let (mut x, mut y) = (0i64, 0i64);
    for i in 0..max {
        let x2 = mul(x, x);
        let y2 = mul(y, y);
        if x2 + y2 > 4 * ONE { return i; }
        y = 2 * mul(x, y) + ci;
        x = x2 - y2 + cr;
    }
    max
}

fn shade(core: usize, it: u32, max: u32) -> u32 {
    if it >= max { return 0x000000; }
    let base = crate::LANE_COLORS[core];
    // brightness ramps with the escape time, with a few bands so the structure shows
    let t = ((it * 9) % 256) as u32;
    let k = 90 + (t * 165) / 255;
    let ch = |s: u32| (((base >> s) & 0xFF) * k / 255) << s;
    ch(16) | ch(8) | ch(0)
}

pub fn area() -> Option<(usize, usize, usize, usize)> {
    let fb = crate::fb::get()?;
    let top = crate::fb::TOP_PX;
    Some((0, top, fb.width, fb.height - top - crate::fb::LANES_H))
}

/// Draw rows until none are left (called on every participating core).
pub fn work(v: &View) {
    let Some(fb) = crate::fb::get() else { return };
    let Some((x0, y0, w, h)) = area() else { return };
    let step = v.span / w as i64;
    let left = v.cx - step * (w as i64 / 2);
    let top = v.cy + step * (h as i64 / 2);
    loop {
        // bands of BAND rows, so the colour of each core's work stays visible
        let first = NEXT_ROW.fetch_add(BAND as u64, AcqRel) as usize;
        if first >= h { break; }
        let core = crate::task::cpu_id();
        for row in first..(first + BAND).min(h) {
            let ci = top - step * row as i64;
            let line = fb.base + (y0 + row) * fb.pitch;
            for col in 0..w {
                let it = iterations(left + step * col as i64, ci, v.max_iter);
                let px = fb.px(shade(core, it, v.max_iter));
                unsafe { core::ptr::write_volatile((line + (x0 + col) * 4) as *mut u32, px) };
            }
            ROWS_BY[core].fetch_add(1, AcqRel);
        }
    }
}

pub fn reset() {
    NEXT_ROW.store(0, Release);
    for r in &ROWS_BY { r.store(0, Release); }
    if let Some((x, y, w, h)) = area() {
        crate::fb::get().unwrap().fill(x, y, w, h, 0x05070A);
    }
}
