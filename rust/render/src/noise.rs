//! The smooth noise that wobbles vertices (`deformVertexes ... noise`) and
//! flickers glow (`rgbGen wave ... noise`).
//!
//! A table of 256 values and a permutation, both filled from the engine's
//! `rand()` once at renderer start. The fill is pinned by the harness seed, so
//! it takes the raw `rand()` results and the engine's `RAND_MAX` as inputs and
//! does the arithmetic itself, in the same precision as C (float division,
//! then double scaling for the table).

const SIZE: usize = 256;
const MASK: i32 = SIZE as i32 - 1;

/// The noise field of one renderer start.
#[derive(Clone, Debug)]
pub struct Noise {
    table: [f32; SIZE],
    perm: [i32; SIZE],
}

fn lerp(a: f32, b: f32, w: f32) -> f32 {
    a * (1.0 - w) + b * w
}

impl Noise {
    /// `draws` are the results of 512 calls of `rand()`, in order: for each of
    /// the 256 entries, one for the table value and one for the permutation.
    pub fn new(draws: &[i32; 2 * SIZE], rand_max: i32) -> Self {
        let unit = |draw: i32| draw as f32 / rand_max as f32;
        let mut table = [0.0; SIZE];
        let mut perm = [0; SIZE];
        for i in 0..SIZE {
            table[i] = (f64::from(unit(draws[2 * i])) * 2.0 - 1.0) as f32;
            // Truncated to a byte, as C stores it.
            perm[i] = i32::from((unit(draws[2 * i + 1]) * 255.0) as u8);
        }
        Self { table, perm }
    }

    fn val(&self, a: i32) -> i32 {
        self.perm[(a & MASK) as usize]
    }

    fn at(&self, x: i32, y: i32, z: i32, t: i32) -> f32 {
        let inner = self.val(z.wrapping_add(self.val(t)));
        let inner = self.val(y.wrapping_add(inner));
        self.table[self.val(x.wrapping_add(inner)) as usize]
    }

    /// The noise at a point and a time, between -1 and 1.
    pub fn get(&self, x: f32, y: f32, z: f32, t: f64) -> f32 {
        // `floor` needs libm; truncation is enough once corrected below zero.
        let cell = |v: f64| {
            let i = v as i32;
            if f64::from(i) > v { i - 1 } else { i }
        };
        let (ix, iy, iz, it) = (cell(x.into()), cell(y.into()), cell(z.into()), cell(t));
        let fx = x - ix as f32;
        let fy = y - iy as f32;
        let fz = z - iz as f32;
        let ft = (t - f64::from(it)) as f32;
        let layer = |dt: i32| {
            let t = it.wrapping_add(dt);
            let corner = |dx: i32, dy: i32, dz: i32| {
                self.at(
                    ix.wrapping_add(dx),
                    iy.wrapping_add(dy),
                    iz.wrapping_add(dz),
                    t,
                )
            };
            let front = lerp(
                lerp(corner(0, 0, 0), corner(1, 0, 0), fx),
                lerp(corner(0, 1, 0), corner(1, 1, 0), fx),
                fy,
            );
            let back = lerp(
                lerp(corner(0, 0, 1), corner(1, 0, 1), fx),
                lerp(corner(0, 1, 1), corner(1, 1, 1), fx),
                fy,
            );
            lerp(front, back, fz)
        };
        lerp(layer(0), layer(1), ft)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field() -> Noise {
        let mut draws = [0; 512];
        for (i, d) in draws.iter_mut().enumerate() {
            *d = ((i as i32).wrapping_mul(1_103_515_245).wrapping_add(12345) >> 1) & 0x7fff_ffff;
        }
        Noise::new(&draws, 0x7fff_ffff)
    }

    #[test]
    fn stays_in_range_and_is_repeatable() {
        let n = field();
        for i in 0..1000 {
            let v = n.get(i as f32 * 0.37, -(i as f32) * 1.3, 5.5, i as f64 * 0.11);
            assert!((-1.0..=1.0).contains(&v));
            assert_eq!(
                v,
                n.get(i as f32 * 0.37, -(i as f32) * 1.3, 5.5, i as f64 * 0.11)
            );
        }
    }

    #[test]
    fn whole_coordinates_give_table_values() {
        let n = field();
        assert_eq!(n.get(3.0, 4.0, 5.0, 6.0), n.at(3, 4, 5, 6));
    }
}
