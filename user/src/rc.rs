//! rc: a compiler for a small subset of Rust, small enough to run on the OS itself.
//! Source text in, AArch64 ELF program out. One pass, no libraries, no assembler, no linker.
//!
//! Supported: fn, const, let/mut, i64, usize, bool, &str, arrays [T; N], slices &[T] / &mut [T], if, match on integers, while,
//! loop, for over ranges (.rev(), .step_by()), labels, print!/println! with {} {name} {:>8} {:<8} {:^8} {:08}, assert!, panic!.
//! Like a rustc debug build it stops the program on overflow, division by zero and out-of-bounds indexing.
//! There is no borrow checker, and no structs, floats or generics.
use alloc::{format, string::{String, ToString}, vec::Vec};

pub struct Err { pub line: u32, pub msg: String }
type R<T> = Result<T, Err>;

pub const LOAD: u64 = 0x1_0000_0000;
const BSS: u64 = LOAD + 0x80_0000; // output buffer: a count, then the bytes
const OUT: u32 = 2048;
const HDR: usize = 176; // ELF header + two program headers

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ty { I64, Usize, Bool, U32, Str, Unit, Never, Lit, Arr(El, usize), Slice(El, bool) }
#[derive(Clone, Copy, PartialEq, Debug)]
enum El { I64, Usize, Bool }
impl El { fn ty(self) -> Ty { match self { El::I64 => Ty::I64, El::Usize => Ty::Usize, El::Bool => Ty::Bool } } }
impl Ty {
    fn el(self) -> Option<El> { Some(match self { Ty::I64 | Ty::Lit => El::I64, Ty::Usize => El::Usize, Ty::Bool => El::Bool, _ => return None }) }
    fn int(self) -> bool { matches!(self, Ty::I64 | Ty::Usize | Ty::Lit) }
    fn words(self) -> usize { match self { Ty::Unit | Ty::Never => 0, Ty::Str | Ty::Slice(..) => 2, _ => 1 } }
    fn name(self) -> String {
        match self {
            Ty::I64 => "i64".into(), Ty::Usize => "usize".into(), Ty::Bool => "bool".into(), Ty::U32 => "u32".into(), Ty::Str => "&str".into(),
            Ty::Unit => "()".into(), Ty::Never => "!".into(), Ty::Lit => "integer".into(), Ty::Arr(e, n) => format!("[{}; {}]", e.ty().name(), n),
            Ty::Slice(e, m) => format!("&{}[{}]", if m { "mut " } else { "" }, e.ty().name()),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
enum T { Int(u64, Option<Ty>), Id(String), Str(Vec<u8>), P(&'static str), Life(String), Eof }

const PUNCT: [&str; 46] = ["..=", "<<=", ">>=", "..", "->", "=>", "::", "==", "!=", "<=", ">=", "&&", "||", "<<", ">>", "+=", "-=", "*=", "/=", "%=",
    "&=", "|=", "^=", "+", "-", "*", "/", "%", "&", "|", "^", "!", "=", "<", ">", "(", ")", "{", "}", "[", "]", ",", ";", ":", ".", "#"];

fn lex(src: &str, line0: u32, out: &mut Vec<(T, u32)>) -> R<()> {
    let s = src.as_bytes();
    let (mut i, mut line) = (0, line0);
    let id = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    while i < s.len() {
        let c = s[i];
        let here = line;
        let e = move |m: &str| Err(Err { line: here, msg: m.into() });
        if c == b'\n' { if line0 > 0 { line += 1; } i += 1; }
        else if c.is_ascii_whitespace() { i += 1; }
        else if s[i..].starts_with(b"//") { while i < s.len() && s[i] != b'\n' { i += 1; } }
        else if s[i..].starts_with(b"/*") { while i < s.len() && !s[i..].starts_with(b"*/") { if s[i] == b'\n' { line += 1; } i += 1; } i += 2; }
        else if c == b'#' { // attributes are ignored
            while i < s.len() && s[i] != b']' { i += 1; }
            i += 1;
        }
        else if c.is_ascii_digit() {
            let radix = match s.get(i + 1) { Some(b'x') if c == b'0' => 16, Some(b'b') if c == b'0' => 2, _ => 10 };
            if radix != 10 { i += 2; }
            let mut v = 0u64;
            while i < s.len() && (s[i] == b'_' || (s[i] as char).is_digit(radix)) {
                if s[i] != b'_' {
                    let Some(n) = v.checked_mul(radix as u64).and_then(|v| v.checked_add((s[i] as char).to_digit(radix).unwrap() as u64)) else { return e("integer literal is too large") };
                    v = n;
                }
                i += 1;
            }
            let b = i;
            while i < s.len() && id(s[i]) { i += 1; }
            let suffix = match &s[b..i] { b"" => None, b"i64" => Some(Ty::I64), b"usize" => Some(Ty::Usize), _ => return e("only i64 and usize numbers are supported") };
            if s.get(i) == Some(&b'.') && s.get(i + 1).is_some_and(|c| c.is_ascii_digit()) { return e("floating point is not supported"); }
            out.push((T::Int(v, suffix), line));
        }
        else if id(c) { let b = i; while i < s.len() && id(s[i]) { i += 1; } out.push((T::Id(src[b..i].into()), line)); }
        else if c == b'\'' {
            let b = i + 1;
            i += 1;
            while i < s.len() && id(s[i]) { i += 1; }
            if s.get(i) == Some(&b'\'') || i == b { return e("character literals are not supported"); }
            out.push((T::Life(src[b..i].into()), line));
        }
        else if c == b'"' {
            let at = line;
            let mut v = Vec::new();
            i += 1;
            loop {
                match s.get(i) {
                    None => return Err(Err { line: at, msg: "unterminated string".into() }),
                    Some(b'"') => break,
                    Some(b'\\') => {
                        i += 1;
                        v.push(match s.get(i) { Some(b'n') => b'\n', Some(b't') => b'\t', Some(b'r') => b'\r', Some(b'0') => 0, Some(b'\\') => b'\\', Some(b'"') => b'"', _ => return e("unsupported escape in string") });
                    }
                    Some(&c) => { if c == b'\n' { line += 1; } v.push(c); }
                }
                i += 1;
            }
            i += 1;
            out.push((T::Str(v), at));
        }
        else if let Some(p) = PUNCT.iter().find(|p| s[i..].starts_with(p.as_bytes())) { out.push((T::P(p), line)); i += p.len(); }
        else { return Err(Err { line, msg: format!("unexpected character `{}`", src[i..].chars().next().unwrap()) }); }
    }
    Ok(())
}

/// Printing and panics, compiled together with every program.
const PRELUDE: &str = r#"
fn __ps(s: &str, w: usize, f: usize) {
    let n = s.len(); let mut pad = 0usize; if w > n { pad = w - n; }
    let mut left = 0usize; if f == 2 { left = pad; } if f == 4 { left = pad / 2; }
    for i in 0usize..left { __putc(32); }
    for i in 0usize..n { __putc(__byte(s, i)); }
    for i in left..pad { __putc(32); }
}
fn __pu(n: usize, neg: bool, w: usize, f: usize) {
    let mut p = 1usize; let mut d = neg as usize + 1;
    while n / p >= 10 { p *= 10; d += 1; }
    let mut pad = 0usize; if w > d { pad = w - d; }
    let mut left = pad; if f == 1 || f == 3 { left = 0; } if f == 4 { left = pad / 2; }
    for i in 0usize..left { __putc(32); }
    if neg { __putc(45); }
    if f == 3 { for i in 0usize..pad { __putc(48); } }
    while p > 0 { __putc(48 + n / p % 10); p /= 10; }
    if f != 3 { for i in left..pad { __putc(32); } }
}
fn __pi(n: i64, w: usize, f: usize) { if n < 0 { __pu(0usize.wrapping_sub(n as usize), true, w, f); } else { __pu(n as usize, false, w, f); } }
fn __pow(b: i64, e: usize, line: usize) -> i64 {
    if b == 0 && e > 0 { return 0; } if b == -1 { return if e % 2 == 0 { 1 } else { -1 }; } if b == 1 { return 1; }
    let mut r = 1i64;
    for i in 0usize..e { let n = r.wrapping_mul(b); if n / b != r { __panic(0, 0, line, 15); } r = n; }
    r
}
fn __upow(b: usize, e: usize, line: usize) -> usize {
    if b == 0 && e > 0 { return 0; } if b == 1 { return 1; }
    let mut r = 1usize;
    for i in 0usize..e { let n = r.wrapping_mul(b); if n / b != r { __panic(0, 0, line, 15); } r = n; }
    r
}
fn __where(line: usize) { print!("\nprogram panicked at line {}: ", line); }
fn __panic(a: usize, b: usize, line: usize, m: usize) {
    __where(line);
    match m {
        0 => { print!("index out of bounds: the len is {} but the index is {}", b, a); }
        1 => { print!("attempt to add with overflow"); }
        2 => { print!("attempt to subtract with overflow"); }
        3 => { print!("attempt to multiply with overflow"); }
        4 => { print!("attempt to divide by zero"); }
        5 => { print!("attempt to divide with overflow"); }
        6 => { print!("attempt to calculate the remainder with a divisor of zero"); }
        7 => { print!("attempt to calculate the remainder with overflow"); }
        8 => { print!("attempt to negate with overflow"); }
        9 => { print!("attempt to shift left with overflow"); }
        10 => { print!("attempt to shift right with overflow"); }
        11 => { print!("slice range starts at {} but ends at {}", a, b); }
        12 => { print!("range end index {} out of range for slice of length {}", a, b); }
        13 => { print!("step_by(0)"); }
        15 => { print!("attempt to exponentiate with overflow"); }
        _ => { print!("assertion failed"); }
    }
    println!(); std::process::exit(101);
}
"#;

#[derive(Clone)]
struct Var { name: String, ty: Ty, mutable: bool, off: usize }
#[derive(Clone)]
struct Func { params: Vec<(String, Ty, bool)>, ret: Ty, body: usize, label: usize }
enum Const { Val(Ty, u64), Arr(El, usize, usize) } // array: length, offset in data
struct Loop { name: Option<String>, brk: usize, cont: usize, depth: usize, ty: Ty, value: bool }
enum Fix { Imm26, Imm19, Adr }

struct C {
    t: Vec<(T, u32)>,
    p: usize,
    code: Vec<u32>,
    data: Vec<u8>,
    labels: Vec<usize>,
    fix: Vec<(usize, usize, Fix)>, // instruction, label (or data offset), kind
    stubs: Vec<(usize, u32, u32)>, // label, line, message
    funcs: Vec<(String, Func)>,
    consts: Vec<(String, Const)>,
    vars: Vec<Var>,
    loops: Vec<Loop>,
    slot: usize,
    max: usize,
    depth: usize,
    barrier: usize,
    ret: Ty,
    epilogue: usize,
    nest: usize,
    putc: usize,
    flush: usize,
}

pub struct Output { pub elf: Vec<u8>, pub instructions: usize, pub functions: usize }

const EQ: u32 = 0; const NE: u32 = 1; const HS: u32 = 2; const LO: u32 = 3; const VS: u32 = 6; const HI: u32 = 8; const LS: u32 = 9;
const GE: u32 = 10; const LT: u32 = 11; const GT: u32 = 12; const LE: u32 = 13;
const PUSH: u32 = 0xF81F_0FE0;
const UNBOUND: usize = usize::MAX;

pub fn compile(src: &str) -> R<Output> {
    let mut t = Vec::new();
    lex(PRELUDE, 0, &mut t)?;
    lex(src, 1, &mut t)?;
    let last = t.last().map(|x| x.1).unwrap_or(1).max(1);
    t.push((T::Eof, last));
    let mut c = C { t, p: 0, code: Vec::new(), data: Vec::new(), labels: Vec::new(), fix: Vec::new(), stubs: Vec::new(), funcs: Vec::new(), consts: Vec::new(),
        vars: Vec::new(), loops: Vec::new(), slot: 0, max: 0, depth: 0, barrier: 0, ret: Ty::Unit, epilogue: 0, nest: 0, putc: 0, flush: 0 };
    c.program()
}

impl C {
    // ---- tokens ----
    fn line(&self) -> u32 { self.t[self.p].1 }
    fn err<X>(&self, m: impl Into<String>) -> R<X> { Err(Err { line: self.line(), msg: m.into() }) }
    fn is(&self, p: &str) -> bool { matches!(&self.t[self.p].0, T::P(q) if *q == p) }
    fn is_at(&self, i: usize, p: &str) -> bool { matches!(self.t.get(i), Some((T::P(q), _)) if *q == p) }
    fn kw(&self, w: &str) -> bool { matches!(&self.t[self.p].0, T::Id(q) if q == w) }
    fn eat(&mut self, p: &str) -> bool { let y = self.is(p); if y { self.p += 1; } y }
    fn eat_kw(&mut self, w: &str) -> bool { let y = self.kw(w); if y { self.p += 1; } y }
    fn show(&self) -> String {
        match &self.t[self.p].0 { T::Int(v, _) => format!("`{}`", v), T::Id(s) => format!("`{}`", s), T::Str(_) => "a string".into(), T::P(p) => format!("`{}`", p), T::Life(l) => format!("`'{}`", l), T::Eof => "the end of the file".into() }
    }
    fn need(&mut self, p: &str) -> R<()> {
        if self.eat(p) { return Ok(()); }
        // a missing `;` belongs to the line before
        let line = if self.p > 0 && (p == ";" || p == ")") { self.t[self.p - 1].1 } else { self.line() };
        Err(Err { line, msg: format!("expected `{}`, found {}", p, self.show()) })
    }
    fn ident(&mut self) -> R<String> {
        match &self.t[self.p].0 { T::Id(s) => { let s = s.clone(); self.p += 1; Ok(s) } _ => self.err(format!("expected a name, found {}", self.show())) }
    }
    /// Index of the token after the bracket that closes the one at `i`.
    fn close(&self, mut i: usize) -> usize {
        let mut d = 0;
        loop {
            match &self.t[i].0 { T::P("(" | "[" | "{") => d += 1, T::P(")" | "]" | "}") => { d -= 1; if d == 0 { return i + 1; } } T::Eof => return i, _ => {} }
            i += 1;
        }
    }

    // ---- instructions ----
    fn e(&mut self, i: u32) { self.code.push(i); }
    fn label(&mut self) -> usize { self.labels.push(UNBOUND); self.labels.len() - 1 }
    fn bind(&mut self, l: usize) { self.labels[l] = self.code.len(); self.barrier = self.code.len(); }
    fn b(&mut self, l: usize) { self.fix.push((self.code.len(), l, Fix::Imm26)); self.e(0x1400_0000); }
    fn bl(&mut self, l: usize) { self.fix.push((self.code.len(), l, Fix::Imm26)); self.e(0x9400_0000); }
    fn bc(&mut self, cond: u32, l: usize) { self.fix.push((self.code.len(), l, Fix::Imm19)); self.e(0x5400_0000 | cond); }
    fn cbz(&mut self, r: u32, l: usize) { self.fix.push((self.code.len(), l, Fix::Imm19)); self.e(0xB400_0000 | r); }
    fn cbnz(&mut self, r: u32, l: usize) { self.fix.push((self.code.len(), l, Fix::Imm19)); self.e(0xB500_0000 | r); }
    /// Jump if the bool in x0 is `on`; folds a comparison that was just made into the branch.
    fn jump_if(&mut self, on: bool, l: usize) {
        if let Some(&i) = self.code.last() {
            if i & 0xFFFF_0FFF == 0x9A9F_07E0 && self.barrier != self.code.len() {
                self.code.pop();
                let cond = (i >> 12 & 15) ^ 1;
                return self.bc(if on { cond } else { cond ^ 1 }, l);
            }
        }
        if on { self.cbnz(0, l) } else { self.cbz(0, l) }
    }
    fn imm(&mut self, r: u32, v: u64) {
        if !v < 0x1_0000 { return self.e(0x9280_0000 | (!v as u32) << 5 | r); }
        self.e(0xD280_0000 | (v as u32 & 0xFFFF) << 5 | r);
        for h in 1..4 { let x = (v >> (16 * h)) as u32 & 0xFFFF; if x != 0 { self.e(0xF280_0000 | h << 21 | x << 5 | r); } }
    }
    fn mov(&mut self, d: u32, s: u32) { if d != s { self.e(0xAA00_03E0 | s << 16 | d); } }
    fn rrr(&mut self, op: u32, d: u32, n: u32, m: u32) { self.e(op | m << 16 | n << 5 | d); }
    fn cmp(&mut self, n: u32, m: u32) { self.rrr(0xEB00_0000, 31, n, m); }
    fn cset(&mut self, cond: u32) { self.e(0x9A9F_07E0 | (cond ^ 1) << 12); }
    fn mem(&mut self, op: u32, r: u32, off: usize) {
        if off < 32768 { self.e(op | (off as u32 / 8) << 10 | 29 << 5 | r); } else { self.frame_addr(9, off); self.e(op | 9 << 5 | r); }
    }
    fn load(&mut self, r: u32, off: usize) { self.mem(0xF940_0000, r, off); }
    fn store(&mut self, r: u32, off: usize) { self.mem(0xF900_0000, r, off); }
    fn frame_addr(&mut self, r: u32, off: usize) {
        self.e(0x9100_0000 | (off as u32 & 0xFFF) << 10 | 29 << 5 | r);
        if off > 0xFFF { self.e(0x9140_0000 | (off as u32 >> 12) << 10 | r << 5 | r); }
    }
    fn data_addr(&mut self, r: u32, off: usize) { self.fix.push((self.code.len(), off, Fix::Adr)); self.e(0x1000_0000 | r); }
    fn push(&mut self) { self.e(PUSH); self.depth += 1; }
    fn pop(&mut self, r: u32) { self.e(0xF841_07E0 | r); self.depth -= 1; }
    fn push_ty(&mut self, t: Ty) { if t.words() == 2 { self.e(0xA9BF_07E0); self.depth += 1; } else { self.push(); } }
    /// Left operand was pushed just before instruction `at`, right one is in x0. Afterwards: x0 = left, x1 = right.
    fn operands(&mut self, at: usize) {
        if self.code.len() == at + 1 && self.barrier <= at - 1 {
            let i = self.code[at];
            if i & 0xFF80_001F == 0xD280_0000 || i & 0xFF80_001F == 0x9280_0000 || i & 0xFFC0_03FF == 0xF940_03A0 {
                self.code.truncate(at - 1);
                self.depth -= 1;
                return self.e(i | 1);
            }
        }
        self.mov(1, 0);
        self.pop(0);
    }
    fn stub(&mut self, line: u32, msg: u32) -> usize {
        if let Some(s) = self.stubs.iter().find(|s| s.1 == line && s.2 == msg) { return s.0; }
        let l = self.label();
        self.stubs.push((l, line, msg));
        l
    }
    fn trap(&mut self, cond: u32, line: u32, msg: u32) { let l = self.stub(line, msg); self.bc(cond, l); }
    fn take(&mut self, words: usize) -> usize { let o = self.slot; self.slot += words * 8; self.max = self.max.max(self.slot); o }
    fn string(&mut self, s: &[u8]) { let o = self.data.len(); self.data.extend_from_slice(s); self.data_addr(0, o); self.imm(1, s.len() as u64); }
    fn call(&mut self, name: &str) { let l = self.funcs.iter().find(|f| f.0 == name).unwrap().1.label; self.bl(l); }

    // ---- types and names ----
    fn ty(&mut self) -> R<Ty> {
        if self.eat("(") { self.need(")")?; return Ok(Ty::Unit); }
        if self.eat("[") {
            let Some(e) = self.ty()?.el() else { return self.err("arrays can hold i64, usize or bool") };
            self.need(";")?;
            let n = self.const_expr(0)?.1;
            self.need("]")?;
            return Ok(Ty::Arr(e, n as usize));
        }
        if self.eat("&") {
            if matches!(self.t[self.p].0, T::Life(_)) { self.p += 1; }
            let m = self.eat_kw("mut");
            if self.eat_kw("str") { return Ok(Ty::Str); }
            self.need("[")?;
            let Some(e) = self.ty()?.el() else { return self.err("slices can hold i64, usize or bool") };
            if self.is(";") { return self.err("use a slice here: `&[i64]` or `&mut [i64]`"); }
            self.need("]")?;
            return Ok(Ty::Slice(e, m));
        }
        let n = self.ident()?;
        match n.as_str() { "i64" => Ok(Ty::I64), "usize" => Ok(Ty::Usize), "bool" => Ok(Ty::Bool),
            _ => { self.p -= 1; self.err(format!("type `{}` is not supported here (this compiler knows i64, usize, bool, &str, arrays and slices)", n)) } }
    }
    fn want(&self, want: Ty, got: Ty, line: u32) -> R<()> {
        let ok = want == got || got == Ty::Never || got == Ty::Lit && matches!(want, Ty::I64 | Ty::Usize)
            || matches!((want, got), (Ty::Slice(a, false), Ty::Slice(b, true)) if a == b);
        if ok { return Ok(()); }
        let hint = match (want, got) {
            (Ty::Usize, Ty::I64) => " (add `as usize`, or declare the variable as `usize`)",
            (Ty::I64, Ty::Usize) => " (add `as i64`)",
            (_, Ty::Unit) => " (is there a `;` too many on the last line?)",
            _ => "",
        };
        Err(Err { line, msg: format!("expected `{}`, found `{}`{}", want.name(), got.name(), hint) })
    }
    fn join(&self, a: Ty, b: Ty, line: u32) -> R<Ty> {
        match (a, b) { (Ty::Never, x) | (x, Ty::Never) => Ok(x), (Ty::Lit, x) if x.int() => Ok(x), (x, Ty::Lit) if x.int() => Ok(x), _ => { self.want(a, b, line)?; Ok(a) } }
    }
    fn var(&self, n: &str) -> Option<Var> { self.vars.iter().rev().find(|v| v.name == n).cloned() }

    /// Constant expressions: array sizes and `const` items.
    fn const_expr(&mut self, min: u8) -> R<(Ty, u64)> {
        let mut l = if self.eat("(") { let v = self.const_expr(0)?; self.need(")")?; v }
        else if self.eat("-") {
            let v = self.const_expr(9)?;
            if v.0 == Ty::Usize || v.1 > 1 << 63 { return self.err("cannot negate this constant"); }
            (Ty::I64, (v.1 as i64).wrapping_neg() as u64)
        }
        else if self.eat_kw("true") { (Ty::Bool, 1) } else if self.eat_kw("false") { (Ty::Bool, 0) }
        else if let T::Int(v, s) = self.t[self.p].0 { self.p += 1; (s.unwrap_or(Ty::Lit), v) }
        else {
            let n = self.ident()?;
            match self.consts.iter().find(|c| c.0 == n) { Some((_, Const::Val(t, v))) => (*t, *v), _ => { self.p -= 1; return self.err(format!("`{}` is not a known constant", n)); } }
        };
        loop {
            let (p, op) = match &self.t[self.p].0 { T::P(o @ ("+" | "-")) => (5, *o), T::P(o @ ("*" | "/" | "%")) => (6, *o), T::P(o @ ("<<" | ">>")) => (4, *o), T::Id(a) if a == "as" => (8, "as"), _ => return Ok(l) };
            if p < min { return Ok(l); }
            self.p += 1;
            if op == "as" { l.0 = self.ty()?; if !l.0.int() { return self.err("unsupported constant cast"); } continue; }
            let r = self.const_expr(p + 1)?;
            let t = if p == 4 { l.0 } else { self.join(l.0, r.0, self.line())? };
            if !t.int() { return self.err("this constant expression is not supported"); }
            let (a, b) = (l.1, r.1);
            let v = if t == Ty::Usize { match op { "+" => a.checked_add(b), "-" => a.checked_sub(b), "*" => a.checked_mul(b), "/" => a.checked_div(b), "%" => a.checked_rem(b), "<<" if b < 64 => Some(a << b), ">>" if b < 64 => Some(a >> b), _ => None } }
            else { let (a, b) = (a as i64, b as i64); match op { "+" => a.checked_add(b), "-" => a.checked_sub(b), "*" => a.checked_mul(b), "/" => a.checked_div(b), "%" => a.checked_rem(b), "<<" if (0..64).contains(&b) => Some(a << b), ">>" if (0..64).contains(&b) => Some(a >> b), _ => None }.map(|v| v as u64) };
            let Some(v) = v else { return self.err("this constant overflows") };
            l = (if t == Ty::Lit && (v as i64) < 0 { Ty::I64 } else { t }, v);
        }
    }

    // ---- program ----
    fn program(&mut self) -> R<Output> {
        // first pass: constants and function signatures, so order in the file doesn't matter
        while self.t[self.p].0 != T::Eof {
            self.eat_kw("pub");
            if self.eat_kw("use") { while !self.is(";") && self.t[self.p].0 != T::Eof { self.p += 1; } self.need(";")?; }
            else if self.eat_kw("const") {
                let n = self.ident()?;
                self.need(":")?;
                let t = self.ty()?;
                self.need("=")?;
                let c = if let Ty::Arr(e, len) = t {
                    let line = self.line();
                    self.need("[")?;
                    let mut v = Vec::new();
                    while !self.is("]") {
                        let l = self.line();
                        let x = self.const_expr(0)?;
                        self.want(e.ty(), x.0, l)?;
                        if self.eat(";") { let k = self.const_expr(0)?.1 as usize; if k != len || len > 1 << 16 { return self.err("wrong array length"); } v = alloc::vec![x.1; k]; break; }
                        v.push(x.1);
                        if !self.eat(",") { break; }
                    }
                    self.need("]")?;
                    if v.len() != len { return Err(Err { line, msg: format!("expected an array with {} elements, found one with {}", len, v.len()) }); }
                    while self.data.len() % 8 != 0 { self.data.push(0); }
                    let off = self.data.len();
                    for x in v { self.data.extend_from_slice(&x.to_le_bytes()); }
                    Const::Arr(e, len, off)
                } else { let l = self.line(); let x = self.const_expr(0)?; self.want(t, x.0, l)?; Const::Val(t, x.1) };
                self.need(";")?;
                self.consts.push((n, c));
            }
            else if self.eat_kw("fn") {
                let line = self.line();
                let n = self.ident()?;
                if self.funcs.iter().any(|f| f.0 == n) { return Err(Err { line, msg: format!("the name `{}` is defined multiple times", n) }); }
                self.need("(")?;
                let mut params = Vec::new();
                while !self.is(")") {
                    let m = self.eat_kw("mut");
                    let p = self.ident()?;
                    self.need(":")?;
                    let t = self.ty()?;
                    if matches!(t, Ty::Arr(..)) { return self.err("pass arrays as slices: `&[i64]` or `&mut [i64]`"); }
                    params.push((p, t, m));
                    if !self.eat(",") { break; }
                }
                self.need(")")?;
                if params.iter().map(|p| p.1.words()).sum::<usize>() > 8 { return self.err("too many parameters"); }
                let ret = if self.eat("->") { self.ty()? } else { Ty::Unit };
                if matches!(ret, Ty::Arr(..) | Ty::Slice(..)) { return self.err("functions can return i64, usize, bool or &str"); }
                if !self.is("{") { return self.err(format!("expected `{{`, found {}", self.show())); }
                let label = self.label();
                self.funcs.push((n, Func { params, ret, body: self.p, label }));
                self.p = self.close(self.p);
                if self.t[self.p].0 == T::Eof && !self.is_at(self.p - 1, "}") { return Err(Err { line, msg: "this function is never closed: a `}` is missing".into() }); }
            }
            else { return self.err(format!("expected `fn` or `const`, found {}", self.show())); }
        }
        let Some(main) = self.funcs.iter().find(|f| f.0 == "main").map(|f| f.1.clone()) else { return self.err("there is no `main` function") };
        if !main.params.is_empty() || main.ret != Ty::Unit { return self.err("`main` takes and returns nothing"); }

        // entry point and the two routines that talk to the kernel
        self.putc = self.label();
        self.flush = self.label();
        let (flush, putc) = (self.flush, self.putc);
        self.bl(main.label);
        self.bl(flush);
        self.imm(0, 0);
        self.imm(8, 3);
        self.e(0xD400_0001);
        self.bind(putc);
        self.imm(9, BSS);
        self.e(0xF940_012A); // ldr x10, [x9]
        self.rrr(0x8B00_0000, 11, 9, 10);
        self.e(0x3900_0000 | 8 << 10 | 11 << 5); // strb w0, [x11, #8]
        self.e(0x9100_0400 | 10 << 5 | 10);
        self.e(0xF900_012A);
        self.e(0xF100_001F | OUT << 10 | 10 << 5);
        self.bc(EQ, flush);
        self.e(0xF100_001F | 10 << 10);
        self.bc(EQ, flush);
        self.e(0xD65F_03C0);
        self.bind(flush);
        self.imm(9, BSS);
        self.e(0xF940_0121); // ldr x1, [x9]
        let done = self.label();
        self.cbz(1, done);
        self.e(0x9100_0000 | 8 << 10 | 9 << 5);
        self.imm(8, 1);
        self.e(0xD400_0001);
        self.e(0xF900_013F); // str xzr, [x9]
        self.bind(done);
        self.e(0xD65F_03C0);

        for i in 0..self.funcs.len() { let f = self.funcs[i].1.clone(); self.function(&f)?; }
        self.finish()
    }

    fn function(&mut self, f: &Func) -> R<()> {
        self.bind(f.label);
        self.vars.clear();
        (self.slot, self.max, self.depth, self.ret) = (0, 0, 0, f.ret);
        self.epilogue = self.label();
        self.e(0xA9BF_7BFD); // stp x29, x30, [sp, #-16]!
        let at = self.code.len();
        self.e(0);
        self.e(0);
        self.e(0x9100_03FD); // mov x29, sp
        let mut r = 0;
        for (n, t, m) in &f.params {
            let off = self.take(t.words());
            for w in 0..t.words() { self.store(r, off + w * 8); r += 1; }
            self.vars.push(Var { name: n.clone(), ty: *t, mutable: *m, off });
        }
        self.p = f.body;
        let t = self.block(Some(f.ret))?;
        let line = self.t[self.p - 1].1;
        self.want(f.ret, t, line)?;
        let ep = self.epilogue;
        self.bind(ep);
        let size = (self.max + 15) & !15;
        if size > 200 * 1024 { return Err(Err { line: self.t[f.body].1, msg: format!("the variables of this function need {} KiB; the limit is 200 KiB", size / 1024) }); }
        let (hi, lo) = (0x9140_0000 | (size as u32 >> 12) << 10, 0x9100_0000 | (size as u32 & 0xFFF) << 10);
        self.code[at] = hi | 0x4000_0000 | 31 << 5 | 31;
        self.code[at + 1] = lo | 0x4000_0000 | 31 << 5 | 31;
        self.e(hi | 29 << 5 | 31); // sp = x29 + frame, which also drops anything left on the stack by an early return
        self.e(lo | 31 << 5 | 31);
        self.e(0xA8C1_7BFD);
        self.e(0xD65F_03C0);
        for (l, line, msg) in core::mem::take(&mut self.stubs) {
            self.bind(l);
            self.imm(2, line as u64);
            self.imm(3, msg as u64);
            self.call("__panic");
        }
        Ok(())
    }

    fn finish(&mut self) -> R<Output> {
        while self.code.len() % 2 != 0 { self.e(0xD503_201F); }
        let data = self.code.len();
        if data * 4 + self.data.len() > 1_000_000 { return self.err("the program is too large (1 MB limit)"); }
        for (i, l, k) in &self.fix {
            let to = |l: usize| self.labels[l] as i64 - *i as i64;
            self.code[*i] |= match k {
                Fix::Imm26 => to(*l) as u32 & 0x3FF_FFFF,
                Fix::Imm19 => (to(*l) as u32 & 0x7_FFFF) << 5,
                Fix::Adr => { let d = ((data - i) * 4 + l) as u32; (d & 3) << 29 | (d >> 2) << 5 }
            };
        }
        let size = HDR + data * 4 + self.data.len();
        let mut o = Vec::with_capacity(size);
        let w16 = |o: &mut Vec<u8>, v: u16| o.extend_from_slice(&v.to_le_bytes());
        let w64 = |o: &mut Vec<u8>, v: u64| o.extend_from_slice(&v.to_le_bytes());
        o.extend_from_slice(b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0");
        for v in [2, 0xB7, 1, 0] { w16(&mut o, v); }
        for v in [LOAD + HDR as u64, 64, 0] { w64(&mut o, v); }
        for v in [0, 0, 64, 56, 2, 64, 0, 0] { w16(&mut o, v); }
        for (flags, off, at, file, mem) in [(5u64, 0, LOAD, size as u64, size as u64), (6, 0, BSS, 0, 4096)] {
            w64(&mut o, flags << 32 | 1);
            for v in [off, at, at, file, mem, 4096] { w64(&mut o, v); }
        }
        for i in &self.code { o.extend_from_slice(&i.to_le_bytes()); }
        o.extend_from_slice(&self.data);
        Ok(Output { elf: o, instructions: self.code.len(), functions: self.funcs.len() })
    }

    // ---- statements ----
    /// `{ ... }`: the value of the last expression, or Never if it can't reach the end.
    fn block(&mut self, want: Option<Ty>) -> R<Ty> {
        self.need("{")?;
        self.nest += 1;
        if self.nest > 60 { return self.err("nested too deeply"); }
        let (vars, slot) = (self.vars.len(), self.slot);
        let mut never = false;
        let t = loop {
            if self.eat("}") { break if never { Ty::Never } else { Ty::Unit }; }
            if self.eat(";") { continue; }
            if self.t[self.p].0 == T::Eof { return self.err("a `}` is missing"); }
            if self.kw("let") { self.let_()?; continue; }
            if self.assignment()? { if !self.is("}") { self.need(";")?; } continue; }
            let line = self.line();
            let blocklike = matches!(&self.t[self.p].0, T::Id(k) if matches!(k.as_str(), "if" | "while" | "loop" | "for" | "match")) || self.is("{") || matches!(self.t[self.p].0, T::Life(_));
            let t = if blocklike { self.primary(want)? } else { self.expr(want)? };
            never |= t == Ty::Never;
            if self.eat("}") { break if never && t == Ty::Unit { Ty::Never } else { t }; }
            if self.eat(";") { continue; }
            if !blocklike { self.need(";")?; }
            self.want(Ty::Unit, t, line)?;
        };
        self.vars.truncate(vars);
        self.slot = slot;
        self.nest -= 1;
        Ok(t)
    }

    fn let_(&mut self) -> R<()> {
        self.p += 1;
        let mutable = self.eat_kw("mut");
        if self.is("(") { return self.err("tuples are not supported"); }
        let name = self.ident()?;
        let line = self.line();
        let ann = if self.eat(":") { Some(self.ty()?) } else { None };
        self.need("=")?;
        let (ty, off);
        if self.is("[") {
            let el = match ann { Some(Ty::Arr(e, _)) => Some(e.ty()), Some(t) => return self.err(format!("expected `{}`, found an array", t.name())), None => None };
            // count the elements first, to know where they go
            let (end, mut i, mut n, mut repeat) = (self.close(self.p) - 1, self.p + 1, 0, None);
            while i < end {
                match self.t[i].0 { T::P("(" | "[" | "{") => { i = self.close(i); continue; } T::P(",") => n += 1, T::P(";") => repeat = Some(i), _ => {} }
                i += 1;
            }
            if repeat.is_none() && end > self.p + 1 && !self.is_at(end - 1, ",") { n += 1; }
            if let Some(r) = repeat { let p = self.p; self.p = r + 1; n = self.const_expr(0)?.1 as usize; self.p = p; }
            if n > 25_000 { return self.err("this array is too large (25,000 elements at most)"); }
            off = self.take(n);
            self.p += 1;
            let mut t = el;
            let mut k = 0;
            while self.p < end {
                let l = self.line();
                let g = self.expr(t)?;
                match t { Some(t) => self.want(t, g, l)?, None => t = Some(match g.el() { Some(e) => e.ty(), None => return self.err("arrays can hold i64, usize or bool") }) }
                if repeat.is_some() {
                    self.p = end;
                    if n > 0 {
                        self.frame_addr(1, off);
                        self.imm(2, n as u64);
                        let top = self.label();
                        self.bind(top);
                        self.e(0xF800_8420); // str x0, [x1], #8
                        self.e(0xF100_0442); // subs x2, x2, #1
                        self.bc(NE, top);
                    }
                    break;
                }
                self.store(0, off + k * 8);
                k += 1;
                if self.p < end { self.need(",")?; }
            }
            self.p = end + 1;
            let Some(e) = t.and_then(|t| t.el()) else { return self.err("type annotations needed for an empty array") };
            ty = Ty::Arr(e, n);
        } else if let (T::Id(src), true) = (self.t[self.p].0.clone(), self.is_at(self.p + 1, ";")) {
            match self.array(&src) {
                Some((e, n)) => { // copying a whole array
                    self.p += 1;
                    off = self.take(n);
                    if n > 0 {
                        self.base(&src, 1)?;
                        self.frame_addr(2, off);
                        self.imm(3, n as u64);
                        let top = self.label();
                        self.bind(top);
                        self.e(0xF840_8420);
                        self.e(0xF800_8440);
                        self.e(0xF100_0463);
                        self.bc(NE, top);
                    }
                    ty = Ty::Arr(e, n);
                }
                None => { (ty, off) = self.let_value(ann)?; }
            }
        } else { (ty, off) = self.let_value(ann)?; }
        if let Some(a) = ann { self.want(a, ty, line)?; }
        self.need(";")?;
        self.vars.push(Var { name, ty: ann.unwrap_or(ty), mutable, off });
        Ok(())
    }

    fn let_value(&mut self, ann: Option<Ty>) -> R<(Ty, usize)> {
        let line = self.line();
        let t = self.expr(ann)?;
        let t = match ann { Some(a) => { self.want(a, t, line)?; a } None if t == Ty::Lit => Ty::I64, None => t };
        let off = self.take(t.words());
        for w in 0..t.words() { self.store(w as u32, off + w * 8); }
        Ok((t, off))
    }

    /// `x = e`, `x += e`, `a[i] = e`, ... The right side is evaluated first, as in Rust.
    fn assignment(&mut self) -> R<bool> {
        let T::Id(name) = self.t[self.p].0.clone() else { return Ok(false) };
        let start = self.p;
        let index = self.is_at(start + 1, "[");
        let at = if index { self.close(start + 1) } else { start + 1 };
        let op = match &self.t[at].0 { T::P(o @ ("=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>=")) => *o, _ => return Ok(false) };
        if name == "_" { self.p = at + 1; self.expr(None)?; return Ok(true); }
        let line = self.line();
        let Some(v) = self.var(&name) else { return self.err(format!("cannot find value `{}` in this scope", name)) };
        let ty = match (index, v.ty) { (false, t) => t, (true, Ty::Arr(e, _) | Ty::Slice(e, _)) => e.ty(), _ => return self.err(format!("cannot index into a value of type `{}`", v.ty.name())) };
        let allowed = if let (true, Ty::Slice(_, m)) = (index, v.ty) { m } else { v.mutable };
        if !allowed { return self.err(if index { format!("cannot assign to `{}[_]`: it is not declared `mut`", name) } else { format!("cannot assign twice to immutable variable `{}` (declare it with `let mut`)", name) }); }
        if matches!(ty, Ty::Arr(..)) { return self.err("assigning whole arrays is not supported"); }
        self.p = at + 1;
        let l2 = self.line();
        let got = self.expr(Some(ty))?;
        let shift = op == "<<=" || op == ">>=";
        if shift { if !got.int() { self.want(ty, got, l2)?; } } else { self.want(ty, got, l2)?; }
        let end = self.p;
        if index {
            self.push();
            self.p = start + 1;
            self.element(&name)?; // x2 = base, x0 = index
            if op == "=" {
                self.pop(1);
                self.e(0xF820_7801 | 2 << 5); // str x1, [x2, x0, lsl #3]
            } else {
                self.e(0x8B00_0C42); // add x2, x2, x0, lsl #3
                self.pop(1);
                self.e(PUSH | 2);
                self.e(0xF940_0040);
                self.arith(&op[..op.len() - 1], ty, line, None)?;
                self.e(0xF841_07E2);
                self.e(0xF900_0040);
            }
            self.p = end;
        } else {
            if op != "=" { self.mov(1, 0); self.load(0, v.off); self.arith(&op[..op.len() - 1], ty, line, None)?; }
            for w in 0..ty.words() { self.store(w as u32, v.off + w * 8); }
        }
        Ok(true)
    }

    // ---- arrays ----
    fn array(&self, n: &str) -> Option<(El, usize)> {
        if let Some(v) = self.var(n) { return if let Ty::Arr(e, k) = v.ty { Some((e, k)) } else { None }; }
        self.consts.iter().find_map(|c| match c { (m, Const::Arr(e, k, _)) if m == n => Some((*e, *k)), _ => None })
    }
    fn elem(&self, n: &str) -> R<El> {
        if let Some((e, _)) = self.array(n) { return Ok(e); }
        match self.var(n) { Some(Var { ty: Ty::Slice(e, _), .. }) => Ok(e), Some(v) => self.err(format!("cannot index into a value of type `{}`", v.ty.name())), None => self.err(format!("cannot find value `{}` in this scope", n)) }
    }
    /// Address of the first element into register r.
    fn base(&mut self, n: &str, r: u32) -> R<()> {
        match self.var(n) {
            Some(Var { ty: Ty::Arr(..), off, .. }) => self.frame_addr(r, off),
            Some(v) => self.load(r, v.off),
            None => match self.consts.iter().find(|c| c.0 == n) { Some((_, Const::Arr(_, _, o))) => { let o = *o; self.data_addr(r, o) } _ => return self.err(format!("`{}` is not an array", n)) },
        }
        Ok(())
    }
    fn length(&mut self, n: &str, r: u32) { match self.array(n) { Some((_, k)) => self.imm(r, k as u64), None => { let v = self.var(n).unwrap(); self.load(r, v.off + 8) } } }
    /// At `[`: evaluate and check an index. Leaves x0 = index, x2 = base.
    fn element(&mut self, n: &str) -> R<El> {
        let e = self.elem(n)?;
        self.need("[")?;
        let line = self.line();
        let t = self.expr(Some(Ty::Usize))?;
        if self.is("..") { return self.err("take a slice with `&` in front: `&a[1..3]`"); }
        self.want(Ty::Usize, t, line)?;
        self.need("]")?;
        self.length(n, 1);
        self.cmp(0, 1);
        self.trap(HS, line, 0);
        self.base(n, 2)?;
        Ok(e)
    }
    fn borrow(&mut self) -> R<Ty> {
        let m = self.eat_kw("mut");
        let n = self.ident()?;
        let e = self.elem(&n)?;
        if m {
            let ok = match self.var(&n) { Some(Var { ty: Ty::Slice(_, m), .. }) => m, Some(v) => v.mutable, None => false };
            if !ok { return self.err(format!("cannot borrow `{}` as mutable: it is not declared `mut`", n)); }
        }
        if self.eat("[") {
            let line = self.line();
            if self.is("..") || self.is("..=") { self.imm(0, 0); } else { let t = self.expr(Some(Ty::Usize))?; self.want(Ty::Usize, t, line)?; }
            self.push();
            if !self.is("..") && !self.is("..=") { return self.err("a reference to a single element is not supported"); }
            let inc = self.eat("..=");
            if !inc { self.p += 1; }
            if self.is("]") && !inc { self.length(&n, 0); } else { let t = self.expr(Some(Ty::Usize))?; self.want(Ty::Usize, t, line)?; }
            if inc { self.e(0xB100_0400); self.trap(HS, line, 12); } // adds x0, x0, #1
            self.need("]")?;
            self.mov(4, 0);
            self.pop(0);
            self.mov(3, 0);
            self.mov(1, 4);
            self.cmp(0, 1);
            self.trap(HI, line, 11);
            self.mov(0, 4);
            self.length(&n, 1);
            self.cmp(0, 1);
            self.trap(HI, line, 12);
            self.base(&n, 0)?;
            self.e(0x8B00_0C00 | 3 << 16); // add x0, x0, x3, lsl #3
            self.rrr(0xCB00_0000, 1, 4, 3);
        } else { self.base(&n, 0)?; self.length(&n, 1); }
        Ok(Ty::Slice(e, m))
    }

    // ---- expressions: the result is in x0 (and x1 for &str and slices) ----
    fn expr(&mut self, want: Option<Ty>) -> R<Ty> { self.binary(1, want) }

    fn binary(&mut self, min: u8, want: Option<Ty>) -> R<Ty> {
        self.nest += 1;
        if self.nest > 60 { return self.err("nested too deeply"); }
        let hint = want.filter(|w| w.int());
        let mut l = self.unary(want)?;
        let mut compared = false;
        loop {
            let line = self.line();
            let (p, op) = match &self.t[self.p].0 {
                T::P(o) => match *o { "||" => (1, *o), "&&" => (2, *o), "==" | "!=" | "<" | ">" | "<=" | ">=" => (3, *o), "|" => (4, *o), "^" => (5, *o), "&" => (6, *o), "<<" | ">>" => (7, *o), "+" | "-" => (8, *o), "*" | "/" | "%" => (9, *o), _ => break },
                T::Id(k) if k == "as" => (10, "as"),
                _ => break,
            };
            if p < min { break; }
            self.p += 1;
            if op == "as" {
                let to = if self.eat_kw("u32") { Ty::U32 } else { self.ty()? };
                if !matches!(to, Ty::I64 | Ty::Usize | Ty::U32) || !(l.int() || l == Ty::Bool || l == Ty::U32 || l == Ty::Never) { return Err(Err { line, msg: format!("cannot cast `{}` as `{}`", l.name(), to.name()) }); }
                if to == Ty::U32 { self.e(0x2A00_03E0); } // mov w0, w0
                l = to;
                continue;
            }
            if op == "&&" || op == "||" {
                self.want(Ty::Bool, l, line)?;
                let end = self.label();
                if op == "&&" { self.cbz(0, end) } else { self.cbnz(0, end) }
                let r = self.binary(p + 1, None)?;
                self.want(Ty::Bool, r, line)?;
                self.bind(end);
                l = Ty::Bool;
                continue;
            }
            if p == 3 { if compared { return Err(Err { line, msg: "comparison operators cannot be chained".into() }); } compared = true; }
            if l.words() != 1 || l == Ty::U32 { return Err(Err { line, msg: format!("cannot use `{}` with `{}`", op, l.name()) }); }
            self.push();
            let at = self.code.len();
            let r = self.binary(p + 1, if l == Ty::Lit { hint } else if p == 7 { None } else { Some(l) })?;
            if p == 7 {
                if !(r.int() || r == Ty::U32) { return Err(Err { line, msg: format!("cannot shift by `{}`", r.name()) }); }
                if l == Ty::Bool { return Err(Err { line, msg: "cannot shift a `bool`".into() }); }
            }
            let t = if p == 7 { l } else { self.join(l, r, line)? };
            let known = if self.code.len() == at + 1 { match self.t[self.p - 1].0 { T::Int(v, _) => Some(v), _ => None } } else { None };
            self.operands(at);
            if p == 3 {
                let s = t != Ty::Usize;
                self.cmp(0, 1);
                self.cset(match op { "==" => EQ, "!=" => NE, "<" => if s { LT } else { LO }, ">" => if s { GT } else { HI }, "<=" => if s { LE } else { LS }, _ => if s { GE } else { HS } });
                l = Ty::Bool;
            } else {
                let t = if t == Ty::Lit { hint.unwrap_or(Ty::I64) } else { t };
                self.arith(op, t, line, known)?;
                l = t;
            }
        }
        self.nest -= 1;
        Ok(l)
    }

    /// x0 = x0 op x1, with the same checks as a debug build of rustc.
    fn arith(&mut self, op: &str, t: Ty, line: u32, known: Option<u64>) -> R<()> {
        let s = t != Ty::Usize;
        if t == Ty::Never { return Ok(()); }
        if !t.int() && !(t == Ty::Bool && matches!(op, "&" | "|" | "^")) { return Err(Err { line, msg: format!("cannot use `{}` with `{}`", op, t.name()) }); }
        match op {
            "+" => { self.rrr(0xAB00_0000, 0, 0, 1); self.trap(if s { VS } else { HS }, line, 1); }
            "-" => { self.rrr(0xEB00_0000, 0, 0, 1); self.trap(if s { VS } else { LO }, line, 2); }
            "*" => {
                self.rrr(if s { 0x9B40_7C00 } else { 0x9BC0_7C00 }, 2, 0, 1);
                self.rrr(0x9B00_7C00, 0, 0, 1);
                if s { self.e(0xEB80_FC00 | 2 << 5 | 31); self.trap(NE, line, 3); } else { let l = self.stub(line, 3); self.cbnz(2, l); }
            }
            "/" | "%" => {
                let d = op == "/";
                if known.is_none_or(|k| k == 0) {
                    let l = self.stub(line, if d { 4 } else { 6 });
                    self.cbz(1, l);
                    if s {
                        self.e(0xB100_043F); // cmn x1, #1
                        self.e(0xFA41_0800); // ccmp x0, #1, #0, eq: overflow only for MIN / -1
                        self.trap(VS, line, if d { 5 } else { 7 });
                    }
                }
                self.rrr(if s { 0x9AC0_0C00 } else { 0x9AC0_0800 }, if d { 0 } else { 2 }, 0, 1);
                if !d { self.e(0x9B00_8000 | 1 << 16 | 2 << 5); } // msub x0, x2, x1, x0
            }
            "&" => self.rrr(0x8A00_0000, 0, 0, 1),
            "|" => self.rrr(0xAA00_0000, 0, 0, 1),
            "^" => self.rrr(0xCA00_0000, 0, 0, 1),
            _ => {
                let left = op == "<<";
                self.e(0xF100_001F | 64 << 10 | 1 << 5);
                self.trap(HS, line, if left { 9 } else { 10 });
                self.rrr(if left { 0x9AC0_2000 } else if s { 0x9AC0_2800 } else { 0x9AC0_2400 }, 0, 0, 1);
            }
        }
        Ok(())
    }

    fn unary(&mut self, want: Option<Ty>) -> R<Ty> {
        let line = self.line();
        if self.eat("-") {
            if let T::Int(v, s) = self.t[self.p].0 {
                if s != Some(Ty::Usize) && v <= 1 << 63 && !self.is_at(self.p + 1, ".") { self.p += 1; self.imm(0, (v as i64).wrapping_neg() as u64); return Ok(Ty::I64); }
            }
            self.nest += 1;
            if self.nest > 60 { return self.err("nested too deeply"); }
            let t = self.unary(Some(Ty::I64))?;
            self.nest -= 1;
            if t == Ty::Usize { return Err(Err { line, msg: "cannot negate a `usize`".into() }); }
            self.want(Ty::I64, t, line)?;
            self.rrr(0xEB00_0000, 0, 31, 0);
            self.trap(VS, line, 8);
            return Ok(Ty::I64);
        }
        if self.eat("!") {
            self.nest += 1;
            if self.nest > 60 { return self.err("nested too deeply"); }
            let t = self.unary(want)?;
            self.nest -= 1;
            return match t {
                Ty::Bool => { self.e(0xD240_0000); Ok(t) }
                Ty::Never => Ok(t),
                _ if t.int() => { self.e(0xAA20_03E0); Ok(if t == Ty::Lit { want.filter(|w| w.int()).unwrap_or(Ty::I64) } else { t }) }
                _ => Err(Err { line, msg: format!("cannot use `!` with `{}`", t.name()) }),
            };
        }
        if self.eat("&") { return self.borrow(); }
        let mut t = self.primary(want)?;
        while self.is(".") { t = self.method(t)?; }
        Ok(t)
    }

    fn method(&mut self, t: Ty) -> R<Ty> {
        self.p += 1;
        let line = self.line();
        let m = self.ident()?;
        self.need("(")?;
        let t = if t == Ty::Lit { Ty::I64 } else { t };
        let s = t == Ty::I64;
        let r = match (m.as_str(), t) {
            ("len", Ty::Str | Ty::Slice(..)) => { self.mov(0, 1); Ty::Usize }
            ("is_empty", Ty::Str | Ty::Slice(..)) => { self.e(0xF100_003F); self.cset(EQ); Ty::Bool }
            ("abs", Ty::I64) => {
                let ok = self.label();
                self.e(0xF100_001F);
                self.bc(GE, ok);
                self.rrr(0xEB00_0000, 0, 31, 0);
                self.trap(VS, line, 8);
                self.bind(ok);
                t
            }
            ("min" | "max" | "wrapping_add" | "wrapping_sub" | "wrapping_mul", Ty::I64 | Ty::Usize) => {
                self.push();
                let at = self.code.len();
                let g = self.expr(Some(t))?;
                self.want(t, g, line)?;
                self.operands(at);
                match m.as_str() {
                    "wrapping_add" => self.rrr(0x8B00_0000, 0, 0, 1),
                    "wrapping_sub" => self.rrr(0xCB00_0000, 0, 0, 1),
                    "wrapping_mul" => self.rrr(0x9B00_7C00, 0, 0, 1),
                    _ => { self.cmp(0, 1); let c = match (m == "min", s) { (true, true) => LT, (true, false) => LO, (false, true) => GT, _ => HI }; self.rrr(0x9A80_0000 | c << 12, 0, 0, 1); }
                }
                t
            }
            ("pow", Ty::I64 | Ty::Usize) => {
                self.push();
                let at = self.code.len();
                let g = self.expr(None)?;
                if g != Ty::Lit && g != Ty::U32 { return Err(Err { line, msg: "the exponent must be a number or `... as u32`".into() }); }
                self.operands(at);
                self.imm(2, line as u64);
                self.call(if s { "__pow" } else { "__upow" });
                t
            }
            _ => return Err(Err { line, msg: format!("no method named `{}` found for `{}`", m, t.name()) }),
        };
        self.need(")")?;
        Ok(r)
    }

    fn primary(&mut self, want: Option<Ty>) -> R<Ty> {
        let line = self.line();
        match self.t[self.p].0.clone() {
            T::Int(v, s) => { self.p += 1; self.imm(0, v); Ok(s.unwrap_or(if v > i64::MAX as u64 { Ty::Usize } else { Ty::Lit })) }
            T::Str(s) => { self.p += 1; self.string(&s); Ok(Ty::Str) }
            T::P("(") => {
                self.p += 1;
                if self.eat(")") { return Ok(Ty::Unit); }
                let t = self.expr(want)?;
                self.need(")")?;
                Ok(t)
            }
            T::P("{") => self.block(want),
            T::Life(l) => {
                self.p += 1;
                self.need(":")?;
                match &self.t[self.p].0 { T::Id(k) if k == "while" || k == "loop" || k == "for" => {} _ => return self.err("expected a loop after the label") }
                self.loop_(Some(l))
            }
            T::Id(k) => match k.as_str() {
                "true" | "false" => { self.p += 1; self.imm(0, (k == "true") as u64); Ok(Ty::Bool) }
                "if" => self.if_(want),
                "match" => self.match_(want),
                "while" | "loop" | "for" => self.loop_(None),
                "return" => {
                    self.p += 1;
                    let ret = self.ret;
                    let t = if self.is(";") || self.is("}") || self.is(",") { Ty::Unit } else { self.expr(Some(ret))? };
                    self.want(ret, t, line)?;
                    let l = self.epilogue;
                    self.b(l);
                    Ok(Ty::Never)
                }
                "break" | "continue" => {
                    self.p += 1;
                    let name = if let T::Life(l) = self.t[self.p].0.clone() { self.p += 1; Some(l) } else { None };
                    let i = match &name { None => self.loops.len().checked_sub(1), Some(_) => self.loops.iter().rposition(|l| l.name == name) };
                    let Some(i) = i else { return Err(Err { line, msg: match name { Some(n) => format!("use of undeclared label `'{}`", n), None => format!("`{}` outside of a loop", k) } }) };
                    if k == "break" {
                        let t = if self.is(";") || self.is("}") || self.is(",") || self.is(")") { Ty::Unit } else {
                            if !self.loops[i].value { return Err(Err { line, msg: "`break` with a value is only allowed in `loop`".into() }); }
                            let t = self.expr(None)?;
                            if t.words() == 0 { return Err(Err { line, msg: "this `break` needs a value".into() }); }
                            t
                        };
                        self.loops[i].ty = self.join(self.loops[i].ty, t, line)?;
                    }
                    let (d, to) = (self.depth - self.loops[i].depth, if k == "break" { self.loops[i].brk } else { self.loops[i].cont });
                    if d > 0 { self.e(0x9100_0000 | (d as u32 * 16) << 10 | 31 << 5 | 31); }
                    self.b(to);
                    Ok(Ty::Never)
                }
                _ => self.name(k, line),
            },
            _ => self.err(format!("expected an expression, found {}", self.show())),
        }
    }

    fn name(&mut self, k: String, line: u32) -> R<Ty> {
        self.p += 1;
        if self.is("!") && !self.is_at(self.p + 1, "=") { self.p += 1; return self.macro_(&k, line); }
        if self.is("::") {
            let mut path = k;
            while self.eat("::") { path += "::"; path += &self.ident()?; }
            return match path.as_str() {
                "i64::MAX" => { self.imm(0, i64::MAX as u64); Ok(Ty::I64) }
                "i64::MIN" => { self.imm(0, i64::MIN as u64); Ok(Ty::I64) }
                "usize::MAX" => { self.imm(0, u64::MAX); Ok(Ty::Usize) }
                "std::process::exit" | "process::exit" => {
                    self.need("(")?;
                    let t = self.expr(Some(Ty::I64))?;
                    self.want(Ty::I64, t, line)?;
                    self.need(")")?;
                    self.push();
                    let f = self.flush;
                    self.bl(f);
                    self.pop(0);
                    self.imm(8, 3);
                    self.e(0xD400_0001);
                    Ok(Ty::Never)
                }
                _ => Err(Err { line, msg: format!("`{}` is not supported", path) }),
            };
        }
        if self.eat("(") { return self.call_(&k, line); }
        if self.is("[") {
            if self.var(&k).is_none() && self.array(&k).is_none() { self.p -= 1; return self.err(format!("cannot find value `{}` in this scope", k)); }
            let e = self.element(&k)?;
            self.e(0xF860_7800 | 2 << 5); // ldr x0, [x2, x0, lsl #3]
            return Ok(e.ty());
        }
        if self.is(".") && self.array(&k).is_some() || self.is(".") && matches!(self.var(&k), Some(Var { ty: Ty::Slice(..), .. })) {
            if let (Some((T::Id(m), _)), true) = (self.t.get(self.p + 1).cloned(), self.is_at(self.p + 2, "(")) {
                if m == "len" { self.p += 3; self.need(")")?; self.length(&k, 0); return Ok(Ty::Usize); }
                if m == "swap" {
                    let ok = match self.var(&k) { Some(Var { ty: Ty::Slice(_, m), .. }) => m, Some(v) => v.mutable, None => false };
                    if !ok { return Err(Err { line, msg: format!("cannot borrow `{}` as mutable: it is not declared `mut`", k) }); }
                    self.p += 3;
                    let a = self.expr(Some(Ty::Usize))?;
                    self.want(Ty::Usize, a, line)?;
                    self.need(",")?;
                    self.push();
                    let b = self.expr(Some(Ty::Usize))?;
                    self.want(Ty::Usize, b, line)?;
                    self.need(")")?;
                    self.mov(3, 0);
                    self.pop(0);
                    self.length(&k, 1);
                    self.cmp(0, 1);
                    self.trap(HS, line, 0);
                    self.mov(4, 0);
                    self.mov(0, 3);
                    self.cmp(0, 1);
                    self.trap(HS, line, 0);
                    self.base(&k, 2)?;
                    self.e(0xF860_7800 | 4 << 16 | 2 << 5 | 5);
                    self.e(0xF860_7800 | 3 << 16 | 2 << 5 | 6);
                    self.e(0xF820_7800 | 3 << 16 | 2 << 5 | 5);
                    self.e(0xF820_7800 | 4 << 16 | 2 << 5 | 6);
                    return Ok(Ty::Unit);
                }
            }
        }
        if let Some(v) = self.var(&k) {
            if matches!(v.ty, Ty::Arr(..)) && !self.is(".") { return Err(Err { line, msg: format!("pass the array as a slice: `&{}` or `&mut {}`", k, k) }); }
            if v.ty.words() == 2 { self.load(1, v.off + 8); }
            if v.ty.words() > 0 && !matches!(v.ty, Ty::Arr(..)) { self.load(0, v.off); }
            return Ok(v.ty);
        }
        if let Some((_, Const::Val(t, v))) = self.consts.iter().find(|c| c.0 == k) { let (t, v) = (*t, *v); self.imm(0, v); return Ok(t); }
        Err(Err { line, msg: format!("cannot find value `{}` in this scope", k) })
    }

    fn call_(&mut self, k: &str, line: u32) -> R<Ty> {
        let usize_arg = |c: &mut C| -> R<()> { let l = c.line(); let t = c.expr(Some(Ty::Usize))?; c.want(Ty::Usize, t, l)?; c.need(")") };
        let Some(f) = self.funcs.iter().find(|f| f.0 == k).map(|f| f.1.clone()) else {
            match k {
                "__putc" => { usize_arg(self)?; let l = self.putc; self.bl(l); return Ok(Ty::Unit); }
                "__byte" => {
                    self.expr(None)?;
                    self.need(",")?;
                    self.push();
                    usize_arg(self)?;
                    self.pop(1);
                    self.e(0x3860_6820); // ldrb w0, [x1, x0]
                    return Ok(Ty::Usize);
                }
                "uptime_ms" => { self.need(")")?; self.imm(8, 5); self.e(0xD400_0001); return Ok(Ty::Usize); }
                "core_id" => { self.need(")")?; self.imm(8, 7); self.e(0xD400_0001); return Ok(Ty::Usize); }
                "sleep_ms" => { usize_arg(self)?; self.push(); let l = self.flush; self.bl(l); self.pop(0); self.imm(8, 8); self.e(0xD400_0001); return Ok(Ty::Unit); }
                _ => return Err(Err { line, msg: format!("cannot find function `{}` in this scope", k) }),
            }
        };
        let n = f.params.len();
        for (i, (_, t, _)) in f.params.iter().enumerate() {
            let l = self.line();
            if self.is(")") { return Err(Err { line, msg: format!("`{}` takes {} arguments but {} were supplied", k, n, i) }); }
            let g = self.expr(Some(*t))?;
            self.want(*t, g, l)?;
            if i + 1 < n { if !self.is(")") { self.need(",")?; } self.push_ty(*t); } else { self.eat(","); }
        }
        if !self.is(")") { return Err(Err { line, msg: format!("`{}` takes {} arguments but more were supplied", k, n) }); }
        self.p += 1;
        let mut r = f.params.iter().map(|p| p.1.words() as u32).sum::<u32>();
        for (i, (_, t, _)) in f.params.iter().enumerate().rev() {
            r -= t.words() as u32;
            if i + 1 == n { if t.words() == 2 { self.mov(r + 1, 1); } self.mov(r, 0); }
            else if t.words() == 2 { self.e(0xA8C1_03E0 | (r + 1) << 10 | r); self.depth -= 1; }
            else { self.pop(r); }
        }
        self.bl(f.label);
        Ok(f.ret)
    }

    fn macro_(&mut self, k: &str, line: u32) -> R<Ty> {
        self.need("(")?;
        match k {
            "print" | "println" => {
                if !self.is(")") { self.format(line)?; }
                if k == "println" { self.imm(0, 10); let l = self.putc; self.bl(l); }
                self.need(")")?;
                Ok(Ty::Unit)
            }
            "panic" | "unreachable" => {
                let p = self.p;
                self.imm(0, line as u64);
                self.call("__where");
                self.p = p;
                if self.is(")") { self.string(b"explicit panic"); self.imm(2, 0); self.imm(3, 0); self.call("__ps"); } else { self.format(line)?; }
                self.need(")")?;
                self.imm(0, 10);
                let (l, f) = (self.putc, self.flush);
                self.bl(l);
                self.bl(f);
                self.imm(0, 101);
                self.imm(8, 3);
                self.e(0xD400_0001);
                Ok(Ty::Never)
            }
            "assert" | "assert_eq" | "assert_ne" => {
                let a = self.expr(None)?;
                let stub = self.stub(line, 14);
                if k == "assert" { self.want(Ty::Bool, a, line)?; self.jump_if(false, stub); } else {
                    if a.words() != 1 { return Err(Err { line, msg: format!("cannot compare `{}`", a.name()) }); }
                    self.need(",")?;
                    self.push();
                    let at = self.code.len();
                    let b = self.expr(Some(a))?;
                    self.join(a, b, line)?;
                    self.operands(at);
                    self.cmp(0, 1);
                    self.bc(if k == "assert_eq" { NE } else { EQ }, stub);
                }
                self.eat(",");
                if !self.is(")") { return self.err("a message in assert! is not supported"); }
                self.p += 1;
                Ok(Ty::Unit)
            }
            _ => Err(Err { line, msg: format!("cannot find macro `{}`", k) }),
        }
    }

    /// The arguments of print!: everything is evaluated first, then printed piece by piece.
    fn format(&mut self, line: u32) -> R<()> {
        let T::Str(f) = self.t[self.p].0.clone() else { return self.err("print! needs a string in quotes first") };
        self.p += 1;
        let slot = self.slot;
        let mut args = Vec::new();
        while self.eat(",") {
            if self.is(")") { break; }
            let l = self.line();
            let t = self.expr(None)?;
            if t.words() == 0 || matches!(t, Ty::Slice(..)) { return Err(Err { line: l, msg: format!("`{}` cannot be printed", t.name()) }); }
            let off = self.take(t.words());
            for w in 0..t.words() { self.store(w as u32, off + w * 8); }
            args.push((t, off));
        }
        let (mut i, mut next, mut lit) = (0, 0, Vec::new());
        let bad = |m: String| -> R<()> { Err(Err { line, msg: m }) };
        while i <= f.len() {
            let c = f.get(i).copied().unwrap_or(0);
            if i < f.len() && c != b'{' && c != b'}' { lit.push(c); i += 1; continue; }
            if i < f.len() && f.get(i + 1) == Some(&c) { lit.push(c); i += 2; continue; }
            if !lit.is_empty() { self.string(&lit); self.imm(2, 0); self.imm(3, 0); self.call("__ps"); lit.clear(); }
            if i == f.len() { break; }
            let Some(end) = f[i..].iter().position(|&b| b == b'}').filter(|_| c == b'{') else { return bad("unmatched brace in the format string (write `{{` or `}}` for a real one)".into()) };
            let spec = String::from_utf8_lossy(&f[i + 1..i + end]).into_owned();
            i += end + 1;
            let (name, spec) = spec.split_once(':').unwrap_or((&spec, ""));
            let (flag, width) = match spec.as_bytes().first() { Some(b'<') => (1, &spec[1..]), Some(b'>') => (2, &spec[1..]), Some(b'0') => (3, &spec[1..]), Some(b'^') => (4, &spec[1..]), _ => (0, spec) };
            let width = if width.is_empty() || width == "?" { 0 } else { match width.parse::<u64>() { Ok(w) if w < 1000 => w, _ => return bad(format!("unsupported format `{{:{}}}`", spec)) } };
            let t = if name.is_empty() {
                let Some(&(t, off)) = args.get(next) else { return bad(format!("{} positional arguments in the format string, but there are {}", next + 1, args.len())) };
                next += 1;
                self.load(0, off);
                if t == Ty::Str { self.load(1, off + 8); }
                t
            } else {
                if self.var(name).is_none() && !self.consts.iter().any(|c| c.0 == name) { return bad(format!("cannot find value `{}` in this scope", name)); }
                let p = self.p;
                self.t.push((T::Eof, line)); // `name` looks at the next token; there is none
                self.p = self.t.len() - 2;
                let t = self.name(name.into(), line);
                self.t.pop();
                self.p = p;
                t?
            };
            match t {
                Ty::I64 | Ty::Lit => { self.imm(1, width); self.imm(2, flag); self.call("__pi"); }
                Ty::Usize | Ty::U32 => { self.imm(1, 0); self.imm(2, width); self.imm(3, flag); self.call("__pu"); }
                Ty::Str | Ty::Bool => {
                    if t == Ty::Bool {
                        let (no, end) = (self.label(), self.label());
                        self.cbz(0, no);
                        self.string(b"true");
                        self.b(end);
                        self.bind(no);
                        self.string(b"false");
                        self.bind(end);
                    }
                    self.imm(2, width);
                    self.imm(3, flag);
                    self.call("__ps");
                }
                _ => return bad(format!("`{}` cannot be printed", t.name())),
            }
        }
        if next < args.len() { return bad("argument never used in the format string".into()); }
        self.slot = slot;
        Ok(())
    }

    // ---- control flow ----
    fn condition(&mut self) -> R<()> { let l = self.line(); let t = self.expr(None)?; self.want(Ty::Bool, t, l) }

    fn if_(&mut self, want: Option<Ty>) -> R<Ty> {
        self.p += 1;
        if self.kw("let") { return self.err("`if let` is not supported"); }
        self.condition()?;
        let (no, end) = (self.label(), self.label());
        self.jump_if(false, no);
        let a = self.block(want)?;
        let line = self.line();
        if !self.eat_kw("else") { self.bind(no); self.want(Ty::Unit, a, line)?; return Ok(Ty::Unit); }
        if a != Ty::Never { self.b(end); }
        self.bind(no);
        self.nest += 1;
        if self.nest > 60 { return self.err("nested too deeply"); }
        let b = if self.kw("if") { self.if_(want)? } else { self.block(want)? };
        self.nest -= 1;
        self.bind(end);
        self.join(a, b, line)
    }

    fn match_(&mut self, want: Option<Ty>) -> R<Ty> {
        self.p += 1;
        let line = self.line();
        let t = self.expr(None)?;
        if !t.int() { return Err(Err { line, msg: format!("`match` works on integers here, not on `{}`", t.name()) }); }
        let slot = self.slot;
        let off = self.take(1);
        self.store(0, off);
        self.need("{")?;
        let end = self.label();
        let (mut out, mut all) = (Ty::Never, false);
        while !self.eat("}") {
            let (hit, next) = (self.label(), self.label());
            let line = self.line();
            if self.eat_kw("_") { all = true; } else {
                self.eat("|");
                loop {
                    let a = self.const_expr(4)?;
                    self.want(if t == Ty::Lit { Ty::I64 } else { t }, a.0, line)?;
                    self.load(0, off);
                    self.imm(1, a.1);
                    self.cmp(0, 1);
                    if self.is("..=") || self.is("..") {
                        let inc = self.is("..=");
                        self.p += 1;
                        let b = self.const_expr(4)?;
                        self.want(if t == Ty::Lit { Ty::I64 } else { t }, b.0, line)?;
                        let (s, no) = (t != Ty::Usize, self.label());
                        self.bc(if s { LT } else { LO }, no);
                        self.imm(1, b.1);
                        self.cmp(0, 1);
                        self.bc(match (s, inc) { (true, true) => LE, (true, false) => LT, (false, true) => LS, _ => LO }, hit);
                        self.bind(no);
                    } else { self.bc(EQ, hit); }
                    if !self.eat("|") { break; }
                }
                self.b(next);
            }
            if self.kw("if") { return self.err("`if` in a match arm is not supported"); }
            self.need("=>")?;
            self.bind(hit);
            let block = self.is("{");
            let l = self.line();
            // an assignment is allowed as an arm, like in Rust
            let g = if block { self.block(want)? } else if self.assignment()? { Ty::Unit } else { self.expr(want)? };
            out = self.join(out, g, l)?;
            if g != Ty::Never { self.b(end); }
            self.bind(next);
            if !self.eat(",") && !block && !self.is("}") { self.need(",")?; }
        }
        if !all { return Err(Err { line, msg: "non-exhaustive patterns: add a `_ => ...` arm".into() }); }
        self.bind(end);
        self.slot = slot;
        Ok(out)
    }

    fn loop_(&mut self, name: Option<String>) -> R<Ty> {
        let kind = self.ident()?;
        let (brk, cont) = (self.label(), self.label());
        let lp = Loop { name, brk, cont, depth: self.depth, ty: Ty::Never, value: kind == "loop" };
        let (slot, vars) = (self.slot, self.vars.len());
        let mut out = Ty::Unit;
        match kind.as_str() {
            "loop" => {
                self.bind(cont);
                self.loops.push(lp);
                let l = self.line();
                let t = self.block(None)?;
                self.want(Ty::Unit, t, l)?;
                self.b(cont);
                out = self.loops.pop().unwrap().ty;
            }
            "while" => {
                self.bind(cont);
                if self.kw("let") { return self.err("`while let` is not supported"); }
                self.condition()?;
                self.jump_if(false, brk);
                self.loops.push(lp);
                let l = self.line();
                let t = self.block(None)?;
                self.want(Ty::Unit, t, l)?;
                self.b(cont);
                self.loops.pop();
            }
            _ => {
                let var = self.ident()?;
                if !self.eat_kw("in") { return self.err(format!("expected `in`, found {}", self.show())); }
                // (a..b).rev() and (a..b).step_by(n)
                let mut adapter = "";
                if self.is("(") {
                    let c = self.close(self.p);
                    if self.is_at(c, ".") { match self.t.get(c + 1) { Some((T::Id(m), _)) if m == "rev" => adapter = "rev", Some((T::Id(m), _)) if m == "step_by" => adapter = "step_by", _ => {} } }
                    if !adapter.is_empty() { self.p += 1; }
                }
                let line = self.line();
                let a = self.expr(None)?;
                let off = self.take(4); // current, end, more, step
                self.store(0, off);
                let inc = self.eat("..=");
                if !inc && !self.eat("..") { return Err(Err { line, msg: "`for` works on ranges here: `for i in 0..n`".into() }); }
                let b = self.expr(if a == Ty::Lit { None } else { Some(a) })?;
                self.store(0, off + 8);
                let t = match self.join(a, b, line)? { Ty::Lit => Ty::I64, t => t };
                if !t.int() { return Err(Err { line, msg: format!("cannot count with `{}`", t.name()) }); }
                if !adapter.is_empty() {
                    self.need(")")?;
                    self.p += 2;
                    self.need("(")?;
                    if adapter == "step_by" {
                        let l = self.line();
                        let s = self.expr(Some(Ty::Usize))?;
                        self.want(Ty::Usize, s, l)?;
                        self.store(0, off + 24);
                        let z = self.stub(l, 13);
                        self.cbz(0, z);
                    }
                    self.need(")")?;
                }
                let s = t == Ty::I64;
                if inc {
                    self.load(0, off);
                    self.load(1, off + 8);
                    self.cmp(0, 1);
                    self.cset(if s { LE } else { LS });
                    self.store(0, off + 16);
                }
                self.bind(cont);
                let at = self.take(1);
                if inc { self.load(0, off + 16); self.cbz(0, brk); }
                self.load(0, off);
                self.load(1, off + 8);
                if !inc { self.cmp(0, 1); self.bc(if s { GE } else { HS }, brk); }
                if inc && adapter != "step_by" { self.cmp(0, 1); self.e(0x9A9F_07E0 | EQ << 12 | 2); self.store(2, off + 16); } // more = current != end
                match adapter {
                    "rev" => {
                        if inc { self.store(1, at); }
                        self.e(0xD100_0421); // sub x1, x1, #1
                        if !inc { self.store(1, at); }
                        self.store(1, off + 8);
                    }
                    "step_by" => {
                        self.store(0, at);
                        self.load(3, off + 24);
                        self.rrr(0xCB00_0000, 2, 1, 0); // distance left
                        self.cmp(2, 3);
                        if inc { self.e(0x9A9F_07E0 | LO << 12 | 4); self.store(4, off + 16); self.rrr(0x8B00_0000, 0, 0, 3); }
                        else { self.rrr(0x8B00_0000, 0, 0, 3); self.rrr(0x9A80_0000 | HI << 12, 0, 0, 1); } // past the end: stop there
                        self.store(0, off);
                    }
                    _ => { self.store(0, at); self.e(0x9100_0400); self.store(0, off); }
                }
                self.vars.push(Var { name: var, ty: t, mutable: false, off: at });
                self.loops.push(lp);
                let l = self.line();
                let t = self.block(None)?;
                self.want(Ty::Unit, t, l)?;
                self.b(cont);
                self.loops.pop();
            }
        }
        self.bind(brk);
        self.slot = slot;
        self.vars.truncate(vars);
        Ok(out)
    }
}

pub fn describe(o: &Output) -> String { format!("{} functions, {} instructions, {} bytes", o.functions, o.instructions, o.elf.len()).to_string() }
