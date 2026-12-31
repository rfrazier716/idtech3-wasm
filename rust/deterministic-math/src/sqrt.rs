//! Correctly rounded square root.

/// Correctly rounded square root: the IEEE 754 result, bit for bit
/// what `sqrtf` and the wasm `f32.sqrt` instruction give, so code that
/// also computes lengths elsewhere agrees exactly.
///
/// `+0.0` and `-0.0` map to themselves (sign bit kept), `+inf` to
/// `+inf`; negative inputs, `-inf` and NaN map to the canonical
/// `f32::NAN`. Subnormal inputs are normalized first and give the
/// correctly rounded (normal) result. Integer-only: no float operation
/// after the bits are read, so nothing depends on the target's FPU.
pub fn sqrt(x: f32) -> f32 {
    let _ = x;
    todo!(
        "fill: move movement::math::sqrt (rust/movement/src/math.rs) here verbatim, \
         with its private isqrt helper; no expression changes"
    )
}

#[cfg(test)]
mod tests {
    // Unit edge cases move here from movement's math.rs unit tests
    // (sqrt_edge_cases) unchanged; the full sweep against std is
    // tests/sqrt_exact.rs.

    #[test]
    #[ignore = "fill: move movement math.rs sqrt_edge_cases verbatim"]
    fn sqrt_edge_cases() {
        // Both zeroes keep their bits; -1, NaN, -inf give NaN; +inf
        // gives +inf; the smallest subnormal 2^-149 gives 0x1a35_04f3;
        // perfect squares 4, 9, 65536, 0.25 are exact; sqrt(2) within
        // 1e-7 of SQRT_2.
        todo!()
    }
}
