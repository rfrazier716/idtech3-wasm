//! Rust arm for the entity-culling check (E5 re-root): calls
//! rust/render `Frustum` natively, never the binder. Case
//! generation mirrors driver.c exactly (same xorshift, same
//! branches, same evaluation order, same counters) so both arms
//! print identical lines. Faults 1-16 mirror faults.c; fault 17
//! is the does-nothing library from stub.c (everything In).
//!
//! usage: drive FAULT QUERIES

use std::io::{BufWriter, Write};

use render::{Cull, Frustum, Plane, Pose};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
    fn unit(&mut self) -> f32 {
        self.next() as f32 / 4294967296.0
    }
    fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }
    // Mostly modest, sometimes beyond ClearBounds' 99999, sometimes exact.
    fn coordinate(&mut self) -> f32 {
        match self.next() % 8 {
            0 => self.range(-200000.0, 200000.0),
            1 => ((self.next() % 9) as i32 - 4) as f32 * 16.0,
            _ => self.range(-300.0, 300.0),
        }
    }
    fn plane(&mut self) -> Plane {
        let mut normal = [0.0f32; 3];
        if self.next() % 4 == 0 {
            // axial, as a box test treats them differently; the C
            // assignment draws the sign before the index
            let sign = if self.next() % 2 != 0 { 1.0 } else { -1.0 };
            normal[(self.next() % 3) as usize] = sign;
        } else {
            for n in &mut normal {
                *n = self.range(-1.0, 1.0);
            }
            // VectorNormalize of q_math.c
            let length = normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2];
            if length != 0.0 {
                let ilength = 1.0 / (f64::from(length).sqrt() as f32);
                for n in &mut normal {
                    *n *= ilength;
                }
            }
        }
        let dist = if self.next() % 4 != 0 {
            self.range(-150.0, 150.0)
        } else {
            ((self.next() % 7) as i32 - 3) as f32 * 32.0
        };
        Plane { normal, dist }
    }
    fn pose(&mut self) -> Pose {
        let mut origin = [0.0f32; 3];
        for o in &mut origin {
            *o = self.coordinate();
        }
        let axis = if self.next() % 5 == 0 {
            // scaled, as for models with a scale
            let mut axis = [[0.0f32; 3]; 3];
            for row in &mut axis {
                for a in row {
                    *a = self.range(-2.0, 2.0);
                }
            }
            axis
        } else {
            let angles = [
                self.range(0.0, 360.0),
                self.range(0.0, 360.0),
                self.range(0.0, 360.0),
            ];
            angles_to_axis(angles)
        };
        Pose { origin, axis }
    }
    fn bounds(&mut self) -> [[f32; 3]; 2] {
        let mut b = [[0.0f32; 3]; 2];
        for i in 0..3 {
            let a = self.coordinate();
            let c = if self.next() % 6 != 0 {
                a + self.range(0.0, 200.0)
            } else {
                self.range(-50.0, 50.0)
            };
            b[0][i] = if a < c { a } else { c };
            b[1][i] = if a < c { c } else { a };
        }
        if self.next() % 20 == 0 {
            // the C chained assignment draws the inner index first
            let inner = (self.next() % 3) as usize;
            b[1][inner] = 0.0;
            let outer = (self.next() % 3) as usize;
            b[0][outer] = 0.0;
        }
        b
    }
    fn radius(&mut self) -> f32 {
        match self.next() % 6 {
            0 => 0.0,
            1 => (self.next() % 4) as f32 * 16.0,
            _ => self.range(0.0, 200.0),
        }
    }
}

/// AnglesToAxis from q_math.c: the trigonometry in double, rounded
/// to float, M_PI a float.
fn angles_to_axis(angles: [f32; 3]) -> [[f32; 3]; 3] {
    let factor = (std::f32::consts::PI * 2.0) / 360.0;
    let (sy, cy) = {
        let angle = angles[1] * factor;
        (f64::from(angle).sin() as f32, f64::from(angle).cos() as f32)
    };
    let (sp, cp) = {
        let angle = angles[0] * factor;
        (f64::from(angle).sin() as f32, f64::from(angle).cos() as f32)
    };
    let (sr, cr) = {
        let angle = angles[2] * factor;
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

fn answer(c: Cull) -> i32 {
    match c {
        Cull::In => 0,
        Cull::Clip => 1,
        Cull::Out => 2,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let queries: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(200000);
    let mut rng = Rng(88172645463325252);
    let mut counts = [[0i32; 3]; 2];
    let stdout = std::io::stdout();
    let mut out = BufWriter::new(stdout.lock());

    for q in 0..queries {
        let num_planes = if rng.next() % 2 != 0 { 4 } else { 5 };
        let planes: [Plane; 5] = std::array::from_fn(|_| rng.plane());
        let no_cull = rng.next() % 10 == 0;
        let pose = rng.pose();
        let bounds = rng.bounds();
        let mut point = [0.0f32; 3];
        for p in &mut point {
            *p = rng.coordinate();
        }
        let radius = rng.radius();

        let view = |count: usize, no_cull: bool| Frustum {
            planes: &planes[..count],
            no_cull,
        };

        // R_CullBox, faults 1-4
        let a0 = if fault == 17 {
            0
        } else {
            let count = if fault == 1 && num_planes == 5 {
                4 // far plane ignored
            } else {
                num_planes
            };
            let asked = if fault == 2 {
                // box in the middle only
                let c = [
                    (bounds[0][0] + bounds[1][0]) / 2.0,
                    (bounds[0][1] + bounds[1][1]) / 2.0,
                    (bounds[0][2] + bounds[1][2]) / 2.0,
                ];
                [c, c]
            } else {
                bounds
            };
            let mut r = answer(view(count, false).world_box(asked));
            if fault == 3 && r == 1 {
                r = 0; // clipped counts as inside
            }
            if fault == 4 && r == 2 && num_planes == 4 {
                r = 1;
            }
            r
        };

        // R_CullLocalBox, faults 5-8
        let a1 = if fault == 17 {
            0
        } else {
            let mut p = pose;
            if fault == 6 {
                p.origin = [0.0; 3]; // origin dropped
            }
            if fault == 7 {
                // axes transposed
                p.axis = std::array::from_fn(|i| std::array::from_fn(|j| pose.axis[j][i]));
            }
            if fault == 8 {
                // bounds do not start at 99999
                for i in 0..3 {
                    if pose.origin[i].abs() > 99999.0 {
                        p.origin[i] = 0.0;
                    }
                }
            }
            answer(view(num_planes, no_cull && fault != 5).local_box(&p, bounds))
        };

        // R_CullPointAndRadius, faults 9-13 (the Ex call below too)
        let ball = |count: usize| -> i32 {
            if fault == 17 {
                return 0;
            }
            let radius = if fault == 9 { radius * 0.99 } else { radius };
            let count = if fault == 11 && count == 5 { 4 } else { count };
            let mut r = answer(view(count, no_cull && fault != 10).ball(point, radius));
            if fault == 12 && r == 1 {
                r = 0;
            }
            if fault == 13 && r == 2 {
                r = 1;
            }
            r
        };
        let a2 = ball(num_planes);

        // R_CullLocalPointAndRadius, faults 14-16
        let a3 = if fault == 17 {
            0
        } else {
            let mut p = pose;
            if fault == 14 {
                p.origin = [0.0; 3];
            }
            if fault == 16 {
                p.axis = std::array::from_fn(|i| std::array::from_fn(|j| pose.axis[j][i]));
            }
            answer(view(num_planes, no_cull && fault != 15).ball(p.to_world(point), radius))
        };

        let ex_planes = 1 + (rng.next() % 5) as usize;
        let a4 = ball(ex_planes);

        counts[0][a0 as usize] += 1;
        counts[0][a1 as usize] += 1;
        counts[1][a2 as usize] += 1;
        counts[1][a3 as usize] += 1;
        counts[1][a4 as usize] += 1;
        writeln!(out, "{q} {a0} {a1} {a2} {a3} {a4}").unwrap();
    }
    writeln!(
        out,
        "boxes in {} clip {} out {}",
        counts[0][0], counts[0][1], counts[0][2]
    )
    .unwrap();
    writeln!(
        out,
        "balls in {} clip {} out {}",
        counts[1][0], counts[1][1], counts[1][2]
    )
    .unwrap();
    writeln!(out, "done").unwrap();
}
