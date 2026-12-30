#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

fn main(args: &str) -> i32 {
    let [a, b] = split_args(args)[..] else { eprintln!("cp <from> <to>"); return 2 };
    match read_file(a).and_then(|d| write_file(b.trim(), &d)) { Ok(()) => 0, Err(e) => { println!("cp: {}", why(e)); 1 } }
}
