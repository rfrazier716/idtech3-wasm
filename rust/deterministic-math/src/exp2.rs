//! Deterministic `2^x` on the non-positive half line.

/// `2^x` for `x <= 0`, the shape exponential decay needs.
///
/// Accuracy: relative error at most `2e-7` against the true value for
/// `-126 <= x <= 0`, exact at every integer in that range (the integer
/// part goes into the exponent bits). Non-decreasing over the tests'
/// 0.001-step sweep of that range; monotonicity between sweep points
/// is not proven and not promised.
///
/// Edge cases: `+0.0`, `-0.0` and every positive `x` (including
/// `+inf`) give `1.0`: a positive argument is clamped, not evaluated.
/// Below `-126` (including `-inf`) the result is `+0.0`: flushed,
/// never a subnormal. NaN gives `f32::NAN`.
///
/// Method: split into integer `n` and fraction in `f64`, evaluate
/// `2^frac` as a fixed Taylor series of `exp(frac * ln 2)`, and scale
/// by `2^n` built from exponent bits, each step a single IEEE 754
/// operation in a fixed order.
pub fn exp2_nonpositive(x: f32) -> f32 {
    let _ = x;
    todo!("fill: move sync::math::exp2_nonpositive (rust/sync/src/math.rs) here verbatim")
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: move sync math.rs exp2_edge_cases verbatim"]
    fn exp2_edge_cases() {
        // 1 at ±0; 0.5 at -1; 2^-10 at -10; every integer n in
        // -126..=0 exactly 2^n by bits; 0 at -126.5, -1000 and -inf;
        // 1 at 3 and +inf; NaN at NaN.
        todo!()
    }
}
