fn quick(a: &mut [i64]) {
    if a.len() < 2 { return; }
    let last = a.len() - 1;
    a.swap(last / 2, last);
    let mut store = 0usize;
    for i in 0usize..last {
        if a[i] < a[last] { a.swap(i, store); store += 1; }
    }
    a.swap(store, last);
    quick(&mut a[..store]);
    quick(&mut a[store + 1..]);
}

fn main() {
    let mut a = [0i64; 5000];
    let mut x = 88172645463325252i64;
    for i in 0usize..a.len() { x ^= x << 13; x ^= (x as usize >> 7) as i64; x ^= x << 17; a[i] = x % 100000; }
    quick(&mut a);
    for i in 1usize..a.len() { assert!(a[i - 1] <= a[i]); }
    println!("sorted {} numbers: {} ... {} ... {}", a.len(), a[0], a[2500], a[4999]);
}
