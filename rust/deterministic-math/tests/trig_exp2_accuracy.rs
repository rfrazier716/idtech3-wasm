//! `deterministic_math` trig and exp2 against `std` (available to tests, not to the crate):
//! the error bounds its docs promise, over sweeps.

#[test]
fn sin_cos_within_bound_of_std() {
    let mut worst_sin = 0.0f32;
    let mut worst_cos = 0.0f32;
    let mut check = |x: f32| {
        let (sin, cos) = deterministic_math::sin_cos(x);
        assert_eq!(sin.to_bits(), deterministic_math::sin(x).to_bits());
        assert_eq!(cos.to_bits(), deterministic_math::cos(x).to_bits());
        worst_sin = worst_sin.max((sin - x.sin()).abs());
        worst_cos = worst_cos.max((cos - x.cos()).abs());
    };
    // Dense near zero.
    let mut i = -20_000;
    while i <= 20_000 {
        check(i as f32 * 0.001);
        i += 1;
    }
    // Dense near multiples of pi/2 across the whole promised range.
    let mut k = -41_721;
    while k <= 41_721 {
        let base = k as f32 * core::f32::consts::FRAC_PI_2;
        for offset in [-0.01, -0.001, 0.0, 0.001, 0.01] {
            let x = base + offset;
            if x.abs() <= 65536.0 {
                check(x);
            }
        }
        k += 37;
    }
    // Coarse sweep of the full range, endpoints included.
    let mut i = -65_536;
    while i <= 65_536 {
        check(i as f32);
        check(i as f32 + 0.5);
        i += 13;
    }
    assert!(worst_sin <= 2e-7, "worst sin error {worst_sin}");
    assert!(worst_cos <= 2e-7, "worst cos error {worst_cos}");
}

#[test]
fn exp2_within_bound_of_std() {
    let mut worst = 0.0f32;
    let mut last = 0.0f32;
    // Start one step in: -126_000 * 0.001 rounds just below -126,
    // into the documented flush-to-zero region.
    let mut i = -125_999;
    while i <= 0 {
        let x = i as f32 * 0.001;
        let value = deterministic_math::exp2_nonpositive(x);
        let expected = x.exp2();
        let relative = ((value - expected) / expected).abs();
        worst = worst.max(relative);
        assert!(value >= last, "not monotonic at {x}");
        last = value;
        i += 1;
    }
    assert!(worst <= 2e-7, "worst exp2 relative error {worst}");
    assert_eq!(deterministic_math::exp2_nonpositive(0.0), 1.0);
    // The doc's closed lower end, and the next f32 below it.
    assert_eq!(
        deterministic_math::exp2_nonpositive(-126.0).to_bits(),
        f32::from_bits(1 << 23).to_bits()
    );
    let below = f32::from_bits((-126.0f32).to_bits() + 1);
    assert_eq!(deterministic_math::exp2_nonpositive(below).to_bits(), 0);
}

#[test]
fn math_is_bit_identical_across_repeated_calls() {
    let mut i: i32 = -10_000;
    while i <= 10_000 {
        let x = i as f32 * 0.37;
        assert_eq!(
            deterministic_math::sin(x).to_bits(),
            deterministic_math::sin(x).to_bits()
        );
        assert_eq!(
            deterministic_math::cos(x).to_bits(),
            deterministic_math::cos(x).to_bits()
        );
        let y = -(i.unsigned_abs() as f32) * 0.01;
        assert_eq!(
            deterministic_math::exp2_nonpositive(y).to_bits(),
            deterministic_math::exp2_nonpositive(y).to_bits()
        );
        i += 1;
    }
    assert_eq!(
        deterministic_math::lerp_vec3([1.0, 2.0, 3.0], [4.0, 5.0, 6.0], 0.0),
        [1.0, 2.0, 3.0]
    );
}

#[test]
fn subnormal_and_signed_zero_arguments() {
    assert_eq!(deterministic_math::sin(0.0).to_bits(), 0);
    assert_eq!(deterministic_math::sin(-0.0).to_bits(), 0x8000_0000);
    assert_eq!(deterministic_math::cos(0.0), 1.0);
    assert_eq!(deterministic_math::cos(-0.0), 1.0);
    for bits in [1u32, 2, 0x0040_0000, 0x007f_ffff] {
        for sign in [0u32, 0x8000_0000] {
            let x = f32::from_bits(bits | sign);
            let s = deterministic_math::sin(x);
            assert!((s - x).abs() <= 2e-7 && s.is_sign_negative() == x.is_sign_negative());
            assert_eq!(deterministic_math::cos(x), 1.0);
        }
    }
    assert_eq!(
        deterministic_math::exp2_nonpositive(f32::from_bits(0x8000_0001)),
        1.0
    );
    assert_eq!(deterministic_math::exp2_nonpositive(-0.0), 1.0);
}

#[test]
fn non_finite_arguments() {
    for bits in [0x7fc0_0000u32, 0xffc0_0001, 0x7f80_0000, 0xff80_0000] {
        let x = f32::from_bits(bits);
        assert!(deterministic_math::sin(x).is_nan());
        assert!(deterministic_math::cos(x).is_nan());
        let (s, c) = deterministic_math::sin_cos(x);
        assert!(s.is_nan() && c.is_nan());
    }
    assert!(deterministic_math::exp2_nonpositive(f32::NAN).is_nan());
    assert_eq!(deterministic_math::exp2_nonpositive(f32::INFINITY), 1.0);
    assert_eq!(
        deterministic_math::exp2_nonpositive(f32::NEG_INFINITY).to_bits(),
        0
    );
}

#[test]
fn large_phases_are_deterministic_and_reduce_exactly() {
    // No accuracy bound beyond 2^16 (matching the doc); results are
    // finite, in range, repeat bit for bit, and stay on the unit
    // circle, which the exact f64 remainder reduction guarantees.
    for i in 0..4096 {
        let x = 65537.0 + i as f32 * 9973.31;
        let x = if i % 2 == 0 { x } else { -x };
        let (s, c) = deterministic_math::sin_cos(x);
        assert!(s.is_finite() && c.is_finite());
        assert!((-1.0..=1.0).contains(&s) && (-1.0..=1.0).contains(&c));
        let (s2, c2) = deterministic_math::sin_cos(x);
        assert_eq!(s.to_bits(), s2.to_bits());
        assert_eq!(c.to_bits(), c2.to_bits());
        assert!((s * s + c * c - 1.0).abs() <= 1e-6);
    }
    let (s, c) = deterministic_math::sin_cos(f32::MAX);
    assert!(s.is_finite() && c.is_finite());
}

fn feed(h: &mut u64, x: f32) {
    for b in x.to_bits().to_le_bytes() {
        *h ^= b as u64;
        *h = h.wrapping_mul(0x100000001b3);
    }
}

#[test]
fn bits_digest_matches_reviewed_tier_a() {
    // FNV-1a 64 recorded from sync::math at 779130b, before any code
    // moved; pins that the move to this crate changed no bits.
    let mut h: u64 = 0xcbf29ce484222325;
    let mut i = -10_000;
    while i <= 10_000 {
        let (s, c) = deterministic_math::sin_cos(i as f32 * 0.37);
        feed(&mut h, s);
        feed(&mut h, c);
        i += 1;
    }
    let mut k = -41_721;
    while k <= 41_721 {
        let base = k as f32 * core::f32::consts::FRAC_PI_2;
        for offset in [-0.01, -0.001, 0.0, 0.001, 0.01] {
            let x = base + offset;
            if x.abs() <= 65536.0 {
                let (s, c) = deterministic_math::sin_cos(x);
                feed(&mut h, s);
                feed(&mut h, c);
            }
        }
        k += 37;
    }
    for i in 0..4096 {
        let x = 65537.0 + i as f32 * 9973.31;
        let x = if i % 2 == 0 { x } else { -x };
        let (s, c) = deterministic_math::sin_cos(x);
        feed(&mut h, s);
        feed(&mut h, c);
    }
    let mut i = -126_000;
    while i <= 0 {
        feed(
            &mut h,
            deterministic_math::exp2_nonpositive(i as f32 * 0.001),
        );
        i += 1;
    }
    assert_eq!(h, 0x2303826a9174fe9e);
}
