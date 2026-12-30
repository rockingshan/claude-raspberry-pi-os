#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

fn main(args: &str) -> i32 {
    let mut r = 0;
    for f in split_args(args) { if let Err(e) = remove(f) { println!("rm: {}: {}", f, why(e)); r = 1; } }
    r
}
