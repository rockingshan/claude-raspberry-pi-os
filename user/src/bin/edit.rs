#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

// edit: a full-screen text editor. Runs in user mode like any other program; the kernel only gives it keys,
// a terminal to print on, and "replace this file".
use alloc::{format, string::String, vec::Vec};

const COLS: usize = 156;
const ROWS: usize = 34;
const TEXT: usize = ROWS - 2; // title bar on top, status bar below
const GUTTER: usize = 5;
const WIDTH: usize = COLS - GUTTER;

struct Ed {
    name: String,
    lines: Vec<Vec<u8>>,
    row: usize,
    col: usize,
    top: usize,
    left: usize,
    dirty: bool,
    cut: Vec<Vec<u8>>,
    msg: String,
    find: Vec<u8>,
    shown: Vec<String>, // what each screen row looks like now: only changed rows are sent
    keys: Vec<u8>,
}

#[derive(PartialEq)]
enum Key { Ch(u8), Ctrl(u8), Enter, Back, Del, Up, Down, Left, Right, Home, End, PgUp, PgDn, None }

fn main(args: &str) -> i32 {
    let name = args.trim();
    if name.is_empty() { println!("edit <file>"); return 2; }
    let (data, msg) = match read_file(name) {
        Ok(d) => { let m = format!("{} bytes read", d.len()); (d, m) }
        Err(-2) => (Vec::new(), String::from("new file")),
        Err(e) => { println!("edit: {}: {}", name, why(e)); return 1; }
    };
    let mut lines: Vec<Vec<u8>> = data.split(|&b| b == b'\n').map(|l| l.to_vec()).collect();
    if lines.len() > 1 && lines.last().unwrap().is_empty() { lines.pop(); }
    let mut e = Ed { name: name.into(), lines, row: 0, col: 0, top: 0, left: 0, dirty: false, cut: Vec::new(), msg, find: Vec::new(),
                     shown: Vec::new(), keys: Vec::new() };
    raw_mode(true);
    print!("\x1b[2J");
    e.shown = alloc::vec![String::new(); ROWS];
    let r = e.run();
    print!("\x1b[0m\x1b[2J\x1b[H");
    raw_mode(false);
    r
}

impl Ed {
    fn byte(&mut self) -> u8 {
        while self.keys.is_empty() {
            let mut b = [0u8; 256];
            let n = read(&mut b);
            self.keys.extend_from_slice(&b[..n]);
        }
        self.keys.remove(0)
    }

    fn key(&mut self) -> Key {
        match self.byte() {
            b'\r' | b'\n' => Key::Enter,
            8 | 0x7F => Key::Back,
            b'\t' => Key::Ch(b'\t'),
            0x1B => {
                if self.byte() != b'[' { return Key::None; }
                match self.byte() {
                    b'A' => Key::Up, b'B' => Key::Down, b'C' => Key::Right, b'D' => Key::Left, b'H' => Key::Home, b'F' => Key::End,
                    d @ b'0'..=b'9' => {
                        while self.byte() != b'~' {}
                        match d { b'1' | b'7' => Key::Home, b'4' | b'8' => Key::End, b'3' => Key::Del, b'5' => Key::PgUp, b'6' => Key::PgDn, _ => Key::None }
                    }
                    _ => Key::None,
                }
            }
            c @ 1..=26 => Key::Ctrl(c + b'a' - 1),
            c @ 0x20..=0x7E => Key::Ch(c),
            _ => Key::None,
        }
    }

    fn run(&mut self) -> i32 {
        let mut quit = false;
        loop {
            if self.keys.is_empty() { self.draw(); } // typing ahead: draw once at the end
            let k = self.key();
            let again = quit;
            quit = false;
            self.msg.clear();
            let len = self.lines[self.row].len();
            match k {
                Key::Ctrl(b'q') | Key::Ctrl(b'x') => {
                    if !self.dirty || again { return 0; }
                    quit = true;
                    self.msg = "Not saved. Ctrl-S saves, Ctrl-Q again throws the changes away.".into();
                }
                Key::Ctrl(b's') | Key::Ctrl(b'o') => self.save(),
                Key::Ctrl(b'f') => self.search(),
                Key::Ctrl(b'k') => {
                    self.cut = alloc::vec![self.lines.remove(self.row)];
                    if self.lines.is_empty() { self.lines.push(Vec::new()); }
                    self.row = self.row.min(self.lines.len() - 1);
                    self.col = 0;
                    self.dirty = true;
                }
                Key::Ctrl(b'u') => for l in self.cut.clone() { self.lines.insert(self.row, l); self.row += 1; self.dirty = true; },
                Key::Up => self.row = self.row.saturating_sub(1),
                Key::Down => self.row = (self.row + 1).min(self.lines.len() - 1),
                Key::Left => if self.col > 0 { self.col -= 1 } else if self.row > 0 { self.row -= 1; self.col = usize::MAX },
                Key::Right => if self.col < len { self.col += 1 } else if self.row + 1 < self.lines.len() { self.row += 1; self.col = 0 },
                Key::Home => self.col = 0,
                Key::End => self.col = len,
                Key::PgUp => self.row = self.row.saturating_sub(TEXT),
                Key::PgDn => self.row = (self.row + TEXT).min(self.lines.len() - 1),
                Key::Ch(b'\t') => { for _ in 0..4 - self.col % 4 { self.lines[self.row].insert(self.col, b' '); self.col += 1; } self.dirty = true; }
                Key::Ch(c) => { self.lines[self.row].insert(self.col, c); self.col += 1; self.dirty = true; }
                Key::Enter => {
                    let rest = self.lines[self.row].split_off(self.col);
                    self.row += 1;
                    self.lines.insert(self.row, rest);
                    self.col = 0;
                    self.dirty = true;
                }
                Key::Back if self.col > 0 => { self.col -= 1; self.lines[self.row].remove(self.col); self.dirty = true; }
                Key::Back if self.row > 0 => {
                    let l = self.lines.remove(self.row);
                    self.row -= 1;
                    self.col = self.lines[self.row].len();
                    self.lines[self.row].extend(l);
                    self.dirty = true;
                }
                Key::Del if self.col < len => { self.lines[self.row].remove(self.col); self.dirty = true; }
                Key::Del if self.row + 1 < self.lines.len() => { let l = self.lines.remove(self.row + 1); self.lines[self.row].extend(l); self.dirty = true; }
                _ => {}
            }
            self.col = self.col.min(self.lines[self.row].len());
        }
    }

    fn save(&mut self) {
        let mut d = self.lines.join(&b'\n');
        if !d.is_empty() { d.push(b'\n'); }
        let t = uptime_ms();
        match write_file(&self.name, &d) {
            Ok(()) => { self.dirty = false; self.msg = format!("Saved: {} bytes are on the card ({} ms)", d.len(), uptime_ms() - t); }
            Err(e) => self.msg = format!("NOT SAVED: {}", why(e)),
        }
    }

    fn search(&mut self) {
        let mut q = Vec::new();
        loop {
            self.msg = format!("Find{}: {}", if self.find.is_empty() { String::new() } else { format!(" [{}]", String::from_utf8_lossy(&self.find)) }, String::from_utf8_lossy(&q));
            self.draw();
            match self.key() {
                Key::Enter => break,
                Key::Back => { q.pop(); }
                Key::Ch(c) => q.push(c),
                Key::Ctrl(_) => { self.msg.clear(); return; }
                _ => {}
            }
        }
        if !q.is_empty() { self.find = q; }
        self.msg.clear();
        if self.find.is_empty() { return; }
        let n = self.lines.len();
        for i in 0..=n {
            let r = (self.row + i) % n;
            let from = if i == 0 { self.col + 1 } else { 0 };
            if let Some(p) = self.lines[r].get(from..).and_then(|l| l.windows(self.find.len()).position(|w| w == &self.find[..])) {
                self.row = r;
                self.col = from + p;
                return;
            }
        }
        self.msg = "Not found".into();
    }

    fn draw(&mut self) {
        if self.row < self.top { self.top = self.row; }
        if self.row >= self.top + TEXT { self.top = self.row + 1 - TEXT; }
        if self.col < self.left { self.left = self.col; }
        if self.col >= self.left + WIDTH { self.left = self.col + 1 - WIDTH; }
        let mut rows = Vec::with_capacity(ROWS);
        rows.push(format!("\x1b[30;43m{:<w$}\x1b[0m", format!("  edit   {}{}", self.name, if self.dirty { "  (changed)" } else { "" }), w = COLS));
        for i in 0..TEXT {
            rows.push(match self.lines.get(self.top + i) {
                Some(l) => format!("\x1b[90m{:>4} \x1b[0m{}", self.top + i + 1,
                    l.iter().skip(self.left).take(WIDTH).map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { '?' }).collect::<String>()),
                None => String::from("\x1b[90m   ~\x1b[0m"),
            });
        }
        let help = "Ctrl-S save  Ctrl-Q quit  Ctrl-F find  Ctrl-K cut line  Ctrl-U paste";
        let left = if self.msg.is_empty() { help } else { &self.msg };
        rows.push(format!("\x1b[30;46m{:<w$.w$}{:>24}  \x1b[0m", format!("  {}", left), format!("line {}/{}, col {}", self.row + 1, self.lines.len(), self.col + 1), w = COLS - 26));
        let mut out = String::new();
        for (i, r) in rows.iter().enumerate() {
            if self.shown[i] != *r { out += &format!("\x1b[{};1H{}\x1b[K", i + 1, r); }
        }
        self.shown = rows;
        out += &format!("\x1b[{};{}H", self.row - self.top + 2, self.col - self.left + GUTTER + 1);
        write(out.as_bytes());
    }
}
