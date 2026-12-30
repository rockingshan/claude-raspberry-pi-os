#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

fn main(args: &str) -> i32 {
    let Some(d) = slurp("cat", &split_args(args)) else { return 1 };
    write_all(&d);
    if d.last().is_some_and(|&b| b != b'\n') { println!(); }
    0
}
