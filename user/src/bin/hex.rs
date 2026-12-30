#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

fn main(args: &str) -> i32 {
    let Some(d) = slurp("hex", &split_args(args)) else { return 1 };
    for (i, c) in d.chunks(16).enumerate() {
        let mut h = alloc::string::String::new();
        for (k, b) in c.iter().enumerate() { h += &alloc::format!("{:02x}{}", b, if k == 7 { "  " } else { " " }); }
        let t: alloc::string::String = c.iter().map(|&b| if (32..127).contains(&b) { b as char } else { '.' }).collect();
        println!("\x1b[90m{:08x}\x1b[0m  {:<50} \x1b[33m{}\x1b[0m", i * 16, h, t);
    }
    0
}
