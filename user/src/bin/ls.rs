#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

use alloc::{format, string::String, vec::Vec};
/// Names in columns; -l adds the sizes. Into a pipe: one plain name per line.
fn main(args: &str) -> i32 {
    let a = split_args(args);
    let long = a.contains(&"-l");
    let pre = a.iter().find(|x| !x.starts_with('-')).copied().unwrap_or("");
    let all: Vec<(usize, String)> = list().into_iter().filter(|f| f.1.starts_with(pre) && (a.contains(&"-a") || !f.1.starts_with('.'))).collect();
    let paint = |n: &str| if n.starts_with("bin/") { "\x1b[32m" } else if n.ends_with(".rs") { "\x1b[33m" } else if n.ends_with(".sh") { "\x1b[35m" } else { "" };
    if a.contains(&"-1") { for (_, n) in &all { println!("{}", n); } return 0; }
    if long {
        for (size, n) in &all { println!("{:>9}  {}{}\x1b[0m", size, paint(n), n); }
        println!("\x1b[90m{} files, {} bytes\x1b[0m", all.len(), all.iter().map(|f| f.0).sum::<usize>());
        return 0;
    }
    let w = all.iter().map(|f| f.1.len()).max().unwrap_or(0) + 3;
    let cols = (150 / w).max(1);
    let rows = all.len().div_ceil(cols);
    for r in 0..rows {
        let l: String = (0..cols).filter_map(|c| all.get(c * rows + r)).map(|(_, n)| format!("{}{:<w$}\x1b[0m", paint(n), n, w = w)).collect();
        println!("{}", l);
    }
    0
}
