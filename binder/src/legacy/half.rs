//! Half-size floats, called by `tr_extramath.c` (`FloatToHalf`, `HalfToFloat`).

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_float_to_half(value: f32) -> u16 {
    render::to_half(value)
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_half_to_float(half: u16) -> f32 {
    render::from_half(half)
}
