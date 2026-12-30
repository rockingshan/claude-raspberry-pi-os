#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

/// Compiler test: the file holds many programs, each after a line `//// name`. Compile and run them all.
fn main(args: &str) -> i32 {
    let Ok(d) = read_file(args.trim()) else { println!("suite <bundle>"); return 2 };
    let all = core::str::from_utf8(&d).unwrap_or("");
    for p in all.split("//// ").skip(1) {
        let (name, src) = p.split_once('\n').unwrap_or((p, ""));
        println!("<<<{}", name);
        match rc::compile(src) {
            Err(e) => println!(">>>{} error {} {}", name, e.line, e.msg),
            Ok(o) => {
                let r = write_file("tmp/suite", &o.elf).and_then(|_| spawn("tmp/suite", "")).map(wait).unwrap_or(-1);
                println!(">>>{} exit {}", name, r);
            }
        }
    }
    println!("SUITE DONE");
    0
}
