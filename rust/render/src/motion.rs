//! Texture motion: where a material's `tcMod` lines put the picture at a given
//! moment.
//!
//! A motion and the shader clock go in; the 2x3 matrix that maps texture
//! coordinates comes out, laid out as the six floats the C stages hand to the
//! GL program (`[a, b, c, d, e, f]` with `s' = a*s + c*t + e`,
//! `t' = b*s + d*t + f`). Waves and turning read a 1024-entry function table
//! that the caller owns, so the table never has to be computed here (it needs
//! `sin`). Arithmetic keeps the precision of C: the clock is a double, the
//! table lookups truncate toward zero and wrap on the table size.

/// Entries in a function table (`FUNCTABLE_SIZE`).
pub const TABLE_SIZE: usize = 1024;

/// One period of a wave, sampled; as built for sine, square, and so on.
pub type Table = [f32; TABLE_SIZE];

/// A wave: `base + table(phase + time * frequency) * amplitude`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wave {
    pub base: f32,
    pub amplitude: f32,
    pub phase: f32,
    pub frequency: f32,
}

/// What one `tcMod` line does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// `tcMod scroll`: slide, keeping only the fraction.
    Scroll([f32; 2]),
    /// `tcMod scale`.
    Scale([f32; 2]),
    /// `tcMod stretch`: grow and shrink around the middle, by a wave
    /// (`Table` is the wave's).
    Stretch(Wave),
    /// `tcMod transform`: a fixed 2x2 and a shift.
    Transform {
        matrix: [[f32; 2]; 2],
        shift: [f32; 2],
    },
    /// `tcMod rotate`, in degrees per second, clockwise (`Table` is sine).
    Rotate(f32),
}

fn index(position: f64) -> usize {
    // Truncate toward zero, then wrap: negative positions wrap like C's `&`.
    (position as i64 & (TABLE_SIZE as i64 - 1)) as usize
}

fn floor(x: f64) -> f64 {
    // Scroll speeds times a clock never come near 2^52; past it x is whole.
    if x.abs() >= 4.5e15 || x.is_nan() {
        return x;
    }
    let whole = x as i64 as f64;
    if whole > x {
        whole - 1.0
    } else if whole == 0.0 {
        0.0f64.copysign(x) // floor keeps the sign of a zero
    } else {
        whole
    }
}

impl Wave {
    fn at(&self, time: f64, table: &Table) -> f32 {
        let place = (f64::from(self.phase) + time * f64::from(self.frequency)) * TABLE_SIZE as f64;
        self.base + table[index(place)] * self.amplitude
    }
}

impl Motion {
    /// The matrix at shader time `time` (seconds). `table` is the function
    /// table the motion reads: the wave's for `Stretch`, sine for `Rotate`;
    /// the others ignore it.
    pub fn matrix(&self, time: f64, table: &Table) -> [f32; 6] {
        match *self {
            Motion::Scroll(speed) => {
                let (s, t) = (f64::from(speed[0]) * time, f64::from(speed[1]) * time);
                [
                    1.0,
                    0.0,
                    0.0,
                    1.0,
                    (s - floor(s)) as f32,
                    (t - floor(t)) as f32,
                ]
            }
            Motion::Scale(by) => [by[0], 0.0, 0.0, by[1], 0.0, 0.0],
            Motion::Stretch(wave) => {
                let p = 1.0 / wave.at(time, table);
                let shift = 0.5 - 0.5 * p;
                [p, 0.0, 0.0, p, shift, shift]
            }
            Motion::Transform { matrix: m, shift } => {
                [m[0][0], m[0][1], m[1][0], m[1][1], shift[0], shift[1]]
            }
            Motion::Rotate(per_second) => {
                let degrees = -f64::from(per_second) * time;
                let step = degrees * f64::from(TABLE_SIZE as f32 / 360.0);
                let at = step as i64;
                let sin = table[(at & (TABLE_SIZE as i64 - 1)) as usize];
                let cos = table[((at + TABLE_SIZE as i64 / 4) & (TABLE_SIZE as i64 - 1)) as usize];
                let (s, c) = (f64::from(sin), f64::from(cos));
                [
                    cos,
                    sin,
                    -sin,
                    cos,
                    (0.5 - 0.5 * c + 0.5 * s) as f32,
                    (0.5 - 0.5 * s - 0.5 * c) as f32,
                ]
            }
        }
    }
}
