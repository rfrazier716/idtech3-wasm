//! Bit order of the wire: the first bit is the lowest bit of the first byte.

/// Stores the low `count` bits of `value` at bit `at`. A byte is cleared when
/// its first bit is written, so `data` may hold anything beforehand.
pub(crate) fn store(data: &mut [u8], mut at: usize, mut value: u64, mut count: usize) {
    while count > 0 {
        let offset = at % 8;
        let here = count.min(8 - offset);
        let byte = &mut data[at / 8];
        if offset == 0 {
            *byte = 0;
        }
        *byte |= ((value & ((1 << here) - 1)) << offset) as u8;
        value >>= here;
        at += here;
        count -= here;
    }
}

/// Stores a code word that must end by bit `limit`, and returns the position
/// after it. What does not fit is cut off and the position is past the limit.
pub(crate) fn store_within(
    data: &mut [u8],
    at: usize,
    limit: usize,
    (code, len): (u64, usize),
) -> usize {
    let fits = len.min(limit.saturating_sub(at));
    store(data, at, code, fits);
    if fits < len { limit + 1 } else { at + len }
}

/// At least 25 bits starting at bit `at`; zeros after the end of `data`.
pub(crate) fn peek(data: &[u8], at: usize) -> u32 {
    let rest = data.get(at / 8..).unwrap_or(&[]);
    let word = match rest.first_chunk() {
        Some(bytes) => u32::from_le_bytes(*bytes),
        None => rest
            .iter()
            .rev()
            .fold(0, |word, &byte| word << 8 | u32::from(byte)),
    };
    word >> (at % 8)
}
