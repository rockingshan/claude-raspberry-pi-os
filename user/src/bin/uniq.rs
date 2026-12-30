#![no_std]
#![no_main]
extern crate alloc;
use user::*;
entry!(main);

/// Drop repeated lines that follow each other; -c counts them.
fn main(args: &str) -> i32 {
    let a = split_args(args);
    let files: alloc::vec::Vec<&str> = a.iter().filter(|x| !x.starts_with('-')).copied().collect();
    let Some(d) = slurp("uniq", &files) else { return 1 };
    let l = lines(&d);
    let mut o = alloc::vec::Vec::new();
    let mut i = 0;
    while i < l.len() {
        let n = l[i..].iter().take_while(|x| **x == l[i]).count();
        if a.contains(&"-c") { o.extend_from_slice(alloc::format!("{:>7} ", n).as_bytes()); }
        o.extend_from_slice(l[i]);
        o.push(b'\n');
        i += n;
    }
    write_all(&o);
    0
}
