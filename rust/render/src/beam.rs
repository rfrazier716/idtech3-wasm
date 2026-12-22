//! Beams: the rail gun's core and its rings, and the lightning gun's bolt,
//! built into the draw batch from an entity's two end points.
//!
//! A core is one flat ribbon from start to end, turned edge-on to the eye
//! (its side is square to both lines of sight); the picture repeats every 256
//! units along it. A bolt is four such ribbons, each a further 45 degrees
//! round the beam. Rings are square discs, one per segment along the beam.
//!
//! Quirks the picture depends on: the length is whole units (truncated); the
//! ribbon's first corner is a quarter as bright (and rounds down); only red,
//! green and blue are written, the alpha column keeps what the batch held;
//! ring discs walk by adding the step to each corner in turn, so the sums
//! round as they accumulate; a beam of two or more segments draws one disc
//! fewer, shifted one step along.

use crate::batch::Batch;
use crate::vector::{Vec3, cross, dot, minus, plus, times, unit_and_length};
use core::f32::consts::FRAC_1_SQRT_2;

/// One flat strip of a beam.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct Ribbon {
    pub start: Vec3,
    pub end: Vec3,
    /// Unit direction from start to end.
    pub direction: Vec3,
    /// Unit vector across the ribbon.
    pub side: Vec3,
    /// Whole units from start to end.
    pub length: f32,
}

impl Ribbon {
    /// The ribbon from `start` to `end`, edge-on to a viewer at `eye`.
    pub fn facing(start: Vec3, end: Vec3, eye: Vec3) -> Self {
        let (direction, length) = unit_and_length(minus(end, start));
        let (towards_start, _) = unit_and_length(minus(start, eye));
        let (towards_end, _) = unit_and_length(minus(end, eye));
        let (side, _) = unit_and_length(cross(towards_start, towards_end));
        Self {
            start,
            end,
            direction,
            side,
            length: whole(length) as f32,
        }
    }

    /// The same ribbon turned 45 degrees round its direction.
    pub fn twisted(&self) -> Self {
        Self {
            side: eighth_turn(self.direction, self.side),
            ..*self
        }
    }

    /// The `n` strands of a ribbon, each turned a further 45 degrees.
    pub fn strands(self) -> impl Iterator<Item = Self> {
        core::iter::successors(Some(self), |r| Some(r.twisted()))
    }
}

/// Square discs along a rail shot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct Rings {
    /// Corners of the next disc to draw.
    pub corners: [Vec3; 4],
    /// From one disc to the next.
    pub step: Vec3,
    /// Discs left to draw.
    pub left: i32,
}

impl Rings {
    /// Discs from `start` towards `end`, one per `spacing` units (at least
    /// one), each `width` units across its diagonal.
    pub fn along(start: Vec3, end: Vec3, spacing: f32, width: i32) -> Self {
        let (forward, length) = unit_and_length(minus(end, start));
        let (right, up) = square_to(forward);
        let mut count = ((whole(length) as f32) / spacing) as i32;
        if count <= 0 {
            count = 1;
        }
        let step = times(forward, spacing);
        // One disc fewer, and the first one step out, for a long shot.
        if count > 1 {
            count -= 1;
        }
        // Corners at 45, 135, 225 and 315 degrees.
        const ROUND: [(f32, f32); 4] = [
            (FRAC_1_SQRT_2, FRAC_1_SQRT_2),
            (-FRAC_1_SQRT_2, FRAC_1_SQRT_2),
            (-FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
            (FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
        ];
        let corners = ROUND.map(|(c, s)| {
            let reach = [0, 1, 2].map(|k| (right[k] * c + up[k] * s) * 0.25 * width as f32);
            let corner = plus(start, reach);
            if count > 1 {
                plus(corner, step)
            } else {
                corner
            }
        });
        Self {
            corners,
            step,
            left: count,
        }
    }
}

impl Batch<'_> {
    /// Adds a ribbon `width` units either side of its line: four vertices
    /// (position, picture coordinates, color) and two triangles. Other
    /// columns, the positions' fourth float and the alpha keep stale values.
    pub fn ribbon(&mut self, ribbon: &Ribbon, width: f32, rgb: [u8; 3]) {
        let across = |at: Vec3, w: f32| plus(at, times(ribbon.side, w));
        let t = ribbon.length / 256.0;
        let positions = [
            across(ribbon.start, width),
            across(ribbon.start, -width),
            across(ribbon.end, width),
            across(ribbon.end, -width),
        ];
        let full = rgb.map(|c| u16::from(c) * 257);
        let dim = rgb.map(|c| (f32::from(c) * 0.25 * 257.0) as u16);
        self.quad(
            [0, 1, 2, 2, 1, 3],
            &positions,
            &[[0.0, 0.0], [0.0, 1.0], [t, 0.0], [t, 1.0]],
            |i| {
                if i == 0 { dim } else { full }
            },
        );
    }

    /// Adds the next disc of `rings` (four vertices, two triangles) and moves
    /// the rings one step on. Other columns keep stale values, as for
    /// [`Batch::ribbon`].
    pub fn ring(&mut self, rings: &mut Rings, rgb: [u8; 3]) {
        let full = rgb.map(|c| u16::from(c) * 257);
        let picture = [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]];
        self.quad([0, 1, 3, 3, 1, 2], &rings.corners, &picture, |_| full);
        for corner in &mut rings.corners {
            *corner = plus(*corner, rings.step);
        }
        rings.left -= 1;
    }

    fn quad(
        &mut self,
        triangles: [u16; 6],
        positions: &[Vec3; 4],
        st: &[[f32; 2]; 4],
        rgb: impl Fn(usize) -> [u16; 3],
    ) {
        let first = self.first as u16;
        for (out, i) in self.indexes.iter_mut().zip(triangles) {
            *out = first.wrapping_add(i);
        }
        for (slot, p) in self.positions.iter_mut().zip(positions) {
            slot[..3].copy_from_slice(p);
        }
        for (slot, s) in self.st.iter_mut().zip(st) {
            *slot = *s;
        }
        for (i, slot) in self.colors.iter_mut().take(4).enumerate() {
            slot[..3].copy_from_slice(&rgb(i));
        }
    }
}

/// Lengths are kept in whole units; saturating, not-a-number is zero.
fn whole(length: f32) -> i32 {
    length as i32
}

/// Two unit vectors square to `forward` (a unit vector) and to each other.
fn square_to(forward: Vec3) -> (Vec3, Vec3) {
    // Rotated and negated, so never along `forward`.
    let skew = [forward[2], -forward[0], forward[1]];
    let d = dot(skew, forward);
    let (right, _) = unit_and_length(plus(skew, times(forward, -d)));
    (right, cross(right, forward))
}

/// Unit vector square to `normal` (a unit vector), from the axis it is least
/// along.
fn square_to_axis(normal: Vec3) -> Vec3 {
    let mut pick = 0;
    let mut least = 1.0f32;
    for (k, &n) in normal.iter().enumerate() {
        if n.abs() < least {
            pick = k;
            least = n.abs();
        }
    }
    let mut axis = [0.0f32; 3];
    axis[pick] = 1.0;
    // The axis with its part along `normal` taken out.
    let inverse = 1.0 / dot(normal, normal);
    let d = dot(normal, axis) * inverse;
    let n = times(normal, inverse);
    unit_and_length(zip3(axis, n, |a, n| a - d * n)).0
}

fn zip3(a: Vec3, b: Vec3, f: impl Fn(f32, f32) -> f32) -> Vec3 {
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
}

/// `point` turned 45 degrees round `direction` (a unit vector): into the
/// frame of `direction`, turned there, and back, every product spelled out
/// so the rounding (zeros and signs included) is the renderer's.
fn eighth_turn(direction: Vec3, point: Vec3) -> Vec3 {
    type M = [[f32; 3]; 3];
    fn product(a: &M, b: &M) -> M {
        core::array::from_fn(|i| {
            core::array::from_fn(|j| a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j])
        })
    }
    let across = square_to_axis(direction);
    let up = cross(across, direction);
    let frame: M = core::array::from_fn(|r| [across[r], up[r], direction[r]]);
    let back: M = core::array::from_fn(|r| core::array::from_fn(|c| frame[c][r]));
    let (c, s) = (FRAC_1_SQRT_2, FRAC_1_SQRT_2);
    let turn: M = [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]];
    let turned = product(&product(&frame, &turn), &back);
    turned.map(|row| row[0] * point[0] + row[1] * point[1] + row[2] * point[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_core_is_edge_on_and_whole_units_long() {
        let r = Ribbon::facing([0.0; 3], [100.7, 0.0, 0.0], [50.0, -100.0, 0.0]);
        assert_eq!(r.length, 100.0);
        assert_eq!(r.direction, [1.0, 0.0, 0.0]);
        assert!(r.side[2].abs() > 0.99);
    }

    #[test]
    fn four_eighth_turns_are_half_a_turn() {
        let r = Ribbon::facing([0.0; 3], [0.0, 0.0, 64.0], [10.0, 0.0, 0.0]);
        let last = r.strands().nth(4).unwrap();
        for k in 0..3 {
            assert!((last.side[k] + r.side[k]).abs() < 1e-5);
        }
    }

    #[test]
    fn a_long_shot_draws_one_disc_fewer() {
        assert_eq!(Rings::along([0.0; 3], [100.0, 0.0, 0.0], 32.0, 16).left, 2);
        assert_eq!(Rings::along([0.0; 3], [10.0, 0.0, 0.0], 32.0, 16).left, 1);
        assert_eq!(Rings::along([0.0; 3], [40.0, 0.0, 0.0], 32.0, 16).left, 1);
    }

    #[test]
    fn a_ribbon_keeps_alpha_and_dims_its_first_corner() {
        let mut idx = [7u16; 6];
        let mut xyz = [[9.0f32; 4]; 4];
        let mut st = [[0.5f32; 2]; 4];
        let mut color = [[1u16; 4]; 4];
        let mut b = Batch {
            first: 10,
            indexes: &mut idx,
            positions: &mut xyz,
            normals: &mut [],
            tangents: &mut [],
            st: &mut st,
            lightmap: &mut [],
            colors: &mut color,
            light_directions: &mut [],
        };
        let r = Ribbon::facing([0.0; 3], [512.0, 0.0, 0.0], [0.0, 0.0, 100.0]);
        b.ribbon(&r, 4.0, [255, 0, 3]);
        assert_eq!(idx, [10, 11, 12, 12, 11, 13]);
        assert_eq!(color[0], [16383, 0, 192, 1]);
        assert_eq!(color[1], [65535, 0, 771, 1]);
        assert_eq!(st[3], [2.0, 1.0]);
        assert_eq!(xyz[0][3], 9.0);
    }
}
