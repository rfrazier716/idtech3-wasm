//! Rust arm for the fog-holding check (E5 re-root): calls
//! rust/render `fog_holding` and `Extent` natively,
//! replicating the product callers' guards and assembly
//! (no-world-model and crosshair returns, frame centers,
//! the IQM default box, the polygon loop and its no-world
//! and one-fog returns). Case generation mirrors driver.c
//! exactly (same LCG, same branches, same counters) so
//! both arms print identical lines. Faults 1-8 mirror
//! faults.c at the same boundary (ball, frame and polygon
//! entries); fault 9 is the does-nothing library from
//! stub.c (finds no fog).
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
    // Coarse steps, so that touching sides (equal values) happen often.
    fn coarse(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * (self.next32() % 17) as f32 / 16.0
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
    fn value(&mut self, coarse: bool) -> f32 {
        if coarse {
            self.coarse(-64.0, 64.0)
        } else {
            self.range(-64.0, 64.0)
        }
    }
    fn spoil(&mut self, f: &mut [f32], odds: &mut i32) {
        if self.next32() % 24 == 0 {
            let v = self.odd();
            let i = (self.next32() % f.len() as u32) as usize;
            f[i] = v;
            *odds += 1;
        }
    }
}

type Volumes = Vec<[[f32; 3]; 2]>;

fn ball(fault: i32, mut center: [f32; 3], mut radius: f32, volumes: &Volumes) -> i32 {
    if fault == 9 {
        return 0;
    }
    if fault == 1 {
        radius *= 1.0001;
    }
    if fault == 2 {
        center[2] = 0.0;
    }
    let volumes: &[[[f32; 3]; 2]] = if fault == 3 && volumes.len() > 1 {
        &volumes[1..]
    } else if fault == 4 && !volumes.is_empty() {
        &volumes[..volumes.len() - 1]
    } else {
        volumes
    };
    let extent = render::Extent::Ball { center, radius };
    render::fog_holding(volumes.iter().copied(), &extent) as i32 + i32::from(fault == 5)
}

fn frame(fault: i32, origin: [f32; 3], mut frame: [[f32; 3]; 2], volumes: &Volumes) -> i32 {
    if fault == 9 {
        return 0;
    }
    if fault == 6 {
        frame[1][0] = frame[0][0];
    }
    let extent = render::Extent::ball_around(origin, frame, |x| x.sqrt());
    render::fog_holding(volumes.iter().copied(), &extent) as i32
}

fn poly(fault: i32, corners: &[[f32; 3]], volumes: &Volumes) -> i32 {
    if fault == 9 {
        return 0;
    }
    let corners: &[[f32; 3]] = if fault == 7 && corners.len() > 1 {
        &corners[..corners.len() - 1]
    } else if fault == 8 && corners.len() > 1 {
        &corners[1..]
    } else {
        corners
    };
    render::Extent::span_of(corners.iter().copied()).map_or(0, |span| {
        render::fog_holding(volumes.iter().copied(), &span) as i32
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(200000);
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let (mut odds, mut inside) = (0, 0);
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());

    for c in 0..cases {
        let k = rng.next32();
        let kind = k % 5;
        // MakeWorld: volumes are fogs[1..numfogs], in order.
        let numfogs = 1 + (rng.next32() % 7) as usize;
        let coarse_world = (k >> 3) & 1 != 0;
        let mut volumes: Volumes = Vec::new();
        for _ in 1..numfogs {
            let mut bounds = [[0.0f32; 3]; 2];
            for j in 0..3 {
                let a = rng.value(coarse_world);
                let b = rng.value(coarse_world);
                bounds[0][j] = if a < b { a } else { b };
                bounds[1][j] = if a < b { b } else { a };
            }
            volumes.push(bounds);
        }
        let no_world_model = (k >> 4) % 16 == 0;
        let mut origin = [0.0f32; 3];
        for o in &mut origin {
            *o = rng.value((k >> 5) & 1 != 0);
        }
        rng.spoil(&mut origin, &mut odds);

        let answer = match kind {
            0 => {
                // Sprite.
                let mut radius = rng.coarse(0.0, 32.0);
                rng.spoil(std::slice::from_mut(&mut radius), &mut odds);
                let crosshair = (k >> 8) % 16 == 0;
                if no_world_model || crosshair {
                    0
                } else {
                    ball(fault, origin, radius, &volumes)
                }
            }
            1 => {
                // MD3 frame.
                let _frame = (k >> 8) & 1;
                let mut local = [0.0f32; 3];
                for o in &mut local {
                    *o = rng.value(true) / 4.0;
                }
                let mut radius = rng.coarse(0.0, 32.0);
                rng.spoil(&mut local, &mut odds);
                rng.spoil(std::slice::from_mut(&mut radius), &mut odds);
                if no_world_model {
                    0
                } else {
                    let center = [
                        origin[0] + local[0],
                        origin[1] + local[1],
                        origin[2] + local[2],
                    ];
                    ball(fault, center, radius, &volumes)
                }
            }
            2 => {
                // MDR frame.
                let _num_bones = 1 + rng.next32() % 4;
                let _frame = rng.next32() % 3;
                let mut local = [0.0f32; 3];
                for o in &mut local {
                    *o = rng.value(true) / 4.0;
                }
                let mut radius = rng.coarse(0.0, 32.0);
                rng.spoil(&mut local, &mut odds);
                rng.spoil(std::slice::from_mut(&mut radius), &mut odds);
                if no_world_model {
                    0
                } else {
                    let center = [
                        origin[0] + local[0],
                        origin[1] + local[1],
                        origin[2] + local[2],
                    ];
                    ball(fault, center, radius, &volumes)
                }
            }
            3 => {
                // IQM: its frame bounds, or none (the default box).
                let frame_index = ((k >> 8) & 1) as usize;
                let mut bounds = [0.0f32; 12];
                for i in 0..3 {
                    let p = rng.value(true) / 2.0;
                    let q = rng.value(false) / 2.0;
                    bounds[frame_index * 6 + i] = if p < q { p } else { q };
                    bounds[frame_index * 6 + 3 + i] = if p < q { q } else { p };
                }
                rng.spoil(&mut bounds[frame_index * 6..frame_index * 6 + 6], &mut odds);
                let frame_bounds = if (k >> 9) % 8 != 0 {
                    [
                        [
                            bounds[frame_index * 6],
                            bounds[frame_index * 6 + 1],
                            bounds[frame_index * 6 + 2],
                        ],
                        [
                            bounds[frame_index * 6 + 3],
                            bounds[frame_index * 6 + 4],
                            bounds[frame_index * 6 + 5],
                        ],
                    ]
                } else {
                    [[-8.0; 3], [8.0; 3]]
                };
                if no_world_model {
                    0
                } else {
                    frame(fault, origin, frame_bounds, &volumes)
                }
            }
            _ => {
                // Polygons: one to three at a time, 1 to 8 corners.
                let n = 1 + (rng.next32() % 8) as usize;
                let count = 1 + (rng.next32() % 3) as usize;
                let mut verts = vec![[0.0f32; 3]; n * count];
                for v in &mut verts {
                    for o in v.iter_mut() {
                        *o = rng.value((k >> 5) & 1 != 0);
                    }
                    rng.spoil(v, &mut odds);
                }
                let no_world = (k >> 8) % 32 == 0;
                let mut packed = 0;
                for p in 0..count {
                    let fog_index = if no_world || numfogs == 1 {
                        0
                    } else {
                        poly(fault, &verts[p * n..(p + 1) * n], &volumes)
                    };
                    packed = packed * 8 + fog_index;
                }
                packed
            }
        };
        if answer != 0 {
            inside += 1;
        }
        writeln!(out, "{c} {kind} {answer}").unwrap();
    }
    writeln!(out, "inside a fog: {inside}").unwrap();
    writeln!(out, "odd values: {odds}").unwrap();
    writeln!(out, "done").unwrap();
}
