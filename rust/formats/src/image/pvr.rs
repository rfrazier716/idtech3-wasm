//! PowerVR textures as the Dreamcast stores them: 16-bit colors, in rows or
//! in Morton order ("twiddled"), or as 2x2 blocks from a book of 256
//! ("vector quantized"), optionally behind their smaller mipmap levels.
//!
//! What C does is the reference, including what it does not check:
//!
//! - Bytes outside the file read as zero. C reads whatever memory is there;
//!   this is the one deliberate difference.
//! - A skipped `GBIX` block may have a negative length.
//! - Twiddled pictures need sides that are powers of two from 8 to 1024, and
//!   mipmapped ones a width that is a power of two up to 1024. C marks either
//!   failure with -1 and uses it as an index or offset: if that points before
//!   the data there is no picture and no message (only if at least one pixel
//!   is visited); a twiddled mipmapped picture with a good width but a side
//!   that cannot be twiddled gets the one color two bytes before its level
//!   everywhere.
//! - Block pictures are twiddled with the size of the whole picture, not the
//!   size in blocks. An odd last row or column is never written, and neither
//!   is anything when a side is shorter than two: those pixels keep what the
//!   caller's memory held.
//! - 1555 colors shift five bits by four, so the top bit falls off; 4444
//!   alpha is always 15.
use super::{Picture, Refusal};

const HEADER: i64 = 16;
/// 256 blocks of four colors.
const BOOK: i64 = 256 * 4 * 2;

#[derive(Clone, Copy)]
enum Color {
    Argb1555,
    Rgb565,
    Argb4444,
}

impl Color {
    fn rgba(self, c: u16) -> [u8; 4] {
        let bits = |shift: u16, mask: u16| (c >> shift) & mask;
        let [r, g, b, a] = match self {
            Color::Argb1555 => [
                bits(10, 31) << 4,
                bits(5, 31) << 4,
                bits(0, 31) << 4,
                bits(15, 1) * 255,
            ],
            Color::Rgb565 => [bits(11, 31) << 3, bits(5, 63) << 2, bits(0, 31) << 3, 255],
            Color::Argb4444 => [
                bits(8, 15) << 4,
                bits(4, 15) << 4,
                bits(0, 15) << 4,
                bits(12, 15) | 15,
            ],
        };
        [r as u8, g as u8, b as u8, a as u8]
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Order {
    Rows,
    Twiddled,
    Blocks,
}

pub(super) struct Pixels<'a> {
    file: &'a [u8],
    /// Where the data after the header starts; may lie outside the file.
    data: i64,
    color: Color,
    order: Order,
    /// Bytes of smaller levels before the picture, if they can be skipped.
    skip: Option<i64>,
}

fn byte(file: &[u8], at: i64) -> u8 {
    usize::try_from(at)
        .ok()
        .and_then(|at| file.get(at))
        .copied()
        .unwrap_or(0)
}

fn word(file: &[u8], at: i64) -> u16 {
    u16::from_le_bytes([byte(file, at), byte(file, at + 1)])
}

fn long(file: &[u8], at: i64) -> u32 {
    u32::from_le_bytes([
        byte(file, at),
        byte(file, at + 1),
        byte(file, at + 2),
        byte(file, at + 3),
    ])
}

pub(super) fn open(file: &[u8]) -> Result<Picture<'_>, Refusal> {
    let start = if file.starts_with(b"GBIX") {
        8 + i64::from(long(file, 4) as i32)
    } else {
        0
    };
    if (0..4).any(|i| byte(file, start + i) != b"PVRT"[i as usize]) {
        return Err(Refusal::NoHeader);
    }
    let kind = long(file, start + 8);
    let color = match kind & 0xff {
        0 => Color::Argb1555,
        1 => Color::Rgb565,
        2 => Color::Argb4444,
        other => return Err(Refusal::Coding(other as u8)),
    };
    let arrangement = (kind >> 8) & 0xff;
    let (order, mipmaps) = match arrangement {
        1 => (Order::Twiddled, false),
        2 => (Order::Twiddled, true),
        3 => (Order::Blocks, false),
        4 => (Order::Blocks, true),
        9 => (Order::Rows, false),
        10 => (Order::Rows, true),
        _ => return Err(Refusal::Arrangement(arrangement as u8)),
    };
    let width = word(file, start + 12);
    let skip = if mipmaps {
        smaller_levels(width, order)
    } else {
        Some(0)
    };
    let pixels = Pixels {
        file,
        data: start + HEADER,
        color,
        order,
        skip,
    };
    Ok(Picture::new(
        width.into(),
        word(file, start + 14).into(),
        super::Pixels::Pvr(pixels),
    ))
}

/// Bytes of the levels from 1x1 up to half of `width`, which has to be a
/// power of two up to 1024. Color levels start after six bytes of padding;
/// block levels are a byte per block, and the 1x1 level shares the first.
fn smaller_levels(width: u16, order: Order) -> Option<i64> {
    if !width.is_power_of_two() || width > 1024 {
        return None;
    }
    let levels = width.trailing_zeros();
    // 1 + 4 + 16 + ... for `n` levels.
    let pixels = |n: u32| ((1i64 << (2 * n)) - 1) / 3;
    Some(match order {
        Order::Blocks if levels == 0 => 0,
        Order::Blocks => 1 + pixels(levels - 1),
        _ => 6 + 2 * pixels(levels),
    })
}

/// log2 of a twiddled side.
fn side(length: u32) -> Option<u32> {
    (length.is_power_of_two() && (8..=1024).contains(&length)).then(|| length.trailing_zeros())
}

/// Morton order on the square part, then the rest of the longer side.
fn twiddle(x: u32, y: u32, wide: u32, high: u32) -> u32 {
    let square = wide.min(high);
    let mut index = 0;
    for bit in 0..square {
        index |= ((y >> bit) & 1) << (2 * bit) | ((x >> bit) & 1) << (2 * bit + 1);
    }
    let rest = if wide > high { x } else { y };
    index | (rest >> square) << (2 * square)
}

impl Pixels<'_> {
    pub(super) fn decode(
        &self,
        width: usize,
        height: usize,
        rgba: &mut [u8],
    ) -> Result<(), Refusal> {
        let (columns, rows) = match self.order {
            Order::Blocks => (width / 2, height / 2),
            _ => (width, height),
        };
        if columns == 0 || rows == 0 {
            return Ok(());
        }
        // C marks a size it cannot skip or twiddle with -1 and goes on with
        // it as an offset or index.
        let skip = self.skip.unwrap_or(-1);
        let sides = side(width as u32).zip(side(height as u32));
        let place = |x: usize, y: usize| match (self.order, sides) {
            (Order::Rows, _) => (y * columns + x) as i64,
            (_, Some((wide, high))) => i64::from(twiddle(x as u32, y as u32, wide, high)),
            (_, None) => -1,
        };
        // Blocks check the index, the others where the color is.
        if self.order == Order::Blocks && sides.is_none() {
            return Err(Refusal::Size);
        }
        let mut put = |x: usize, y: usize, c: u16| {
            let at = (y * width + x) * 4;
            rgba[at..at + 4].copy_from_slice(&self.color.rgba(c));
        };
        for y in 0..rows {
            for x in 0..columns {
                if self.order == Order::Blocks {
                    let block = i64::from(byte(self.file, self.data + BOOK + skip + place(x, y)));
                    let color = |k: i64| word(self.file, self.data + (block * 4 + k) * 2);
                    put(2 * x, 2 * y, color(0));
                    put(2 * x, 2 * y + 1, color(1));
                    put(2 * x + 1, 2 * y, color(2));
                    put(2 * x + 1, 2 * y + 1, color(3));
                } else {
                    let at = skip + place(x, y) * 2;
                    if at < 0 {
                        return Err(Refusal::Size);
                    }
                    put(x, y, word(self.file, self.data + at));
                }
            }
        }
        Ok(())
    }
}
