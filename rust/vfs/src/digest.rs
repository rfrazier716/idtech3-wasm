//! MD4, folded to 32 bits. Servers and clients identify packs by it.
//!
//! One thing differs from MD4: the only block of an empty message counts
//! twice. Packs without contents are known by that checksum.

const SHIFTS: [[u32; 4]; 3] = [[3, 7, 11, 19], [3, 5, 9, 13], [3, 9, 11, 15]];
const ADD: [u32; 3] = [0, 0x5a82_7999, 0x6ed9_eba1];

/// Order in which a round uses the 16 words of a block.
fn word_index(round: usize, step: usize) -> usize {
    match round {
        0 => step,
        1 => step % 4 * 4 + step / 4,
        // Bits of the step number reversed.
        _ => (step as u8).reverse_bits() as usize >> 4,
    }
}

fn mix(state: [u32; 4], block: &[u32; 16]) -> [u32; 4] {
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
                .wrapping_add(block[word_index(round, step)])
                .wrapping_add(ADD[round])
                .rotate_left(SHIFTS[round][step % 4]);
            (a, b, c, d) = (d, sum, b, c);
        }
    }
    let mixed = [a, b, c, d];
    core::array::from_fn(|i| state[i].wrapping_add(mixed[i]))
}

/// The checksum of a sequence of little-endian words.
pub fn checksum(words: impl IntoIterator<Item = u32>) -> u32 {
    let mut state = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let mut block = [0; 16];
    let mut count = 0;
    for word in words {
        block[count % 16] = word;
        count += 1;
        if count % 16 == 0 {
            state = mix(state, &block);
        }
    }
    // Padding: one set bit, zeros, and the length in bits.
    let used = count % 16;
    block[used] = 0x80;
    block[used + 1..].fill(0);
    if used >= 14 {
        state = mix(state, &block);
        block.fill(0);
    }
    let bits = count as u64 * 32;
    block[14] = bits as u32;
    block[15] = (bits >> 32) as u32;
    state = mix(state, &block);
    if count == 0 {
        state = mix(state, &block);
    }
    state.into_iter().fold(0, |sum, word| sum ^ word)
}

#[cfg(test)]
mod tests {
    use super::checksum;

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
