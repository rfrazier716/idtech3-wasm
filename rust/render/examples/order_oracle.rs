//! Reads the output of `harness/oracles/draw-order/driver.c` on stdin and
//! checks `render::draw_order` against it. `--fault N` breaks the Rust side on
//! purpose, to show the check notices.
use std::io::{self, BufRead};

fn main() {
    let fault: u32 = std::env::args()
        .skip_while(|a| a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let mut keys: Vec<u32> = Vec::new();
    let (mut seen, mut wrong, mut done) = (0u32, 0u32, false);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut words = line.split_whitespace();
        match words.next() {
            Some("keys") => keys = words.map(|w| u32::from_str_radix(w, 16).unwrap()).collect(),
            Some("order") => {
                let want: Vec<u32> = words.map(|w| w.parse().unwrap()).collect();
                let mut items: Vec<(u32, u32)> = keys.iter().copied().zip(0..).collect();
                let k = |t: &(u32, u32)| match fault {
                    2 => t.0 & 0xffff,
                    3 => t.0 >> 8,
                    4 => !t.0,
                    _ => t.0,
                };
                match fault {
                    0 | 2 | 3 | 4 => render::draw_order(&mut items, k),
                    1 => items.sort_unstable_by_key(|t| (t.0, std::cmp::Reverse(t.1))),
                    5 => {} // does nothing
                    _ => items.sort_by_key(|t| t.0 % 7),
                }
                let got: Vec<u32> = items.iter().map(|t| t.1).collect();
                let by_positions = render::draw_positions(&keys);
                if fault == 0 && by_positions != want {
                    wrong += 1;
                }
                seen += 1;
                if got != want {
                    wrong += 1;
                    if wrong <= 3 {
                        eprintln!("list {seen}: {} surfaces, orders differ", want.len());
                    }
                }
            }
            Some("done") => done = true,
            _ => {}
        }
    }
    let cut = if done { "" } else { " (C output cut off)" };
    println!("draw-order: {seen} lists, {wrong} differences{cut}");
    std::process::exit(i32::from(wrong > 0 || seen == 0 || !done));
}
