//! Reads the output of `harness/checks/portal-view/driver.c` on stdin and
//! checks `render::look_through` against it. `--fault N` breaks the Rust side
//! on purpose and `--stub` finds no portal entity at all, to show the check
//! notices.
use std::io::{self, BufRead};

use render::{Beacon, Flat, look_through};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: u32 = args
        .iter()
        .skip_while(|a| *a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let stub = args.iter().any(|a| a == "--stub");
    let (mut count, mut portals, mut mirrors, mut turned, mut absent, mut wrong, mut done) =
        (0u32, 0u32, 0u32, 0u32, 0u32, 0u32, false);
    let trig = |a: f64| (a.sin(), a.cos());
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        if line == "done" {
            done = true;
            continue;
        }
        let Some(rest) = line.strip_prefix("q ") else {
            continue;
        };
        let (input, answer) = rest.split_once(" = ").unwrap();
        let mut parts = input.split(" |");
        let mut head = parts.next().unwrap().split_whitespace();
        let moved_by_entity = head.next().unwrap() == "1";
        let time: i32 = head.next().unwrap().parse().unwrap();
        let _n: usize = head.next().unwrap().parse().unwrap();
        let mut f = || f32::from_bits(u32::from_str_radix(head.next().unwrap(), 16).unwrap());
        let normal = [f(), f(), f()];
        let dist = f();
        let shift = [f(), f(), f()];
        let mut beacons = Vec::new();
        for e in parts {
            let mut w = e.split_whitespace();
            let portal = w.next().unwrap() == "1";
            let mut f = || f32::from_bits(u32::from_str_radix(w.next().unwrap(), 16).unwrap());
            let origin = [f(), f(), f()];
            let far_origin = [f(), f(), f()];
            let axes = [[f(), f(), f()], [f(), f(), f()], [f(), f(), f()]];
            let mut i = || w.next().unwrap().parse::<i32>().unwrap();
            let (spins, speed, turn) = (i(), i(), i());
            if portal {
                beacons.push(Beacon {
                    origin,
                    far_origin,
                    axes,
                    spins,
                    speed,
                    turn,
                });
            }
        }
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let mut first = Flat { normal, dist };
        let mut moved = first;
        if moved_by_entity {
            moved.normal = [-normal[1], normal[0] * 0.5, normal[2]];
            moved.dist = dist + dot(moved.normal, shift);
            first.dist = dist + dot(normal, shift);
        }
        let mut time = time;
        match fault {
            1 => beacons.iter_mut().for_each(|b| {
                if b.origin == b.far_origin {
                    b.far_origin[0] += 1.0
                }
            }),
            2 => time += 1,
            3 => beacons.retain(|b| (dot(b.origin, first.normal) - first.dist).abs() < 32.0),
            4 => beacons.reverse(),
            _ => {}
        }
        if stub {
            beacons.clear();
        }
        let mut got = look_through(first, moved, beacons.iter().copied(), time, &trig);
        match fault {
            5 => got.surface.axes.swap(1, 2),
            6 => got.mirror = !got.mirror,
            _ => {}
        }
        let mut want = answer.split_whitespace();
        let ret: i32 = want.next().unwrap().parse().unwrap();
        let mirror: i32 = want.next().unwrap().parse().unwrap();
        let mut bits = Vec::new();
        for w in want {
            bits.push(u32::from_str_radix(w, 16).unwrap());
        }
        let mut mine = Vec::new();
        if got.found {
            for s in [got.surface, got.camera] {
                mine.extend(s.origin);
                mine.extend(s.axes.concat());
            }
            mine.extend(got.sees_from.unwrap());
        }
        let mine: Vec<u32> = mine.iter().map(|x| x.to_bits()).collect();
        count += 1;
        absent += u32::from(ret == 0);
        portals += u32::from(ret == 1 && mirror == 0);
        mirrors += u32::from(mirror == 1);
        turned += u32::from(
            mirror == 0 && ret == 1 && beacons.iter().any(|b| b.spins != 0 || b.turn != 0),
        );
        let same = i32::from(got.found) == ret
            && (!got.found || i32::from(got.mirror) == mirror)
            && mine == bits;
        if !same {
            if wrong < 3 {
                eprintln!("portal {count}: differs\n  got  {mine:08x?}\n  want {bits:08x?}");
            }
            wrong += 1;
        }
    }
    println!(
        "{count} views ({portals} portals, {mirrors} mirrors, {turned} with turned cameras, {absent} without entity), {wrong} differences"
    );
    if !done || portals == 0 || mirrors == 0 || turned == 0 || absent == 0 || wrong != 0 {
        std::process::exit(1);
    }
}
