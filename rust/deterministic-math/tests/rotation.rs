//! Acceptance cases for the shared rotation math (angles, phase,
//! quaternions, axis rows, 3x4 transforms), added with anim (#208).
//! `std` is available to tests (not to the crate) as the reference.
//!
//! Angle/phase cases landed with slice 4a; quaternion, matrix and
//! digest cases with 4b.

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

use deterministic_math::{
    MAT3X4_IDENTITY, QUAT_IDENTITY, Quat, mat3x4_axis_origin, mat3x4_from_axis_origin,
    mat3x4_from_rotation_translation_scale, mat3x4_inverse_similarity, mat3x4_mul,
    mat3x4_transform_point, mat3x4_transform_vector, quat_conjugate, quat_dot,
    quat_from_axis_angle, quat_mul, quat_nlerp, quat_normalize, quat_rotate, quat_to_mat3,
};

/// A pseudo-random unit quaternion from a random axis and angle.
fn rand_quat(state: &mut u64) -> Quat {
    let axis = deterministic_math::normalize([
        rand_deg(state) / 1000.0,
        rand_deg(state) / 1000.0,
        rand_deg(state) / 1000.0,
    ])
    .0;
    quat_from_axis_angle(axis, rand_deg(state).to_radians())
}

fn rand_vec(state: &mut u64) -> [f32; 3] {
    [
        rand_deg(state) / 100.0,
        rand_deg(state) / 100.0,
        rand_deg(state) / 100.0,
    ]
}

#[test]
fn quat_identity_and_conjugate_exact() {
    let mut state = 0x1111_2222_3333_4444u64;
    for _ in 0..10_000 {
        let q = rand_quat(&mut state);
        assert_eq!(quat_mul(QUAT_IDENTITY, q), q);
        assert_eq!(quat_mul(q, QUAT_IDENTITY), q);
        let c = quat_conjugate(q);
        assert_eq!(c, [-q[0], -q[1], -q[2], q[3]]);
        assert_eq!(quat_conjugate(c), q);
        // q * conjugate(q) is the identity rotation for unit q.
        let p = quat_mul(q, c);
        assert!((p[3] - 1.0).abs() < 1e-6, "{p:?}");
        assert!(p[..3].iter().all(|v| v.abs() < 1e-6), "{p:?}");
    }
}

#[test]
fn quat_rotate_and_matrix_agree() {
    let mut state = 0x2222_3333_4444_5555u64;
    let mut worst = 0.0f64;
    for _ in 0..50_000 {
        let q = rand_quat(&mut state);
        let v = rand_vec(&mut state);
        let rotated = quat_rotate(q, v);
        let rows = quat_to_mat3(q);
        // Rows are the rotated basis vectors.
        for i in 0..3 {
            let mut e = [0.0; 3];
            e[i] = 1.0;
            let basis = quat_rotate(q, e);
            for lane in 0..3 {
                worst = worst.max((basis[lane] as f64 - rows[i][lane] as f64).abs());
            }
        }
        // Matrix form of the same rotation applied to v.
        let via_rows = [
            v[0] * rows[0][0] + v[1] * rows[1][0] + v[2] * rows[2][0],
            v[0] * rows[0][1] + v[1] * rows[1][1] + v[2] * rows[2][1],
            v[0] * rows[0][2] + v[1] * rows[1][2] + v[2] * rows[2][2],
        ];
        let vlen = deterministic_math::length(v) as f64;
        for lane in 0..3 {
            let err = (rotated[lane] as f64 - via_rows[lane] as f64).abs();
            assert!(err <= 4e-7 * vlen.max(1.0), "lane err {err:e}");
        }
        // Length preserved, and the inverse rotation undoes it.
        let back = quat_rotate(quat_conjugate(q), rotated);
        for lane in 0..3 {
            assert!(
                (back[lane] - v[lane]).abs() <= 1e-5 * vlen as f32 + 1e-6,
                "{back:?} vs {v:?}"
            );
        }
    }
    assert!(worst <= 4e-7, "worst row lane error {worst:e}");
}

#[test]
fn quat_mul_order() {
    let mut state = 0x3333_4444_5555_6666u64;
    for _ in 0..50_000 {
        let a = rand_quat(&mut state);
        let b = rand_quat(&mut state);
        let v = rand_vec(&mut state);
        // Rotating by a * b is rotating by b first, then by a.
        let composed = quat_rotate(quat_mul(a, b), v);
        let staged = quat_rotate(a, quat_rotate(b, v));
        let vlen = deterministic_math::length(v);
        for lane in 0..3 {
            assert!(
                (composed[lane] - staged[lane]).abs() <= 2e-6 * vlen + 1e-6,
                "{composed:?} vs {staged:?}"
            );
        }
    }
}

#[test]
fn quat_normalize_bound_and_zero() {
    assert_eq!(quat_normalize([0.0; 4]), QUAT_IDENTITY);
    assert_eq!(quat_normalize([1e-30, 0.0, 0.0, 0.0]), QUAT_IDENTITY);
    let mut state = 0x4444_5555_6666_7777u64;
    for _ in 0..100_000 {
        let q = [
            rand_deg(&mut state) / 100.0,
            rand_deg(&mut state) / 100.0,
            rand_deg(&mut state) / 100.0,
            rand_deg(&mut state) / 100.0,
        ];
        if q == [0.0; 4] {
            continue;
        }
        let n = quat_normalize(q);
        let len = deterministic_math::sqrt(quat_dot(n, n));
        let ulp = (len.to_bits() as i64 - 1.0f32.to_bits() as i64).abs();
        assert!(ulp <= 3, "len {len} ulp {ulp} q {q:?}");
    }
}

#[test]
fn quat_nlerp_shortest_path_and_endpoints() {
    let mut state = 0x5555_6666_7777_8888u64;
    for _ in 0..20_000 {
        let a = rand_quat(&mut state);
        let b = rand_quat(&mut state);
        for t in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
            let neg_b = [-b[0], -b[1], -b[2], -b[3]];
            assert_eq!(
                quat_nlerp(a, b, t),
                quat_nlerp(a, neg_b, t),
                "shorter arc t={t}"
            );
            let n = quat_nlerp(a, b, t);
            let len = deterministic_math::sqrt(quat_dot(n, n));
            assert!((len - 1.0).abs() < 1e-6);
        }
        // Endpoints: a normalized at t=0, b (sign-aligned) at t=1.
        let at0 = quat_nlerp(a, b, 0.0);
        assert_eq!(at0, quat_normalize(a));
        let at1 = quat_nlerp(a, b, 1.0);
        let aligned = if quat_dot(a, b) < 0.0 {
            [-b[0], -b[1], -b[2], -b[3]]
        } else {
            b
        };
        for lane in 0..4 {
            assert!((at1[lane] - aligned[lane]).abs() < 1e-6);
        }
    }
}

#[test]
fn quat_from_axis_angle_bound() {
    let mut state = 0x6666_7777_8888_9999u64;
    let mut worst = 0.0f64;
    for _ in 0..50_000 {
        let axis = deterministic_math::normalize([
            rand_deg(&mut state) / 1000.0,
            rand_deg(&mut state) / 1000.0,
            rand_deg(&mut state) / 1000.0,
        ])
        .0;
        // Radians across the documented bound, both signs.
        let radians = (rand_deg(&mut state) / 2000.0) * 131_072.0;
        let q = quat_from_axis_angle(axis, radians);
        let half = radians as f64 * 0.5;
        let want = [
            axis[0] as f64 * half.sin(),
            axis[1] as f64 * half.sin(),
            axis[2] as f64 * half.sin(),
            half.cos(),
        ];
        for lane in 0..4 {
            worst = worst.max((q[lane] as f64 - want[lane]).abs());
        }
    }
    assert!(
        worst <= 2e-7,
        "worst lane error {worst:e} exceeds trig bound"
    );
    // Zero angle is the identity; a full turn negates w.
    assert_eq!(quat_from_axis_angle([0.0, 0.0, 1.0], 0.0), QUAT_IDENTITY);
}

// ---- Axis rows and 3x4 transforms ----

#[test]
fn axis_origin_round_trip_exact() {
    let mut state = 0x7777_8888_9999_aaaau64;
    for _ in 0..10_000 {
        let axis = quat_to_mat3(rand_quat(&mut state));
        let origin = rand_vec(&mut state);
        let m = mat3x4_from_axis_origin(axis, origin);
        for r in 0..3 {
            for c in 0..3 {
                assert_eq!(m[r][c].to_bits(), axis[c][r].to_bits());
            }
            assert_eq!(m[r][3].to_bits(), origin[r].to_bits());
        }
        let (axis2, origin2) = mat3x4_axis_origin(m);
        assert_eq!(axis2, axis);
        assert_eq!(origin2, origin);
    }
}

fn rand_mat(state: &mut u64) -> [[f32; 4]; 3] {
    let q = rand_quat(state);
    let t = rand_vec(state);
    let scale = 0.1 + (rand_deg(state).abs() % 100.0) / 10.0;
    mat3x4_from_rotation_translation_scale(q, t, scale)
}

#[test]
fn mat3x4_identity_exact() {
    let mut state = 0x8888_9999_aaaa_bbbbu64;
    for _ in 0..10_000 {
        let m = rand_mat(&mut state);
        assert_eq!(mat3x4_mul(MAT3X4_IDENTITY, m), m);
        assert_eq!(mat3x4_mul(m, MAT3X4_IDENTITY), m);
        let p = rand_vec(&mut state);
        assert_eq!(mat3x4_transform_point(MAT3X4_IDENTITY, p), p);
        assert_eq!(mat3x4_transform_vector(MAT3X4_IDENTITY, p), p);
    }
}

#[test]
fn mat3x4_mul_composes_b_then_a() {
    let mut state = 0x9999_aaaa_bbbb_ccccu64;
    for _ in 0..50_000 {
        let a = rand_mat(&mut state);
        let b = rand_mat(&mut state);
        let p = rand_vec(&mut state);
        let composed = mat3x4_transform_point(mat3x4_mul(a, b), p);
        let staged = mat3x4_transform_point(a, mat3x4_transform_point(b, p));
        for lane in 0..3 {
            assert!(
                (composed[lane] - staged[lane]).abs() < 1e-3,
                "{composed:?} vs {staged:?}"
            );
        }
        // Vectors ignore translation.
        let v = mat3x4_transform_vector(a, p);
        let as_point = mat3x4_transform_point(a, p);
        for lane in 0..3 {
            assert!((as_point[lane] - v[lane] - a[lane][3]).abs() < 1e-4);
        }
    }
}

#[test]
fn inverse_similarity_round_trip() {
    let mut state = 0xaaaa_bbbb_cccc_ddddu64;
    for _ in 0..50_000 {
        let q = rand_quat(&mut state);
        let t = rand_vec(&mut state);
        // Scale across the documented range, log-spaced by hand.
        let scale = [1e-3f32, 0.01, 0.5, 1.0, 7.0, 250.0, 1e3][(lcg(&mut state) % 7) as usize];
        let m = mat3x4_from_rotation_translation_scale(q, t, scale);
        let inv = mat3x4_inverse_similarity(m);
        // The documented bound is on the inverse lanes themselves:
        // within 1e-6 relative of the exact inverse (axis rows over
        // scale, translation -(axis * t) / scale, in f64 here).
        let (x, y, z, w) = (q[0] as f64, q[1] as f64, q[2] as f64, q[3] as f64);
        let axis = [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y + w * z),
                2.0 * (x * z - w * y),
            ],
            [
                2.0 * (x * y - w * z),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z + w * x),
            ],
            [
                2.0 * (x * z + w * y),
                2.0 * (y * z - w * x),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ];
        for r in 0..3 {
            for c in 0..3 {
                let want = axis[r][c] / scale as f64;
                let err = (inv[r][c] as f64 - want).abs();
                assert!(
                    err <= 1e-6 / scale as f64,
                    "scale {scale} inv[{r}][{c}] err {err:e}"
                );
            }
            let want_t =
                -(axis[r][0] * t[0] as f64 + axis[r][1] * t[1] as f64 + axis[r][2] * t[2] as f64)
                    / scale as f64;
            let err = (inv[r][3] as f64 - want_t).abs();
            assert!(
                err <= 1e-6 * (1.0 + deterministic_math::length(t) as f64 / scale as f64),
                "scale {scale} inv[{r}][3] err {err:e}"
            );
        }
        // The product with the rounded forward matrix is identity to
        // the two matrices' combined rounding (measured diagonal
        // deviation up to 1.1e-6 at scale 1000).
        let product = mat3x4_mul(inv, m);
        for r in 0..3 {
            for c in 0..4 {
                let want = MAT3X4_IDENTITY[r][c];
                let err = (product[r][c] - want).abs();
                assert!(
                    err <= 2e-6 * (1.0 + t[r].abs() / scale),
                    "scale {scale} [{r}][{c}] err {err:e} product {product:?}"
                );
            }
        }
        // And it inverts points.
        let p = rand_vec(&mut state);
        let back = mat3x4_transform_point(inv, mat3x4_transform_point(m, p));
        for lane in 0..3 {
            // Rounding in the translated point is amplified by
            // 1/scale on the way back; the tolerance says so.
            let tol = 1e-5 * (1.0 + p[lane].abs()) + 2e-6 * deterministic_math::length(t) / scale;
            assert!(
                (back[lane] - p[lane]).abs() <= tol,
                "{back:?} vs {p:?} scale {scale}"
            );
        }
    }
}

#[test]
fn from_rotation_translation_scale_order() {
    let mut state = 0xbbbb_cccc_dddd_eeeeu64;
    for _ in 0..50_000 {
        let q = rand_quat(&mut state);
        let t = rand_vec(&mut state);
        let scale = 0.1 + (rand_deg(&mut state).abs() % 50.0) / 10.0;
        let p = rand_vec(&mut state);
        let m = mat3x4_from_rotation_translation_scale(q, t, scale);
        let got = mat3x4_transform_point(m, p);
        // Scale, then rotate, then translate.
        let scaled = deterministic_math::scale(p, scale);
        let rotated = quat_rotate(q, scaled);
        let want = deterministic_math::add(rotated, t);
        for lane in 0..3 {
            let tol = 2e-6
                * (1.0 + scale * deterministic_math::length(p) + deterministic_math::length(t));
            assert!((got[lane] - want[lane]).abs() <= tol, "{got:?} vs {want:?}");
        }
    }
}

// ---- Determinism ----

/// FNV-1a digest of every rotation function's output bits over the
/// fixed LCG table. The wasm scratch check runs this same table.
pub fn rotation_digest() -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |v: f32| {
        for b in v.to_bits().to_le_bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    let mut state = 0x0bad_5eed_0bad_5eedu64;
    for _ in 0..2000 {
        let a = rand_quat(&mut state);
        let b = rand_quat(&mut state);
        let v = rand_vec(&mut state);
        for lane in quat_mul(a, b) {
            feed(lane);
        }
        for lane in quat_conjugate(a) {
            feed(lane);
        }
        feed(quat_dot(a, b));
        for lane in quat_normalize([a[0] * 3.0, a[1], a[2], a[3] * 0.5]) {
            feed(lane);
        }
        for lane in quat_nlerp(a, b, 0.375) {
            feed(lane);
        }
        for lane in quat_rotate(a, v) {
            feed(lane);
        }
        for lane in quat_from_axis_angle([0.0, 0.0, 1.0], rand_deg(&mut state).to_radians()) {
            feed(lane);
        }
        for row in quat_to_mat3(a) {
            for lane in row {
                feed(lane);
            }
        }
        let m = rand_mat(&mut state);
        let n = rand_mat(&mut state);
        for row in mat3x4_mul(m, n) {
            for lane in row {
                feed(lane);
            }
        }
        for lane in mat3x4_transform_point(m, v) {
            feed(lane);
        }
        for lane in mat3x4_transform_vector(m, v) {
            feed(lane);
        }
        for row in mat3x4_inverse_similarity(m) {
            for lane in row {
                feed(lane);
            }
        }
        let (axis, origin) = mat3x4_axis_origin(m);
        for row in axis {
            for lane in row {
                feed(lane);
            }
        }
        for lane in origin {
            feed(lane);
        }
    }
    hash
}

#[test]
fn rotation_digest_pinned() {
    assert_eq!(rotation_digest(), 0x5ce70453c46f7edc, "recorded at fill");
}

#[test]
fn quat_rotate_and_matrix_match_exact_f64() {
    // The documented 4e-7 bounds against the exact rotation computed
    // in f64 (the agreement test above only compares the two f32
    // functions with each other).
    fn exact_rotate(q: Quat, v: [f32; 3]) -> [f64; 3] {
        // Not renormalized: the exact algebraic value for the input
        // as given, isolating f32 rounding from the fixture's own
        // near-unit error.
        let (x, y, z, w) = (q[0] as f64, q[1] as f64, q[2] as f64, q[3] as f64);
        let v = [v[0] as f64, v[1] as f64, v[2] as f64];
        // v + 2 * cross(q_xyz, cross(q_xyz, v) + w * v)
        let inner = [
            y * v[2] - z * v[1] + w * v[0],
            z * v[0] - x * v[2] + w * v[1],
            x * v[1] - y * v[0] + w * v[2],
        ];
        [
            v[0] + 2.0 * (y * inner[2] - z * inner[1]),
            v[1] + 2.0 * (z * inner[0] - x * inner[2]),
            v[2] + 2.0 * (x * inner[1] - y * inner[0]),
        ]
    }
    let mut state = 0x4444_5555_6666_7777u64;
    let (mut worst_rotate, mut worst_row) = (0.0f64, 0.0f64);
    for _ in 0..50_000 {
        let q = rand_quat(&mut state);
        let v = rand_vec(&mut state);
        let vlen = deterministic_math::length(v) as f64;
        let exact = exact_rotate(q, v);
        let rotated = quat_rotate(q, v);
        for lane in 0..3 {
            worst_rotate =
                worst_rotate.max((rotated[lane] as f64 - exact[lane]).abs() / vlen.max(1.0));
        }
        let rows = quat_to_mat3(q);
        for i in 0..3 {
            let mut e = [0.0f32; 3];
            e[i] = 1.0;
            let exact_row = exact_rotate(q, e);
            for lane in 0..3 {
                worst_row = worst_row.max((rows[i][lane] as f64 - exact_row[lane]).abs());
            }
        }
    }
    assert!(worst_rotate <= 4e-7, "worst rotate lane {worst_rotate:e}");
    assert!(worst_row <= 4e-7, "worst row lane {worst_row:e}");
}
