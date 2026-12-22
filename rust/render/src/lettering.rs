//! Lettering: a sign surface whose material says `deformVertexes textN`
//! is drawn as a row of characters instead of itself, spelling the scene's
//! Nth text. The surface's first four corners say where: the row is centred
//! on them, one character high for half their vertical extent, running
//! across the surface's facing direction, each character cut from a 16 by 16
//! sheet of the 256 byte values.
//!
//! Arithmetic keeps the order and single precision of the renderer this
//! answers to, so the corners come out bit for bit the same.

use crate::vector::{Vec3, cross, plus, times};

/// Characters per row (and rows) of the character sheet, as a fraction.
const CELL: f32 = 0.0625;

/// Where the characters of one sign go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lettering {
    /// Centre of the first character.
    first: Vec3,
    /// Half a character's width, pointing back along the row (the row is
    /// laid out from its end toward the start, two of these per character).
    half_width: Vec3,
    /// Half a character's height.
    half_height: Vec3,
}

/// One character of a sign: centre, half extents, and the corners of its
/// cell in the character sheet (`+left +up` corner, then the opposite one).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glyph {
    pub centre: Vec3,
    pub left: Vec3,
    pub up: Vec3,
    pub cell: [[f32; 2]; 2],
}

impl Lettering {
    /// The row for `length` characters on the sign whose first four corners
    /// are `corners` and which faces `normal`.
    pub fn new(corners: &[Vec3; 4], normal: Vec3, length: usize) -> Self {
        let down = [0.0, 0.0, -1.0];
        let across = cross(normal, down);
        let mut sum = [0.0f32; 3];
        let (mut bottom, mut top) = (999_999.0f32, -999_999.0f32);
        for corner in corners {
            sum = plus(*corner, sum);
            // Strict comparisons: a corner at NaN height changes neither.
            if corner[2] < bottom {
                bottom = corner[2];
            }
            if corner[2] > top {
                top = corner[2];
            }
        }
        let centre = times(sum, 0.25);
        let rise = (top - bottom) * 0.5;
        let half_width = times(across, rise * -0.75);
        // An empty text still moves the start back by one character.
        let along = length as f32 - 1.0;
        Lettering {
            first: plus(centre, times(half_width, along)),
            half_width,
            half_height: [0.0, 0.0, rise],
        }
    }

    /// The characters of `text`, a space drawing nothing but taking its
    /// place. Each place is reached from the last one (the rounding adds up
    /// along the row as the renderer's does).
    pub fn glyphs<'a>(&self, text: &'a [u8]) -> impl Iterator<Item = Glyph> + 'a {
        let (left, up) = (self.half_width, self.half_height);
        let step = times(left, -2.0);
        text.iter()
            .scan(self.first, move |place, &byte| {
                let here = *place;
                *place = plus(*place, step);
                Some((here, byte))
            })
            .filter(|&(_, byte)| byte != b' ')
            .map(move |(centre, byte)| {
                let s = f32::from(byte & 15) * CELL;
                let t = f32::from(byte >> 4) * CELL;
                Glyph {
                    centre,
                    left,
                    up,
                    cell: [[s, t], [s + CELL, t + CELL]],
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    #[test]
    fn a_sign_facing_x_spells_its_text_leftward() {
        let corners = [
            [0.0, -8.0, 0.0],
            [0.0, 8.0, 0.0],
            [0.0, 8.0, 16.0],
            [0.0, -8.0, 16.0],
        ];
        let row = Lettering::new(&corners, [1.0, 0.0, 0.0], 3);
        let glyphs: Vec<Glyph> = row.glyphs(b"A Z").collect();
        assert_eq!(glyphs.len(), 2);
        // Half height 8, half width 6 along +y (the cross of x and -z).
        assert_eq!(glyphs[0].up, [0.0, 0.0, 8.0]);
        assert_eq!(glyphs[0].left, [0.0, -6.0, 0.0]);
        assert_eq!(glyphs[0].centre, [0.0, -12.0, 8.0]);
        assert_eq!(glyphs[1].centre, [0.0, 12.0, 8.0]);
        assert_eq!(glyphs[0].cell, [[0.0625, 0.25], [0.125, 0.3125]]);
        assert_eq!(glyphs[1].cell[0], [10.0 * 0.0625, 5.0 * 0.0625]);
    }

    #[test]
    fn high_bytes_use_the_lower_half_of_the_sheet() {
        let corners = [[0.0; 3]; 4];
        let glyph = Lettering::new(&corners, [1.0, 0.0, 0.0], 1)
            .glyphs(&[0xff])
            .next()
            .unwrap();
        assert_eq!(glyph.cell, [[0.9375, 0.9375], [1.0, 1.0]]);
    }
}
