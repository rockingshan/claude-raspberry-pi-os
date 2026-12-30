#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

/// Read every file on the disk back and verify its checksum.
fn main(_: &str) -> i32 {
    let mut bad = 0;
    let all = list();
    for (_, n) in &all { if let Err(e) = read_file(n) { println!("{}: {}", n, why(e)); bad += 1; } }
    println!("checked {} files, {} damaged", all.len(), bad);
    bad
}
