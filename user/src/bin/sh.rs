#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

// The shell: an ordinary program. Pipes, redirection, jobs, variables, scripts, and a line editor with live colours,
// suggestions from the history, Tab completion and Ctrl-R search.
use alloc::{boxed::Box, format, string::{String, ToString}, vec::Vec};

// ---- language ----
#[derive(Clone, Debug, PartialEq)]
enum Part { Lit(String), Var(String), Cmd(String), Math(String) }
type Word = Vec<(Part, bool)>; // bool: in quotes, so not split and no wildcards
#[derive(Clone, Debug, PartialEq)]
enum Tok { W(Word), Op(&'static str) }
#[derive(Clone, Default)]
struct Cmd { words: Vec<Word>, input: Option<Word>, output: Option<(Word, bool)> }
#[derive(Clone)]
enum Node {
    Pipe(Vec<Cmd>), Not(Box<Node>), Time(Box<Node>), And(Box<Node>, Box<Node>), Or(Box<Node>, Box<Node>), Seq(Vec<Node>), Bg(String),
    If(Vec<(Node, Node)>, Option<Box<Node>>), While(Box<Node>, Box<Node>), For(String, Vec<Word>, Box<Node>),
}
enum Bad { More, Msg(String) }
type P<T> = Result<T, Bad>;
fn bad<T>(m: impl ToString) -> P<T> { Err(Bad::Msg(m.to_string())) }

/// Text up to the matching closing parenthesis; `i` is just after the opening one.
fn until_paren(s: &[u8], mut i: usize) -> P<usize> {
    let mut d = 1;
    while i < s.len() { match s[i] { b'(' => d += 1, b')' => { d -= 1; if d == 0 { return Ok(i); } } _ => {} } i += 1; }
    Err(Bad::More)
}
fn dollar(src: &str, i: &mut usize) -> P<Part> {
    let s = src.as_bytes();
    let at = *i + 1;
    if s.get(at) == Some(&b'(') {
        let e = until_paren(s, at + 1)?;
        *i = e + 1;
        if s.get(at + 1) == Some(&b'(') && s[e - 1] == b')' { return Ok(Part::Math(src[at + 2..e - 1].into())); }
        return Ok(Part::Cmd(src[at + 1..e].into()));
    }
    if s.get(at) == Some(&b'{') { let Some(e) = src[at..].find('}') else { return Err(Bad::More) }; *i = at + e + 1; return Ok(Part::Var(src[at + 1..at + e].into())); }
    let mut e = at;
    if s.get(at).is_some_and(|c| b"?#@$".contains(c) || c.is_ascii_digit()) { e += 1; } else { while e < s.len() && (s[e].is_ascii_alphanumeric() || s[e] == b'_') { e += 1; } }
    *i = e;
    Ok(if e == at { Part::Lit("$".into()) } else { Part::Var(src[at..e].into()) })
}

const OPS: [&str; 11] = ["&&", "||", ">>", ";", "&", "|", "<", ">", "(", ")", "\n"];
fn lex(src: &str) -> P<Vec<Tok>> {
    let s = src.as_bytes();
    let mut t = Vec::new();
    let mut w: Option<Word> = None;
    let mut i = 0;
    fn lit(w: &mut Option<Word>, c: &str, q: bool) {
        let w = w.get_or_insert_with(Vec::new);
        if let Some((Part::Lit(l), k)) = w.last_mut() { if *k == q { l.push_str(c); return; } }
        w.push((Part::Lit(c.into()), q));
    }
    while i < s.len() {
        let c = s[i];
        if c == b'\\' { if i + 1 >= s.len() { return Err(Bad::More); } if s[i + 1] != b'\n' { lit(&mut w, &src[i + 1..i + 2], true); } i += 2; continue; }
        if c == b'#' && w.is_none() { while i < s.len() && s[i] != b'\n' { i += 1; } continue; }
        if c == b'\'' { let Some(e) = src[i + 1..].find('\'') else { return Err(Bad::More) }; lit(&mut w, &src[i + 1..i + 1 + e], true); i += e + 2; continue; }
        if c == b'"' {
            i += 1;
            lit(&mut w, "", true);
            loop {
                match s.get(i) {
                    None => return Err(Bad::More),
                    Some(b'"') => { i += 1; break; }
                    Some(b'\\') if s.get(i + 1).is_some_and(|c| b"\"\\$".contains(c)) => { lit(&mut w, &src[i + 1..i + 2], true); i += 2; }
                    Some(b'$') => { let p = dollar(src, &mut i)?; w.get_or_insert_with(Vec::new).push((p, true)); }
                    Some(_) => { lit(&mut w, &src[i..i + 1], true); i += 1; }
                }
            }
            continue;
        }
        if c == b'$' { let p = dollar(src, &mut i)?; w.get_or_insert_with(Vec::new).push((p, false)); continue; }
        if let Some(o) = OPS.iter().find(|o| s[i..].starts_with(o.as_bytes())) { if let Some(x) = w.take() { t.push(Tok::W(x)); } t.push(Tok::Op(o)); i += o.len(); continue; }
        if c.is_ascii_whitespace() { if let Some(x) = w.take() { t.push(Tok::W(x)); } i += 1; continue; }
        if !c.is_ascii() { return bad("only plain ASCII text is supported"); }
        lit(&mut w, &src[i..i + 1], false);
        i += 1;
    }
    if let Some(x) = w { t.push(Tok::W(x)); }
    Ok(t)
}

struct Parser { t: Vec<Tok>, p: usize, depth: usize }
fn plain(w: &Word) -> Option<&str> { match &w[..] { [(Part::Lit(l), false)] => Some(l), _ => None } }
impl Parser {
    fn word(&self) -> Option<&str> { match self.t.get(self.p) { Some(Tok::W(w)) => plain(w), _ => None } }
    fn op(&self, o: &str) -> bool { matches!(self.t.get(self.p), Some(Tok::Op(x)) if *x == o) }
    fn newlines(&mut self) { while self.op("\n") || self.op(";") { self.p += 1; } }
    fn need(&mut self, k: &str) -> P<()> {
        self.newlines();
        if self.p >= self.t.len() { return Err(Bad::More); }
        if self.word() != Some(k) { return bad(format!("expected `{}`", k)); }
        self.p += 1;
        Ok(())
    }
    /// Commands until one of the closing words (which is not consumed).
    fn list(&mut self, ends: &[&str]) -> P<Node> {
        self.depth += 1;
        if self.depth > 20 { return bad("nested too deeply"); }
        let mut v = Vec::new();
        loop {
            self.newlines();
            if self.p >= self.t.len() { if ends.is_empty() { break; } return Err(Bad::More); }
            if self.word().is_some_and(|w| ends.contains(&w)) { break; }
            let at = self.p;
            let n = self.and_or()?;
            if self.op("&") { let text = show(&self.t[at..self.p]); self.p += 1; v.push(Node::Bg(text)); continue; }
            v.push(n);
            if self.p < self.t.len() && !self.op(";") && !self.op("\n") { return bad("unexpected text after the command"); }
        }
        self.depth -= 1;
        Ok(if v.len() == 1 { v.pop().unwrap() } else { Node::Seq(v) })
    }
    fn and_or(&mut self) -> P<Node> {
        let mut l = self.pipeline()?;
        loop {
            let and = self.op("&&");
            if !and && !self.op("||") { return Ok(l); }
            self.p += 1;
            while self.op("\n") { self.p += 1; }
            if self.p >= self.t.len() { return Err(Bad::More); }
            let r = self.pipeline()?;
            l = if and { Node::And(Box::new(l), Box::new(r)) } else { Node::Or(Box::new(l), Box::new(r)) };
        }
    }
    fn pipeline(&mut self) -> P<Node> {
        match self.word() {
            Some("!") => { self.p += 1; return Ok(Node::Not(Box::new(self.pipeline()?))); }
            Some("time") => { self.p += 1; return Ok(Node::Time(Box::new(self.pipeline()?))); }
            Some("if") => {
                self.p += 1;
                let mut arms = Vec::new();
                loop {
                    let c = self.list(&["then"])?;
                    self.need("then")?;
                    arms.push((c, self.list(&["elif", "else", "fi"])?));
                    match self.word() {
                        Some("elif") => self.p += 1,
                        Some("else") => { self.p += 1; let e = self.list(&["fi"])?; self.p += 1; return Ok(Node::If(arms, Some(Box::new(e)))); }
                        _ => { self.p += 1; return Ok(Node::If(arms, None)); }
                    }
                }
            }
            Some("while") => { self.p += 1; let c = self.list(&["do"])?; self.need("do")?; let b = self.list(&["done"])?; self.p += 1; return Ok(Node::While(Box::new(c), Box::new(b))); }
            Some("for") => {
                self.p += 1;
                let Some(v) = self.word().map(String::from) else { return bad("for <name> in <words>; do ...; done") };
                self.p += 1;
                self.need("in")?;
                let mut words = Vec::new();
                while let Some(Tok::W(w)) = self.t.get(self.p) { words.push(w.clone()); self.p += 1; }
                self.need("do")?;
                let b = self.list(&["done"])?;
                self.p += 1;
                return Ok(Node::For(v, words, Box::new(b)));
            }
            Some(k @ ("then" | "do" | "done" | "fi" | "else" | "elif")) => return bad(format!("unexpected `{}`", k)),
            _ => {}
        }
        let mut v = Vec::new();
        loop {
            let mut c = Cmd::default();
            loop {
                match self.t.get(self.p) {
                    Some(Tok::W(w)) => { c.words.push(w.clone()); self.p += 1; }
                    Some(Tok::Op(o @ ("<" | ">" | ">>"))) => {
                        self.p += 1;
                        let Some(Tok::W(w)) = self.t.get(self.p) else { return bad(format!("a file name must follow `{}`", o)) };
                        if *o == "<" { c.input = Some(w.clone()); } else { c.output = Some((w.clone(), *o == ">>")); }
                        self.p += 1;
                    }
                    _ => break,
                }
            }
            if c.words.is_empty() { return if self.p >= self.t.len() && !v.is_empty() { Err(Bad::More) } else { bad("a command is missing here") }; }
            v.push(c);
            if !self.op("|") { return Ok(Node::Pipe(v)); }
            self.p += 1;
            while self.op("\n") { self.p += 1; }
        }
    }
}
fn parse(s: &str) -> P<Node> { Parser { t: lex(s)?, p: 0, depth: 0 }.list(&[]) }

/// Tokens back to text (for background jobs, which run in a second shell).
fn show(t: &[Tok]) -> String {
    let mut o = String::new();
    for t in t {
        match t {
            Tok::Op(x) => o += x,
            Tok::W(w) => for (p, q) in w {
                let s = match p { Part::Lit(l) if *q => { o += "'"; o += &l.replace('\'', "'\\''"); o += "'"; continue; } Part::Lit(l) => l.clone(), Part::Var(v) => format!("${{{}}}", v), Part::Cmd(c) => format!("$({})", c), Part::Math(m) => format!("$(({}))", m) };
                if *q { o += "\""; o += &s; o += "\""; } else { o += &s; }
            },
        }
        o.push(' ');
    }
    o.trim_end().into()
}

/// $(( ... ))
fn math(s: &str, get: &dyn Fn(&str) -> String) -> Result<i64, String> {
    struct M<'a> { s: &'a [u8], i: usize, get: &'a dyn Fn(&str) -> String, d: usize }
    impl M<'_> {
        fn ws(&mut self) { while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) { self.i += 1; } }
        fn go(&mut self, min: u8) -> Result<i64, String> {
            self.d += 1;
            if self.d > 40 { return Err("arithmetic nested too deeply".into()); }
            self.ws();
            let b = self.i;
            let mut l = match self.s.get(self.i) {
                Some(b'(') => { self.i += 1; let v = self.go(0)?; self.ws(); if self.s.get(self.i) != Some(&b')') { return Err("`)` missing".into()); } self.i += 1; v }
                Some(b'-') => { self.i += 1; self.go(9)?.wrapping_neg() }
                Some(c) if c.is_ascii_alphanumeric() || *c == b'_' || *c == b'$' => {
                    self.i += 1;
                    while self.s.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') { self.i += 1; }
                    let w = core::str::from_utf8(&self.s[b..self.i]).unwrap_or("");
                    let v = if w.as_bytes()[0].is_ascii_digit() { w.to_string() } else { (self.get)(w.trim_start_matches('$')) };
                    if v.is_empty() { 0 } else { v.trim().parse().map_err(|_| format!("`{}` is not a number", v))? }
                }
                _ => return Err("bad arithmetic".into()),
            };
            loop {
                self.ws();
                let r = &self.s[self.i..];
                let Some((o, p)) = [("==", 1), ("!=", 1), ("<=", 2), (">=", 2), ("<", 2), (">", 2), ("+", 4), ("-", 4), ("*", 5), ("/", 5), ("%", 5)].into_iter().find(|o: &(&str, u8)| r.starts_with(o.0.as_bytes())) else { break };
                if p < min { break; }
                self.i += o.len();
                let r = self.go(p + 1)?;
                l = match o { "==" => (l == r) as i64, "!=" => (l != r) as i64, "<=" => (l <= r) as i64, ">=" => (l >= r) as i64, "<" => (l < r) as i64, ">" => (l > r) as i64, "+" => l.wrapping_add(r), "-" => l.wrapping_sub(r), "*" => l.wrapping_mul(r),
                    _ if r == 0 => return Err("division by zero".into()), "/" => l.wrapping_div(r), _ => l.wrapping_rem(r) };
            }
            self.d -= 1;
            Ok(l)
        }
    }
    let mut m = M { s: s.as_bytes(), i: 0, get, d: 0 };
    let v = m.go(0)?;
    if m.i < s.len() { return Err("bad arithmetic".into()); }
    Ok(v)
}

fn wild(p: &[u8], s: &[u8]) -> bool {
    match p.first() { None => s.is_empty(), Some(b'*') => (0..=s.len()).any(|i| wild(&p[1..], &s[i..])), Some(b'?') => !s.is_empty() && wild(&p[1..], &s[1..]), Some(c) => s.first() == Some(c) && wild(&p[1..], &s[1..]) }
}

// ---- running things ----
struct Job { n: usize, group: usize, pids: Vec<usize>, text: String, stopped: bool }
struct Sh { vars: Vec<(String, String)>, args: Vec<String>, last: i64, jobs: Vec<Job>, history: Vec<String>, interactive: bool, quit: Option<i64>, interrupted: bool, text: String }
enum Sink<'a> { Mine, Take(&'a mut Vec<u8>) }

const BUILTINS: [&str; 18] = ["help", "echo", "jobs", "fg", "bg", "kill", "history", "clear", "reboot", "exit", "test", "[", "true", "false", "set", "source", "time", "ver"];

impl Sh {
    fn get(&self, n: &str) -> String {
        match n {
            "?" => self.last.to_string(), "#" => self.args.len().saturating_sub(1).to_string(), "@" => self.args.iter().skip(1).cloned().collect::<Vec<_>>().join(" "), "$" => getpid().to_string(),
            _ => if let Ok(i) = n.parse::<usize>() { self.args.get(i).cloned().unwrap_or_default() } else { self.vars.iter().find(|v| v.0 == n).map(|v| v.1.clone()).unwrap_or_default() },
        }
    }
    fn set(&mut self, n: &str, v: String) { match self.vars.iter_mut().find(|x| x.0 == n) { Some(x) => x.1 = v, None => self.vars.push((n.into(), v)) } }

    fn expand(&mut self, w: &Word) -> Result<Vec<String>, String> {
        let mut out: Vec<(String, bool)> = Vec::new(); // text, has wildcards
        let mut open = false;
        for (p, q) in w {
            let s = match p {
                Part::Lit(l) => {
                    if !open { out.push((String::new(), false)); open = true; }
                    let o = out.last_mut().unwrap();
                    if !q && l.contains(['*', '?']) { o.1 = true; }
                    o.0 += l;
                    continue;
                }
                Part::Var(v) => self.get(v),
                Part::Math(m) => { let m = m.clone(); math(&m, &|n| self.get(n))?.to_string() }
                Part::Cmd(c) => {
                    let mut o = Vec::new();
                    match parse(c) { Ok(n) => { self.last = self.run(&n, &mut Sink::Take(&mut o)); } Err(Bad::Msg(m)) => return Err(m), Err(Bad::More) => return Err("unfinished command in $( )".into()) }
                    String::from_utf8_lossy(&o).trim_end_matches('\n').into()
                }
            };
            if *q { if !open { out.push((String::new(), false)); open = true; } out.last_mut().unwrap().0 += &s; continue; }
            if s.starts_with(|c: char| c.is_whitespace()) { open = false; }
            for (i, x) in s.split_whitespace().enumerate() {
                if i > 0 || !open { out.push((String::new(), false)); }
                open = true;
                out.last_mut().unwrap().0 += x;
            }
            if s.ends_with(|c: char| c.is_whitespace()) { open = false; }
        }
        let mut r = Vec::new();
        for (s, g) in out {
            if !g { r.push(s); continue; }
            let m: Vec<String> = list().into_iter().map(|f| f.1).filter(|f| wild(s.as_bytes(), f.as_bytes()) && (s.contains('/') || !f.contains('/')) && (s.starts_with('.') || !f.starts_with('.'))).collect();
            if m.is_empty() { r.push(s); } else { r.extend(m); }
        }
        Ok(r)
    }

    fn check_keys(&mut self) { // Ctrl-C while no program runs (a loop of built-ins)
        if self.interactive { let mut b = [0u8; 32]; let n = poll_keys(&mut b); if b[..n].contains(&3) { self.interrupted = true; } }
    }

    fn run(&mut self, n: &Node, out: &mut Sink) -> i64 {
        if self.quit.is_some() || self.interrupted { return self.last; }
        let r = match n {
            Node::Seq(v) => { let mut r = self.last; for n in v { r = self.run(n, out); self.last = r; } r }
            Node::And(a, b) => { let r = self.run(a, out); self.last = r; if r == 0 { self.run(b, out) } else { r } }
            Node::Or(a, b) => { let r = self.run(a, out); self.last = r; if r != 0 { self.run(b, out) } else { r } }
            Node::Not(a) => (self.run(a, out) == 0) as i64,
            Node::Time(a) => { let t = uptime_ms(); let r = self.run(a, out); let t = uptime_ms() - t; eprintln!("\x1b[90m{}.{:03} s\x1b[0m", t / 1000, t % 1000); r }
            Node::If(arms, other) => {
                for (c, b) in arms { if self.run(c, out) == 0 { return self.run(b, out); } }
                match other { Some(e) => self.run(e, out), None => 0 }
            }
            Node::While(c, b) => { let mut r = 0; while !self.interrupted && self.quit.is_none() && self.run(c, out) == 0 { r = self.run(b, out); self.last = r; self.check_keys(); } r }
            Node::For(v, words, b) => {
                let mut all = Vec::new();
                for w in words { match self.expand(w) { Ok(x) => all.extend(x), Err(m) => { eprintln!("sh: {}", m); return 2; } } }
                let mut r = 0;
                for x in all { if self.interrupted || self.quit.is_some() { break; } self.set(v, x); r = self.run(b, out); self.last = r; self.check_keys(); }
                r
            }
            Node::Bg(text) => self.background(text),
            Node::Pipe(c) => self.pipeline(c, out),
        };
        self.last = r;
        r
    }

    /// One plain program runs directly, anything else in a second shell.
    fn background(&mut self, text: &str) -> i64 {
        let simple = match parse(text) { Ok(Node::Pipe(c)) if c.len() == 1 && c[0].input.is_none() && c[0].output.is_none() => Some(c[0].clone()), _ => None };
        let mut r = None;
        if let Some(c) = simple {
            let mut w = Vec::new();
            for x in &c.words { match self.expand(x) { Ok(x) => w.extend(x), Err(m) => { eprintln!("sh: {}", m); return 2; } } }
            if let Some((cmd, a)) = w.split_first() { if !BUILTINS.contains(&cmd.as_str()) && !cmd.contains('=') { r = Some((cmd.clone(), self.start(cmd, a, 0, 0, 1))); } }
        }
        // the second shell must see the same variables
        let (name, r) = r.unwrap_or_else(|| {
            let vars: String = self.vars.iter().map(|(k, v)| format!("{}='{}'; ", k, v.replace('\'', "'\\''"))).collect();
            (String::from("sh"), spawn_io("bin/sh", &format!("-c\x1f{}{}", vars, text), 0, 0, 1))
        });
        match r {
            Ok(pid) => {
                let n = self.jobs.iter().map(|j| j.n).max().unwrap_or(0) + 1;
                if self.interactive { eprintln!("[{}] {} started ({})", n, name, pid); }
                self.jobs.push(Job { n, group: pid, pids: alloc::vec![pid], text: text.into(), stopped: false });
                0
            }
            Err(e) => { self.complain(&name, e); 127 }
        }
    }
    fn complain(&self, cmd: &str, e: i64) { if e == -2 { eprintln!("{}: not found", cmd); } else { eprintln!("{}: {}", cmd, why(e)); } }

    fn start(&self, cmd: &str, args: &[String], input: usize, output: usize, group: usize) -> Result<usize, i64> {
        let path = if let Some(p) = cmd.strip_prefix("./") { String::from(p) } else if cmd.contains('/') { cmd.into() } else { format!("bin/{}", cmd) };
        if path.ends_with(".sh") { let mut a = alloc::vec![path]; a.extend(args.iter().cloned()); return spawn_io("bin/sh", &join(&a), input, output, group); }
        spawn_io(&path, &join(args), input, output, group)
    }

    fn pipeline(&mut self, cmds: &[Cmd], out: &mut Sink) -> i64 {
        let mut all: Vec<Vec<String>> = Vec::new();
        for c in cmds { let mut w = Vec::new(); for x in &c.words { match self.expand(x) { Ok(x) => w.extend(x), Err(m) => { eprintln!("sh: {}", m); return 2; } } } all.push(w); }
        // name=value ...
        if let ([c], [(Part::Lit(l), false), rest @ ..]) = (cmds, &cmds[0].words[0][..]) {
            if let Some((n, v)) = l.split_once('=') {
                if !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !n.as_bytes()[0].is_ascii_digit() && c.words.len() == 1 {
                    let mut w: Word = alloc::vec![(Part::Lit(v.into()), true)];
                    w.extend(rest.iter().map(|(p, _)| (p.clone(), true)));
                    let v = match self.expand(&w) { Ok(v) => v.concat(), Err(m) => { eprintln!("sh: {}", m); return 2; } };
                    self.set(n, v);
                    return 0;
                }
            }
        }
        let last = cmds.len() - 1;
        let to = match &cmds[last].output { Some((w, add)) => match self.expand(w) { Ok(v) if v.len() == 1 => Some((v[0].clone(), *add)), _ => { eprintln!("sh: bad file name after `>`"); return 2; } }, None => None };
        let mut taken = Vec::new();
        let take = to.is_some() || matches!(out, Sink::Take(_));
        let (mut pids, mut group, mut code, mut prev, mut end) = (Vec::new(), if self.interactive { 1 } else { 0 }, 0, 0usize, 0usize);
        for (i, (c, w)) in cmds.iter().zip(&all).enumerate() {
            if c.output.is_some() && i < last { eprintln!("sh: `>` only works at the end of a pipe"); code = 2; break; }
            let mut input = prev;
            if let Some(f) = &c.input {
                let d = match self.expand(f) { Ok(v) if v.len() == 1 => read_file(&v[0]).map_err(|e| format!("{}: {}", v[0], why(e))), _ => Err("bad file name after `<`".into()) };
                match (d, pipe()) { (Ok(d), Ok(p)) => { pipe_fill(p, &d); pipe_close_write(p); if prev != 0 { pipe_close(prev); } input = p; } (Err(m), _) => { eprintln!("sh: {}", m); code = 1; break; } _ => { eprintln!("sh: too many pipes"); code = 1; break; } }
            }
            let Some((cmd, args)) = w.split_first() else { code = 0; continue };
            if BUILTINS.contains(&cmd.as_str()) {
                let mut o = String::new();
                code = self.builtin(cmd, args, &mut o);
                if input != 0 { pipe_close(input); }
                prev = 0;
                if i < last { if let Ok(p) = pipe() { pipe_fill(p, o.as_bytes()); pipe_close_write(p); prev = p; } }
                else if take { taken.extend_from_slice(o.as_bytes()); } else { write_all(o.as_bytes()); }
                continue;
            }
            let output = if i < last || take { match pipe() { Ok(p) => p, Err(_) => { eprintln!("sh: too many pipes"); code = 1; break; } } } else { 0 };
            match self.start(cmd, args, input, output, group) {
                Ok(p) => { if group == 1 { group = p; } pids.push(p); if self.interactive && pids.len() == 1 { foreground_job(p, !take); } code = 0; }
                Err(e) => { self.complain(cmd, e); code = 127; }
            }
            if input != 0 { pipe_close(input); }
            if output != 0 { pipe_close_write(output); }
            prev = if i < last { output } else { end = output; 0 };
        }
        if prev != 0 { pipe_close(prev); }
        if end != 0 {
            let mut b = alloc::vec![0u8; 16384];
            loop { let n = pipe_read(end, &mut b); if n == 0 { break; } taken.extend_from_slice(&b[..n]); if taken.len() > 8 << 20 { eprintln!("sh: more than 8 MB of output"); break; } }
            pipe_close(end);
        }
        if !pids.is_empty() {
            let failed = code;
            code = self.wait_for(Job { n: 0, group, pids, text: String::new(), stopped: false });
            if failed != 0 { code = failed; }
            if self.interactive && code != 0 && code != 141 && failed == 0 && code != 148 { let c = all[last].first().cloned().unwrap_or_default(); if code == 130 { self.interrupted = true; } eprintln!("\x1b[90m[{} ended with code {}]\x1b[0m", c, code); }
        }
        if let Some((f, add)) = to {
            if code == 130 { return code; }
            let mut d = if add { read_file(&f).unwrap_or_default() } else { Vec::new() };
            d.extend(taken);
            if let Err(e) = write_file(&f, &d) { eprintln!("sh: {}: {}", f, why(e)); return 1; }
        } else if let Sink::Take(o) = out { o.extend(taken); }
        code
    }

    /// Wait for a job in the foreground. Ctrl-Z puts it in the list instead.
    fn wait_for(&mut self, mut j: Job) -> i64 {
        let mut code = 0;
        while let Some(&p) = j.pids.first() {
            let r = wait_or_stop(p);
            if r == STOPPED && self.interactive {
                foreground_job(0, false);
                if j.n == 0 { j.n = self.jobs.iter().map(|j| j.n).max().unwrap_or(0) + 1; j.text = self.text.clone(); }
                j.stopped = true;
                eprintln!("\n[{}] stopped   {}   \x1b[90m(fg or bg to continue)\x1b[0m", j.n, j.text);
                self.jobs.push(j);
                return 148;
            }
            code = r;
            j.pids.remove(0);
        }
        if self.interactive { foreground_job(0, false); }
        code
    }

    fn reap(&mut self) {
        for mut j in core::mem::take(&mut self.jobs) {
            let mut code = 0;
            j.pids.retain(|&p| match try_wait(p) { None => true, Some(c) => { code = c; false } });
            if j.pids.is_empty() { if self.interactive { eprintln!("\x1b[90m[{}] {}   {}\x1b[0m", j.n, if code == 0 { "done".into() } else { format!("ended with code {}", code) }, j.text); } } else { self.jobs.push(j); }
        }
    }

    fn builtin(&mut self, cmd: &str, a: &[String], o: &mut String) -> i64 {
        let arg = a.first().map(|s| s.as_str()).unwrap_or("");
        let job = |s: &Sh| { let n = arg.trim_start_matches('%').parse::<usize>().ok(); s.jobs.iter().rposition(|j| n.is_none_or(|n| j.n == n)) };
        match cmd {
            "help" => {
                let p: Vec<String> = list().into_iter().filter_map(|f| f.1.strip_prefix("bin/").map(String::from)).collect();
                *o += &format!("\x1b[1mprograms\x1b[0m   {}\n\x1b[1mbuilt in\x1b[0m   {}\n", p.join(" "), BUILTINS.join(" "));
                *o += "\x1b[1msyntax\x1b[0m     a | b   a > file   a >> file   a < file   a && b   a || b   a ; b   a &   name=value $name $(cmd) $((1+2)) *.rs\n";
                *o += "           if c; then ...; else ...; fi    while c; do ...; done    for x in 1 2 3; do ...; done    file.sh args\n";
                *o += "\x1b[1mkeys\x1b[0m       Tab completes, Right accepts the grey suggestion, Up/Down history, Ctrl-R search, Ctrl-C stop, Ctrl-Z pause\n";
                0
            }
            "echo" => { let n = arg == "-n"; *o += &a[n as usize..].join(" "); if !n { o.push('\n'); } 0 }
            "jobs" => { for j in &self.jobs { *o += &format!("[{}] {}   {}\n", j.n, if j.stopped { "stopped" } else { "running" }, j.text); } 0 }
            "fg" | "bg" => {
                let Some(i) = job(self) else { eprintln!("{}: no such job", cmd); return 1 };
                self.jobs[i].stopped = false;
                eprintln!("{}", self.jobs[i].text);
                let g = self.jobs[i].group;
                if cmd == "bg" { cont(g); return 0; }
                let j = self.jobs.remove(i);
                foreground_job(g, true);
                cont(g);
                self.wait_for(j)
            }
            "kill" => {
                let ok = if arg.starts_with('%') { job(self).map(|i| { let g = self.jobs[i].group; cont(g); kill_group(g) }).unwrap_or(false) } else { arg.parse().map(|p| { let k = kill(p); if k { cont(p); } k }).unwrap_or(false) };
                if !ok { eprintln!("kill: no such program"); }
                !ok as i64
            }
            "history" => { for (i, h) in self.history.iter().enumerate() { *o += &format!("{:>4}  {}\n", i + 1, h); } 0 }
            "clear" => { *o += "\x1b[2J\x1b[H"; 0 }
            "reboot" => { reboot(); 0 }
            "exit" => { self.quit = Some(arg.parse().unwrap_or(self.last)); 0 }
            "true" | "time" => 0,
            "false" => 1,
            "ver" => { *o += "pikernel: an operating system written by Claude in Rust\n"; 0 }
            "set" => { for (k, v) in &self.vars { *o += &format!("{}={}\n", k, v); } 0 }
            "source" => match read_file(arg) { Ok(d) => self.script(&String::from_utf8_lossy(&d)), Err(e) => { eprintln!("source: {}: {}", arg, why(e)); 1 } },
            _ => { // test, [
                let a: Vec<&str> = a.iter().map(|s| s.as_str()).filter(|s| *s != "]").collect();
                let (neg, a) = match a.split_first() { Some((&"!", r)) => (true, r.to_vec()), _ => (false, a) };
                let num = |s: &str| s.parse::<i64>().ok();
                let r = match a[..] {
                    [] => Some(false), ["-f" | "-e", f] => Some(list().iter().any(|x| x.1 == f)), ["-n", s] => Some(!s.is_empty()), ["-z", s] => Some(s.is_empty()), ["-z"] => Some(true), ["-n"] => Some(false), [s] => Some(!s.is_empty()),
                    [x, "=" | "==", y] => Some(x == y), [x, "!=", y] => Some(x != y),
                    [x, op, y] => match (num(x), op, num(y)) { (Some(x), "-eq", Some(y)) => Some(x == y), (Some(x), "-ne", Some(y)) => Some(x != y), (Some(x), "-lt", Some(y)) => Some(x < y), (Some(x), "-le", Some(y)) => Some(x <= y), (Some(x), "-gt", Some(y)) => Some(x > y), (Some(x), "-ge", Some(y)) => Some(x >= y), _ => None },
                    _ => None,
                };
                match r { Some(r) => (r == neg) as i64, None => { eprintln!("test: cannot understand this"); 2 } }
            }
        }
    }

    fn script(&mut self, s: &str) -> i64 {
        match parse(s) { Ok(n) => self.run(&n, &mut Sink::Mine), Err(Bad::Msg(m)) => { eprintln!("sh: {}", m); 2 } Err(Bad::More) => { eprintln!("sh: the script ends in the middle of something"); 2 } }
    }
}
fn join(a: &[String]) -> String { a.join(if a.iter().any(|x| x.is_empty() || x.contains(char::is_whitespace)) { "\x1f" } else { " " }) }

// ---- line editor ----
struct Line<'a> { b: Vec<u8>, at: usize, names: &'a [String], files: &'a [String], keys: Vec<u8>, ps: &'a str }
enum End { Run, Cancel, Eof }

impl Line<'_> {
    fn known(&self, w: &str) -> bool {
        if ["if", "then", "else", "elif", "fi", "while", "for", "in", "do", "done", "!"].contains(&w) || BUILTINS.contains(&w) { return true; }
        let p = w.strip_prefix("./").unwrap_or(w);
        self.names.iter().any(|n| n == w) || (w.contains('/') || w.ends_with(".sh")) && self.files.iter().any(|f| f == p)
    }
    /// The line with colours: commands green (red if unknown), text yellow, variables magenta, operators cyan.
    fn painted(&self) -> String {
        let s: String = String::from_utf8_lossy(&self.b).into_owned();
        let b = s.as_bytes();
        let (mut o, mut i, mut first) = (String::new(), 0, true);
        while i < b.len() {
            let st = i;
            let c = match b[i] {
                b' ' => { o.push(' '); i += 1; continue; }
                b'#' => { i = b.len(); "90" }
                q @ (b'"' | b'\'') => { i += 1; while i < b.len() && b[i] != q { i += 1; } i = (i + 1).min(b.len()); first = false; "33" }
                b'|' | b'&' | b';' | b'<' | b'>' => { first = !matches!(b[i], b'<' | b'>'); i += 1; "96" }
                b'$' => { i += 1; if b.get(i) == Some(&b'(') { first = true; i += 1; } else { while i < b.len() && (b[i].is_ascii_alphanumeric() || b"_?#@{}".contains(&b[i])) { i += 1; } first = false; } "95" }
                b')' => { i += 1; "95" }
                _ => {
                    while i < b.len() && !b" |&;<>\"'$)".contains(&b[i]) { i += 1; }
                    let w = &s[st..i];
                    if first && w.contains('=') { "35" }
                    else if first { first = ["if", "then", "else", "elif", "while", "do", "!", "time"].contains(&w); if self.known(w) { "92" } else { "91" } }
                    else if w == "do" || w == "then" { first = true; "92" }
                    else if w.starts_with('-') { "94" } else { "0" }
                }
            };
            o += &format!("\x1b[{}m{}\x1b[0m", c, &s[st..i]);
        }
        o
    }
    fn hint<'h>(&self, h: &'h [String]) -> &'h str {
        if self.b.is_empty() || self.at < self.b.len() { return ""; }
        h.iter().rev().find(|x| x.len() > self.b.len() && x.as_bytes().starts_with(&self.b)).map(|x| &x[self.b.len()..]).unwrap_or("")
    }
    fn draw(&self, h: &[String]) {
        let g = self.hint(h);
        let back = self.b.len() - self.at + g.len();
        let mut o = format!("\r\x1b[K{}{}", self.ps, self.painted());
        if !g.is_empty() { o += &format!("\x1b[90m{}\x1b[0m", g); }
        if back > 0 { o += &format!("\x1b[{}D", back); }
        write(o.as_bytes());
    }
    fn byte(&mut self) -> u8 {
        while self.keys.is_empty() { let mut b = [0u8; 256]; let n = read(&mut b); self.keys.extend_from_slice(&b[..n]); }
        self.keys.remove(0)
    }
    fn set(&mut self, s: &str) { self.b = s.as_bytes().to_vec(); self.at = self.b.len(); }
    fn insert(&mut self, s: &[u8]) { for &c in s { if self.b.len() < 145 { self.b.insert(self.at, c); self.at += 1; } } }

    fn complete(&mut self) {
        let st = self.b[..self.at].iter().rposition(|c| b" |&;<>($\"'".contains(c)).map(|i| i + 1).unwrap_or(0);
        let w = String::from_utf8_lossy(&self.b[st..self.at]).into_owned();
        let before = String::from_utf8_lossy(&self.b[..st]).trim_end().to_string();
        let first = before.is_empty() || before.ends_with(['|', '&', ';', '(']) || ["then", "do", "else", "time", "if", "while"].iter().any(|k| before.ends_with(k));
        let mut c: Vec<String> = if let Some(p) = w.strip_prefix("./") { self.files.iter().filter(|f| f.starts_with(p)).map(|f| format!("./{}", f)).collect() }
            else if first && !w.contains('/') { let mut v: Vec<String> = self.names.iter().cloned().chain(BUILTINS.iter().map(|s| s.to_string())).filter(|n| n.starts_with(&w)).collect(); v.sort(); v }
            else { self.files.iter().filter(|f| f.starts_with(&w) && (!w.is_empty() || !f.contains('/') && !f.starts_with('.'))).cloned().collect() };
        c.dedup();
        let Some(f) = c.first() else { return };
        let mut n = f.len();
        for x in &c { n = n.min(x.bytes().zip(f.bytes()).take_while(|(a, b)| a == b).count()); }
        let add = f.as_bytes()[w.len()..n].to_vec();
        self.insert(&add);
        if c.len() == 1 { self.insert(b" "); } else if add.is_empty() {
            let width = c.iter().map(|x| x.len()).max().unwrap_or(0) + 3;
            let mut o = String::from("\n");
            for (i, x) in c.iter().take(120).enumerate() { if i > 0 && i % (150 / width).max(1) == 0 { o.push('\n'); } o += &format!("\x1b[36m{:<w$}\x1b[0m", x, w = width); }
            o.push('\n');
            write(o.as_bytes());
        }
    }

    fn search(&mut self, h: &[String]) {
        let mut q = String::new();
        let mut skip = 0;
        loop {
            let hit = h.iter().rev().filter(|x| !q.is_empty() && x.contains(&q)).nth(skip).cloned().unwrap_or_default();
            write(format!("\r\x1b[K\x1b[96msearch:\x1b[0m {}   \x1b[90m->\x1b[0m {}", q, hit).as_bytes());
            match self.byte() {
                18 => skip += 1,
                8 | 0x7F => { q.pop(); skip = 0; }
                c @ 0x20..=0x7E => { q.push(c as char); skip = 0; }
                3 | 7 => return,
                c => { if !hit.is_empty() { self.set(&hit); } if c == 0x1B { self.keys.insert(0, c); } else if c == b'\r' || c == b'\n' { self.keys.insert(0, c); } return; }
            }
        }
    }

    fn edit(&mut self, h: &[String]) -> End {
        let mut hist = h.len();
        let mut draft = Vec::new();
        loop {
            if self.keys.is_empty() { self.draw(h); }
            match self.byte() {
                b'\r' | b'\n' => { let k = core::mem::take(&mut self.at); let _ = k; self.at = 0; write(format!("\r\x1b[K{}{}\n", self.ps, self.painted()).as_bytes()); return End::Run; }
                3 => { println!("^C"); return End::Cancel; }
                4 if self.b.is_empty() => return End::Eof,
                9 => self.complete(),
                1 => self.at = 0,
                5 | 6 if self.at == self.b.len() => { let g = self.hint(h).to_string(); self.insert(g.as_bytes()); }
                5 => self.at = self.b.len(),
                6 => self.at += 1,
                2 => self.at = self.at.saturating_sub(1),
                11 => self.b.truncate(self.at),
                21 => { self.b.drain(..self.at); self.at = 0; }
                12 => print!("\x1b[2J\x1b[H"),
                18 => self.search(h),
                23 => { let e = self.at; while self.at > 0 && self.b[self.at - 1] == b' ' { self.at -= 1; } while self.at > 0 && self.b[self.at - 1] != b' ' { self.at -= 1; } self.b.drain(self.at..e); }
                8 | 0x7F => if self.at > 0 { self.at -= 1; self.b.remove(self.at); },
                0x1B => {
                    if self.byte() != b'[' { continue; }
                    let mut c = self.byte();
                    if c.is_ascii_digit() { let d = c; while c != b'~' && !c.is_ascii_alphabetic() { c = self.byte(); } if c == b'~' { c = match d { b'1' | b'7' => b'H', b'4' | b'8' => b'F', b'3' => b'~', _ => 0 }; } }
                    match c {
                        b'A' | b'B' => {
                            if hist == h.len() { draft = self.b.clone(); }
                            // only lines that start with what was typed, like fish
                            let ok = |i: usize| h[i].as_bytes().starts_with(&draft) && h[i].as_bytes() != &self.b[..];
                            let next = if c == b'A' { (0..hist).rev().find(|&i| ok(i)) } else { (hist + 1..h.len()).find(|&i| ok(i)) };
                            match next { Some(i) => { hist = i; self.set(&h[i]); } None if c == b'B' => { hist = h.len(); self.b = draft.clone(); self.at = self.b.len(); } _ => {} }
                        }
                        b'C' => if self.at < self.b.len() { self.at += 1 } else { let g = self.hint(h).to_string(); self.insert(g.as_bytes()); },
                        b'D' => self.at = self.at.saturating_sub(1),
                        b'H' => self.at = 0,
                        b'F' => self.at = self.b.len(),
                        b'~' => if self.at < self.b.len() { self.b.remove(self.at); },
                        _ => {}
                    }
                }
                c @ 0x20..=0x7E => self.insert(&[c]),
                _ => {}
            }
        }
    }
}

fn main(args: &str) -> i32 {
    let mut sh = Sh { vars: Vec::new(), args: Vec::new(), last: 0, jobs: Vec::new(), history: Vec::new(), interactive: false, quit: None, interrupted: false, text: String::new() };
    if let Some(c) = args.strip_prefix("-c\x1f") { let r = sh.script(c); return sh.quit.unwrap_or(r) as i32; }
    let a: Vec<String> = split_args(args).iter().map(|s| s.to_string()).collect();
    if let Some(f) = a.first() {
        let d = match read_file(f) { Ok(d) => d, Err(e) => { eprintln!("sh: {}: {}", f, why(e)); return 127; } };
        sh.args = a;
        let r = sh.script(&String::from_utf8_lossy(&d));
        return sh.quit.unwrap_or(r) as i32;
    }
    sh.interactive = true;
    sh.history = read_file(".history").map(|d| lines(&d).iter().map(|l| String::from_utf8_lossy(l).into_owned()).collect()).unwrap_or_default();
    println!("Type 'help' for a list of commands.");
    let mut rest = Vec::new(); // keys typed ahead
    let mut text = String::new();
    loop {
        sh.reap();
        let files: Vec<String> = list().into_iter().map(|f| f.1).collect();
        let names: Vec<String> = files.iter().filter_map(|f| f.strip_prefix("bin/").map(String::from)).collect();
        let ps = if !text.is_empty() { "\x1b[90m...\x1b[0m " } else if sh.last == 0 { "\x1b[36mpi>\x1b[0m " } else { "\x1b[31mpi>\x1b[0m " };
        let mut l = Line { b: Vec::new(), at: 0, names: &names, files: &files, keys: core::mem::take(&mut rest), ps };
        let end = l.edit(if text.is_empty() { &sh.history } else { &[] });
        rest = core::mem::take(&mut l.keys);
        let line = String::from_utf8_lossy(&l.b).into_owned();
        match end { End::Cancel => { text.clear(); sh.last = 130; continue; } End::Eof => return 0, End::Run => {} }
        if !text.is_empty() { text.push('\n'); }
        text += &line;
        if text.trim().is_empty() { text.clear(); continue; }
        let node = match parse(&text) { Err(Bad::More) => continue, r => r };
        let whole = core::mem::take(&mut text);
        let one = whole.trim().replace('\n', "; ");
        if sh.history.last() != Some(&one) {
            sh.history.push(one.clone());
            if sh.history.len() > 200 { sh.history.remove(0); }
            let mut h = sh.history.join("\n");
            h.push('\n');
            let _ = write_file(".history", h.as_bytes());
        }
        sh.text = one;
        sh.interrupted = false;
        match node { Ok(n) => { sh.run(&n, &mut Sink::Mine); } Err(Bad::Msg(m)) => { eprintln!("sh: {}", m); sh.last = 2; } _ => {} }
        if sh.quit.is_some() { return sh.quit.unwrap() as i32; }
    }
}
