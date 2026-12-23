//! Picture sizes the card likes: the next size that is a power of two.

/// The smallest power of two that is at least `size`; one for anything below.
/// (Past 2^30 the old loop wrapped round and never ended; here it stops at 2^30.)
pub fn next_power_of_two(size: i32) -> i32 {
    match u32::try_from(size) {
        Ok(size) if size > 1 => size.next_power_of_two().min(1 << 30) as i32,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_up() {
        assert_eq!(next_power_of_two(-5), 1);
        assert_eq!(next_power_of_two(0), 1);
        assert_eq!(next_power_of_two(1), 1);
        assert_eq!(next_power_of_two(2), 2);
        assert_eq!(next_power_of_two(3), 4);
        assert_eq!(next_power_of_two(256), 256);
        assert_eq!(next_power_of_two(257), 512);
        assert_eq!(next_power_of_two(1 << 30), 1 << 30);
        assert_eq!(next_power_of_two(i32::MAX), 1 << 30);
    }
}
