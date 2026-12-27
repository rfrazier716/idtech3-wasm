//! Rust arm for the light-probe check (E5 re-root): calls
//! rust/render `nearest_probe` natively, with the gate the
//! C glue around it made (probes off or a count not above
//! zero answers 0 without asking) and its reach, the world
//! size squared. Case generation mirrors driver.c exactly
//! (same LCG, same branches, same seen counters) so both
//! arms print identical lines. Faults 1-8 mirror faults.c;
//! fault 9 is the does-nothing library from stub.c (always
//! 0). Fault 6 is the shifted stride: probes are read 4
//! bytes earlier each step from the byte layout driver.c
//! sets up (40 cubemaps of 84 bytes, filled with 0x5a, the
//! place at offset 64 in each).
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

const PROBES: usize = 40;
// sizeof(cubemap_t) in the C arm: name[64], origin, parallaxRadius,
// image pointer; the place sits at offset 64.
const CUBEMAP_BYTES: usize = 84;
const ORIGIN_OFFSET: usize = 64;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(100000);
    let mut rng = Rng(0x2545F4914F6CDD1D);
    let (mut off, mut none, mut first, mut last, mut middle, mut tie, mut odd_seen) =
        (0, 0, 0, 0, 0, 0, 0);
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());

    for c in 0..cases {
        let k = rng.next32();
        let spread = if k % 7 == 0 {
            300000.0
        } else if k % 3 == 0 {
            20.0
        } else {
            3000.0
        };
        let count: i32 = if k % 17 == 0 {
            0
        } else if k % 19 == 0 {
            -3
        } else {
            (rng.next32() % (PROBES as u32 + 1)) as i32
        };
        let cubes_on = k % 11 != 0;
        let mut probes = [[0.0f32; 3]; PROBES];
        for i in 0..PROBES {
            for j in 0..3 {
                probes[i][j] = rng.range(-spread, spread);
            }
            if k % 5 == 0 && i > 0 && rng.next32() % 3 == 0 {
                probes[i] = probes[i - 1];
            }
            if k % 29 == 0 && rng.next32() % 4 == 0 {
                let v = rng.odd();
                let j = (rng.next32() % 3) as usize;
                probes[i][j] = v;
            }
        }
        let mut point = [0.0f32; 3];
        for j in 0..3 {
            point[j] = rng.range(-spread, spread);
        }
        if k % 31 == 0 {
            let v = rng.odd();
            let j = (rng.next32() % 3) as usize;
            point[j] = v;
        }
        if k % 13 == 0 && count > 0 {
            // VectorCopy expands its source per component, so the
            // index is drawn once for each component of the point.
            for j in 0..3 {
                point[j] = probes[(rng.next32() % count as u32) as usize][j];
            }
        }

        let answer = if !cubes_on || count <= 0 {
            0
        } else if fault == 9 {
            0
        } else {
            let mut asked = count;
            if fault == 2 && asked > 0 {
                asked -= 1;
            }
            let mut at = point;
            if fault == 3 {
                at[2] = 0.0;
            }
            // WORLD_SIZE squared, as the C glue passes it.
            let mut within = 262144.0f32 * 262144.0;
            if fault == 4 {
                within *= 4.0;
            }
            if fault == 5 {
                within *= 0.99;
            }
            let places: Vec<[f32; 3]> = if fault == 6 {
                // The stride 4 bytes short, over the 0x5a filled layout.
                let mut bytes = [0x5au8; PROBES * CUBEMAP_BYTES];
                for (i, probe) in probes.iter().enumerate() {
                    for (j, value) in probe.iter().enumerate() {
                        let at = i * CUBEMAP_BYTES + ORIGIN_OFFSET + j * 4;
                        bytes[at..at + 4].copy_from_slice(&value.to_bits().to_le_bytes());
                    }
                }
                (0..asked as usize)
                    .map(|i| {
                        [0, 1, 2].map(|j| {
                            let at = ORIGIN_OFFSET + i * (CUBEMAP_BYTES - 4) + j * 4;
                            f32::from_bits(u32::from_le_bytes(
                                bytes[at..at + 4].try_into().unwrap(),
                            ))
                        })
                    })
                    .collect()
            } else {
                probes[..asked as usize].to_vec()
            };
            let mut r = render::nearest_probe(at, within, places.iter().copied()) as i32;
            if fault == 1 {
                r = if r > 0 { r - 1 } else { r };
            }
            if fault == 7 && r > 1 {
                r -= 1;
            }
            if fault == 8 && asked > 1 && r > 0 && r < asked {
                // Ties go to the later probe.
                let dist = |place: [f32; 3]| {
                    let mut d = 0.0f32;
                    for j in 0..3 {
                        d += (at[j] - place[j]) * (at[j] - place[j]);
                    }
                    d
                };
                if dist(places[(r - 1) as usize]) == dist(places[r as usize]) {
                    r += 1;
                }
            }
            r
        };

        if !cubes_on {
            off += 1;
        } else if answer == 0 {
            none += 1;
        } else if answer == 1 {
            first += 1;
        } else if answer == count {
            last += 1;
        } else {
            middle += 1;
        }
        if k % 5 == 0 && answer > 0 {
            tie += 1;
        }
        if k % 29 == 0 || k % 31 == 0 {
            odd_seen += 1;
        }
        writeln!(out, "{c} {answer}").unwrap();
    }
    writeln!(
        out,
        "seen: off, none, first, last, middle, ties, not a number: {off} {none} {first} {last} {middle} {tie} {odd_seen}"
    )
    .unwrap();
    writeln!(out, "done").unwrap();
}
