//! The same compiler, running on the desktop: rc-host in.rs [out.elf]. For checking and disassembling.
extern crate alloc;
#[path = "../../../user/src/rc.rs"]
#[allow(dead_code)]
mod rc;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    match rc::compile(&std::fs::read_to_string(&a[1]).unwrap()) {
        Ok(o) => { println!("{}", rc::describe(&o)); if let Some(f) = a.get(2) { std::fs::write(f, &o.elf).unwrap(); } }
        Err(e) => { println!("error: line {}: {}", e.line, e.msg); std::process::exit(1); }
    }
}
