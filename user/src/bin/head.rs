#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

/// The first lines (10, or -N). Stops reading as soon as it has them.
fn main(args: &str) -> i32 {
    let a = split_args(args);
    let mut n: usize = a.iter().find_map(|x| x.strip_prefix('-')?.parse().ok()).unwrap_or(10);
    let files: alloc::vec::Vec<&str> = a.iter().filter(|x| !x.starts_with('-')).copied().collect();
    if !files.is_empty() { let Some(d) = slurp("head", &files) else { return 1 }; for l in lines(&d).iter().take(n) { write(l); println!(); } return 0; }
    let mut b = [0u8; 256];
    while n > 0 {
        let k = read(&mut b);
        if k == 0 { break; }
        let mut end = k;
        for (i, &c) in b[..k].iter().enumerate() { if c == b'\n' { n -= 1; if n == 0 { end = i + 1; break; } } }
        write(&b[..end]);
    }
    0
}
