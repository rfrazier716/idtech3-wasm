//! Rust arm for the model-detail check (E5 re-root): calls
//! rust/render `Detail::level` natively. Case generation
//! mirrors driver.c exactly (same LCG, same MD3/MDR bounds,
//! views and settings; the frame's bounds are the ones the
//! product text picks; where an assignment draws on both
//! sides, the right side draws first, as the C compiler
//! orders it) so both arms print identical lines.
//! Faults 1-11 mirror faults.c; fault 12 is the library from
//! stub.c, which always answers 0.
//!
//! usage: drive FAULT CASES

use render::{Detail, Lens};

struct Gen {
    state: u64,
}

impl Gen {
    fn next32(&mut self) -> u32 {
        self.state = self
            .state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.state >> 33) as u32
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
    fn random_bounds(&mut self) -> [[f32; 3]; 2] {
        let mut bounds = [[0.0; 3]; 2];
        for i in 0..3 {
            bounds[0][i] = -self.range(0.0, 64.0);
            bounds[1][i] = self.range(0.0, 64.0);
        }
        match self.next32() % 16 {
            0 => bounds = [[0.0; 3]; 2], // no size
            1 => {
                // As the C compiler orders bounds[next32() % 2][next32() % 3] = odd().
                let value = self.odd();
                let side = (self.next32() % 2) as usize;
                let axis = (self.next32() % 3) as usize;
                bounds[side][axis] = value;
            }
            2 => bounds.swap(0, 1),
            3 => {
                for side in &mut bounds {
                    for value in side {
                        *value *= 40.0;
                    }
                }
            }
            _ => {}
        }
        bounds
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[allow(clippy::too_many_arguments)]
fn level(
    fault: i32,
    mut levels: i32,
    mut scale: f32,
    mut bias: i32,
    bounds: Option<[[f32; 3]; 2]>,
    at: [f32; 3],
    eye: [f32; 3],
    forward: [f32; 3],
    projection: [f32; 16],
) -> i32 {
    if fault == 12 {
        return 0;
    }
    let mut bounds = bounds;
    let mut at = at;
    let mut eye = eye;
    let mut forward = forward;
    let mut projection = projection;
    if fault == 1 {
        bias = 0; // r_lodbias ignored
    }
    if fault == 2 {
        scale *= 0.5; // r_lodscale halved
    }
    if fault == 3 {
        eye = [0.0; 3]; // view from the origin
    }
    if fault == 4 {
        forward = forward.map(|f| -f); // looking backwards
    }
    if fault == 5 {
        // Matrix transposed, as faults.c swaps it.
        for i in 0..4 {
            projection.swap(i * 4 + 1, 4 + i);
        }
    }
    if fault == 6 {
        if let Some(b) = &mut bounds {
            b[0] = [0.0; 3]; // mins ignored
        }
    }
    if fault == 7 && levels > 1 {
        levels -= 1; // one level lost
    }
    if fault == 8 {
        for i in 0..3 {
            at[i] += forward[i]; // one unit farther
        }
    }
    if fault == 9 {
        if let Some(b) = &mut bounds {
            for side in b {
                for value in side {
                    *value *= 1.01; // ball 1% larger
                }
            }
        }
    }
    let lens = Lens {
        eye,
        forward,
        projection,
    };
    let mut r = Detail { scale, bias }.level(levels, &lens, bounds.unwrap_or([[0.0; 3]; 2]), at);
    if fault == 10 && levels > 1 && r < levels - 1 {
        r += 1; // one level coarser
    }
    if fault == 11 && levels > 1 {
        r = levels - 1 - r; // order reversed
    }
    r
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(200000);
    let mut g = Gen {
        state: 0x9e3779b97f4a7c15,
    };
    let (mut behind, mut histogram) = (0, [0; 8]);
    for c in 0..cases {
        let k = g.next32();
        let levels = [0, 1, 2, 2, 3, 3, 3, 2, 3, 4, 5, 8, 3, 2, 3, 3][(k % 16) as usize];
        let frame = (g.next32() % 4) as usize;
        let mut frames = [[[0.0; 3]; 2]; 4];
        if (k >> 4) & 1 == 1 {
            // MDR: the bone count is drawn, then every frame's bounds.
            let _bones = g.next32() % 4;
            for f in &mut frames {
                *f = g.random_bounds();
            }
        } else {
            for f in &mut frames {
                *f = g.random_bounds();
            }
        }
        let scale = if (k >> 5) % 4 != 0 {
            1.0
        } else if g.next32() % 8 != 0 {
            g.range(-5.0, 40.0)
        } else {
            g.odd()
        };
        let bias = if (k >> 7) % 4 != 0 {
            0
        } else if g.next32() % 8 != 0 {
            (g.next32() % 7) as i32 - 3
        } else {
            (g.next32() % 200001) as i32 - 100000
        };
        let mut eye = [0.0; 3];
        for value in &mut eye {
            *value = g.range(-4000.0, 4000.0);
        }
        let mut forward = [0.0; 3];
        if (k >> 9) % 4 != 0 {
            for value in &mut forward {
                *value = g.range(-1.0, 1.0);
            }
            // VectorNormalize, as q_math.c writes it.
            let length = dot(forward, forward);
            if length != 0.0 {
                let ilength = 1.0 / (length as f64).sqrt() as f32;
                for value in &mut forward {
                    *value *= ilength;
                }
            }
        } else {
            let sign = if g.next32() % 2 == 1 { 1.0 } else { -1.0 };
            let axis = (g.next32() % 3) as usize;
            forward[axis] = sign;
        }
        let mut m = [0.0; 16];
        if (k >> 11) % 16 != 0 {
            m[0] = g.range(0.5, 3.0);
            m[5] = g.range(0.5, 3.0);
            if (k >> 15) % 8 == 0 {
                m[8] = g.range(-0.1, 0.1);
                m[9] = g.range(-0.1, 0.1);
            }
            m[10] = g.range(-1.01, -1.0);
            m[11] = -1.0;
            m[14] = g.range(-10.0, -1.0);
        } else {
            for value in &mut m {
                *value = g.range(-3.0, 3.0);
            }
            if g.next32() % 2 == 1 {
                let value = g.odd();
                let at = (g.next32() % 16) as usize;
                m[at] = value;
            }
        }
        let a = g.next32() % 8;
        let depth = match a {
            0 => -g.range(0.0, 2000.0),
            1 => 0.0,
            2 => g.range(0.0, 16.0),
            _ => g.range(0.0, 1.0) * g.range(0.0, 1.0) * 8000.0,
        };
        let mut lateral = [0.0; 3];
        for value in &mut lateral {
            *value = if g.next32() % 4 != 0 {
                g.range(-200.0, 200.0)
            } else {
                0.0
            };
        }
        if a == 1 && g.next32() % 2 == 1 {
            lateral = [0.0; 3];
        }
        let mut origin = [0.0; 3];
        for i in 0..3 {
            origin[i] = eye[i] + forward[i] * depth + lateral[i];
        }
        if (k >> 18) % 64 == 0 {
            let value = g.odd();
            let axis = (g.next32() % 3) as usize;
            origin[axis] = value;
        }
        let bounds = if levels >= 2 {
            Some(frames[frame])
        } else {
            None
        };
        let answer = level(fault, levels, scale, bias, bounds, origin, eye, forward, m);
        let is_behind = dot(forward, origin) - dot(forward, eye) <= 0.0;
        if is_behind {
            behind += 1;
        }
        if (0..8).contains(&answer) {
            histogram[answer as usize] += 1;
        }
        println!("{c} {answer} {}", i32::from(is_behind));
    }
    println!("{cases} cases");
    println!(
        "answers at levels 0, 1, 2, 3+, and behind the eye: {} {} {} {} {}",
        histogram[0],
        histogram[1],
        histogram[2],
        cases - histogram[0] - histogram[1] - histogram[2],
        behind
    );
    println!("done");
}
