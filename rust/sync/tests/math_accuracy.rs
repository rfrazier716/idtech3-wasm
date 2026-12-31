//! `sync::math` against `std` (available to tests, not to the crate):
//! the error bounds its docs promise, over sweeps.

#[test]
#[ignore = "fill: math::sin_cos"]
fn sin_cos_within_bound_of_std() {
    // Sweep x over -2^16..=2^16 (dense near 0 and multiples of pi/2):
    // |sync::math::sin(x) - x.sin()| <= 2e-7, same for cos; sin_cos
    // equals (sin, cos) bit for bit.
    todo!()
}

#[test]
#[ignore = "fill: math::exp2_nonpositive"]
fn exp2_within_bound_of_std() {
    // Sweep x over -126.0..=0.0: relative error against x.exp2() at
    // most 2e-7; monotonic non-decreasing in x.
    todo!()
}

#[test]
#[ignore = "fill: math"]
fn math_is_bit_identical_across_repeated_calls() {
    // Each function called twice over the sweep gives identical bits
    // (no hidden state); lerp at 0.0 returns a exactly.
    todo!()
}
