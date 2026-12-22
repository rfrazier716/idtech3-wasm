//! Reads the output of `harness/checks/normal-deform/driver.c` on stdin and
//! checks `render::Wiggle` against it. `--fault N` breaks the input of the
//! Rust side on purpose and `--stub` leaves the normals alone, to show the
//! check notices.
use std::io::{self, BufRead};

use render::{Noise, Wiggle};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: u32 = args
        .iter()
        .skip_while(|a| *a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let stub = args.iter().any(|a| a == "--stub");
    let mut rand_max = 0;
    let mut noise = None;
    let (mut seen, mut wrong, mut done, mut moved) = (0u32, 0u32, false, 0u32);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut words = line.split_whitespace();
        match words.next() {
            Some("rand_max") => rand_max = words.next().unwrap().parse().unwrap(),
            Some("draws") => {
                let mut draws = [0i32; 512];
                for (d, w) in draws.iter_mut().zip(words) {
                    *d = w.parse().unwrap();
                }
                if fault == 1 {
                    draws.swap(0, 1);
                }
                noise = Some(Noise::new(&draws, rand_max));
            }
            Some("q") => {
                let n: usize = words.next().unwrap().parse().unwrap();
                let time = f64::from_bits(u64::from_str_radix(words.next().unwrap(), 16).unwrap());
                let hex: Vec<u32> = words
                    .filter(|w| *w != "=")
                    .map(|w| u32::from_str_radix(w, 16).unwrap())
                    .collect();
                let (mut amplitude, mut frequency) =
                    (f32::from_bits(hex[0]), f32::from_bits(hex[1]));
                let mut positions = vec![[0.0f32; 4]; n];
                let mut normals = vec![[0i16; 4]; n];
                for v in 0..n {
                    let at = 2 + v * 8;
                    for j in 0..4 {
                        positions[v][j] = f32::from_bits(hex[at + j]);
                        normals[v][j] = hex[at + 4 + j] as u16 as i16;
                    }
                }
                let want: Vec<u16> = hex[2 + n * 8..].iter().map(|&w| w as u16).collect();
                let before: Vec<u16> = normals.iter().flatten().map(|&w| w as u16).collect();
                match fault {
                    2 => amplitude *= 1.001,
                    3 => frequency = 0.0,
                    4 => positions.iter_mut().for_each(|p| p[1] += 1e-2),
                    5 => normals
                        .iter_mut()
                        .for_each(|p| p[2] = p[2].saturating_add(1)),
                    6 => positions.iter_mut().for_each(|p| p.swap(0, 2)),
                    _ => {}
                }
                let time = if fault == 6 { time + 0.5 } else { time };
                if !stub {
                    Wiggle {
                        amplitude,
                        frequency,
                    }
                    .apply(
                        noise.as_ref().unwrap(),
                        time,
                        &positions,
                        &mut normals,
                    );
                }
                seen += 1;
                moved += u32::from(want != before);
                let got: Vec<u16> = normals.iter().flatten().map(|&w| w as u16).collect();
                if got != want {
                    wrong += 1;
                    if wrong <= 5 {
                        eprintln!("query {seen}: C {want:04x?}, Rust {got:04x?}");
                    }
                }
            }
            Some("done") => done = true,
            _ => {}
        }
    }
    let cut = if done { "" } else { " (C output cut off)" };
    println!("normal-deform: {seen} batches ({moved} changed by C), {wrong} differences{cut}");
    std::process::exit(i32::from(wrong > 0 || seen == 0 || moved == 0 || !done));
}
