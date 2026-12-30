#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

/// grep [-v] [-i] [-n] [-c] text [files]: plain text, no patterns.
fn main(args: &str) -> i32 {
    let a = split_args(args);
    let f = |o: &str| a.contains(&o);
    let rest: alloc::vec::Vec<&str> = a.iter().filter(|x| !matches!(**x, "-v" | "-i" | "-n" | "-c")).copied().collect();
    let Some((pat, files)) = rest.split_first() else { eprintln!("grep [-v] [-i] [-n] [-c] <text> [files]"); return 2 };
    let Some(d) = slurp("grep", files) else { return 2 };
    let low = |s: &[u8]| if f("-i") { s.to_ascii_lowercase() } else { s.to_vec() };
    let p = low(pat.as_bytes());
    let mut n = 0;
    let mut out = alloc::vec::Vec::new();
    for (i, l) in lines(&d).iter().enumerate() {
        let hay = low(l);
        let at = if p.is_empty() { Some(0) } else { hay.windows(p.len()).position(|w| w == &p[..]) };
        if at.is_some() == f("-v") { continue; }
        n += 1;
        if f("-c") { continue; }
        if f("-n") { out.extend_from_slice(alloc::format!("{}:", i + 1).as_bytes()); }
        out.extend_from_slice(l);
        out.push(b'\n');
    }
    if f("-c") { println!("{}", n); }
    write_all(&out);
    (n == 0) as i32
}
