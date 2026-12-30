#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

/// Lines, words, bytes. -l, -w, -c show only that one.
fn main(args: &str) -> i32 {
    let a = split_args(args);
    let files: alloc::vec::Vec<&str> = a.iter().filter(|x| !x.starts_with('-')).copied().collect();
    let Some(d) = slurp("wc", &files) else { return 1 };
    let l = d.iter().filter(|&&b| b == b'\n').count();
    let w = d.split(|b| b.is_ascii_whitespace()).filter(|w| !w.is_empty()).count();
    match a.iter().find(|x| x.starts_with('-')) { Some(&"-l") => println!("{}", l), Some(&"-w") => println!("{}", w), Some(&"-c") => println!("{}", d.len()), _ => println!("{} lines, {} words, {} bytes", l, w, d.len()) }
    0
}
