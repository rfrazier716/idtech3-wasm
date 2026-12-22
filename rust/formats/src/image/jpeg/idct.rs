//! Inverse DCT of one block into 8 or 16 samples a side, with libjpeg's
//! integer arithmetic ("islow", 13-bit constants), so that every sample is
//! the one libjpeg gives.
//!
//! A block becomes 16 samples along an axis where its component is sampled at
//! half the resolution of the picture: jpeg-9 upsamples chroma that way
//! instead of by interpolation. Both passes use one of two kernels, so there
//! are only four shapes. Arithmetic wraps as 32-bit C arithmetic does on the
//! reference build, which matters for damaged files only.
use super::Block;

const CONST_BITS: u32 = 13;
const PASS1_BITS: u32 = 2;

const fn fix(x: f64) -> i32 {
    (x * (1 << CONST_BITS) as f64 + 0.5) as i32
}

/// What a column pass adds before shifting, so that it rounds.
const PASS1_ROUND: i32 = 1 << (CONST_BITS - PASS1_BITS - 1);
/// What a row pass adds to the DC term: rounding, and the offset that makes
/// sample 0 the middle of the range limiting table.
const PASS2_BIAS: i32 = (512 << (PASS1_BITS + 3)) + (1 << (PASS1_BITS + 2));

/// Limits a row pass's result to a sample, as libjpeg's table does: the low
/// ten bits, offset by the middle of the range.
fn sample(value: i32) -> u8 {
    (((value >> (CONST_BITS + PASS1_BITS + 3)) & 1023) - 384).clamp(0, 255) as u8
}

/// 8-point kernel. `even` is the DC term already scaled and rounded; `x` are
/// the other seven inputs. Results are scaled by 2^13.
fn kernel8(even: i32, x: [i32; 8]) -> [i32; 8] {
    let (z2, z3) = (x[2], x[6]);
    let z1 = z2.wrapping_add(z3).wrapping_mul(fix(0.541196100));
    let tmp2 = z1.wrapping_add(z2.wrapping_mul(fix(0.765366865)));
    let tmp3 = z1.wrapping_sub(z3.wrapping_mul(fix(1.847759065)));
    let z4 = x[4].wrapping_shl(CONST_BITS);
    let (tmp0, tmp1) = (even.wrapping_add(z4), even.wrapping_sub(z4));
    let tmp10 = tmp0.wrapping_add(tmp2);
    let tmp13 = tmp0.wrapping_sub(tmp2);
    let tmp11 = tmp1.wrapping_add(tmp3);
    let tmp12 = tmp1.wrapping_sub(tmp3);

    let (mut t0, mut t1, mut t2, mut t3) = (x[7], x[5], x[3], x[1]);
    let mut z2 = t0.wrapping_add(t2);
    let mut z3 = t1.wrapping_add(t3);
    let mut z1 = z2.wrapping_add(z3).wrapping_mul(fix(1.175875602));
    z2 = z2.wrapping_mul(-fix(1.961570560)).wrapping_add(z1);
    z3 = z3.wrapping_mul(-fix(0.390180644)).wrapping_add(z1);
    z1 = t0.wrapping_add(t3).wrapping_mul(-fix(0.899976223));
    t0 = t0
        .wrapping_mul(fix(0.298631336))
        .wrapping_add(z1.wrapping_add(z2));
    t3 = t3
        .wrapping_mul(fix(1.501321110))
        .wrapping_add(z1.wrapping_add(z3));
    z1 = t1.wrapping_add(t2).wrapping_mul(-fix(2.562915447));
    t1 = t1
        .wrapping_mul(fix(2.053119869))
        .wrapping_add(z1.wrapping_add(z3));
    t2 = t2
        .wrapping_mul(fix(3.072711026))
        .wrapping_add(z1.wrapping_add(z2));

    [
        tmp10.wrapping_add(t3),
        tmp11.wrapping_add(t2),
        tmp12.wrapping_add(t1),
        tmp13.wrapping_add(t0),
        tmp13.wrapping_sub(t0),
        tmp12.wrapping_sub(t1),
        tmp11.wrapping_sub(t2),
        tmp10.wrapping_sub(t3),
    ]
}

/// 16-point kernel from 8 inputs; see [`kernel8`].
fn kernel16(even: i32, x: [i32; 8]) -> [i32; 16] {
    let m = |a: i32, c: f64| a.wrapping_mul(fix(c));
    let tmp1 = m(x[4], 1.306562965);
    let tmp2 = m(x[4], 0.541196100);
    let tmp10 = even.wrapping_add(tmp1);
    let tmp11 = even.wrapping_sub(tmp1);
    let tmp12 = even.wrapping_add(tmp2);
    let tmp13 = even.wrapping_sub(tmp2);

    let (z1, z2) = (x[2], x[6]);
    let z3 = z1.wrapping_sub(z2);
    let z4 = m(z3, 0.275899379);
    let z3 = m(z3, 1.387039845);
    let tmp0 = z3.wrapping_add(m(z2, 2.562915447));
    let tmp1 = z4.wrapping_add(m(z1, 0.899976223));
    let tmp2 = z3.wrapping_sub(m(z1, 0.601344887));
    let tmp3 = z4.wrapping_sub(m(z2, 0.509795579));

    let tmp20 = tmp10.wrapping_add(tmp0);
    let tmp27 = tmp10.wrapping_sub(tmp0);
    let tmp21 = tmp12.wrapping_add(tmp1);
    let tmp26 = tmp12.wrapping_sub(tmp1);
    let tmp22 = tmp13.wrapping_add(tmp2);
    let tmp25 = tmp13.wrapping_sub(tmp2);
    let tmp23 = tmp11.wrapping_add(tmp3);
    let tmp24 = tmp11.wrapping_sub(tmp3);

    let (z1, mut z2, z3, z4) = (x[1], x[3], x[5], x[7]);
    let sum13 = z1.wrapping_add(z3);
    let mut o1 = m(z1.wrapping_add(z2), 1.353318001);
    let mut o2 = m(sum13, 1.247225013);
    let mut o3 = m(z1.wrapping_add(z4), 1.093201867);
    let mut o10 = m(z1.wrapping_sub(z4), 0.897167586);
    let mut o11 = m(sum13, 0.666655658);
    let mut o12 = m(z1.wrapping_sub(z2), 0.410524528);
    let o0 = o1
        .wrapping_add(o2)
        .wrapping_add(o3)
        .wrapping_sub(m(z1, 2.286341144));
    let o13 = o10
        .wrapping_add(o11)
        .wrapping_add(o12)
        .wrapping_sub(m(z1, 1.835730603));
    let w = m(z2.wrapping_add(z3), 0.138617169);
    o1 = o1.wrapping_add(w.wrapping_add(m(z2, 0.071888074)));
    o2 = o2.wrapping_add(w.wrapping_sub(m(z3, 1.125726048)));
    let w = m(z3.wrapping_sub(z2), 1.407403738);
    o11 = o11.wrapping_add(w.wrapping_sub(m(z3, 0.766367282)));
    o12 = o12.wrapping_add(w.wrapping_add(m(z2, 1.971951411)));
    z2 = z2.wrapping_add(z4);
    let w = z2.wrapping_mul(-fix(0.666655658));
    o1 = o1.wrapping_add(w);
    o3 = o3.wrapping_add(w.wrapping_add(m(z4, 1.065388962)));
    let w = z2.wrapping_mul(-fix(1.247225013));
    o10 = o10.wrapping_add(w.wrapping_add(m(z4, 3.141271809)));
    o12 = o12.wrapping_add(w);
    let w = z3.wrapping_add(z4).wrapping_mul(-fix(1.353318001));
    o2 = o2.wrapping_add(w);
    o3 = o3.wrapping_add(w);
    let w = m(z4.wrapping_sub(z3), 0.410524528);
    o10 = o10.wrapping_add(w);
    o11 = o11.wrapping_add(w);

    [
        tmp20.wrapping_add(o0),
        tmp21.wrapping_add(o1),
        tmp22.wrapping_add(o2),
        tmp23.wrapping_add(o3),
        tmp24.wrapping_add(o10),
        tmp25.wrapping_add(o11),
        tmp26.wrapping_add(o12),
        tmp27.wrapping_add(o13),
        tmp27.wrapping_sub(o13),
        tmp26.wrapping_sub(o12),
        tmp25.wrapping_sub(o11),
        tmp24.wrapping_sub(o10),
        tmp23.wrapping_sub(o3),
        tmp22.wrapping_sub(o2),
        tmp21.wrapping_sub(o1),
        tmp20.wrapping_sub(o0),
    ]
}

/// Writes the samples of `block`, dequantized with `quant`, into `out`:
/// `height` rows of `width` samples (8 or 16 each), rows `stride` apart.
pub fn inverse(
    block: &Block,
    quant: &[i32; 64],
    width: usize,
    height: usize,
    out: &mut [u8],
    stride: usize,
) {
    let mut work = [0i32; 16 * 8];
    // Columns: `height` outputs from each of the 8 columns of coefficients.
    for column in 0..8 {
        let x: [i32; 8] = core::array::from_fn(|row| {
            i32::from(block[row * 8 + column]) * quant[row * 8 + column]
        });
        let scaled = |value: i32| value >> (CONST_BITS - PASS1_BITS);
        if height == 8 {
            // Libjpeg tests the coefficients, not their products; the two
            // ways differ only when a product overflows.
            if (1..8).all(|row| block[row * 8 + column] == 0) {
                for row in 0..8 {
                    work[row * 8 + column] = x[0].wrapping_shl(PASS1_BITS);
                }
                continue;
            }
            let even = x[0].wrapping_shl(CONST_BITS).wrapping_add(PASS1_ROUND);
            for (row, value) in kernel8(even, x).into_iter().enumerate() {
                work[row * 8 + column] = scaled(value);
            }
        } else {
            let even = x[0].wrapping_shl(CONST_BITS).wrapping_add(PASS1_ROUND);
            for (row, value) in kernel16(even, x).into_iter().enumerate() {
                work[row * 8 + column] = scaled(value);
            }
        }
    }
    // Rows: `width` samples from each row of the work array.
    for (row, line) in work.as_chunks::<8>().0.iter().take(height).enumerate() {
        let out = &mut out[row * stride..row * stride + width];
        let x: [i32; 8] = *line;
        let dc = x[0].wrapping_add(PASS2_BIAS);
        if width == 8 {
            if height == 8 && x[1..].iter().all(|&value| value == 0) {
                out.fill((((dc >> (PASS1_BITS + 3)) & 1023) - 384).clamp(0, 255) as u8);
                continue;
            }
            for (sample_out, value) in out.iter_mut().zip(kernel8(dc.wrapping_shl(CONST_BITS), x)) {
                *sample_out = sample(value);
            }
        } else {
            for (sample_out, value) in out.iter_mut().zip(kernel16(dc.wrapping_shl(CONST_BITS), x))
            {
                *sample_out = sample(value);
            }
        }
    }
}
