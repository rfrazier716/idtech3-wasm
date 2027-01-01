//! Identities the vector and lerp docs promise, over sweeps and edge
//! values, plus bits digests recorded from the pre-migration Tier A
//! crates (movement::math, antilag::{lerp, lerp_vec3},
//! sync::math::{ma, scale, lerp} at 779130b) pinning that the move
//! to this crate changed no bits. The sync duplicates gave the same
//! ma/scale and lerp_vec3 digests as movement and antilag before one
//! copy was kept, which proved them expression-identical.

use deterministic_math::*;

fn feed(h: &mut u64, x: f32) {
    for b in x.to_bits().to_le_bytes() {
        *h ^= b as u64;
        *h = h.wrapping_mul(0x100000001b3);
    }
}

fn feed3(h: &mut u64, v: Vec3) {
    for x in v {
        feed(h, x);
    }
}

/// The fixed input table the digests were recorded over: a fixed
/// integer LCG, components in [-10, 10).
fn table() -> Vec<(Vec3, Vec3, f32, f32)> {
    let mut state: u32 = 0x9e3779b9;
    let mut next = move || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        ((state >> 8) as f32 / 16777216.0) * 20.0 - 10.0
    };
    (0..4096)
        .map(|_| {
            let a = [next(), next(), next()];
            let b = [next(), next(), next()];
            let s = next() * 0.1;
            let frac = (next() + 10.0) / 20.0;
            (a, b, s, frac)
        })
        .collect()
}

#[test]
fn lerp_endpoints_and_expression() {
    for (a, b, _s, frac) in table() {
        assert_eq!(lerp(a[0], b[0], 0.0).to_bits(), a[0].to_bits());
        assert_eq!(
            lerp(a[0], b[0], frac).to_bits(),
            (a[0] + frac * (b[0] - a[0])).to_bits()
        );
        assert_eq!(lerp(a[0], a[0], frac), a[0]);
        let v = lerp_vec3(a, b, frac);
        for i in 0..3 {
            assert_eq!(v[i].to_bits(), lerp(a[i], b[i], frac).to_bits());
        }
    }
    // IEEE zero-sum sign, as the doc states.
    assert_eq!(lerp(-0.0, 1.0, 0.0).to_bits(), 0.0f32.to_bits());
    assert_eq!(lerp(-0.0, -1.0, 0.0).to_bits(), (-0.0f32).to_bits());
}

#[test]
fn ops_match_their_documented_expression() {
    for (a, b, s, _frac) in table() {
        assert_eq!(add(a, b), [a[0] + b[0], a[1] + b[1], a[2] + b[2]]);
        assert_eq!(sub(a, b), [a[0] - b[0], a[1] - b[1], a[2] - b[2]]);
        assert_eq!(scale(a, s), [a[0] * s, a[1] * s, a[2] * s]);
        // Multiply then add, never fused.
        let two_step = [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]];
        assert_eq!(ma(a, s, b), two_step);
        assert_eq!(
            dot(a, b).to_bits(),
            (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]).to_bits()
        );
        assert_eq!(
            cross(a, b),
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        );
        let axis = normalize(b).0;
        assert_eq!(reject(a, axis), ma(a, -dot(a, axis), axis));
    }
    // One input where a fused multiply-add would round differently
    // from the two-step form ma promises.
    let a = [1.0e8, 0.0, 0.0];
    let b = [1.0, 0.0, 0.0];
    assert_eq!(ma(a, 0.5, b)[0].to_bits(), (1.0e8f32 + 0.5).to_bits());
}

#[test]
fn cross_and_reject_identities() {
    assert_eq!(cross([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]);
    for (a, b, _s, _frac) in table() {
        assert_eq!(cross(a, a), [0.0; 3]);
        let c = cross(a, b);
        let scale = length(a) * length(b);
        assert!(dot(c, a).abs() <= 1e-5 * scale.max(1.0));
        let axis = normalize(b).0;
        let r = reject(a, axis);
        assert!(dot(r, axis).abs() <= 1e-5 * length(a).max(1.0));
        let self_reject = reject(axis, axis);
        assert!(length(self_reject) <= 1e-6);
    }
}

#[test]
fn length_and_normalize_edges() {
    for (a, _b, _s, _frac) in table() {
        assert_eq!(length(a).to_bits(), sqrt(dot(a, a)).to_bits());
        let (unit, len) = normalize(a);
        assert_eq!(len.to_bits(), length(a).to_bits());
        if len != 0.0 {
            assert!((length(unit) - 1.0).abs() <= 4.0 * f32::EPSILON);
        }
    }
    assert_eq!(normalize([0.0; 3]), ([0.0; 3], 0.0));
    let (unit, len) = normalize([-0.0; 3]);
    assert_eq!(len.to_bits(), 0);
    for lane in unit {
        assert_eq!(lane.to_bits(), 0);
    }
    // Subnormal vector whose squared length underflows counts as zero.
    let tiny = f32::from_bits(1);
    assert_eq!(normalize([tiny, 0.0, 0.0]), ([0.0; 3], 0.0));
    // Non-finite lanes propagate as documented.
    let (unit, len) = normalize([f32::INFINITY, 0.0, 0.0]);
    assert_eq!(len, f32::INFINITY);
    assert!(unit[0].is_nan());
    let (unit, len) = normalize([f32::NAN, 0.0, 0.0]);
    assert!(len.is_nan());
    assert!(unit.iter().all(|lane| lane.is_nan()));
    assert_eq!(length([f32::INFINITY, 0.0, 0.0]), f32::INFINITY);
    // The doc's ulp bound, measured over the sweep it names.
    let mut state: u32 = 0x9e3779b9;
    let mut next = move || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        ((state >> 8) as f32 / 16777216.0) * 20.0 - 10.0
    };
    let mut worst_ulp: i64 = 0;
    for _ in 0..200_000 {
        let a = [next(), next(), next()];
        let _ = next();
        let _ = next();
        let (unit, len) = normalize(a);
        if len == 0.0 {
            continue;
        }
        let ulp = (length(unit).to_bits() as i64 - 1.0f32.to_bits() as i64).abs();
        worst_ulp = worst_ulp.max(ulp);
    }
    assert!(worst_ulp <= 3, "worst normalize ulp {worst_ulp}");
}

#[test]
fn vector_and_lerp_bits_digest_matches_reviewed_tier_a() {
    let mut hall: u64 = 0xcbf29ce484222325;
    let mut hms: u64 = 0xcbf29ce484222325;
    let mut hlerp: u64 = 0xcbf29ce484222325;
    let mut hvec: u64 = 0xcbf29ce484222325;
    for (a, b, s, frac) in table() {
        feed3(&mut hall, add(a, b));
        feed3(&mut hall, sub(a, b));
        feed3(&mut hall, scale(a, s));
        feed3(&mut hall, ma(a, s, b));
        feed(&mut hall, dot(a, b));
        feed3(&mut hall, cross(a, b));
        feed(&mut hall, length(a));
        let (unit, len) = normalize(a);
        feed3(&mut hall, unit);
        feed(&mut hall, len);
        feed3(&mut hall, reject(a, normalize(b).0));
        feed3(&mut hms, ma(a, s, b));
        feed3(&mut hms, scale(a, s));
        feed(&mut hlerp, lerp(a[0], b[0], frac));
        let v = lerp_vec3(a, b, frac);
        feed3(&mut hlerp, v);
        feed3(&mut hvec, v);
    }
    // Recorded from movement::math at 779130b.
    assert_eq!(hall, 0x43b6ddcf565c67e7);
    // Recorded identically from movement::math and sync::math.
    assert_eq!(hms, 0x0b3eab20f3a78737);
    // Recorded from antilag::{lerp, lerp_vec3} at 779130b.
    assert_eq!(hlerp, 0xa240d0f373dbbf5a);
    // Recorded identically from antilag::lerp_vec3 and sync::math::lerp.
    assert_eq!(hvec, 0x8b173037da91a964);
}
