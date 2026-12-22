//! Picture sizes before upload: stretching a picture to new sides (to make
//! them powers of two) and halving it, for `r_picmip`, the texture size limit
//! and mip levels made on the CPU.
//!
//! Colour is averaged in light, not in bytes: each byte is taken through a
//! 2.2 power curve, four (or two) are summed and the sum goes back through the
//! inverse curve. Normal maps average the directions and renormalise them with
//! the engine's fast inverse square root; their height (alpha) keeps the
//! highest of the four.

use crate::deform::fast_inverse_root;

/// What a picture holds, which decides how two by two pixels become one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Content {
    /// Colour and alpha.
    Colour,
    /// A normal map with height in alpha. `alpha_first` is the swizzled
    /// layout: X in the fourth byte, height in the first.
    Normal { alpha_first: bool },
}

/// Halves pictures. Holds the light curve of the 256 byte values, built once
/// with the platform's `powf` so the rounding matches.
pub struct Halver<P> {
    /// A quarter of `(b / 255) ^ 2.2`: one pixel's share of four.
    quarter_light: [f32; 256],
    pow: P,
}

impl<P: Fn(f32, f32) -> f32> Halver<P> {
    pub fn new(pow: P) -> Self {
        let quarter_light = core::array::from_fn(|b| pow(b as f32 / 255.0, 2.2) * 0.25);
        Self { quarter_light, pow }
    }

    /// Halves a `width` by `height` RGBA picture in place: the smaller one is
    /// packed at the start of `rgba`, the rest is left as it was.
    ///
    /// Kept as the engine does it:
    /// - an odd last row or column is dropped;
    /// - with an odd width every pair of rows starts one pixel further back
    ///   than the last (the walk steps a full row plus the pixels it used);
    /// - a colour picture one pixel thin averages neighbouring pairs of the
    ///   line (an odd last pixel dropped); a thin normal map stays as it is;
    /// - a single pixel stays as it is.
    pub fn halve(&self, rgba: &mut [u8], width: usize, height: usize, content: Content) {
        if width * height <= 1 {
            return;
        }
        if width == 1 || height == 1 {
            if content == Content::Colour {
                self.halve_line(rgba, width * height / 2);
            }
            return;
        }
        let stride = 4 * width;
        let (half_w, half_h) = (width / 2, height / 2);
        let pair_step = stride + 8 * half_w;
        let mut to = 0;
        for row in 0..half_h {
            let top = row * pair_step;
            for col in 0..half_w {
                let a = top + 8 * col;
                let corners = [a, a + 4, a + stride, a + stride + 4];
                let pixel = match content {
                    Content::Colour => self.colour(rgba, corners),
                    Content::Normal { alpha_first } => normal(rgba, corners, alpha_first),
                };
                rgba[to..to + 4].copy_from_slice(&pixel);
                to += 4;
            }
        }
    }

    fn halve_line(&self, rgba: &mut [u8], pairs: usize) {
        for pair in 0..pairs {
            let (a, b) = (8 * pair, 8 * pair + 4);
            let mut pixel = [0; 4];
            for c in 0..3 {
                let total = (self.quarter_light[usize::from(rgba[a + c])]
                    + self.quarter_light[usize::from(rgba[b + c])])
                    * 2.0;
                pixel[c] = self.to_byte(total);
            }
            pixel[3] = ((u32::from(rgba[a + 3]) + u32::from(rgba[b + 3])) >> 1) as u8;
            rgba[4 * pair..4 * pair + 4].copy_from_slice(&pixel);
        }
    }

    fn colour(&self, rgba: &[u8], corners: [usize; 4]) -> [u8; 4] {
        let mut pixel = [0; 4];
        for c in 0..3 {
            let total = corners
                .iter()
                .map(|&at| self.quarter_light[usize::from(rgba[at + c])])
                .fold(0.0, |sum, light| sum + light);
            pixel[c] = self.to_byte(total);
        }
        let alpha: u32 = corners.iter().map(|&at| u32::from(rgba[at + 3])).sum();
        pixel[3] = (alpha >> 2) as u8;
        pixel
    }

    /// Light back to a byte, truncated as C converts a float.
    fn to_byte(&self, light: f32) -> u8 {
        ((self.pow)(light, 1.0 / 2.2) * 255.0) as i32 as u8
    }
}

fn normal(rgba: &[u8], corners: [usize; 4], alpha_first: bool) -> [u8; 4] {
    let (x, height) = if alpha_first { (3, 0) } else { (0, 3) };
    let axes = [x, 1, 2];
    let mut v = [0.0f32; 3];
    for &at in &corners {
        for (sum, &axis) in v.iter_mut().zip(&axes) {
            *sum += f32::from(rgba[at + axis]) / 127.5 - 1.0;
        }
    }
    let scale = fast_inverse_root(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
    let mut pixel = [0; 4];
    for (&component, &axis) in v.iter().zip(&axes) {
        pixel[axis] = ((component * scale) * 127.5 + 128.0) as i32 as u8;
    }
    pixel[height] = corners
        .iter()
        .map(|&at| rgba[at + height])
        .max()
        .unwrap_or(0);
    pixel
}

/// Stretches (or shrinks, down to half) a `from_w` by `from_h` RGBA picture
/// to `to_w` by `to_h` into `to`. Each pixel is the plain byte average of four
/// source pixels, sampled a quarter and three quarters of the way across the
/// source span it covers (columns in 16.16 fixed point, rows in double).
pub fn stretch(from: &[u8], from_w: usize, from_h: usize, to: &mut [u8], to_w: usize, to_h: usize) {
    // The engine's int arithmetic: from_w * 0x10000 wraps for very wide pictures.
    let step = (from_w as i32).wrapping_mul(0x10000) / to_w as i32;
    let columns = |start: i32| {
        (0..to_w as i32).map(move |i| 4 * (start.wrapping_add(i.wrapping_mul(step)) >> 16) as usize)
    };
    let row =
        |i: usize, at: f64| 4 * from_w * ((i as f64 + at) * from_h as f64 / to_h as f64) as usize;
    for (i, out_row) in to.chunks_exact_mut(4 * to_w).take(to_h).enumerate() {
        let (near, far) = (row(i, 0.25), row(i, 0.75));
        let spans = columns(step >> 2).zip(columns(3 * (step >> 2)));
        for (out, (left, right)) in out_row.as_chunks_mut::<4>().0.iter_mut().zip(spans) {
            let taps = [near + left, near + right, far + left, far + right];
            for (c, byte) in out.iter_mut().enumerate() {
                let sum: u32 = taps.iter().map(|&at| u32::from(from[at + c])).sum();
                *byte = (sum >> 2) as u8;
            }
        }
    }
}
