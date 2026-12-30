#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

fn main(args: &str) -> i32 { let Ok(s) = args.trim().parse::<u64>() else { eprintln!("sleep <seconds>"); return 2 }; sleep_ms(s * 1000); 0 }
