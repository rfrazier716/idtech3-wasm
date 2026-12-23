//! MD5 of a byte sequence, as upper-case hex. The client identifies itself to
//! servers by it (`cl_guid`: the MD5 of its key file, after the server's address).

const SHIFTS: [[u32; 4]; 4] = [
    [7, 12, 17, 22],
    [5, 9, 14, 20],
    [4, 11, 16, 23],
    [6, 10, 15, 21],
];
const START: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];

/// `floor(2^32 * abs(sin(i + 1)))`.
const SINES: [u32; 64] = [
    0xd76a_a478,
    0xe8c7_b756,
    0x2420_70db,
    0xc1bd_ceee,
    0xf57c_0faf,
    0x4787_c62a,
    0xa830_4613,
    0xfd46_9501,
    0x6980_98d8,
    0x8b44_f7af,
    0xffff_5bb1,
    0x895c_d7be,
    0x6b90_1122,
    0xfd98_7193,
    0xa679_438e,
    0x49b4_0821,
    0xf61e_2562,
    0xc040_b340,
    0x265e_5a51,
    0xe9b6_c7aa,
    0xd62f_105d,
    0x0244_1453,
    0xd8a1_e681,
    0xe7d3_fbc8,
    0x21e1_cde6,
    0xc337_07d6,
    0xf4d5_0d87,
    0x455a_14ed,
    0xa9e3_e905,
    0xfcef_a3f8,
    0x676f_02d9,
    0x8d2a_4c8a,
    0xfffa_3942,
    0x8771_f681,
    0x6d9d_6122,
    0xfde5_380c,
    0xa4be_ea44,
    0x4bde_cfa9,
    0xf6bb_4b60,
    0xbebf_bc70,
    0x289b_7ec6,
    0xeaa1_27fa,
    0xd4ef_3085,
    0x0488_1d05,
    0xd9d4_d039,
    0xe6db_99e5,
    0x1fa2_7cf8,
    0xc4ac_5665,
    0xf429_2244,
    0x432a_ff97,
    0xab94_23a7,
    0xfc93_a039,
    0x655b_59c3,
    0x8f0c_cc92,
    0xffef_f47d,
    0x8584_5dd1,
    0x6fa8_7e4f,
    0xfe2c_e6e0,
    0xa301_4314,
    0x4e08_11a1,
    0xf753_7e82,
    0xbd3a_f235,
    0x2ad7_d2bb,
    0xeb86_d391,
];

fn mix(state: [u32; 4], block: &[u8; 64]) -> [u32; 4] {
    let words: [u32; 16] =
        core::array::from_fn(|i| u32::from_le_bytes(core::array::from_fn(|b| block[i * 4 + b])));
    let [mut a, mut b, mut c, mut d] = state;
    for step in 0..64 {
        let round = step / 16;
        let (f, word) = match round {
            0 => (d ^ (b & (c ^ d)), step),
            1 => (c ^ (d & (b ^ c)), (5 * step + 1) % 16),
            2 => (b ^ c ^ d, (3 * step + 5) % 16),
            _ => (c ^ (b | !d), (7 * step) % 16),
        };
        let sum = a
            .wrapping_add(f)
            .wrapping_add(SINES[step])
            .wrapping_add(words[word])
            .rotate_left(SHIFTS[round][step % 4]);
        (a, b, c, d) = (d, b.wrapping_add(sum), b, c);
    }
    let mixed = [a, b, c, d];
    core::array::from_fn(|i| state[i].wrapping_add(mixed[i]))
}

/// The MD5 of the bytes as 32 upper-case hex digits.
pub fn md5_hex(bytes: impl IntoIterator<Item = u8>) -> [u8; 32] {
    let mut state = START;
    let mut block = [0; 64];
    let mut length = 0u64;
    for byte in bytes {
        block[length as usize % 64] = byte;
        length += 1;
        if length.is_multiple_of(64) {
            state = mix(state, &block);
        }
    }
    let used = length as usize % 64;
    block[used] = 0x80;
    block[used + 1..].fill(0);
    if used >= 56 {
        state = mix(state, &block);
        block.fill(0);
    }
    block[56..].copy_from_slice(&length.wrapping_mul(8).to_le_bytes());
    state = mix(state, &block);

    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let digest = state.map(u32::to_le_bytes);
    let mut hex = [0; 32];
    for (i, byte) in digest.iter().flatten().enumerate() {
        hex[i * 2] = DIGITS[usize::from(byte >> 4)];
        hex[i * 2 + 1] = DIGITS[usize::from(byte & 15)];
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::md5_hex;

    fn hex(text: &[u8]) -> [u8; 32] {
        md5_hex(text.iter().copied())
    }

    #[test]
    fn rfc_1321_suite() {
        assert_eq!(hex(b""), *b"D41D8CD98F00B204E9800998ECF8427E");
        assert_eq!(hex(b"a"), *b"0CC175B9C0F1B6A831C399E269772661");
        assert_eq!(hex(b"abc"), *b"900150983CD24FB0D6963F7D28E17F72");
        assert_eq!(hex(b"message digest"), *b"F96B697D7CB7938D525A2F31AAF161D0");
        assert_eq!(
            hex(
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"
            ),
            *b"57EDF4A22BE3C955AC49DA2E2107B67A"
        );
    }
}
