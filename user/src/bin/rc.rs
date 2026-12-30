#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

/// rc prog.rs        compile to ./prog
/// rc -r prog.rs     compile and run it right away
fn main(args: &str) -> i32 {
    let (run, file) = match args.trim().strip_prefix("-r ") { Some(f) => (true, f.trim()), None => (false, args.trim()) };
    let Some(out) = file.strip_suffix(".rs") else { println!("rc [-r] <file.rs>"); return 2 };
    let src = match read_file(file) { Ok(d) => d, Err(e) => { eprintln!("rc: {}: {}", file, why(e)); return 1; } };
    let Ok(src) = core::str::from_utf8(&src) else { println!("rc: {} is not text", file); return 1 };
    let t = uptime_ms();
    match rc::compile(src) {
        Ok(o) => {
            let ms = uptime_ms() - t;
            if let Err(e) = write_file(out, &o.elf) { println!("rc: {}: {}", out, why(e)); return 1; }
            println!("\x1b[32mcompiled\x1b[0m {} -> ./{}  ({}, {} ms)", file, out, rc::describe(&o), ms);
        }
        Err(e) => {
            eprintln!("\x1b[31merror\x1b[0m: {}\n \x1b[36m-->\x1b[0m {}:{}", e.msg, file, e.line);
            if let Some(l) = src.lines().nth(e.line.max(1) as usize - 1) { eprintln!("\x1b[36m{:>4} |\x1b[0m {}", e.line, l); }
            return 1;
        }
    }
    if !run { return 0; }
    match spawn(out, "") { Ok(p) => wait(p), Err(e) => { println!("rc: {}", why(e)); 1 } }
}
