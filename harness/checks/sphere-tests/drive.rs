//! Rust arm for the sphere-tests check (E5 re-root): calls
//! rust/render `Ball::touches` and `Ball::around` natively.
//! Case generation mirrors driver.c exactly (same LCG, same
//! branches, same seen counters) so both arms print
//! identical lines, floats as bits with NaN as "nan". The
//! holding ball starts from a sentinel, as in driver.c, so
//! the does-nothing library leaves it standing. Faults 1-8
//! mirror faults.c; fault 9 is that library from stub.c
//! (never touches, writes nothing).
//!
//! usage: drive FAULT CASES

use std::io::Write;

struct Rng(u64);

impl Rng {
    fn next32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
    fn unit(&mut self) -> f32 {
        (self.next32() & 0xffffff) as f32 / 16777216.0
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
    fn odd(&mut self) -> f32 {
        let v = [
            0.0,
            -0.0,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
            1e30,
            -1e30,
            1e-30,
        ];
        v[(self.next32() % 8) as usize]
    }
}

fn bits(f: f32) -> String {
    if f.is_nan() {
        "nan".to_string()
    } else {
        format!("{:08x}", f.to_bits())
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(100000);
    let mut rng = Rng(0x2545F4914F6CDD1D);
    let (mut touch_seen, mut apart, mut edge, mut inside, mut odd_seen, mut negative) =
        (0, 0, 0, 0, 0, 0);
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());

    for c in 0..cases {
        let k = rng.next32();
        let spread = if k % 7 == 0 {
            100000.0
        } else if k % 3 == 0 {
            20.0
        } else {
            2000.0
        };
        let (mut a, mut b) = ([0.0f32; 3], [0.0f32; 3]);
        let mut r1 = rng.range(0.0, spread);
        let mut r2 = rng.range(0.0, spread);
        for j in 0..3 {
            a[j] = rng.range(-spread, spread);
            b[j] = rng.range(-spread, spread);
        }
        if k % 5 == 0 {
            b = a;
            let j = (rng.next32() % 3) as usize;
            b[j] += r1 + r2;
            edge += 1;
        }
        if k % 11 == 0 {
            b = a;
        }
        if k % 13 == 0 {
            r2 = 0.0;
        }
        if k % 17 == 0 {
            r1 = -r1;
            negative += 1;
        }
        if k % 19 == 0 {
            r2 = -r2;
            negative += 1;
        }
        if k % 29 == 0 {
            if rng.next32() & 1 != 0 {
                let v = rng.odd();
                let j = (rng.next32() % 3) as usize;
                a[j] = v;
            } else {
                r1 = rng.odd();
            }
            odd_seen += 1;
        }
        if k % 31 == 0 {
            if rng.next32() & 1 != 0 {
                let v = rng.odd();
                let j = (rng.next32() % 3) as usize;
                b[j] = v;
            } else {
                r2 = rng.odd();
            }
            odd_seen += 1;
        }

        let touch = if fault == 9 {
            0
        } else if fault == 4 {
            // Touching does not count.
            let mut d = 0.0f32;
            for j in 0..3 {
                d += (a[j] - b[j]) * (a[j] - b[j]);
            }
            let r = r1 + r2;
            (d < r * r) as i32
        } else {
            let mut at = a;
            let (mut radius1, mut radius2) = (r1, r2);
            if fault == 1 {
                radius1 *= 1.01;
            }
            if fault == 2 {
                at[2] = b[2];
            }
            if fault == 3 {
                radius1 = if radius1 < 0.0 { -radius1 } else { radius1 };
                radius2 = if radius2 < 0.0 { -radius2 } else { radius2 };
            }
            render::Ball {
                at,
                radius: radius1,
            }
            .touches(render::Ball {
                at: b,
                radius: radius2,
            }) as i32
        };

        // Sentinel the C arm starts from; the stub leaves it standing.
        let sentinel = f32::from_bits(0x11111111);
        let (mut mid, mut radius) = ([sentinel; 3], 0.0f32);
        if fault != 9 {
            let ball =
                render::Ball { at: a, radius: r1 }.around(render::Ball { at: b, radius: r2 });
            mid = ball.at;
            radius = ball.radius;
            if fault == 5 {
                radius = if r1 > r2 { r1 } else { r2 };
            }
            if fault == 6 {
                mid[2] = a[2];
            }
            if fault == 7 {
                radius += 0.001 * radius;
            }
            if fault == 8 && r1 < r2 {
                radius = radius - r2 + r1;
            }
        }

        if touch != 0 {
            touch_seen += 1;
        } else {
            apart += 1;
        }
        if radius >= r1 && radius >= r2 {
            inside += 1;
        }
        writeln!(
            out,
            "{c} {touch} {} {} {} {}",
            bits(mid[0]),
            bits(mid[1]),
            bits(mid[2]),
            bits(radius)
        )
        .unwrap();
    }
    writeln!(
        out,
        "seen: touch, apart, exact edge, holds both, not a number, negative reach: {touch_seen} {apart} {edge} {inside} {odd_seen} {negative}"
    )
    .unwrap();
    writeln!(out, "done").unwrap();
}
