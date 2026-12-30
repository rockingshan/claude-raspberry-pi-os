#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

fn main(_: &str) -> i32 { print!("{}{}", sysinfo(), disk_info()); 0 }
