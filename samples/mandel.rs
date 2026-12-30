// The Mandelbrot set in fixed-point numbers: 1.0 is ONE.
const ONE: i64 = 1 << 24;
const W: i64 = 118;
const H: i64 = 30;

fn escape(cx: i64, cy: i64) -> i64 {
    let mut x = 0i64;
    let mut y = 0i64;
    for i in 0i64..200i64 {
        let xx = x * x / ONE;
        let yy = y * y / ONE;
        if xx + yy > 4 * ONE { return i; }
        y = 2 * x * y / ONE + cy;
        x = xx - yy + cx;
    }
    200
}

fn main() {
    for r in 0i64..H {
        for c in 0i64..W {
            let n = escape(-5 * ONE / 2 + c * 7 * ONE / (2 * W), r * 5 * ONE / (2 * H) - 5 * ONE / 4);
            print!("{}", match n { 0..=2 => " ", 3 | 4 => ".", 5..=7 => ":", 8..=12 => "+", 13..=30 => "*", 31..=199 => "%", _ => "@" });
        }
        println!();
    }
}
