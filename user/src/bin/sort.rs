#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

/// sort [-n] [-r] [-u] [files]
fn main(args: &str) -> i32 {
    let a = split_args(args);
    let files: alloc::vec::Vec<&str> = a.iter().filter(|x| !x.starts_with('-')).copied().collect();
    let Some(d) = slurp("sort", &files) else { return 1 };
    let mut l = lines(&d);
    let num = |x: &[u8]| { let s = core::str::from_utf8(x).unwrap_or("").trim_start(); let e = s.char_indices().find(|&(i, c)| !(c.is_ascii_digit() || i == 0 && c == '-')).map(|c| c.0).unwrap_or(s.len()); s[..e].parse::<i64>().unwrap_or(0) };
    if a.contains(&"-n") { l.sort_by_key(|x| num(x)); } else { l.sort(); }
    if a.contains(&"-u") { l.dedup(); }
    if a.contains(&"-r") { l.reverse(); }
    let mut o = l.join(&b'\n');
    if !o.is_empty() { o.push(b'\n'); }
    write_all(&o);
    0
}
