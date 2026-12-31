//! `sync::math` against `std` (available to tests, not to the crate):
//! the error bounds its docs promise, over sweeps.

#[test]
fn sin_cos_within_bound_of_std() {
    let mut worst_sin = 0.0f32;
    let mut worst_cos = 0.0f32;
    let mut check = |x: f32| {
        let (sin, cos) = sync::math::sin_cos(x);
        assert_eq!(sin.to_bits(), sync::math::sin(x).to_bits());
        assert_eq!(cos.to_bits(), sync::math::cos(x).to_bits());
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
        let value = sync::math::exp2_nonpositive(x);
        let expected = x.exp2();
        let relative = ((value - expected) / expected).abs();
        worst = worst.max(relative);
        assert!(value >= last, "not monotonic at {x}");
        last = value;
        i += 1;
    }
    assert!(worst <= 2e-7, "worst exp2 relative error {worst}");
    assert_eq!(sync::math::exp2_nonpositive(0.0), 1.0);
}

#[test]
fn math_is_bit_identical_across_repeated_calls() {
    let mut i: i32 = -10_000;
    while i <= 10_000 {
        let x = i as f32 * 0.37;
        assert_eq!(sync::math::sin(x).to_bits(), sync::math::sin(x).to_bits());
        assert_eq!(sync::math::cos(x).to_bits(), sync::math::cos(x).to_bits());
        let y = -(i.unsigned_abs() as f32) * 0.01;
        assert_eq!(
            sync::math::exp2_nonpositive(y).to_bits(),
            sync::math::exp2_nonpositive(y).to_bits()
        );
        i += 1;
    }
    assert_eq!(
        sync::math::lerp([1.0, 2.0, 3.0], [4.0, 5.0, 6.0], 0.0),
        [1.0, 2.0, 3.0]
    );
}
