#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

/// Pass the input on and also save it to a file.
fn main(args: &str) -> i32 {
    let Some(d) = slurp("tee", &[]) else { return 1 };
    write_all(&d);
    for f in split_args(args) { if let Err(e) = write_file(f, &d) { eprintln!("tee: {}: {}", f, why(e)); return 1; } }
    0
}
