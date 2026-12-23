//! MD4, folded to 32 bits. Servers and clients identify packs and maps by it.
//!
//! Two things differ from MD4: the only block of an empty message counts
//! twice (packs without contents are known by that checksum), and the length
//! counted in the last block is kept in 32 bits, as the original counter was.

const SHIFTS: [[u32; 4]; 3] = [[3, 7, 11, 19], [3, 5, 9, 13], [3, 9, 11, 15]];
const ADD: [u32; 3] = [0, 0x5a82_7999, 0x6ed9_eba1];
const START: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];

/// Order in which a round uses the 16 words of a block.
fn word_index(round: usize, step: usize) -> usize {
    match round {
        0 => step,
        1 => step % 4 * 4 + step / 4,
        // Bits of the step number reversed.
        _ => (step as u8).reverse_bits() as usize >> 4,
    }
}

fn mix(state: [u32; 4], block: &[u8; 64]) -> [u32; 4] {
    let words: [u32; 16] =
        core::array::from_fn(|i| u32::from_le_bytes(core::array::from_fn(|b| block[i * 4 + b])));
    let [mut a, mut b, mut c, mut d] = state;
    for round in 0..3 {
        for step in 0..16 {
            let f = match round {
                0 => b & c | !b & d,
                1 => b & c | b & d | c & d,
                _ => b ^ c ^ d,
            };
            let sum = a
                .wrapping_add(f)
                .wrapping_add(words[word_index(round, step)])
                .wrapping_add(ADD[round])
                .rotate_left(SHIFTS[round][step % 4]);
            (a, b, c, d) = (d, sum, b, c);
        }
    }
    let mixed = [a, b, c, d];
    core::array::from_fn(|i| state[i].wrapping_add(mixed[i]))
}

/// The checksum of a sequence of bytes (`Com_BlockChecksum`).
pub fn checksum_bytes(bytes: impl IntoIterator<Item = u8>) -> u32 {
    let mut state = START;
    let mut block = [0; 64];
    let mut length = 0u32;
    for byte in bytes {
        block[length as usize % 64] = byte;
        length = length.wrapping_add(1);
        if length.is_multiple_of(64) {
            state = mix(state, &block);
        }
    }
    // Padding: one set bit, zeros, and the length in bits.
    let used = length as usize % 64;
    block[used] = 0x80;
    block[used + 1..].fill(0);
    if used >= 56 {
        state = mix(state, &block);
        block.fill(0);
    }
    block[56..60].copy_from_slice(&length.wrapping_mul(8).to_le_bytes());
    state = mix(state, &block);
    if length == 0 {
        state = mix(state, &block);
    }
    state.into_iter().fold(0, |sum, word| sum ^ word)
}

/// The checksum of a sequence of little-endian words.
pub fn checksum(words: impl IntoIterator<Item = u32>) -> u32 {
    checksum_bytes(words.into_iter().flat_map(u32::to_le_bytes))
}

#[cfg(test)]
mod tests {
    use super::{checksum, checksum_bytes};

    /// MD4 digest given as hex, folded the way the engine does.
    fn folded(hex: &str) -> u32 {
        (0..4)
            .map(|i| {
                u32::from_le_bytes(core::array::from_fn(|b| {
                    u8::from_str_radix(&hex[(i * 4 + b) * 2..][..2], 16).unwrap()
                }))
            })
            .fold(0, |sum, word| sum ^ word)
    }

    #[test]
    fn byte_lengths() {
        // RFC 1320 test suite.
        assert_eq!(
            checksum_bytes(*b"a"),
            folded("bde52cb31de33e46245e05fbdbd6fb24")
        );
        assert_eq!(
            checksum_bytes(*b"abc"),
            folded("a448017aaf21d8525fc10ae87aa6729d")
        );
        assert_eq!(
            checksum_bytes(*b"message digest"),
            folded("d9130a8164549fe818874806e1c7014b")
        );
        assert_eq!(
            checksum_bytes(*b"abcdefghijklmnopqrstuvwxyz"),
            folded("d79e1c308aa5bbcdeea8ed63df412da9")
        );
        // 62 bytes: the length needs a second padding block.
        assert_eq!(
            checksum_bytes(*b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"),
            folded("043f8582f241db351ce627e153e7f0e4")
        );
        assert_eq!(checksum_bytes([]), checksum([]));
    }

    #[test]
    fn known_digests() {
        // From Com_BlockChecksum.
        assert_eq!(checksum([]) as i32, -1_737_972_033);
        // Little-endian words of MD4("1234567890" * 8) = e33b4ddc 9c38f219 9c3e7b16 4fcc0536
        let digits = "1234567890".repeat(8).into_bytes();
        let words = digits
            .chunks(4)
            .map(|w| u32::from_le_bytes(w.try_into().unwrap()));
        assert_eq!(
            checksum(words),
            0xdc4d_3be3 ^ 0x19f2_389c ^ 0x167b_3e9c ^ 0x3605_cc4f
        );
    }
}
