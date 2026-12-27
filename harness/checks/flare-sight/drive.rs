//! Rust arm for the flare-sight check (E5 re-root): calls
//! rust/render `sight` natively. Case generation mirrors
//! driver.c exactly (same LCG, same branches, same counters)
//! so both arms print identical lines. Faults 1-8 mirror
//! faults.c; fault 9 is the does-nothing library from
//! stub.c (always says no, out untouched).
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
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(200000);
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let (mut odds, mut seen, mut behind) = (0, 0, 0);
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());

    for c in 0..cases {
        let k = rng.next32();
        // Sentinel the C arm leaves in out when the point is not wanted.
        let sentinel = f32::from_bits(0x11111111);
        let mut answer = [sentinel; 4];
        let (mut model, mut projection) = ([0.0f32; 16], [0.0f32; 16]);
        for i in 0..16 {
            model[i] = if i % 5 == 0 {
                1.0
            } else {
                rng.range(-0.1, 0.1)
            };
            projection[i] = if i % 5 == 0 {
                rng.range(0.5, 2.0)
            } else {
                rng.range(-0.3, 0.3)
            };
        }
        model[12] = rng.range(-50.0, 50.0);
        model[13] = rng.range(-50.0, 50.0);
        model[14] = rng.range(-50.0, 50.0);
        projection[11] = if k & 2 != 0 {
            1.0
        } else {
            rng.range(-1.2, 1.2)
        };
        projection[15] = if k & 4 != 0 {
            rng.range(1.0, 40.0)
        } else {
            rng.range(-2.0, 2.0)
        };
        let (mut point, mut normal, mut origin) = ([0.0f32; 3], [0.0f32; 3], [0.0f32; 3]);
        for i in 0..3 {
            point[i] = rng.range(-40.0, 40.0);
            normal[i] = rng.range(-1.0, 1.0);
            origin[i] = rng.range(-40.0, 40.0);
        }
        let mut viewport = [
            (rng.next32() % 64) as i32,
            (rng.next32() % 64) as i32,
            1 + (rng.next32() % 2000) as i32,
            1 + (rng.next32() % 1200) as i32,
        ];
        if k & 24 == 0 {
            normal = [0.0; 3];
        }
        if (k >> 5) % 32 == 0 {
            odds += 1;
            match rng.next32() % 5 {
                0 => {
                    let v = rng.odd();
                    let i = (rng.next32() % 3) as usize;
                    point[i] = v;
                }
                1 => {
                    let v = rng.odd();
                    let i = (rng.next32() % 3) as usize;
                    normal[i] = v;
                }
                2 => {
                    let v = rng.odd();
                    let i = (rng.next32() % 16) as usize;
                    model[i] = v;
                }
                3 => {
                    let v = rng.odd();
                    let i = (rng.next32() % 16) as usize;
                    projection[i] = v;
                }
                _ => {
                    let v = rng.odd();
                    let i = (rng.next32() % 3) as usize;
                    origin[i] = v;
                }
            }
        }

        if fault == 1 {
            point[2] = 0.0;
        }
        if fault == 2 {
            origin[0] = 0.0;
        }
        let facing = if k & 32 != 0 {
            None
        } else {
            if fault == 3 {
                normal[1] = -normal[1];
            }
            Some(normal)
        };
        if fault == 4 {
            viewport[0] = 0;
        }
        if fault == 5 {
            viewport[3] = viewport[2];
        }
        let wanted = if fault == 9 {
            0
        } else {
            let view = render::Viewpoint {
                origin,
                model: &model,
                projection: &projection,
                viewport,
            };
            match render::sight(point, facing, &view) {
                Some(s) => {
                    answer = [s.window[0], s.window[1], s.eye_depth, s.fade];
                    1
                }
                None => 0,
            }
        };
        if fault == 6 && wanted != 0 {
            answer[2] = -answer[2];
        }
        if fault == 7 && wanted != 0 {
            answer[0] += 1.0;
        }
        if fault == 8 && wanted != 0 {
            answer[3] = 1.0;
        }
        seen += wanted;
        if wanted == 0 {
            behind += 1;
        }
        writeln!(
            out,
            "{c} {wanted} {} {} {} {}",
            bits(answer[0]),
            bits(answer[1]),
            bits(answer[2]),
            bits(answer[3])
        )
        .unwrap();
    }
    writeln!(out, "odd values: {odds}").unwrap();
    writeln!(out, "seen: {seen}, not wanted: {behind}").unwrap();
    writeln!(out, "done").unwrap();
}
