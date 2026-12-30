#![no_std]
#![no_main]
use user::*;
entry!(main);

fn main(args: &str) -> i32 {
    println!("Hello from user mode! I am process {} on core {}.", getpid(), getcpu());
    if !args.is_empty() { println!("You said: {}", args); }
    0
}
