fn main() {
    let a = [10i64, 20, 30];
    let mut sum = 0i64;
    for i in 0usize..=3 { sum += a[i]; println!("a[{}] = {}, sum = {:>4}", i, a[i], sum); }
}
