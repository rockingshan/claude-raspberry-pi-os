#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

fn main(_: &str) -> i32 {
    println!("\x1b[1m  pid  name           kind    state     core  ran on    cpu ms\x1b[0m");
    print!("{}", ps());
    0
}
