//! HDMI framebuffer from the GPU (mailbox) + a text console with a 12x24 anti-aliased font.
use crate::mailbox::{self, Message};
use core::ptr::write_volatile;

static FONT: &[u8; 95 * 24 * 12] = include_bytes!("font.bin");
pub const CW: usize = 12;
pub const CH: usize = 24;
const TOP: usize = 72; // header bar height
pub const TOP_PX: usize = TOP;
pub const LEFT: usize = 16; // left margin
pub const LANES_H: usize = 4 * 40 + 24; // bottom area: one lane per core

pub struct Fb {
    pub base: usize,
    pub width: usize,
    pub height: usize,
    pub pitch: usize,
    pub bgr: bool,
    pub bg: u32,
}

pub static mut FB: Option<Fb> = None;

pub fn init(w: u32, h: u32) -> Result<(), &'static str> {
    let mut m = Message([0; 64]);
    let msg = [
        35 * 4, 0,
        0x48003, 8, 8, w, h,          // set physical size
        0x48004, 8, 8, w, h,          // set virtual size
        0x48009, 8, 8, 0, 0,          // set virtual offset
        0x48005, 4, 4, 32,            // set depth
        0x48006, 4, 4, 0,             // set pixel order: 0 = BGR, so a u32 is 0x00RRGGBB
        0x40001, 8, 8, 4096, 0,       // allocate buffer (align 4096) -> address, size
        0x40008, 4, 4, 0,             // get pitch
        0,
    ];
    m.0[..msg.len()].copy_from_slice(&msg);
    if !mailbox::call(&mut m, mailbox::CH_PROP) {
        return Err("mailbox call failed");
    }
    let addr = m.0[28] & 0x3FFF_FFFF; // GPU bus address -> ARM physical address
    if addr == 0 {
        return Err("no framebuffer returned");
    }
    let fb = Fb {
        base: addr as usize,
        width: m.0[5] as usize,
        height: m.0[6] as usize,
        pitch: m.0[33] as usize,
        bgr: m.0[24] == 0,
        bg: 0x101418,
    };
    unsafe { FB = Some(fb) };
    Ok(())
}

pub fn get() -> Option<&'static mut Fb> {
    unsafe { (*core::ptr::addr_of_mut!(FB)).as_mut() }
}

impl Fb {
    pub fn px(&self, c: u32) -> u32 { self.color(c) }

    #[inline]
    fn color(&self, c: u32) -> u32 {
        if self.bgr { c } else { ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF) }
    }

    pub fn fill(&self, x: usize, y: usize, w: usize, h: usize, c: u32) {
        let c = self.color(c);
        for yy in y..(y + h).min(self.height) {
            let row = self.base + yy * self.pitch;
            for xx in x..(x + w).min(self.width) {
                unsafe { write_volatile((row + xx * 4) as *mut u32, c) };
            }
        }
    }

    fn blend(a: u32, b: u32, t: u32) -> u32 {
        let ch = |s: u32| -> u32 {
            let x = (a >> s) & 0xFF;
            let y = (b >> s) & 0xFF;
            ((x * (255 - t) + y * t) / 255) << s
        };
        ch(16) | ch(8) | ch(0)
    }

    /// Draw one character at pixel position (x, y), scaled by `scale`.
    pub fn glyph(&self, x: usize, y: usize, c: u8, fg: u32, bg: u32, scale: usize) {
        let idx = if (32..127).contains(&c) { (c - 32) as usize } else { (b'?' - 32) as usize };
        let g = &FONT[idx * CW * CH..(idx + 1) * CW * CH];
        for gy in 0..CH {
            for gx in 0..CW {
                let px = Self::blend(bg, fg, g[gy * CW + gx] as u32);
                let px = self.color(px);
                for sy in 0..scale {
                    let yy = y + gy * scale + sy;
                    if yy >= self.height { continue; }
                    let row = self.base + yy * self.pitch;
                    for sx in 0..scale {
                        let xx = x + gx * scale + sx;
                        if xx < self.width {
                            unsafe { write_volatile((row + xx * 4) as *mut u32, px) };
                        }
                    }
                }
            }
        }
    }

    pub fn text(&self, x: usize, y: usize, s: &str, fg: u32, bg: u32, scale: usize) {
        for (i, b) in s.bytes().enumerate() {
            self.glyph(x + i * CW * scale, y, b, fg, bg, scale);
        }
    }

    pub fn header(&self, right: &str) {
        self.fill(0, 0, self.width, TOP - 8, 0x1B2430);
        self.fill(0, TOP - 8, self.width, 4, 0xF2B035);
        // a small "chip" mark: a square with pins
        self.fill(24, 14, 36, 36, 0xF2B035);
        self.fill(30, 20, 24, 24, 0x1B2430);
        for i in 0..4 {
            self.fill(18, 18 + i * 9, 6, 3, 0xF2B035);
            self.fill(60, 18 + i * 9, 6, 3, 0xF2B035);
        }
        self.text(80, 8, "pikernel", 0xFFFFFF, 0x1B2430, 2);
        self.text(80 + 9 * 24, 20, "Rust, bare metal, Raspberry Pi 4", 0x9FB0C0, 0x1B2430, 1);
        self.fill(self.width - 560, 4, 560, 30, 0x1B2430);
        let x = self.width.saturating_sub(right.len() * CW + 24);
        self.text(x, 12, right, 0xF2B035, 0x1B2430, 1);
    }
}
