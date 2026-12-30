#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

fn main(args: &str) -> i32 {
    let l = alloc::format!("{}\n", if args.is_empty() { "y" } else { args }).repeat(20);
    loop { write(l.as_bytes()); }
}
