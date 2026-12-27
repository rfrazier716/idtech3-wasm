//! Rust arm for the skeletal-culling check (E5 re-root): calls
//! rust/render `Frustum::model_staged` natively, never the binder,
//! and applies the C shims around it (R_CullFrames' r_speeds
//! counters in tr_mesh.c, the MDR frame copy, and IQM asked as a
//! scaled model with boxes only, clip when it has none). Case
//! generation mirrors driver.c exactly (same xorshift, same
//! branches, same evaluation order, same counters) so both arms
//! print identical lines. Faults 1-11 mirror faults.c; fault 12 is
//! the does-nothing library from stub.c (everything In, counted as
//! a ball In by the shim, except an IQM without boxes).
//!
//! usage: drive FAULT QUERIES

use std::io::{BufWriter, Write};

use render::{Cull, Frame, Frustum, Plane, Pose, Stage};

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
    fn frame(&mut self) -> Frame {
        let bounds = self.bounds();
        let mut center = [0.0f32; 3];
        for i in 0..3 {
            center[i] = if self.next() % 3 != 0 {
                (bounds[0][i] + bounds[1][i]) / 2.0
            } else {
                self.coordinate()
            };
        }
        // a ball that holds the box, or one that is too small or too large
        let radius = if self.next() % 3 != 0 {
            self.radius() + 0.5 * radius2(bounds)
        } else {
            self.radius()
        };
        Frame {
            bounds,
            center,
            radius,
        }
    }
}

/// Radius2 of driver.c: VectorLength of the box diagonal.
fn radius2(b: [[f32; 3]; 2]) -> f32 {
    let d = [b[1][0] - b[0][0], b[1][1] - b[0][1], b[1][2] - b[0][2]];
    f64::from(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() as f32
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

/// The packed answer the old crossing returned: cull in bits 0-1, the
/// deciding test in bits 2-3 (0 ball, 1 ball clipped then box,
/// 2 box), with faults 1-11 of faults.c and the stub as fault 12.
#[allow(clippy::too_many_arguments)]
fn packed(
    fault: i32,
    planes: &[Plane; 5],
    num_planes: usize,
    no_cull: bool,
    pose: &Pose,
    new: &Frame,
    old: &Frame,
    same: bool,
    scaled: bool,
) -> i32 {
    if fault == 12 {
        return 0;
    }
    // fault 1: IQM and scaled MDR ask balls; fault 2: MDR never asks its balls
    let scaled = match fault {
        1 => false,
        2 => true,
        _ => scaled,
    };
    let same = same || fault == 3; // the old frame's ball never asked
    let no_cull = no_cull && fault != 4;
    let (mut new, mut old) = (*new, *old);
    if fault == 5 {
        old = new; // old frame ignored for the box
    }
    if fault == 7 {
        // MDR frame copied without its ball's center
        new.center = [0.0; 3];
        old.center = [0.0; 3];
    }
    if fault == 8 {
        // MDR frame copied without its radius
        new.radius = 0.0;
        old.radius = 0.0;
    }
    if fault == 9 {
        // box corners swapped (lower bound lost)
        new.bounds[0] = new.bounds[1];
        old.bounds[0] = old.bounds[1];
    }
    let count = if fault == 6 && num_planes == 5 {
        4
    } else {
        num_planes
    };
    let view = Frustum {
        planes: &planes[..count],
        no_cull,
    };
    let (cull, stage) = view.model_staged(pose, &new, &old, same, scaled);
    let mut r = answer(cull)
        | match stage {
            Stage::Ball => 0,
            Stage::ClippedBall => 4,
            Stage::Box => 8,
        };
    if fault == 10 && r >> 2 == 1 {
        r &= 3; // counter of an agreed clip lost
    }
    if fault == 11 && r >> 2 == 2 {
        r &= 3; // box answer counted as a ball's
    }
    r
}

/// R_CullFrames' counters: the twelve tr.pc words, of which the
/// md3 ball and box counters (words 6-11) can move.
fn counters(packed: i32) -> (i32, [i32; 12]) {
    let mut pc = [0i32; 12];
    let cull = packed & 3;
    match packed >> 2 {
        0 => {
            if cull == 2 {
                pc[8] += 1;
            } else {
                pc[6] += 1;
            }
            return (cull, pc);
        }
        1 => pc[7] += 1,
        _ => {}
    }
    if cull == 0 {
        pc[9] += 1;
    } else if cull == 1 {
        pc[10] += 1;
    } else {
        pc[11] += 1;
    }
    (cull, pc)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let queries: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(200000);
    let mut rng = Rng(0x9e3779b97f4a7c15);
    let mut counts = [[0i32; 3]; 2];
    let stdout = std::io::stdout();
    let mut out = BufWriter::new(stdout.lock());

    for q in 0..queries {
        let num_planes = if rng.next() % 2 != 0 { 4 } else { 5 };
        let planes: [Plane; 5] = std::array::from_fn(|_| rng.plane());
        let no_cull = rng.next() % 10 == 0;
        let pose = rng.pose();

        // An MDR: frames strided by their bones at an offset after the
        // header. The stride and offset draw from the stream, as in
        // driver.c, though the frames themselves are all that is asked.
        let _num_bones = rng.next() % 4;
        let _ofs_frames = rng.next() % 3;
        let frames: [Frame; 3] = std::array::from_fn(|_| rng.frame());
        let frame = (rng.next() % 3) as usize;
        let mut oldframe = if rng.next() % 3 != 0 {
            frame
        } else {
            (rng.next() % 3) as usize
        };
        let scaled = rng.next() % 5 == 0;

        let mdr = counters(packed(
            fault,
            &planes,
            num_planes,
            no_cull,
            &pose,
            &frames[frame],
            &frames[oldframe],
            frame == oldframe,
            scaled,
        ));

        // An IQM: a box per frame, or none at all; the same boxes as
        // the MDR, so both formats see many answers.
        let has_bounds = rng.next() % 20 != 0;
        if rng.next() % 2 != 0 {
            oldframe = (rng.next() % 3) as usize;
        }
        let iqm = if !has_bounds {
            // R_CullIQM answers clip and counts a box clip itself,
            // without asking the model cull (stub included)
            let mut pc = [0i32; 12];
            pc[10] += 1;
            (1, pc)
        } else {
            let box_frame = |f: &Frame| Frame {
                bounds: f.bounds,
                center: [0.0; 3],
                radius: 0.0,
            };
            counters(packed(
                fault,
                &planes,
                num_planes,
                no_cull,
                &pose,
                &box_frame(&frames[frame]),
                &box_frame(&frames[oldframe]),
                frame == oldframe,
                true,
            ))
        };

        counts[0][mdr.0 as usize] += 1;
        counts[1][iqm.0 as usize] += 1;
        write!(out, "{q} {}", mdr.0).unwrap();
        for word in mdr.1 {
            write!(out, " {word}").unwrap();
        }
        write!(out, " {}", iqm.0).unwrap();
        for word in iqm.1 {
            write!(out, " {word}").unwrap();
        }
        writeln!(out).unwrap();
    }
    writeln!(
        out,
        "mdr in {} clip {} out {}",
        counts[0][0], counts[0][1], counts[0][2]
    )
    .unwrap();
    writeln!(
        out,
        "iqm in {} clip {} out {}",
        counts[1][0], counts[1][1], counts[1][2]
    )
    .unwrap();
    writeln!(out, "done").unwrap();
}
