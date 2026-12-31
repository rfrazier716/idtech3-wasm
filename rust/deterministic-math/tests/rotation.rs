//! Acceptance cases for the shared rotation math (angles, phase,
//! quaternions, axis rows, 3x4 transforms), added with anim (#208).
//! `std` is available to tests (not to the crate) as the reference.
//!
//! Scaffold: every case is a fill point. The fill writes each body,
//! removes its `#[ignore]`, and records the digest constant.

// ---- Angles ----

#[test]
#[ignore = "fill: angle_mod output is always k * 360/65536 for k in 0..65536 and idempotent"]
fn angle_mod_lands_on_the_short_circle() {}

#[test]
#[ignore = "fill: angle_mod bits equal the stock f64 expression over a dense sweep, negatives included"]
fn angle_mod_matches_the_stock_expression_bits() {}

#[test]
#[ignore = "fill: angle_mod NaN gives +0.0, infinities saturate as documented"]
fn angle_mod_non_finite_edges() {}

#[test]
#[ignore = "fill: angle_mod_180 range is (-180, 180] and agrees with angle_mod modulo 360"]
fn angle_mod_180_range() {}

#[test]
#[ignore = "fill: angle_subtract equals the stock f32 loops bit for bit for |a - b| <= 540"]
fn angle_subtract_matches_stock_loops_in_range() {}

#[test]
#[ignore = "fill: angle_subtract stays in [-180, 180] for huge finite differences; non-finite gives NaN"]
fn angle_subtract_large_and_non_finite() {}

#[test]
#[ignore = "fill: short_to_angle(angle_to_short(x)) lands within 360/65536 of angle_mod(x); NaN short is 0"]
fn shorts_round_trip() {}

#[test]
#[ignore = "fill: angles_to_axis rows orthonormal within bound; yaw 90 forward is +y, axis[1] is left; matches f64 reference within 4e-7"]
fn angles_to_axis_stock_convention_and_bound() {}

// ---- Phase ----

#[test]
#[ignore = "fill: periodic_phase(e + k * period) is bit-identical to periodic_phase(e) for k up to 2^31 and negative e"]
fn periodic_phase_reduces_in_integer_time() {}

#[test]
#[ignore = "fill: periodic_phase range [0, TAU as f32], period 0 gives 0.0, quarter period within 1 ulp of pi/2"]
fn periodic_phase_range_and_edges() {}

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
