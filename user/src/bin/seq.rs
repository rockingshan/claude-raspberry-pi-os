#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

fn main(args: &str) -> i32 {
    let a: alloc::vec::Vec<i64> = split_args(args).iter().filter_map(|x| x.parse().ok()).collect();
    let (from, step, to) = match a[..] { [t] => (1, 1, t), [f, t] => (f, 1, t), [f, s, t] if s != 0 => (f, s, t), _ => { eprintln!("seq [from [step]] <to>"); return 2; } };
    let mut o = alloc::string::String::new();
    let mut i = from;
    while if step > 0 { i <= to } else { i >= to } { o += &alloc::format!("{}\n", i); if o.len() > 4000 { write(o.as_bytes()); o.clear(); } i += step; }
    write(o.as_bytes());
    0
}
