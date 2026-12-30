#![no_std]
#![no_main]
use user::*;
entry!(main);

fn main(args: &str) -> i32 {
    let n: u32 = args.trim().parse().unwrap_or(5);
    for i in 1..=n {
        println!("counter {}: {}/{} (core {})", getpid(), i, n, getcpu());
        sleep_ms(500);
    }
    0
}
