//! Half-size floats, called by `tr_extramath.c` (`FloatToHalf`, `HalfToFloat`).

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_float_to_half(value: f32) -> u16 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FLOAT_TO_HALF);
    render::to_half(value)
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_half_to_float(half: u16) -> f32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_HALF_TO_FLOAT);
    render::from_half(half)
}
