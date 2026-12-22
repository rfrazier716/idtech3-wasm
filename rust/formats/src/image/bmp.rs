//! Windows bitmaps, uncompressed, with 8, 16, 24 or 32 bits per pixel.
//!
//! Rows are read without the padding to four bytes that other programs write,
//! and always start at the bottom. Content was made for that.
use super::{Picture, Refusal, area, from_bgr, from_bgra, upwards};
use crate::fields::Fields;

const HEADER: usize = 54;
const PALETTE: usize = 256 * 4;

pub(super) struct Pixels<'a> {
    data: &'a [u8],
    depth: u16,
    /// Blue, green, red, unused. Empty unless `depth` is 8.
    palette: &'a [u8],
}

pub(super) fn open(file: &[u8]) -> Result<Picture<'_>, Refusal> {
    let (header, rest) = file.split_at_checked(HEADER).ok_or(Refusal::NoHeader)?;
    let mut fields = Fields(&header[2..]);
    let file_size = fields.int() as u32;
    fields.skip(4);
    let offset = fields.int() as u32;
    fields.skip(4);
    let (width, height) = (fields.int(), fields.int().unsigned_abs());
    fields.skip(2);
    let depth = fields.short();
    let compression = fields.int();

    let palette = match depth {
        8 => rest.get(..PALETTE).ok_or(Refusal::NoHeader)?,
        _ => &[],
    };
    let data = file.get(offset as usize..).ok_or(Refusal::Offset)?;
    // One right letter is enough.
    if header[0] != b'B' && header[1] != b'M' {
        return Err(Refusal::Variant);
    }
    if file_size as usize != file.len() {
        return Err(Refusal::FileSize(file_size));
    }
    if compression != 0 {
        return Err(Refusal::Compressed);
    }
    if !matches!(depth, 8 | 16 | 24 | 32) {
        return Err(Refusal::Depth(depth));
    }
    let width = u32::try_from(width).map_err(|_| Refusal::Size)?;
    if area(width, height)? * u64::from(depth / 8) > data.len() as u64 {
        return Err(Refusal::Cut);
    }
    Ok(Picture::new(
        width,
        height,
        super::Pixels::Bmp(Pixels {
            data,
            depth,
            palette,
        }),
    ))
}

impl Pixels<'_> {
    pub(super) fn decode(&self, width: usize, rgba: &mut [u8]) -> Result<(), Refusal> {
        match self.depth {
            8 => {
                let palette = self.palette.as_chunks().0;
                upwards(width, self.data, rgba, |&[index]| {
                    let [blue, green, red, _] = palette[usize::from(index)];
                    [red, green, blue, 255]
                });
            }
            16 => upwards(width, self.data, rgba, |&pixel| {
                let five_bits = |shift: u16| ((u16::from_le_bytes(pixel) >> shift) as u8 & 31) << 3;
                [five_bits(10), five_bits(5), five_bits(0), 255]
            }),
            24 => upwards(width, self.data, rgba, from_bgr),
            _ => upwards(width, self.data, rgba, from_bgra),
        }
        Ok(())
    }
}
