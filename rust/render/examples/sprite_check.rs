//! Reads the output of `harness/checks/sprite-deform/driver.c` on stdin and
//! checks `render::Viewer` against it. `--fault N` breaks the input of the
//! Rust side on purpose and `--stub` turns nothing, to show the check notices.
use std::io::{self, BufRead};

use render::Viewer;

type Vec3 = [f32; 3];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: u32 = args
        .iter()
        .skip_while(|a| *a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let stub = args.iter().any(|a| a == "--stub");
    let (mut seen, mut wrong, mut done) = (0u32, 0u32, false);
    let mut kinds = [0u32; 2];
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut words = line.split_whitespace();
        match words.next() {
            Some("q") => {
                let mut int = || words.next().unwrap().parse::<usize>().unwrap();
                let (kind, world, mirror, stretch, m) = (int(), int(), int(), int(), int());
                let rest: Vec<&str> = words.collect();
                let split = rest.iter().position(|w| *w == "=").unwrap();
                let hex = |w: &&str| u32::from_str_radix(w, 16).unwrap();
                let input: Vec<u32> = rest[..split].iter().map(hex).collect();
                let want: Vec<u32> = rest[split + 1..].iter().map(hex).collect();
                let f = |i: usize| f32::from_bits(input[i]);
                let v3 = |i: usize| -> Vec3 { [f(i), f(i + 1), f(i + 2)] };
                let mut view = [v3(0), v3(3), v3(6)];
                let entity = [v3(9), v3(12), v3(15)];
                let axis = v3(18);
                let mut positions: Vec<[f32; 4]> = (0..m)
                    .map(|v| core::array::from_fn(|j| f(21 + 4 * v + j)))
                    .collect();
                let mut indexes: Vec<u16> = input[21 + 4 * m..].iter().map(|&i| i as u16).collect();
                if fault == 4 {
                    view.swap(1, 2);
                }
                if fault == 5 {
                    for six in indexes.chunks_mut(6) {
                        six.reverse();
                    }
                }
                if fault == 6 {
                    // The batch reads one quad on.
                    let shift = 4.min(positions.len());
                    positions.rotate_left(shift);
                }
                let viewer = Viewer::new(
                    view,
                    (world == 0 && fault != 2).then_some(entity),
                    (mirror != 0) ^ (fault == 1),
                    (stretch != 0 && world == 0 && fault != 3).then_some(axis),
                );
                let got: Vec<u32> = if kind == 0 {
                    let mut sprites: Vec<[Vec3; 3]> = if stub {
                        Vec::new()
                    } else {
                        viewer
                            .face_all(&positions)
                            .map(|s| [s.centre, s.left, s.up])
                            .collect()
                    };
                    if fault == 7 {
                        sprites.pop();
                    }
                    sprites
                        .iter()
                        .flatten()
                        .flatten()
                        .map(|x| x.to_bits())
                        .collect()
                } else {
                    if !stub {
                        viewer.pivot_all(&mut positions, &indexes);
                    }
                    if fault == 7
                        && let Some(p) = positions.last_mut()
                    {
                        p[0] = -p[0];
                    }
                    positions.iter().flatten().map(|x| x.to_bits()).collect()
                };
                seen += 1;
                kinds[kind] += 1;
                if got != want {
                    wrong += 1;
                    if wrong <= 5 {
                        eprintln!("query {seen} kind {kind}: C {want:08x?}, Rust {got:08x?}");
                    }
                }
            }
            Some("done") => done = true,
            _ => {}
        }
    }
    let cut = if done { "" } else { " (C output cut off)" };
    println!(
        "sprite-deform: {seen} queries (autosprite {}, autosprite2 {}), {wrong} differences{cut}",
        kinds[0], kinds[1]
    );
    std::process::exit(i32::from(
        wrong > 0 || seen == 0 || !done || kinds.contains(&0),
    ));
}
