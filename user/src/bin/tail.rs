#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

fn main(args: &str) -> i32 {
    let a = split_args(args);
    let n: usize = a.iter().find_map(|x| x.strip_prefix('-')?.parse().ok()).unwrap_or(10);
    let files: alloc::vec::Vec<&str> = a.iter().filter(|x| !x.starts_with('-')).copied().collect();
    let Some(d) = slurp("tail", &files) else { return 1 };
    let l = lines(&d);
    for x in &l[l.len().saturating_sub(n)..] { write(x); println!(); }
    0
}
