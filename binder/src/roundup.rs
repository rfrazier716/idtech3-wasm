//! The next size that is a power of two, called by `tr_extramath.c` (`NextPowerOfTwo`).

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_next_power_of_two(size: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_NEXT_POWER_OF_TWO);
    render::next_power_of_two(size)
}
