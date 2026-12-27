//! Rust arm for the view-projection check (E5 re-root): calls
//! rust/render `set_sides` and `set_depth` natively, with the
//! stereo scaling, trigonometry and frustum hand-on the C glue
//! around them made. Case generation mirrors driver.c exactly
//! (same LCG, same branches, same seen counters) so both arms
//! print identical lines; the seen not-a-number count comes from
//! the clean matrix, as it came from the C side before. Faults
//! 1-11 mirror faults.c; fault 12 is the writes-nothing library
//! from stub.c.
//!
//! usage: drive FAULT CASES

use std::io::{BufWriter, Write};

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
            1e-20,
        ];
        v[(self.next32() % 9) as usize]
    }
}

/// AnglesToAxis from q_math.c: M_PI is math.h's double (q_shared.h
/// only defines its float one if math.h has not), the angle is
/// rounded to float, and the trigonometry runs in double on it.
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

struct View {
    origin: [f32; 3],
    axis: [[f32; 3]; 3],
    portal_normal: [f32; 3],
    portal_dist: f32,
    is_portal: bool,
    stereo_frame: u32,
    fov_x: f32,
    fov_y: f32,
    z_far: f32,
    z_proj: f32,
    z_near: f32,
    stereo_cvar: f32,
    compute_frustum: bool,
}

/// R_SetupProjection then R_SetupProjectionZ, as the C glue ran
/// them: stereo scaling and tan in C, the matrix entries from the
/// crate, the frustum arguments handed on. Returns the matrix,
/// the frustum call count and its arguments.
fn setup(view: &View, fault: i32) -> ([f32; 16], i32, [f32; 8]) {
    let mut stereo_sep = view.stereo_cvar;
    if stereo_sep != 0.0 {
        stereo_sep = match view.stereo_frame {
            1 => view.z_proj / stereo_sep,  // STEREO_LEFT
            2 => view.z_proj / -stereo_sep, // STEREO_RIGHT
            _ => 0.0,
        };
    }
    // zProj * tan(fov * M_PI / 360.0f): M_PI is math.h's double,
    // so the angle, the tan and the product all run in double,
    // rounded to float at the end.
    let reach = |fov: f32| {
        let angle = f64::from(fov) * std::f64::consts::PI / 360.0;
        (f64::from(view.z_proj) * angle.tan()) as f32
    };
    let ymax = reach(view.fov_y);
    let xmax = reach(view.fov_x);
    let xmin = -xmax;

    let mut matrix: [f32; 16] = std::array::from_fn(|i| 1000.0 + i as f32);
    if fault != 12 {
        let (mut x_max, mut y_max, mut stereo) = (xmax, ymax, stereo_sep);
        if fault == 1 {
            stereo = 0.0; // stereo ignored
        }
        if fault == 2 {
            std::mem::swap(&mut x_max, &mut y_max); // lens axes exchanged
        }
        render::set_sides(
            &mut matrix,
            render::Reach {
                x_max,
                y_max,
                z_proj: view.z_proj,
                stereo,
            },
        );
        if fault == 3 {
            matrix[8] = -matrix[8]; // shift side flipped
        }
        if fault == 4 {
            matrix[11] = 1.0; // w sign
        }
        if fault == 5 {
            matrix[5] *= 1.0001; // 0.01% off
        }
    }
    let (calls, args) = if view.compute_frustum {
        (
            1,
            [
                xmin,
                xmax,
                ymax,
                view.z_proj,
                view.z_far,
                stereo_sep,
                0.0,
                0.0,
            ],
        )
    } else {
        (0, [0.0; 8])
    };
    if fault != 12 {
        let mut portal = view.is_portal.then_some(render::PortalPlane {
            normal: view.portal_normal,
            dist: view.portal_dist,
            axis: view.axis,
            origin: view.origin,
        });
        if fault == 6 {
            portal = None; // portal ignored
        }
        if fault == 7 {
            if let Some(p) = &mut portal {
                p.normal[0] = -p.normal[0]; // plane mirrored
            }
        }
        let (mut z_near, mut z_far) = (view.z_near, view.z_far);
        if fault == 8 {
            std::mem::swap(&mut z_near, &mut z_far); // limits exchanged
        }
        render::set_depth(&mut matrix, z_near, z_far, portal);
        if fault == 9 {
            matrix[14] += 0.001; // one entry a hair off
        }
        if fault == 10 && portal.is_some() {
            matrix[2] = 0.0; // no tilt
        }
        if fault == 11 {
            matrix[6] = 0.0; // no tilt, other part
        }
    }
    (matrix, calls, args)
}

fn token(out: &mut impl Write, v: f32) {
    if v.is_nan() {
        write!(out, " nan").unwrap();
    } else {
        write!(out, " {:08x}", v.to_bits()).unwrap();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(200000);
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let (mut mono, mut stereo, mut portal) = (0, 0, 0);
    let (mut plain, mut frustum, mut not_number) = (0, 0, 0);
    let stdout = std::io::stdout();
    let mut out = BufWriter::with_capacity(1 << 20, stdout.lock());

    for c in 0..cases {
        let k = rng.next32();
        let mut z_proj = rng.range(0.5, 8.0);
        let z_far0 = rng.range(100.0, 20000.0);
        let sep = if k & 2 != 0 {
            rng.range(-2.0, 2.0)
        } else {
            0.0
        };
        let compute_frustum = k & 1 != 0;
        let mut fov_x = rng.range(20.0, 150.0);
        let mut fov_y = rng.range(20.0, 150.0);
        let stereo_frame = rng.next32() % 3;
        let is_portal = k & 4 != 0;
        let mut z_far = z_far0;
        let mut origin = [0.0; 3];
        for x in &mut origin {
            *x = rng.range(-4000.0, 4000.0);
        }
        let mut axis = [[0.0; 3]; 3];
        for row in &mut axis {
            for x in row {
                *x = rng.range(-1.0, 1.0);
            }
        }
        if k & 8 != 0 {
            let angles = [
                rng.range(-90.0, 90.0),
                rng.range(-180.0, 180.0),
                rng.range(-180.0, 180.0),
            ];
            axis = angles_to_axis(angles);
        }
        let mut portal_normal = [0.0; 3];
        for x in &mut portal_normal {
            *x = rng.range(-1.0, 1.0);
        }
        let mut portal_dist = rng.range(-4000.0, 4000.0);
        if (k >> 4) % 8 == 0 {
            let at = (rng.next32() % 3) as usize;
            portal_normal[at] = 0.0; // zero components: sign 0
        }
        if (k >> 4) % 8 == 1 {
            let at = (rng.next32() % 3) as usize;
            portal_normal[at] = -0.0;
        }
        let mut stereo_cvar = sep;
        let mut z_near = if k & 16 != 0 {
            4.0
        } else {
            rng.range(0.5, 16.0)
        };
        if (k >> 9) % 40 == 0 {
            let at = (rng.next32() % 4) as usize;
            let value = rng.odd();
            if at < 3 {
                portal_normal[at] = value;
            } else {
                portal_dist = value;
            }
        }
        if (k >> 9) % 40 == 1 {
            // driver.c evaluates odd() before the index draw.
            let value = rng.odd();
            let at = rng.next32() % 6;
            match at {
                0 => fov_x = value,
                1 => fov_y = value,
                2 => z_far = value,
                3 => z_near = value,
                4 => z_proj = value,
                _ => stereo_cvar = value,
            }
        }
        if (k >> 9) % 40 == 2 {
            let at = (rng.next32() % 9) as usize;
            axis[at / 3][at % 3] = rng.odd();
        }
        let view = View {
            origin,
            axis,
            portal_normal,
            portal_dist,
            is_portal,
            stereo_frame,
            fov_x,
            fov_y,
            z_far,
            z_proj,
            z_near,
            stereo_cvar,
            compute_frustum,
        };

        let (clean, _, _) = setup(&view, 0);
        if sep != 0.0 && stereo_frame != 0 {
            stereo += 1;
        } else {
            mono += 1;
        }
        if is_portal {
            portal += 1;
        } else {
            plain += 1;
        }
        if compute_frustum {
            frustum += 1;
        }
        if clean[10].is_nan() {
            not_number += 1;
        }

        let (matrix, calls, frustum_args) = setup(&view, fault);
        write!(out, "{c} {calls}").unwrap();
        for v in matrix {
            token(&mut out, v);
        }
        if compute_frustum {
            for v in frustum_args {
                token(&mut out, v);
            }
        } else {
            write!(out, " none").unwrap();
        }
        writeln!(out).unwrap();
    }
    writeln!(
        out,
        "seen: mono, stereo, portal, plain, frustum, not a number: \
         {mono} {stereo} {portal} {plain} {frustum} {not_number}"
    )
    .unwrap();
    writeln!(out, "done").unwrap();
}
