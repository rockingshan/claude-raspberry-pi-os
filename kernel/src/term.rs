//! The HDMI console: a grid of character cells with ANSI escape sequences. Printing only changes cells in cached
//! memory; the `display` task copies changed cells to the (slow, uncached) framebuffer.
use crate::sync::Mutex;

pub const COLS: usize = 157;
pub const ROWS: usize = 34;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Cell { pub ch: u8, pub fg: u8, pub bg: u8 }
const BLANK: Cell = Cell { ch: b' ', fg: 7, bg: 0 };

pub struct Term {
    pub cells: [[Cell; COLS]; ROWS],
    pub col: usize,
    pub row: usize,
    pub cursor: bool,
    fg: u8,
    bg: u8,
    inverse: bool,
    esc: u8, // 0 text, 1 after ESC, 2 inside CSI
    args: [u16; 8],
    nargs: usize,
    private: bool,
}

pub static TERM: Mutex<Term> = Mutex::new(Term {
    cells: [[BLANK; COLS]; ROWS], col: 0, row: 0, cursor: true, fg: 7, bg: 0, inverse: false,
    esc: 0, args: [0; 8], nargs: 0, private: false,
});

pub fn write(s: &[u8]) {
    let mut t = TERM.lock();
    for &b in s { t.put(b); }
}

impl Term {
    fn blank(&self) -> Cell { Cell { ch: b' ', fg: 7, bg: self.bg } }

    fn newline(&mut self) {
        self.row += 1;
        if self.row >= ROWS {
            self.cells.copy_within(1.., 0);
            self.cells[ROWS - 1] = [self.blank(); COLS];
            self.row = ROWS - 1;
        }
    }

    fn put(&mut self, c: u8) {
        match self.esc {
            1 => {
                self.esc = if c == b'[' { 2 } else { 0 };
                self.args = [0; 8];
                self.nargs = 0;
                self.private = false;
                return;
            }
            2 => {
                match c {
                    b'0'..=b'9' => { let a = &mut self.args[self.nargs]; *a = a.wrapping_mul(10).wrapping_add((c - b'0') as u16); }
                    b';' => self.nargs = (self.nargs + 1).min(7),
                    b'?' => self.private = true,
                    0x40..=0x7E => { self.esc = 0; self.csi(c); }
                    _ => self.esc = 0,
                }
                return;
            }
            _ => {}
        }
        match c {
            0x1B => self.esc = 1,
            b'\n' => { self.col = 0; self.newline(); }
            b'\r' => self.col = 0,
            0x08 => self.col = self.col.saturating_sub(1),
            b'\t' => for _ in 0..(8 - self.col % 8) { self.put(b' '); },
            0..=0x1F | 0x7F => {}
            _ => {
                if self.col >= COLS { self.col = 0; self.newline(); }
                let (fg, bg) = if self.inverse { (self.bg, self.fg) } else { (self.fg, self.bg) };
                self.cells[self.row][self.col] = Cell { ch: c, fg, bg };
                self.col += 1;
            }
        }
    }

    fn csi(&mut self, c: u8) {
        let a = |i: usize| self.args[i] as usize;
        let n = a(0).max(1);
        match c {
            b'H' | b'f' => { self.row = (n - 1).min(ROWS - 1); self.col = (a(1).max(1) - 1).min(COLS - 1); }
            b'A' => self.row = self.row.saturating_sub(n),
            b'B' => self.row = (self.row + n).min(ROWS - 1),
            b'C' => self.col = (self.col + n).min(COLS - 1),
            b'D' => self.col = self.col.saturating_sub(n),
            b'K' => {
                let (b, row, col) = (self.blank(), self.row, self.col.min(COLS));
                match a(0) { 0 => self.cells[row][col..].fill(b), 1 => self.cells[row][..col].fill(b), _ => self.cells[row].fill(b) }
            }
            b'J' => {
                let b = self.blank();
                if a(0) == 2 { self.cells = [[b; COLS]; ROWS]; } else {
                    let (row, col) = (self.row, self.col.min(COLS));
                    self.cells[row][col..].fill(b);
                    for r in &mut self.cells[row + 1..] { r.fill(b); }
                }
            }
            b'm' => for i in 0..=self.nargs {
                match self.args[i] {
                    0 => { self.fg = 7; self.bg = 0; self.inverse = false; }
                    1 => if self.fg < 8 { self.fg += 8; },
                    7 => self.inverse = true,
                    27 => self.inverse = false,
                    v @ 30..=37 => self.fg = v as u8 - 30,
                    39 => self.fg = 7,
                    v @ 40..=47 => self.bg = v as u8 - 40,
                    49 => self.bg = 0,
                    v @ 90..=97 => self.fg = v as u8 - 90 + 8,
                    _ => {}
                }
            },
            b'h' if self.private && self.args[0] == 25 => self.cursor = true,
            b'l' if self.private && self.args[0] == 25 => self.cursor = false,
            _ => {}
        }
    }
}
