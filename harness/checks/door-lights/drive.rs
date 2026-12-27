//! Rust arm for the door-lights check (E5 re-root): calls
//! rust/render `Placement::local` and `lamps_near_box`
//! natively, with the surface marking the C glue around
//! them made. Case generation mirrors driver.c exactly
//! (same LCG, same branches, same seen counters) so both
//! arms print identical lines: the entity flag, every
//! surface kind and light bits, and every light place as
//! float bits with NaN as "nan", sentinels included.
//! Faults 1-9 mirror faults.c, in the entry point each
//! sat in: faults 1-3 spoil the place-only call (the back
//! end), faults 4-9 the near-box call (the door, whose
//! placing inside it stays clean). Fault 10 is the
//! does-nothing library from stub.c (places not written,
//! mask 0, the marking still made).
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

/// AnglesToAxis from q_math.c: M_PI from math.h is a double, so the
/// angle is formed in double and rounded to float; the trigonometry
/// is in double, rounded to float.
fn angles_to_axis(angles: [f32; 3]) -> [[f32; 3]; 3] {
    let factor = (std::f64::consts::PI * 2.0) / 360.0;
    let (sy, cy) = {
        let angle = (f64::from(angles[1]) * factor) as f32;
        (f64::from(angle).sin() as f32, f64::from(angle).cos() as f32)
    };
    let (sp, cp) = {
        let angle = (f64::from(angles[0]) * factor) as f32;
        (f64::from(angle).sin() as f32, f64::from(angle).cos() as f32)
    };
    let (sr, cr) = {
        let angle = (f64::from(angles[2]) * factor) as f32;
        (f64::from(angle).sin() as f32, f64::from(angle).cos() as f32)
    };
    let forward = [cp * cy, cp * sy, -sp];
    let right = [
        -1.0 * sr * sp * cy + -1.0 * cr * -sy,
        -1.0 * sr * sp * sy + -1.0 * cr * cy,
        -1.0 * sr * cp,
    ];
    let up = [cr * sp * cy + -sr * -sy, cr * sp * sy + -sr * cy, cr * cp];
    [forward, right.map(|x| 0.0 - x), up]
}

struct Place {
    origin: [f32; 3],
    axis: [[f32; 3]; 3],
}

/// RandomPlace from driver.c.
fn random_place(rng: &mut Rng, k: u32) -> Place {
    let mut origin = [0.0f32; 3];
    for value in &mut origin {
        *value = rng.range(-4000.0, 4000.0);
    }
    let mut axis = [[0.0f32; 3]; 3];
    if k & 1 != 0 {
        let angles = [
            rng.range(-180.0, 180.0),
            rng.range(-180.0, 180.0),
            rng.range(-180.0, 180.0),
        ];
        axis = angles_to_axis(angles);
    } else if k & 2 != 0 {
        for i in 0..3 {
            for j in 0..3 {
                axis[i][j] = if i == j { 1.0 } else { 0.0 };
            }
        }
    } else {
        for i in 0..3 {
            for j in 0..3 {
                axis[i][j] = rng.range(-2.0, 2.0);
            }
        }
    }
    if k % 37 == 0 {
        let at = (rng.next32() % 9) as usize;
        axis[at / 3][at % 3] = rng.odd();
    }
    if k % 41 == 0 {
        let v = rng.odd();
        let j = (rng.next32() % 3) as usize;
        origin[j] = v;
    }
    Place { origin, axis }
}

const MAX_DLIGHTS: usize = 32;
const SURFACES: usize = 24;
// SF_FACE, SF_GRID, SF_TRIANGLES, SF_MDV, SF_POLY, SF_FLARE.
const KINDS: [i32; 6] = [2, 3, 4, 6, 5, 9];

#[derive(Clone, Copy)]
struct Lamp {
    origin: [f32; 3],
    radius: f32,
    transformed: [f32; 3],
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(100000);
    let mut rng = Rng(0x2545F4914F6CDD1D);
    let (mut none, mut some, mut all, mut full, mut odd_seen, mut back_end) = (0, 0, 0, 0, 0, 0);
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, stdout.lock());

    for c in 0..cases {
        let k = rng.next32();
        let count = if k % 9 == 0 {
            MAX_DLIGHTS
        } else {
            (rng.next32() % 12) as usize
        };
        // The 0x5a fill of driver.c, in the places nobody writes.
        let sentinel = f32::from_bits(0x5a5a5a5a);
        let mut lamps = [Lamp {
            origin: [0.0; 3],
            radius: 0.0,
            transformed: [sentinel; 3],
        }; MAX_DLIGHTS + 4];
        let body = random_place(&mut rng, k >> 8);

        // A door near a few lights.
        // bounds[corner][axis] in driver.c; kept that way here.
        let mut corners = [[0.0f32; 3]; 2];
        for i in 0..3 {
            let a = rng.range(-600.0, 600.0);
            let b = a + rng.range(0.0, 300.0);
            corners[0][i] = a;
            corners[1][i] = b;
        }
        if k % 53 == 1 {
            let v = rng.odd();
            let corner = (rng.next32() % 2) as usize;
            let i = (rng.next32() % 3) as usize;
            corners[corner][i] = v;
        }
        if k % 59 == 2 {
            corners.swap(0, 1);
        }
        let first_surface = (rng.next32() % 8) as usize;
        let num_surfaces = (rng.next32() % (SURFACES as u32 - 8)) as usize;
        let mut kinds = [0i32; SURFACES];
        // The 0x6b fill of driver.c, in the bits nobody writes.
        let mut surface_bits = [0x6b6b6b6bu32; SURFACES];
        for kind in &mut kinds {
            *kind = KINDS[(rng.next32() % 6) as usize];
        }
        for lamp in lamps.iter_mut().take(count) {
            let mut local = [0.0f32; 3];
            for j in 0..3 {
                local[j] = rng.range(corners[0][j] - 500.0, corners[1][j] + 500.0);
            }
            // Put the light there in the world, so near and far both occur.
            lamp.origin = body.origin;
            for j in 0..3 {
                for t in 0..3 {
                    lamp.origin[t] += local[j] * body.axis[j][t];
                }
            }
            lamp.radius = if rng.next32() % 13 == 0 {
                rng.odd()
            } else {
                rng.range(0.0, 400.0)
            };
            if rng.next32() % 97 == 0 {
                let v = rng.odd();
                let j = (rng.next32() % 3) as usize;
                lamp.origin[j] = v;
            }
            for _ in 0..3 {
                rng.unit();
            }
        }
        let num_lamps: i32 = if k % 211 == 3 { -1 } else { count as i32 };
        let mut need_dlights: i32 = 0x77;

        // Places the first `asked` lamps in the body's space. The
        // place-only call carries faults 1-3; the placing inside the
        // near-box call is clean of them, as it was.
        let place = |lamps: &mut [Lamp], asked: i32, at: &Place, spoil: bool| {
            if spoil && fault == 1 {
                return;
            }
            let mut axis = at.axis;
            if spoil && fault == 2 {
                for i in 0..3 {
                    for j in 0..3 {
                        axis[i][j] = at.axis[j][i];
                    }
                }
            }
            let origin = if spoil && fault == 3 {
                [0.0; 3]
            } else {
                at.origin
            };
            let placement = render::Placement { origin, axis };
            for lamp in lamps.iter_mut().take(asked.max(0) as usize) {
                lamp.transformed = placement.local(lamp.origin);
            }
        };

        if k % 5 == 4 {
            // The back end: only the places.
            let seed = rng.next32();
            let at = random_place(&mut rng, seed);
            if fault != 10 {
                place(&mut lamps, num_lamps, &at, true);
            }
            back_end += 1;
        } else {
            let mask: u32 = if fault == 10 {
                0
            } else {
                let mut asked = num_lamps;
                let mut asked_corners = corners;
                if fault == 4 {
                    asked_corners.swap(0, 1);
                }
                if fault == 5 && asked > 0 {
                    asked -= 1;
                }
                place(&mut lamps, asked, &body, false);
                let reach = |lamp: &Lamp| {
                    if fault == 6 {
                        lamp.radius * 0.99
                    } else {
                        lamp.radius
                    }
                };
                let mut mask = render::lamps_near_box(
                    asked_corners,
                    lamps
                        .iter()
                        .take(asked.max(0) as usize)
                        .map(|lamp| (lamp.transformed, reach(lamp))),
                );
                if fault == 7 {
                    mask <<= 1;
                }
                if fault == 8 && asked > 1 {
                    mask &= !1;
                }
                if fault == 9 {
                    lamps[0].transformed[0] += 0.5;
                }
                mask
            };
            need_dlights = (mask != 0) as i32;
            // Every face, curve and triangle surface of the door gets
            // the bits; other kinds keep the sentinel.
            for i in first_surface..first_surface + num_surfaces {
                if matches!(kinds[i], 2 | 3 | 4) {
                    surface_bits[i] = mask;
                }
            }
            let mut seen_mask = 0u32;
            let mut any = false;
            for i in 0..SURFACES {
                if i >= first_surface
                    && i < first_surface + num_surfaces
                    && matches!(kinds[i], 2 | 3 | 4)
                {
                    seen_mask = surface_bits[i];
                    any = true;
                }
            }
            if any && count > 0 {
                if seen_mask == 0 {
                    none += 1;
                } else if seen_mask
                    == if count >= 32 {
                        0xffffffff
                    } else {
                        (1u32 << count) - 1
                    }
                {
                    all += 1;
                    if count == MAX_DLIGHTS {
                        full += 1;
                    }
                } else {
                    some += 1;
                }
            }
        }

        write!(out, "{c} {need_dlights}").unwrap();
        for i in 0..SURFACES {
            write!(out, " {} {:08x}", kinds[i], surface_bits[i]).unwrap();
        }
        for lamp in &lamps {
            for value in lamp.transformed {
                if value.is_nan() {
                    odd_seen += 1;
                }
                write!(out, " {}", bits(value)).unwrap();
            }
        }
        writeln!(out).unwrap();
    }
    writeln!(
        out,
        "seen: none, some, all, all 32, not a number, back end: {none} {some} {all} {full} {odd_seen} {back_end}"
    )
    .unwrap();
    writeln!(out, "done").unwrap();
}
