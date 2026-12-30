#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

/// For the power-cut test: `saver` saves the same file over and over, each version whole and self-describing.
/// `saver verify` says whether the file on the disk is one complete version.
fn main(args: &str) -> i32 {
    if args.trim() == "verify" {
        return match read_file("precious.txt") {
            Ok(d) => match core::str::from_utf8(&d).ok().and_then(|s| s.split_once('\n')).and_then(|(h, _)| h.strip_prefix("version ")?.parse::<u32>().ok()) {
                Some(v) if d == content(v) => { println!("VERIFY OK version {} ({} bytes)", v, d.len()); 0 }
                _ => { println!("VERIFY BROKEN: mixed content"); 1 }
            },
            Err(e) => { println!("VERIFY BROKEN: {}", why(e)); 1 }
        };
    }
    let mut v = read_file("precious.txt").ok().and_then(|d| core::str::from_utf8(&d).ok()?.lines().next()?.strip_prefix("version ")?.parse().ok()).unwrap_or(0u32);
    loop {
        v += 1;
        if let Err(e) = write_file("precious.txt", &content(v)) { println!("saver: {}", why(e)); return 1; }
        println!("saved {}", v);
    }
}

fn content(v: u32) -> alloc::vec::Vec<u8> {
    let mut s = alloc::format!("version {}\n", v);
    while s.len() < 60_000 { s += &alloc::format!("this line belongs to version {} and nothing else\n", v); }
    s.into_bytes()
}
