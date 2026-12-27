//! Rust arm for the fog-vectors check (E5 re-root): calls
//! rust/render `Fog::vectors` natively. Case generation
//! mirrors driver.c exactly (same LCG, same branches, same
//! counters) so both arms print identical lines. Faults
//! 1-9 mirror faults.c; fault 10 is the does-nothing
//! library from stub.c (writes zeros). With no fog the
//! product caller returns before asking, so the sentinels
//! print unchanged and no fault applies.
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
    let (mut odds, mut surfaces) = (0, 0);
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());

    for c in 0..cases {
        let k = rng.next32();
        // Sentinels: what is not written must stay.
        let (mut distance, mut depth, mut eye_t) = (
            [111.0, 112.0, 113.0, 114.0],
            [222.0, 223.0, 224.0, 225.0],
            -7.0f32,
        );

        let mut scale = rng.range(0.0001, 0.01);
        let has_surface = k & 1 != 0;
        let mut surface = [0.0f32; 4];
        for i in 0..4 {
            surface[i] = rng.range(-1.0, 1.0) * if i == 3 { 2000.0 } else { 1.0 };
        }
        let mut model = [0.0f32; 16];
        for m in &mut model {
            *m = rng.range(-1.0, 1.0);
        }
        let (mut origin, mut eye, mut view_origin) = ([0.0f32; 3], [0.0f32; 3], [0.0f32; 3]);
        for i in 0..3 {
            origin[i] = rng.range(-4000.0, 4000.0);
            eye[i] = rng.range(-4000.0, 4000.0);
            view_origin[i] = rng.range(-4000.0, 4000.0);
        }
        let (mut axes, mut view_axes) = ([[0.0f32; 3]; 3], [[0.0f32; 3]; 3]);
        for i in 0..9 {
            axes[i / 3][i % 3] = rng.range(-1.0, 1.0);
            view_axes[i / 3][i % 3] = rng.range(-1.0, 1.0);
        }
        if (k >> 1) % 32 == 0 {
            odds += 1;
            match rng.next32() % 4 {
                0 => {
                    let v = rng.odd();
                    let i = (rng.next32() % 16) as usize;
                    model[i] = v;
                }
                1 => {
                    let v = rng.odd();
                    let i = (rng.next32() % 4) as usize;
                    surface[i] = v;
                }
                2 => {
                    let v = rng.odd();
                    let i = (rng.next32() % 3) as usize;
                    origin[i] = v;
                }
                _ => scale = rng.odd(),
            }
        }
        if has_surface {
            surfaces += 1;
        }
        let fog_num = if (k >> 8) % 16 == 0 { 0 } else { 1 };

        if fog_num != 0 {
            if fault == 1 {
                model[6] = model[2];
            }
            if fault == 2 {
                let t = axes[0][1];
                axes[0][1] = axes[1][0];
                axes[1][0] = t;
            }
            let mut plane = has_surface.then_some(surface);
            if fault == 3 {
                if let Some(p) = &mut plane {
                    p[3] = -p[3];
                }
            }
            if fault == 4 {
                scale = 1.0;
            }
            if fault == 10 {
                distance = [0.0; 4];
                if plane.is_some() {
                    depth = [0.0; 4];
                }
                eye_t = 0.0;
            } else {
                let at = render::FogSpot {
                    model,
                    origin,
                    axes,
                    eye,
                    view_origin,
                    view_forward: view_axes[0],
                };
                let v = render::Fog { scale, plane }.vectors(&at);
                distance = v.distance;
                if let Some(d) = v.depth {
                    depth = d;
                }
                eye_t = v.eye_t;
                if fault == 5 {
                    distance[3] = -distance[3];
                }
                if fault == 6 && plane.is_some() {
                    depth[3] += 1e-4;
                }
                if fault == 7 {
                    eye_t = if plane.is_some() { -eye_t } else { 0.0 };
                }
                if fault == 8 && plane.is_none() {
                    depth[0] = 0.0;
                }
                if fault == 9 {
                    distance[2] = -distance[2];
                }
            }
        }

        write!(out, "{c}").unwrap();
        for f in distance.iter().chain(depth.iter()).chain([eye_t].iter()) {
            write!(out, " {}", bits(*f)).unwrap();
        }
        writeln!(out).unwrap();
    }
    writeln!(out, "odd values: {odds}").unwrap();
    writeln!(out, "with surface: {surfaces}").unwrap();
    writeln!(out, "done").unwrap();
}
