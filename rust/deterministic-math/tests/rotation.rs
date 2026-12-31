//! Acceptance cases for the shared rotation math (angles, phase,
//! quaternions, axis rows, 3x4 transforms), added with anim (#208).
//! `std` is available to tests (not to the crate) as the reference.
//!
//! Scaffold: every case is a fill point. The fill writes each body,
//! removes its `#[ignore]`, and records the digest constant.

// ---- Angles ----

use deterministic_math::{
    angle_mod, angle_mod_180, angle_subtract, angle_to_short, angles_to_axis, periodic_phase,
    short_to_angle,
};

fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state >> 11
}

/// A pseudo-random angle in roughly [-2000, 2000] degrees.
fn rand_deg(state: &mut u64) -> f32 {
    (lcg(state) % 4_000_001) as f32 / 1000.0 - 2000.0
}

#[test]
fn angle_mod_lands_on_the_short_circle() {
    let mut state = 0x1234_5678_9abc_def0u64;
    for _ in 0..200_000 {
        let m = angle_mod(rand_deg(&mut state));
        assert!((0.0..360.0).contains(&m), "{m}");
        // One of the 65536 short-circle values: m * 65536/360 is an
        // integer (within f32 representation of the quotient).
        let k = m as f64 * 65536.0 / 360.0;
        assert!((k - k.round()).abs() < 1e-3, "{m} -> {k}");
        assert_eq!(angle_mod(m).to_bits(), m.to_bits(), "idempotent {m}");
    }
    for k in 0..65536i32 {
        let a = short_to_angle(k);
        assert_eq!(angle_mod(a).to_bits(), a.to_bits(), "k={k}");
    }
}

#[test]
fn angle_mod_matches_the_stock_expression_bits() {
    let stock = |deg: f32| -> f32 {
        ((360.0f64 / 65536.0) * (((deg as f64 * (65536.0f64 / 360.0)) as i32 & 65535) as f64))
            as f32
    };
    let mut state = 0x0fed_cba9_8765_4321u64;
    for _ in 0..200_000 {
        let d = rand_deg(&mut state);
        assert_eq!(angle_mod(d).to_bits(), stock(d).to_bits(), "{d}");
    }
    for d in [
        0.0, -0.0, 180.0, -180.0, 360.0, -360.0, 359.999, -0.001, 1e6, -1e6,
    ] {
        assert_eq!(angle_mod(d).to_bits(), stock(d).to_bits(), "{d}");
    }
}

#[test]
fn angle_mod_non_finite_edges() {
    assert_eq!(angle_mod(f32::NAN).to_bits(), 0.0f32.to_bits());
    // Saturating `as i32`: +inf -> i32::MAX, & 65535 = 65535;
    // -inf -> i32::MIN, & 65535 = 0.
    assert_eq!(angle_mod(f32::INFINITY), short_to_angle(65535));
    assert_eq!(angle_mod(f32::NEG_INFINITY), 0.0);
}

#[test]
fn angle_mod_180_range() {
    let mut state = 0x5555_aaaa_3333_ccccu64;
    for _ in 0..200_000 {
        let d = rand_deg(&mut state);
        let m = angle_mod_180(d);
        assert!(m > -180.0 && m <= 180.0, "{d} -> {m}");
        let diff = (angle_mod(d) - m).rem_euclid(360.0);
        assert!(diff == 0.0 || (diff - 360.0).abs() < 1e-3, "{d}: {diff}");
    }
    assert_eq!(angle_mod_180(180.0), 180.0);
    assert_eq!(angle_mod_180(270.0), -90.0);
}

#[test]
fn angle_subtract_matches_stock_loops_in_range() {
    let stock = |a: f32, b: f32| -> f32 {
        let mut d = a - b;
        while d > 180.0 {
            d -= 360.0;
        }
        while d < -180.0 {
            d += 360.0;
        }
        d
    };
    let mut state = 0x9999_1111_7777_2222u64;
    for _ in 0..200_000 {
        // |a - b| <= 540 by construction.
        let a = (lcg(&mut state) % 540_001) as f32 / 1000.0 - 270.0;
        let b = (lcg(&mut state) % 540_001) as f32 / 1000.0 - 270.0;
        if (a - b).abs() <= 540.0 {
            assert_eq!(
                angle_subtract(a, b).to_bits(),
                stock(a, b).to_bits(),
                "{a} {b}"
            );
        }
    }
    for (a, b) in [
        (180.0, 0.0),
        (-180.0, 0.0),
        (540.0, 0.0),
        (-540.0, 0.0),
        (0.0, 0.0),
    ] {
        assert_eq!(angle_subtract(a, b).to_bits(), stock(a, b).to_bits());
    }
}

#[test]
fn angle_subtract_large_and_non_finite() {
    for d in [1e6f32, -1e6, 1e12, -3.4e38, 123_456_789.0] {
        let r = angle_subtract(d, 0.0);
        assert!((-180.0..=180.0).contains(&r), "{d} -> {r}");
    }
    assert!(angle_subtract(f32::INFINITY, 0.0).is_nan());
    assert!(angle_subtract(0.0, f32::NEG_INFINITY).is_nan());
    assert!(angle_subtract(f32::NAN, 0.0).is_nan());
}

#[test]
fn shorts_round_trip() {
    assert_eq!(angle_to_short(f32::NAN), 0);
    let mut state = 0x2468_ace0_1357_9bdfu64;
    for _ in 0..200_000 {
        let d = rand_deg(&mut state);
        let back = short_to_angle(angle_to_short(d));
        let diff = angle_subtract(back, angle_mod(d)).abs();
        assert!(diff <= 360.0 / 65536.0 + 1e-6, "{d}: {back} diff {diff}");
    }
    for k in [0, 1, 16384, 32768, 49152, 65535] {
        assert_eq!(angle_to_short(short_to_angle(k)), k);
    }
}

#[test]
fn angles_to_axis_stock_convention_and_bound() {
    // Yaw 90: forward +y, left -x, up +z.
    let axis = angles_to_axis([0.0, 90.0, 0.0]);
    assert!((axis[0][1] - 1.0).abs() < 4e-7, "{axis:?}");
    assert!((axis[1][0] + 1.0).abs() < 4e-7, "{axis:?}");
    assert!((axis[2][2] - 1.0).abs() < 4e-7, "{axis:?}");
    // Identity.
    assert_eq!(
        angles_to_axis([0.0, 0.0, 0.0]),
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    );

    let mut state = 0x1357_9bdf_2468_ace0u64;
    let mut worst = 0.0f64;
    for _ in 0..50_000 {
        let angles = [
            rand_deg(&mut state) % 360.0,
            rand_deg(&mut state) % 360.0,
            rand_deg(&mut state) % 360.0,
        ];
        let axis = angles_to_axis(angles);
        // f64 reference, same convention.
        let (p, y, r) = (
            (angles[0] as f64).to_radians(),
            (angles[1] as f64).to_radians(),
            (angles[2] as f64).to_radians(),
        );
        let (sp, cp, sy, cy, sr, cr) = (p.sin(), p.cos(), y.sin(), y.cos(), r.sin(), r.cos());
        let fwd = [cp * cy, cp * sy, -sp];
        let right = [-sr * sp * cy + cr * sy, -sr * sp * sy - cr * cy, -sr * cp];
        let up = [cr * sp * cy + sr * sy, cr * sp * sy - sr * cy, cr * cp];
        let want = [fwd, [-right[0], -right[1], -right[2]], up];
        for row in 0..3 {
            let len: f64 = axis[row].iter().map(|v| (*v as f64) * (*v as f64)).sum();
            assert!((len.sqrt() - 1.0).abs() < 1e-6, "row len {angles:?}");
            for lane in 0..3 {
                worst = worst.max((axis[row][lane] as f64 - want[row][lane]).abs());
            }
        }
        // Rows mutually orthogonal.
        for (a, b) in [(0, 1), (0, 2), (1, 2)] {
            let d: f64 = (0..3).map(|i| axis[a][i] as f64 * axis[b][i] as f64).sum();
            assert!(d.abs() < 1e-6, "dot {angles:?}");
        }
    }
    assert!(
        worst <= 1e-6,
        "worst lane error {worst:e} exceeds documented 1e-6"
    );
}

// ---- Phase ----

#[test]
fn periodic_phase_reduces_in_integer_time() {
    for period in [1u32, 7, 1000, 60_000, 3_600_000, u32::MAX] {
        for e in [0i64, 1, -1, 123_456, -987_654_321] {
            let base = periodic_phase(e, period);
            for k in [1i64, -1, 1000, 1 << 31, -(1 << 31)] {
                let shifted = e.wrapping_add(k.wrapping_mul(period as i64));
                assert_eq!(
                    periodic_phase(shifted, period).to_bits(),
                    base.to_bits(),
                    "period {period} e {e} k {k}"
                );
            }
        }
    }
}

#[test]
fn periodic_phase_range_and_edges() {
    assert_eq!(periodic_phase(12345, 0), 0.0);
    assert_eq!(periodic_phase(0, 1000), 0.0);
    for e in -100_000i64..100_000 {
        let ph = periodic_phase(e, 997);
        assert!((0.0..=core::f32::consts::TAU).contains(&ph), "{e} {ph}");
    }
    // Quarter period within 1 ulp of pi/2.
    let q = periodic_phase(250, 1000);
    let pi2 = core::f32::consts::FRAC_PI_2;
    assert!(
        (q.to_bits() as i64 - pi2.to_bits() as i64).abs() <= 1,
        "{q} vs {pi2}"
    );
    let half = periodic_phase(500, 1000);
    assert!((half.to_bits() as i64 - core::f32::consts::PI.to_bits() as i64).abs() <= 1);
}

// ---- Quaternions ----

#[test]
#[ignore = "fill: identity on either side of quat_mul is exact; conjugate is exact"]
fn quat_identity_and_conjugate_exact() {}

#[test]
#[ignore = "fill: quat_rotate agrees with quat_to_mat3 rows and with an f64 reference within 4e-7 * |v|"]
fn quat_rotate_and_matrix_agree() {}

#[test]
#[ignore = "fill: quat_mul composes as b then a (rotate by product == rotate by b then a, within bound)"]
fn quat_mul_order() {}

#[test]
#[ignore = "fill: quat_normalize length within 3 ulp of 1; zero and underflow give identity"]
fn quat_normalize_bound_and_zero() {}

#[test]
#[ignore = "fill: quat_nlerp takes the shorter arc (negated b gives the same result), endpoints as documented"]
fn quat_nlerp_shortest_path_and_endpoints() {}

#[test]
#[ignore = "fill: quat_from_axis_angle within the trig bound of an f64 reference for |radians| <= 2^17"]
fn quat_from_axis_angle_bound() {}

// ---- Axis rows and 3x4 transforms ----

#[test]
#[ignore = "fill: from_axis_origin and axis_origin round-trip bit for bit; m[r][c] == axis[c][r]"]
fn axis_origin_round_trip_exact() {}

#[test]
#[ignore = "fill: identity on either side of mat3x4_mul is exact for finite input"]
fn mat3x4_identity_exact() {}

#[test]
#[ignore = "fill: transform_point(mul(a, b), p) within bound of transform_point(a, transform_point(b, p))"]
fn mat3x4_mul_composes_b_then_a() {}

#[test]
#[ignore = "fill: inverse_similarity * m within 1e-6 relative of identity over random similarity transforms, scale in [1e-3, 1e3]"]
fn inverse_similarity_round_trip() {}

#[test]
#[ignore = "fill: from_rotation_translation_scale transforms a point as scale, rotate, translate within bound"]
fn from_rotation_translation_scale_order() {}

// ---- Determinism ----

#[test]
#[ignore = "fill: FNV-1a digest of every rotation function's output bits over the fixed LCG table, constant recorded at fill"]
fn rotation_digest_pinned() {}
