// Written on the OS, compiled on the OS, run on the OS.
const LIMIT: usize = 20000;

fn sieve(composite: &mut [bool]) -> usize {
    let mut found = 0usize;
    for n in 2usize..composite.len() {
        if composite[n] { continue; }
        found += 1;
        let mut k = n * n;
        while k < composite.len() {
            composite[k] = true;
            k += n;
        }
    }
    found
}

fn main() {
    let mut composite = [false; LIMIT];
    let n = sieve(&mut composite);
    println!("{} primes below {}", n, LIMIT);
    print!("the last ones:");
    let mut shown = 0i64;
    for i in (0usize..LIMIT).rev() {
        if !composite[i] {
            print!(" {}", i);
            shown += 1;
            if shown == 8 { break; }
        }
    }
    println!();
}
