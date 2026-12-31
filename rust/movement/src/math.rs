//! Vector arithmetic the primitives share, public so a game calling
//! them can build wish directions with the same bits.
//!
//! `core` has no float square root, so [`sqrt`] is written here. It is
//! correctly rounded (the IEEE 754 result, bit for bit what `sqrtf` and
//! the wasm `f32.sqrt` instruction give), so a game that also computes
//! lengths elsewhere agrees with these primitives exactly. Everything
//! else is single `+ - * /` steps, which IEEE 754 already pins.

use crate::Vec3;

/// Correctly rounded square root. `+0.0` and `-0.0` map to themselves,
/// negative and NaN inputs to NaN, `+inf` to `+inf`; subnormals are
/// handled.
pub fn sqrt(x: f32) -> f32 {
    let bits = x.to_bits();
    let sign = bits & 0x8000_0000;
    let exp_field = ((bits >> 23) & 0xff) as i32;
    let frac = bits & 0x007f_ffff;
    if exp_field == 0xff {
        // Infinity keeps its sign only when positive; a negative
        // infinity and every NaN map to NaN, as sqrtf does.
        return if frac == 0 && sign == 0 { x } else { f32::NAN };
    }
    if exp_field == 0 && frac == 0 {
        return x; // Both zeroes map to themselves, sign bit kept.
    }
    if sign != 0 {
        return f32::NAN;
    }
    // Write x = (m / 2^23) * 2^e with m a 24-bit significand, then
    // make e even (doubling m when it is odd) so the square root is
    // sqrt(m / 2^23) * 2^(e/2) with the first factor in [1, 2).
    let (mut m, mut e) = if exp_field == 0 {
        // Subnormal: value is (frac / 2^23) * 2^-126; normalize m.
        let mut m = frac as u64;
        let mut e = -126i32;
        while m < (1 << 23) {
            m <<= 1;
            e -= 1;
        }
        (m, e)
    } else {
        ((frac | (1 << 23)) as u64, exp_field - 127)
    };
    if e % 2 != 0 {
        m <<= 1;
        e -= 1;
    }
    // The result significand, scaled by 2^23, is sqrt(m * 2^23).
    // Take its integer floor s and remainder r; the true value is
    // s + delta with (s + 1/2)^2 = s^2 + s + 1/4, so it rounds up
    // exactly when r > s. No tie is possible, which makes this
    // round-to-nearest with no even case to break.
    let n = m << 23;
    let mut s = isqrt(n);
    let r = n - s * s;
    if r > s {
        s += 1;
    }
    let mut result_exp = e / 2 + 127;
    if s >= (1 << 24) {
        s >>= 1;
        result_exp += 1;
    }
    debug_assert!(((1 << 23)..(1 << 24)).contains(&s));
    debug_assert!((0..0xff).contains(&result_exp));
    f32::from_bits(((result_exp as u32) << 23) | ((s as u32) & 0x007f_ffff))
}

/// Floor of the square root of `n`, bit by bit. Deterministic and
/// branch-light; `n` here is at most 2^48.
fn isqrt(n: u64) -> u64 {
    let mut root = 0u64;
    let mut bit = 1u64 << 46;
    let mut rest = n;
    while bit != 0 {
        if rest >= root + bit {
            rest -= root + bit;
            root = (root >> 1) + bit;
        } else {
            root >>= 1;
        }
        bit >>= 2;
    }
    root
}

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

/// `a + s * b`.
pub fn ma(a: Vec3, s: f32, b: Vec3) -> Vec3 {
    [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn length(a: Vec3) -> f32 {
    sqrt(dot(a, a))
}

/// The unit vector along `a` and the length it had; `([0.0; 3], 0.0)`
/// for a zero vector.
pub fn normalize(a: Vec3) -> (Vec3, f32) {
    let len = length(a);
    if len == 0.0 {
        return ([0.0; 3], 0.0);
    }
    (scale(a, 1.0 / len), len)
}

/// `a` without its component along the unit vector `axis`.
pub fn reject(a: Vec3, axis: Vec3) -> Vec3 {
    ma(a, -dot(a, axis), axis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqrt_edge_cases() {
        assert_eq!(sqrt(0.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(sqrt(-0.0).to_bits(), (-0.0f32).to_bits());
        assert!(sqrt(-1.0).is_nan());
        assert!(sqrt(f32::NAN).is_nan());
        assert!(sqrt(f32::NEG_INFINITY).is_nan());
        assert_eq!(sqrt(f32::INFINITY), f32::INFINITY);
        // Smallest subnormal is 2^-149; its root is 2^-74.5, a normal
        // number with significand sqrt(2). Bit-exactness against std
        // over a sweep is tests/math_exact.rs; here the value must be
        // the correctly rounded one, whose square brackets 2^-149.
        let tiny = f32::from_bits(1);
        let root = sqrt(tiny);
        assert!(root > 0.0 && root.is_normal());
        assert_eq!(root.to_bits(), 0x1a35_04f3);
        for (x, want) in [(4.0, 2.0), (9.0, 3.0), (65536.0, 256.0), (0.25, 0.5)] {
            assert_eq!(sqrt(x), want, "sqrt({x})");
        }
        assert!((sqrt(2.0) - core::f32::consts::SQRT_2).abs() < 1e-7);
    }

    #[test]
    fn normalize_returns_unit_vector_and_length() {
        let (unit, len) = normalize([3.0, 4.0, 0.0]);
        assert_eq!(len, 5.0);
        assert!((unit[0] - 0.6).abs() < 1e-7);
        assert!((unit[1] - 0.8).abs() < 1e-7);
        assert_eq!(unit[2], 0.0);
        assert_eq!(normalize([0.0; 3]), ([0.0; 3], 0.0));
    }
}
