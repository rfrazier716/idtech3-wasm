//! Reads the output of `harness/checks/sprite-entity/driver.c` on stdin and
//! checks `render::Viewer::billboard` against it. `--fault N` breaks the Rust
//! side on purpose and `--stub` hands back an empty quad, to show the check
//! notices.
use std::io::{self, BufRead};

use render::{Billboard, Quad, Viewer};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: u32 = args
        .iter()
        .skip_while(|a| *a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let stub = args.iter().any(|a| a == "--stub");
    let (mut count, mut turned, mut mirrored, mut wrong, mut done) =
        (0u32, 0u32, 0u32, 0u32, false);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut head = line.split_whitespace();
        match head.next() {
            Some("done") => {
                done = true;
                continue;
            }
            Some("q") => {}
            _ => continue,
        }
        let mirror = head.next().unwrap() == "1";
        let mut words = head
            .filter(|w| *w != "=")
            .map(|w| u32::from_str_radix(w, 16).unwrap());
        let mut f = || f32::from_bits(words.next().unwrap());
        let view: [[f32; 3]; 3] = std::array::from_fn(|_| std::array::from_fn(|_| f()));
        let centre = std::array::from_fn(|_| f());
        let (radius, rotation) = (f(), f());
        let tint: [u8; 4] = std::array::from_fn(|_| words.next().unwrap() as u8);
        let mut f = || f32::from_bits(words.next().unwrap());
        let want: [f32; 13] = std::array::from_fn(|_| f());
        count += 1;
        turned += u32::from(rotation != 0.0);
        mirrored += u32::from(mirror);
        let mirror = mirror != (fault == 1);
        let viewer = Viewer::new(view, None, mirror, None);
        let billboard = Billboard {
            centre,
            radius,
            rotation,
            tint,
        };
        let quad = if stub {
            Quad::default()
        } else if fault == 3 {
            // Radians kept in double precision.
            let a = std::f64::consts::PI * f64::from(rotation) / 180.0;
            let mut b = billboard;
            b.rotation = 1.0;
            viewer.billboard(&b, |_| (a.sin(), a.cos()))
        } else if fault == 4 {
            viewer.billboard(&billboard, |a| (-a.sin(), a.cos()))
        } else {
            viewer.billboard(&billboard, |a| (a.sin(), a.cos()))
        };
        let mut quad = quad;
        match fault {
            // Mirrored by negation instead of subtraction from zero: a
            // positive zero would turn negative.
            2 if mirror => quad.left = quad.left.map(|x| if x == 0.0 { -0.0 } else { x }),
            5 => quad.color = tint.map(|b| f32::from(b) / 255.0),
            6 => std::mem::swap(&mut quad.left, &mut quad.up),
            _ => {}
        }
        let got = [quad.origin, quad.left, quad.up].concat();
        let got: Vec<u32> = got.iter().chain(&quad.color).map(|x| x.to_bits()).collect();
        let want: Vec<u32> = want.iter().map(|x| x.to_bits()).collect();
        if got != want {
            if wrong < 3 {
                eprintln!("sprite {count}: differs\n  got  {got:08x?}\n  want {want:08x?}");
            }
            wrong += 1;
        }
    }
    println!("{count} sprites ({turned} turned, {mirrored} mirrored), {wrong} differences");
    if !done || turned == 0 || mirrored == 0 || wrong != 0 {
        std::process::exit(1);
    }
}
