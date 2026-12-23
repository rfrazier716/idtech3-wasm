//! The next size that is a power of two, called by `tr_extramath.c` (`NextPowerOfTwo`).

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_next_power_of_two(size: i32) -> i32 {
    render::next_power_of_two(size)
}
