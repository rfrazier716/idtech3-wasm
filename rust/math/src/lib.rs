//! Deterministic float math for the engine and for SDK game
//! crates: the one home for the general-purpose transcendentals
//! that `core` does not provide.
//!
//! The implementations are the series forms the engine already
//! shipped, moved here verbatim so unification changes no
//! answers: range-reduced Taylor sine, half-angle atan, Newton
//! square root, and exp/log power. Accuracy is part of the
//! contract. Texture mip generation raises pixels to the 2.2
//! power and back at every level, and bot aim angles were tuned
//! against the libm baseline; an approximation that is merely
//! close moves both.
//!
//! Approximations that are themselves observable C behavior do
//! not live here and are not unified away: the `Q_rsqrt`
//! estimate and the Vorbis window approximations stay beside the
//! code whose behavior they are.
//!
//! No `mul_add`: hardware fused multiply-add differs across
//! CPUs and wasm hosts, and simulation answers must not.
#![no_std]
#![forbid(unsafe_code)]

/// Pure-Rust floor without pulling in libm.
pub fn floor_f64(x: f64) -> f64 {
    if x.abs() >= 4.5e15 || x.is_nan() {
        return x;
    }
    let whole = x as i64 as f64;
    if whole > x {
        whole - 1.0
    } else if whole == 0.0 {
        0.0f64.copysign(x)
    } else {
        whole
    }
}

/// Host math for `no_std` hosts: the renderer calls these through
/// [`Host`] where the product host answers with C libm. Accuracy is
/// part of the contract, not an implementation detail: texture mip
/// generation (`shrink::Halver`) raises pixels to the 2.2 power and
/// back through `1.0 / 2.2` at every level, and the gamma tables
/// raise through `1.0 / gamma`. An approximation that treats a
/// fractional exponent as a square root darkens every mip level
/// again, which is how the raw page rendered systematically darker
/// than the product while geometry stayed correct. These series
/// implementations match libm closely enough that the halver
/// roundtrip is the identity within a byte.
pub fn sin_f64(x: f64) -> f64 {
    let tau = core::f64::consts::TAU;
    let mut t = x - floor_f64((x + core::f64::consts::PI) / tau) * tau;
    if t > core::f64::consts::FRAC_PI_2 {
        t = core::f64::consts::PI - t;
    } else if t < -core::f64::consts::FRAC_PI_2 {
        t = -core::f64::consts::PI - t;
    }
    let t2 = t * t;
    // Taylor through t^17: the t^9 truncation left about
    // 2e-6 of error near pi/2, enough to move bot aim
    // angles against the libm baseline by tick 40.
    t * (1.0
        - t2 / 6.0
            * (1.0
                - t2 / 20.0
                    * (1.0
                        - t2 / 42.0
                            * (1.0
                                - t2 / 72.0
                                    * (1.0
                                        - t2 / 110.0
                                            * (1.0
                                                - t2 / 156.0
                                                    * (1.0 - t2 / 210.0 * (1.0 - t2 / 272.0))))))))
}

pub fn cos_f64(x: f64) -> f64 {
    sin_f64(x + core::f64::consts::FRAC_PI_2)
}

/// atan by tan half-angle reduction to a Taylor series:
/// atan(x) = 2 atan(x / (1 + sqrt(1 + x*x))), three
/// times, then Taylor through x^11. Matches libm to
/// about 1e-12 over the reduced range.
fn atan_f64(mut x: f64) -> f64 {
    let mut scale = 1.0;
    for _ in 0..3 {
        x = x / (1.0 + sqrt_f64(1.0 + x * x));
        scale *= 2.0;
    }
    let x2 = x * x;
    let mut term = x;
    let mut sum = x;
    for (i, coeff) in [1.0 / 3.0, 1.0 / 5.0, 1.0 / 7.0, 1.0 / 9.0, 1.0 / 11.0]
        .iter()
        .enumerate()
    {
        term *= x2;
        if i % 2 == 0 {
            sum -= term * coeff;
        } else {
            sum += term * coeff;
        }
    }
    sum * scale
}

/// The trap-facts atan2 the server host takes as a
/// function pointer. Quadrant form over atan_f64 above;
/// the previous acos route carried the Abramowitz and
/// Stegun acos error (about 2e-4 rad, 0.011 degrees)
/// into bot aim, diverging raw bot angles from the
/// libm baseline by tick 40 of a seeded match.
pub fn atan2_f64(y: f64, x: f64) -> f64 {
    if x > 0.0 {
        atan_f64(y / x)
    } else if x < 0.0 {
        if y >= 0.0 {
            atan_f64(y / x) + core::f64::consts::PI
        } else {
            atan_f64(y / x) - core::f64::consts::PI
        }
    } else if y > 0.0 {
        core::f64::consts::FRAC_PI_2
    } else if y < 0.0 {
        -core::f64::consts::FRAC_PI_2
    } else {
        0.0
    }
}

pub fn tan_f64(x: f64) -> f64 {
    sin_f64(x) / cos_f64(x)
}

pub fn acos_f64(x: f64) -> f64 {
    let clamped = x.clamp(-1.0, 1.0);
    atan2_f64(sqrt_f64(1.0 - clamped * clamped), clamped)
}

pub fn sqrt_f64(x: f64) -> f64 {
    if x.is_nan() || x == f64::INFINITY {
        return x;
    }
    if x <= 0.0 {
        return 0.0;
    }
    // Scale subnormals into the normal range by 2^54 so the
    // half-exponent guess starts within sqrt(2) of the root
    // and converges in 6 Newton steps, then undo by 2^-27.
    let (scaled, undo) = if x < f64::MIN_POSITIVE {
        (
            x * f64::from_bits((1023 + 54) << 52),
            f64::from_bits((1023 - 27) << 52),
        )
    } else {
        (x, 1.0)
    };
    let mut g = f64::from_bits((scaled.to_bits() >> 1) + (1023 << 51));
    for _ in 0..6 {
        g = 0.5 * (g + scaled / g);
    }
    g * undo
}

pub fn pow_f64(base: f64, exp: f64) -> f64 {
    if exp == 0.0 || base == 1.0 {
        return 1.0;
    }
    if base.is_nan() || exp.is_nan() {
        return f64::NAN;
    }
    if !base.is_finite() || !exp.is_finite() {
        // C pow answers; the range reduction below would
        // loop forever on an infinite base.
        if base.is_infinite() {
            return if exp > 0.0 { f64::INFINITY } else { 0.0 };
        }
        let abs = base.abs();
        if exp == f64::INFINITY {
            return if abs > 1.0 {
                f64::INFINITY
            } else if abs == 1.0 {
                1.0
            } else {
                0.0
            };
        }
        if exp == f64::NEG_INFINITY {
            return if abs > 1.0 {
                0.0
            } else if abs == 1.0 {
                1.0
            } else {
                f64::INFINITY
            };
        }
        return f64::NAN;
    }
    if base <= 0.0 {
        return 0.0;
    }
    if (exp - 1.0).abs() < 1e-12 {
        return base;
    }
    if (exp - 0.5).abs() < 1e-12 {
        return sqrt_f64(base);
    }
    // exp(exp * ln(base)) via range-reduced ln and Taylor exp.
    let mut y = base;
    let mut k = 0i32;
    while y >= 2.0 {
        y *= 0.5;
        k += 1;
    }
    while y < 0.5 {
        y *= 2.0;
        k -= 1;
    }
    let u = (y - 1.0) / (y + 1.0);
    let u2 = u * u;
    let mut sum = 0.0;
    let mut term = u;
    for n in 0..16 {
        sum += term / (2 * n + 1) as f64;
        term *= u2;
    }
    let ln = 2.0 * sum + f64::from(k) * core::f64::consts::LN_2;
    let p = exp * ln;
    let kf = floor_f64(p / core::f64::consts::LN_2 + 0.5);
    // Scale by 2^ki through the exponent field; a shift
    // cast truncates past ki = 31.
    if kf > 1023.0 {
        return f64::INFINITY;
    }
    if kf < -1022.0 {
        return 0.0;
    }
    let r = p - kf * core::f64::consts::LN_2;
    let mut e = 1.0;
    let mut t = 1.0;
    for n in 1..20 {
        t *= r / f64::from(n);
        e += t;
    }
    let ki = kf as i32;
    e * f64::from_bits(((ki + 1023) as u64) << 52)
}

pub fn powf_f32(base: f32, exp: f32) -> f32 {
    pow_f64(f64::from(base), f64::from(exp)) as f32
}

pub fn log2_f64(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if x == f64::INFINITY {
        return f64::INFINITY;
    }
    if x <= 0.0 {
        return f64::NEG_INFINITY;
    }
    let mut y = x;
    let mut k = 0i32;
    while y >= 2.0 {
        y *= 0.5;
        k += 1;
    }
    while y < 1.0 {
        y *= 2.0;
        k -= 1;
    }
    let z = (y - 1.0) / (y + 1.0);
    let z2 = z * z;
    let ln_y = 2.0 * z * (1.0 + z2 / 3.0 + z2 * z2 / 5.0 + z2 * z2 * z2 / 7.0);
    f64::from(k) + ln_y * core::f64::consts::LOG2_E
}

/// Ceiling, as [`floor_f64`] with the sign flipped. Exact for
/// every finite input, identity for inf and NaN as C's ceil is.
pub fn ceil_f64(x: f64) -> f64 {
    -floor_f64(-x)
}

/// `floor` for f32 trap answers: exact for every finite f32,
/// identity for inf and NaN as C's floor is. The saturating
/// cast this replaces answered wrong past the i64 range.
pub fn floor_f32(value: f32) -> f32 {
    // Past 2^23 every f32 is already an integer; check
    // that before the cast, which saturates past i64.
    if !value.is_finite() || value == 0.0 || value.abs() >= 8_388_608.0 {
        return value;
    }
    let truncated = (value as i64) as f32;
    if value < 0.0 && truncated != value {
        truncated - 1.0
    } else {
        truncated
    }
}

/// Ceiling for f32, as [`floor_f32`] with the sign
/// flipped, so signed zero survives as C ceil keeps it.
pub fn ceil_f32(value: f32) -> f32 {
    -floor_f32(-value)
}

/// Correctly rounded f32 square root. `core` has none. NaN,
/// negative, and infinite inputs return themselves, as the
/// hardware instruction answers; callers that want C `sqrt`
/// domain behavior clamp before calling.
pub fn sqrt_f32(value: f32) -> f32 {
    if value.is_nan() || value <= 0.0 || value.is_infinite() {
        return value;
    }
    let value = f64::from(value);
    let guess = f64::from_bits((value.to_bits() >> 1) + (1023 << 51));
    (0..5).fold(guess, |root, _| 0.5 * (root + value / root)) as f32
}

/// Six-step `f32` Newton square root from the bit-hack seed,
/// clamping non-positive inputs to `0.0`.
///
/// Kept beside [`sqrt_f32`] for bot movement and AI parity with
/// the locked corpus goldens: iterating in `f32` can differ by
/// 1 ULP from correctly rounded `f64`-backed [`sqrt_f32`], and
/// over thousands of ticks in a seeded match that ULP shift
/// changes bot trajectories.
pub fn sqrt_f32_newton(value: f32) -> f32 {
    if value <= 0.0 {
        return 0.0;
    }
    let mut guess = f32::from_bits((value.to_bits() >> 1) + 0x1fc0_0000);
    for _ in 0..6 {
        guess = 0.5 * (guess + value / guess);
    }
    guess
}

fn atan_series_f32(x: f32) -> f32 {
    let x2 = x * x;
    x * (1.0
        + x2 * (-1.0 / 3.0
            + x2 * (0.2
                + x2 * (-1.0 / 7.0 + x2 * (1.0 / 9.0 + x2 * (-1.0 / 11.0 + x2 * (1.0 / 13.0)))))))
}

fn atan_f32(x: f32) -> f32 {
    // atan(x) = pi/2 - atan(1/x) for x > 1 (sign-symmetric).
    if x > 1.0 {
        return core::f32::consts::FRAC_PI_2 - atan_f32(1.0 / x);
    }
    if x < -1.0 {
        return -core::f32::consts::FRAC_PI_2 - atan_f32(1.0 / x);
    }
    // atan(x) = pi/4 + atan((x-1)/(x+1)) near 1, mirrored near -1,
    // so the series argument stays within ~0.21.
    if x > 0.41421357 {
        return core::f32::consts::FRAC_PI_4 + atan_series_f32((x - 1.0) / (x + 1.0));
    }
    if x < -0.41421357 {
        return -core::f32::consts::FRAC_PI_4 + atan_series_f32((x + 1.0) / (1.0 - x));
    }
    atan_series_f32(x)
}

/// Single-precision `atan2` in radians via range reduction and
/// a degree-13 Taylor polynomial (accuracy ~1e-7 rad).
///
/// Preserves the exact `f32` rounding of bot angle calculations
/// (`Vector2Angles`) for corpus parity beside [`atan2_f64`].
pub fn atan2_f32(y: f32, x: f32) -> f32 {
    if x > 0.0 {
        atan_f32(y / x)
    } else if x < 0.0 {
        if y >= 0.0 {
            atan_f32(y / x) + core::f32::consts::PI
        } else {
            atan_f32(y / x) - core::f32::consts::PI
        }
    } else if y > 0.0 {
        core::f32::consts::FRAC_PI_2
    } else if y < 0.0 {
        -core::f32::consts::FRAC_PI_2
    } else {
        0.0
    }
}

/// Exact IEEE-754 `fmodf(degrees, 360.0)` in pure Rust so
/// callers do not emit an `fmodf` import on wasm32 targets.
fn rem_360_f32(degrees: f32) -> f32 {
    if !degrees.is_finite() {
        return f32::NAN;
    }
    let abs = degrees.abs();
    if abs < 360.0 {
        return degrees;
    }
    // 360 = 45 * 8. Below 2^26, `abs` is exact in f64 and
    // `abs / 360.0 < 2^18`, separated by at least 2^-15 / 360
    // (> 2^-24) from any non-hit integer, far above f64's 1 ULP.
    if abs < 67_108_864.0 {
        let ax = f64::from(abs);
        let q = floor_f64(ax / 360.0);
        return ((ax - q * 360.0) as f32).copysign(degrees);
    }
    // For abs >= 2^26, abs = mant * 2^shift with shift >= 3, so
    // abs is an integer multiple of 8 and abs mod 360 =
    // ((mant * 2^(shift - 3)) mod 45) * 8. Since 2^12 = 4096 =
    // 91 * 45 + 1, powers of two mod 45 repeat with period 12.
    const POW2_MOD_45: [u32; 12] = [1, 2, 4, 8, 16, 32, 19, 38, 31, 17, 34, 23];
    let bits = abs.to_bits();
    let exp = ((bits >> 23) & 0xff) as i32 - 127;
    let mant = (bits & 0x007f_ffff) | 0x0080_0000;
    let shift = (exp - 26) as usize;
    let rem = ((mant % 45) * POW2_MOD_45[shift % 12]) % 45 * 8;
    (rem as f32).copysign(degrees)
}

/// Single-precision sine and cosine of an angle in degrees via
/// `[-180, 180]` reduction and degree-13/12 Taylor polynomials.
///
/// Bit-exact with the pre-unification bot movement helper while
/// using pure-Rust `rem_360_f32` instead of `% 360.0` so no
/// `fmodf` symbol is imported.
pub fn sin_cos_deg_f32(degrees: f32) -> (f32, f32) {
    let mut deg = rem_360_f32(degrees);
    if deg > 180.0 {
        deg -= 360.0;
    } else if deg < -180.0 {
        deg += 360.0;
    }
    let x = deg * (core::f32::consts::PI / 180.0);
    let x2 = x * x;
    // sin: x - x^3/3! + x^5/5! - ... + x^13/13!
    let sin = x
        * (1.0
            + x2 * (-1.0 / 6.0
                + x2 * (1.0 / 120.0
                    + x2 * (-1.0 / 5040.0
                        + x2 * (1.0 / 362_880.0
                            + x2 * (-1.0 / 39_916_800.0 + x2 * (1.0 / 6_227_020_800.0)))))));
    // cos: 1 - x^2/2! + x^4/4! - ... + x^12/12!
    let cos = 1.0
        + x2 * (-0.5
            + x2 * (1.0 / 24.0
                + x2 * (-1.0 / 720.0
                    + x2 * (1.0 / 40_320.0
                        + x2 * (-1.0 / 3_628_800.0 + x2 * (1.0 / 479_001_600.0))))));
    (sin, cos)
}

/// Sine and cosine of one angle, in that order.
pub fn sin_cos_f64(x: f64) -> (f64, f64) {
    (sin_f64(x), cos_f64(x))
}

/// Forward, right, and up unit vectors for pitch, yaw, and
/// roll in degrees (`AngleVectors`, q_math.c). The QVM trap
/// form of this is adapter-internal; SDK code calls it here.
pub fn angle_vectors(angles: [f32; 3]) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let turn = |degrees: f32| {
        let radians = f64::from(degrees) * (core::f64::consts::PI * 2.0 / 360.0);
        let (s, c) = sin_cos_f64(radians);
        (s as f32, c as f32)
    };
    let (sy, cy) = turn(angles[1]);
    let (sp, cp) = turn(angles[0]);
    let (sr, cr) = turn(angles[2]);
    (
        [cp * cy, cp * sy, -sp],
        [-sr * sp * cy + cr * sy, -sr * sp * sy - cr * cy, -sr * cp],
        [cr * sp * cy + -sr * -sy, cr * sp * sy + -sr * cy, cr * cp],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: f64, expected: f64, tol: f64) {
        assert!(
            (actual - expected).abs() <= tol,
            "expected {expected} +- {tol}, got {actual}"
        );
    }

    #[test]
    fn pow_matches_libm_on_fractional_exponents() {
        close(pow_f64(0.5, 2.2), 0.217_637_640_824_031_02, 1e-9);
        close(pow_f64(0.25, 1.0 / 2.2), 0.532_520_544_719_981_3, 1e-9);
        close(pow_f64(2.0, 0.5), core::f64::consts::SQRT_2, 1e-12);
        close(pow_f64(0.75, 1.0), 0.75, 1e-12);
        close(pow_f64(0.0, 2.2), 0.0, 0.0);
        close(pow_f64(0.0, 0.0), 1.0, 0.0);
    }

    #[test]
    fn halver_roundtrip_is_identity_within_a_byte() {
        for byte in 0..=255u32 {
            let c = f64::from(byte) / 255.0;
            let back = pow_f64(pow_f64(c, 2.2), 1.0 / 2.2) * 255.0;
            assert!(
                (back - f64::from(byte)).abs() < 1.0,
                "byte {byte} roundtrips to {back}"
            );
        }
    }

    #[test]
    fn trig_and_log_match_libm() {
        close(sin_f64(0.7), 0.644_217_687_237_691, 1e-12);
        close(sin_f64(1.5), 0.997_494_986_604_054_4, 1e-12);
        close(cos_f64(0.7), 0.764_842_187_284_488_5, 1e-12);
        close(tan_f64(0.7), 0.842_288_380_463_079_4, 1e-11);
        close(acos_f64(0.7), 0.795_398_830_184_143_6, 1e-12);
        close(sqrt_f64(2.0), core::f64::consts::SQRT_2, 1e-12);
        close(log2_f64(0.3), -1.736_965_594_166_206_3, 1e-6);
        close(log2_f64(1024.0), 10.0, 1e-9);
        close(atan2_f64(1.0, 1.0), core::f64::consts::FRAC_PI_4, 1e-12);
        close(atan2_f64(3.0, -7.0), 2.736_700_867_304_709_7, 1e-12);
        close(
            atan2_f64(-1.0, -1.0),
            -3.0 * core::f64::consts::FRAC_PI_4,
            1e-12,
        );
        close(atan2_f64(0.0, 0.0), 0.0, 0.0);
    }

    #[test]
    fn floor_and_ceil_are_exact_at_the_edges() {
        assert_eq!(floor_f64(-0.5), -1.0);
        assert_eq!(ceil_f64(-0.5), 0.0);
        assert_eq!(floor_f64(1e30), 1e30);
        assert_eq!(ceil_f64(-1e30), -1e30);
        assert_eq!(floor_f32(-0.5), -1.0);
        assert_eq!(ceil_f32(0.5), 1.0);
        assert_eq!(floor_f32(3.0e38), 3.0e38);
        assert_eq!(ceil_f32(-3.0e38), -3.0e38);
        assert_eq!(floor_f32(-3.0e38), -3.0e38);
        assert_eq!(ceil_f32(3.0e38), 3.0e38);
        assert_eq!(floor_f32(-1.0e20), -1.0e20);
        assert_eq!(ceil_f32(1.0e20), 1.0e20);
        assert_eq!(ceil_f32(-0.5).to_bits(), (-0.0f32).to_bits());
        assert_eq!(floor_f32(-0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(ceil_f32(-0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(floor_f32(f32::INFINITY), f32::INFINITY);
        assert!(ceil_f32(f32::NAN).is_nan());
        // Signed zero survives, as C floor and ceil keep it.
        assert_eq!(floor_f64(-0.0).to_bits(), (-0.0f64).to_bits());
        assert_eq!(ceil_f64(-0.0).to_bits(), (-0.0f64).to_bits());
    }

    #[test]
    fn sqrt_f32_is_correctly_rounded() {
        for value in [0.0f32, 0.25, 1.0, 2.0, 3.0, 1.0e30, 1.0e-30] {
            let root = sqrt_f32(value);
            assert!(
                (f64::from(root) * f64::from(root) - f64::from(value)).abs()
                    <= f64::from(value) * 1e-6 + 1e-30,
                "sqrt({value}) = {root}"
            );
        }
        assert_eq!(sqrt_f32(4.0), 2.0);
        assert!(sqrt_f32(f32::NAN).is_nan());
    }

    #[test]
    fn sqrt_pow_log2_hold_at_extremes() {
        close(sqrt_f64(1.0e20), 1.0e10, 1.0);
        close(sqrt_f64(1.0e-20), 1.0e-10, 1.0e-18);
        // Subnormal f64: 2^-1074 has exact square root 2^-537.
        let tiny = f64::from_bits(1);
        let root_tiny = sqrt_f64(tiny);
        close(root_tiny, f64::from_bits((1023 - 537) << 52), 1.0e-170);
        assert_eq!(sqrt_f64(f64::INFINITY), f64::INFINITY);
        assert!(sqrt_f64(f64::NAN).is_nan());
        close(pow_f64(2.0, 40.0), 1.099_511_627_776e12, 1.0);
        close(pow_f64(2.0, -40.0), 9.094_947_017_729_282e-13, 1.0e-24);
        assert_eq!(pow_f64(f64::INFINITY, 2.0), f64::INFINITY);
        assert_eq!(pow_f64(2.0, f64::INFINITY), f64::INFINITY);
        assert_eq!(pow_f64(2.0, f64::NEG_INFINITY), 0.0);
        assert_eq!(pow_f64(0.5, f64::NEG_INFINITY), f64::INFINITY);
        assert_eq!(pow_f64(1.0, f64::INFINITY), 1.0);
        assert_eq!(pow_f64(1.0, f64::NAN), 1.0);
        assert!(pow_f64(f64::INFINITY, f64::NAN).is_nan());
        assert!(pow_f64(f64::NAN, f64::INFINITY).is_nan());
        assert_eq!(pow_f64(2.0, 2000.0), f64::INFINITY);
        assert_eq!(pow_f64(2.0, -2000.0), 0.0);
        assert_eq!(log2_f64(f64::INFINITY), f64::INFINITY);
        assert!(log2_f64(f64::NAN).is_nan());
    }

    #[test]
    fn angle_vectors_point_where_the_angles_say() {
        let (forward, right, up) = angle_vectors([0.0, 0.0, 0.0]);
        assert_eq!(forward, [1.0, 0.0, 0.0]);
        assert_eq!(right, [0.0, -1.0, 0.0]);
        assert_eq!(up, [0.0, 0.0, 1.0]);
        let (forward, _, _) = angle_vectors([0.0, 90.0, 0.0]);
        assert!(forward[0].abs() < 1e-6 && (forward[1] - 1.0).abs() < 1e-6);
        let (forward, _, _) = angle_vectors([90.0, 0.0, 0.0]);
        assert!((forward[2] + 1.0).abs() < 1e-6);
    }

    #[test]
    fn rem_360_f32_bit_matches_fmodf_across_ranges_and_exponents() {
        let samples = [
            0.0f32,
            -0.0,
            1.0e-38,
            -1.0e-38,
            f32::from_bits(1),
            -f32::from_bits(1),
            0.5,
            -0.5,
            179.99998,
            180.0,
            -180.0,
            359.99997,
            -359.99997,
            360.0,
            -360.0,
            360.00003,
            -360.00003,
            540.0,
            -540.0,
            719.99994,
            720.0,
            -720.0,
            1080.25,
            -1080.25,
            67_108_860.0,
            -67_108_860.0,
            67_108_864.0,
            -67_108_864.0,
            67_108_872.0,
            -67_108_872.0,
            1.0e12,
            -1.0e12,
            1.0e25,
            -1.0e25,
            f32::MAX,
            -f32::MAX,
        ];
        for &x in &samples {
            assert_eq!(
                rem_360_f32(x).to_bits(),
                (x % 360.0).to_bits(),
                "rem_360_f32({x:?}) mismatch"
            );
        }
        assert!(rem_360_f32(f32::NAN).is_nan());
        assert!(rem_360_f32(f32::INFINITY).is_nan());
        assert!(rem_360_f32(f32::NEG_INFINITY).is_nan());

        // Dense sweep across normal exponents and near multiples of 360.
        for exp in 127u32..=254 {
            for &mant in &[
                0u32,
                1,
                2,
                45,
                0x002a_aaaa,
                0x0034_0000,
                0x0034_0001,
                0x0055_5555,
                0x007f_fffe,
                0x007f_ffff,
            ] {
                for sign in [0u32, 0x8000_0000] {
                    let x = f32::from_bits(sign | (exp << 23) | mant);
                    assert_eq!(
                        rem_360_f32(x).to_bits(),
                        (x % 360.0).to_bits(),
                        "rem_360_f32({x:?} bits={:#010x}) mismatch",
                        x.to_bits()
                    );
                }
            }
        }
        for k in -2000i32..=2000 {
            let base = (k as f32) * 360.0;
            for delta in [-2i32, -1, 0, 1, 2] {
                let bits = (base.to_bits() as i32).wrapping_add(delta) as u32;
                let x = f32::from_bits(bits);
                if x.is_finite() {
                    assert_eq!(
                        rem_360_f32(x).to_bits(),
                        (x % 360.0).to_bits(),
                        "near multiple k={k} delta={delta} x={x:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn bot_f32_helpers_bit_match_pre_unification_formulas() {
        fn old_sqrt(value: f32) -> f32 {
            if value <= 0.0 {
                return 0.0;
            }
            let mut guess = f32::from_bits((value.to_bits() >> 1) + 0x1fc0_0000);
            for _ in 0..6 {
                guess = 0.5 * (guess + value / guess);
            }
            guess
        }
        fn old_atan_series(x: f32) -> f32 {
            let x2 = x * x;
            x * (1.0
                + x2 * (-1.0 / 3.0
                    + x2 * (0.2
                        + x2 * (-1.0 / 7.0
                            + x2 * (1.0 / 9.0 + x2 * (-1.0 / 11.0 + x2 * (1.0 / 13.0)))))))
        }
        fn old_atan(x: f32) -> f32 {
            if x > 1.0 {
                return core::f32::consts::FRAC_PI_2 - old_atan(1.0 / x);
            }
            if x < -1.0 {
                return -core::f32::consts::FRAC_PI_2 - old_atan(1.0 / x);
            }
            if x > 0.41421357 {
                return core::f32::consts::FRAC_PI_4 + old_atan_series((x - 1.0) / (x + 1.0));
            }
            if x < -0.41421357 {
                return -core::f32::consts::FRAC_PI_4 + old_atan_series((x + 1.0) / (1.0 - x));
            }
            old_atan_series(x)
        }
        fn old_atan2(y: f32, x: f32) -> f32 {
            if x > 0.0 {
                old_atan(y / x)
            } else if x < 0.0 {
                if y >= 0.0 {
                    old_atan(y / x) + core::f32::consts::PI
                } else {
                    old_atan(y / x) - core::f32::consts::PI
                }
            } else if y > 0.0 {
                core::f32::consts::FRAC_PI_2
            } else if y < 0.0 {
                -core::f32::consts::FRAC_PI_2
            } else {
                0.0
            }
        }
        fn old_sin_cos_deg(degrees: f32) -> (f32, f32) {
            let mut deg = degrees % 360.0;
            if deg > 180.0 {
                deg -= 360.0;
            } else if deg < -180.0 {
                deg += 360.0;
            }
            let x = deg * (core::f32::consts::PI / 180.0);
            let x2 = x * x;
            let sin = x
                * (1.0
                    + x2 * (-1.0 / 6.0
                        + x2 * (1.0 / 120.0
                            + x2 * (-1.0 / 5040.0
                                + x2 * (1.0 / 362880.0
                                    + x2 * (-1.0 / 39916800.0 + x2 * (1.0 / 6227020800.0)))))));
            let cos = 1.0
                + x2 * (-0.5
                    + x2 * (1.0 / 24.0
                        + x2 * (-1.0 / 720.0
                            + x2 * (1.0 / 40320.0
                                + x2 * (-1.0 / 3628800.0 + x2 * (1.0 / 479001600.0))))));
            (sin, cos)
        }
        fn old_aas_sqrt(value: f32) -> f32 {
            if value <= 0.0 || value.is_nan() {
                return if value == 0.0 { 0.0 } else { value };
            }
            let mut guess = f64::from(f32::from_bits((value.to_bits() >> 1) + 0x1fc0_0000));
            let value = f64::from(value);
            for _ in 0..4 {
                guess = 0.5 * (guess + value / guess);
            }
            guess as f32
        }

        // sqrt_f32_newton vs old move_ai/movement sqrt (including
        // values where f32 Newton differs by 1 ULP from f64 sqrt_f32).
        let mut newton_diffs_from_f64 = 0usize;
        for i in -10i32..=2000 {
            let v = (i as f32) * 0.37;
            assert_eq!(
                sqrt_f32_newton(v).to_bits(),
                old_sqrt(v).to_bits(),
                "sqrt_f32_newton({v})"
            );
            if v > 0.0 && sqrt_f32_newton(v).to_bits() != sqrt_f32(v).to_bits() {
                newton_diffs_from_f64 += 1;
            }
            if v > 0.0 {
                assert_eq!(
                    sqrt_f32(v).to_bits(),
                    old_aas_sqrt(v).to_bits(),
                    "aas sqrt_f32({v}) stays bit-exact"
                );
            }
        }
        for &v in &[
            -0.0f32, 0.0, 1.0e-12, 1.0e-6, 0.5, 2.0, 3.0, 640.0, 1024.5, 1.0e6, 1.0e12,
        ] {
            assert_eq!(sqrt_f32_newton(v).to_bits(), old_sqrt(v).to_bits());
            if v > 0.0 {
                assert_eq!(sqrt_f32(v).to_bits(), old_aas_sqrt(v).to_bits());
            }
        }
        assert!(
            newton_diffs_from_f64 > 0,
            "expected at least one input where f32 Newton differs from f64 sqrt_f32"
        );

        // atan2_f32 vs old move_ai atan2 across all quadrants, axes,
        // range-reduction thresholds, and zero.
        let coords = [
            -1000.0f32,
            -10.5,
            -2.5,
            -1.0001,
            -1.0,
            -0.9999,
            -0.4142136,
            -0.41421354,
            -0.25,
            -0.01,
            -0.0,
            0.0,
            0.01,
            0.25,
            0.41421354,
            0.4142136,
            0.9999,
            1.0,
            1.0001,
            2.5,
            10.5,
            1000.0,
        ];
        for &y in &coords {
            for &x in &coords {
                assert_eq!(
                    atan2_f32(y, x).to_bits(),
                    old_atan2(y, x).to_bits(),
                    "atan2_f32({y}, {x})"
                );
            }
        }

        // sin_cos_deg_f32 vs old movement sin_cos_deg across full
        // multi-turn degree sweep and edge angles.
        for step in -2000i32..=2000 {
            let deg = (step as f32) * 0.73;
            let got = sin_cos_deg_f32(deg);
            let want = old_sin_cos_deg(deg);
            assert_eq!(got.0.to_bits(), want.0.to_bits(), "sin({deg})");
            assert_eq!(got.1.to_bits(), want.1.to_bits(), "cos({deg})");
        }
        for &deg in &[
            -1080.0f32,
            -720.0,
            -540.0,
            -360.0,
            -270.0,
            -180.0,
            -90.0,
            -0.0,
            0.0,
            90.0,
            180.0,
            270.0,
            360.0,
            540.0,
            720.0,
            1080.0,
            67_108_864.0,
            -67_108_864.0,
        ] {
            let got = sin_cos_deg_f32(deg);
            let want = old_sin_cos_deg(deg);
            assert_eq!(got.0.to_bits(), want.0.to_bits(), "edge sin({deg})");
            assert_eq!(got.1.to_bits(), want.1.to_bits(), "edge cos({deg})");
        }
    }
}
