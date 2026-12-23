//! Lightmap and light-grid colour: how bright the stored light is made when
//! the map was lit for more overbright bits than the screen carries.
//!
//! Colours that would pass full white are scaled down together, so the hue
//! stays instead of washing out to white.

/// The brightness step between what a map stores and what the screen shows,
/// as a bit count: `r_mapOverBrightBits` minus the bits the screen has.
#[derive(Clone, Copy, Debug)]
pub struct Overbright {
    shift: u32,
}

impl Overbright {
    /// `shift` is taken as the platform shifts (modulo 32), so a map lit for
    /// fewer bits than the screen has behaves as the C reference does.
    pub fn new(shift: i32) -> Self {
        Self {
            shift: shift as u32,
        }
    }

    /// A stored colour (RGB bytes, alpha kept as it is) as it will be shown.
    pub fn bytes(self, [r, g, b, a]: [u8; 4]) -> [u8; 4] {
        let lift = |c: u8| i32::from(c).wrapping_shl(self.shift);
        let (r, g, b) = (lift(r), lift(g), lift(b));
        // Past the byte range in any channel: all three scale to the strongest.
        let (r, g, b) = if (r | g | b) > 255 {
            let top = r.max(g).max(b);
            let down = |c: i32| c.wrapping_mul(255) / top;
            (down(r), down(g), down(b))
        } else {
            (r, g, b)
        };
        [r as u8, g as u8, b as u8, a]
    }

    /// The same for a colour held as floats on a 0 to 255 scale; the result is
    /// on a 0 to 1 scale, with only the channels past 1 brought down.
    pub fn floats(self, [r, g, b, a]: [f32; 4]) -> [f32; 4] {
        let scale = 1i32.wrapping_shl(self.shift) as f32 / 255.0;
        let (r, g, b) = (r * scale, g * scale, b * scale);
        let top = r.max(g).max(b);
        if r > 1.0 || g > 1.0 || b > 1.0 {
            [r / top, g / top, b / top, a]
        } else {
            [r, g, b, a]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Overbright;

    #[test]
    fn dim_colours_just_shift() {
        assert_eq!(Overbright::new(1).bytes([10, 20, 30, 7]), [20, 40, 60, 7]);
        assert_eq!(Overbright::new(0).bytes([200, 1, 2, 3]), [200, 1, 2, 3]);
    }

    #[test]
    fn bright_colours_keep_their_hue() {
        // 200, 100, 0 shifted by 1 is 400, 200, 0: scaled so the top is 255.
        assert_eq!(Overbright::new(1).bytes([200, 100, 0, 9]), [255, 127, 0, 9]);
    }

    #[test]
    fn floats_scale_to_one() {
        let c = Overbright::new(2).floats([255.0, 127.5, 0.0, 5.0]);
        assert_eq!(c, [1.0, 0.5, 0.0, 5.0]);
    }
}
