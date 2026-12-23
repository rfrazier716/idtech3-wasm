//! Half-size floats: the 16-bit form the renderer keeps for light and colour values.
//!
//! The conversion is a cheap re-labelling of bits, not IEEE rounding, and the renderer
//! relies on that: the fraction is cut, not rounded; the exponent is moved by 112 and
//! clamped to 0..=31; zero, subnormals, infinities and NaN get no special case.

const BIAS_SHIFT: i32 = 127 - 15;

/// The half-size float for `value`.
pub fn to_half(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = (bits >> 31) as u16;
    let exponent = ((bits >> 23 & 0xff) as i32 - BIAS_SHIFT).clamp(0, 31) as u16;
    let fraction = (bits & 0x7f_ffff) >> 13;
    sign << 15 | exponent << 10 | fraction as u16
}

/// The float for a half-size one. A half of zero comes back as a tiny float, not zero.
pub fn from_half(half: u16) -> f32 {
    let sign = u32::from(half >> 15);
    let exponent = u32::from(half >> 10 & 0x1f) + BIAS_SHIFT as u32;
    let fraction = u32::from(half & 0x3ff) << 13;
    f32::from_bits(sign << 31 | exponent << 23 | fraction)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn re_labels_bits() {
        assert_eq!(to_half(1.0), 0x3c00);
        assert_eq!(to_half(-2.0), 0xc000);
        assert_eq!(to_half(0.0), 0);
        assert_eq!(to_half(1e-30) >> 10 & 0x1f, 0); // too small: exponent clamps to 0, fraction stays
        assert_eq!(to_half(1e30) >> 10 & 0x1f, 31); // too big: clamps to 31
        assert_eq!(from_half(0x3c00), 1.0);
        assert_eq!(from_half(0xc000), -2.0);
        assert_eq!(from_half(0), f32::from_bits(112 << 23));
    }
}
