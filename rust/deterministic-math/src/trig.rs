//! Deterministic sine and cosine.

/// Sine of `x` radians.
///
/// Accuracy: absolute error at most `2e-7` against the true sine for
/// `abs(x) <= 2^16`. Beyond `2^16` the result is still deterministic
/// (the reduction there is an exact `f64` remainder by the `f64` value
/// of `2 * pi`), but the error grows with `abs(x)` because that value
/// is not exactly `2 * pi`, and no bound is promised: callers with
/// large phases (trajectories after hours of server time) reduce in
/// integer arithmetic first, as `sync`'s sine trajectories reduce
/// elapsed milliseconds modulo the period.
///
/// Edge cases: `sin(+0.0)` is `+0.0` and `sin(-0.0)` is `-0.0` (sign
/// bit kept); NaN and both infinities give `f32::NAN`. Subnormal
/// inputs return a value within the bound (the polynomial's leading
/// term is `x` itself).
///
/// Method: reduction by `pi / 2` to the nearest quadrant and a fixed
/// Taylor polynomial on `abs(r) <= pi / 4`, all in `f64`, every step a
/// single IEEE 754 operation in a fixed order, then one cast to `f32`.
pub fn sin(x: f32) -> f32 {
    sin_cos(x).0
}

/// Cosine of `x` radians, with the bound and the large-phase caveat of
/// [`sin`]. `cos(±0.0)` is `1.0`; NaN and both infinities give
/// `f32::NAN`.
pub fn cos(x: f32) -> f32 {
    sin_cos(x).1
}

/// `(sin(x), cos(x))` from one argument reduction. Each half is bit
/// identical to [`sin`] and [`cos`] alone.
pub fn sin_cos(x: f32) -> (f32, f32) {
    let _ = x;
    todo!(
        "fill: move sync::math::sin_cos (rust/sync/src/math.rs) here verbatim: \
         same f64 reduction, quadrant rounding, polynomials and casts"
    )
}

#[cfg(test)]
mod tests {
    // Unit edge cases move here from sync's math.rs unit tests
    // (sin_cos_edge_cases) unchanged; the sweeps against std are
    // tests/trig_exp2_accuracy.rs.

    #[test]
    #[ignore = "fill: move sync math.rs sin_cos_edge_cases verbatim"]
    fn sin_cos_edge_cases() {
        // sin(±0) keeps the sign bit, cos(±0) == 1; NaN and ±inf give
        // NaN from sin and cos; sin(pi/2) ~ 1, cos(pi) ~ -1,
        // sin(pi) ~ 0, cos(2 pi) ~ 1, each within 2e-7.
        todo!()
    }
}
