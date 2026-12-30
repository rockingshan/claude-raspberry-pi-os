fn place(row: usize, cols: &mut [bool], up: &mut [bool], down: &mut [bool]) -> i64 {
    let n = cols.len();
    if row == n { return 1; }
    let mut found = 0i64;
    for c in 0usize..n {
        if cols[c] || up[row + c] || down[row + n - c] { continue; }
        cols[c] = true; up[row + c] = true; down[row + n - c] = true;
        found += place(row + 1, cols, up, down);
        cols[c] = false; up[row + c] = false; down[row + n - c] = false;
    }
    found
}

fn main() {
    let mut cols = [false; 8]; let mut up = [false; 20]; let mut down = [false; 20];
    for n in 1usize..=8 { println!("{} queens: {:>3} ways", n, place(0, &mut cols[..n], &mut up, &mut down)); }
}
