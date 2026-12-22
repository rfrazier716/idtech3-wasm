//! PCX with 256 colors.
use super::{Picture, Refusal};
use crate::fields::Fields;

const HEADER: usize = 128;

/// At the end of the file: a mark, then red, green and blue for each color.
const PALETTE: usize = 1 + 256 * 3;
const PALETTE_MARK: u8 = 12;

/// Each side has to be shorter than this.
const LIMIT: u16 = 1024;

pub(super) struct Pixels<'a> {
    file: &'a [u8],
}

pub(super) fn open(file: &[u8]) -> Result<Picture<'_>, Refusal> {
    let header = file.get(..HEADER).ok_or(Refusal::NoHeader)?;
    let mut last = Fields(&header[8..12]);
    // The picture is taken to start at 0. An empty one is not an error.
    let mut side = || last.short().wrapping_add(1);
    let (width, height) = (side(), side());
    let supported = header[..4] == [10, 5, 1, 8] && header[65] == 1;
    if !supported || width >= LIMIT || height >= LIMIT {
        return Err(Refusal::Variant);
    }
    Ok(Picture::new(
        width.into(),
        height.into(),
        super::Pixels::Pcx(Pixels { file }),
    ))
}

impl Pixels<'_> {
    /// Rows follow each other without a gap, whatever length the header gives
    /// them. Nothing stops pixels from running into the palette.
    pub(super) fn decode(&self, rgba: &mut [u8]) -> Result<(), Refusal> {
        let mut pixels = rgba.as_chunks_mut::<4>().0;
        let mut data = self.file[HEADER..].iter();
        while !pixels.is_empty() {
            let &first = data.next().ok_or(Refusal::Cut)?;
            let (count, index) = if first >= 0xc0 {
                (usize::from(first & 0x3f), *data.next().ok_or(Refusal::Cut)?)
            } else {
                (1, first)
            };
            let (run, rest) = pixels.split_at_mut(count.min(pixels.len()));
            run.fill([index; 4]);
            pixels = rest;
        }

        let palette = self
            .file
            .last_chunk::<PALETTE>()
            .ok_or(Refusal::NoPalette)?;
        let [PALETTE_MARK, colors @ ..] = palette else {
            return Err(Refusal::NoPalette);
        };
        let colors = colors.as_chunks().0;
        for pixel in rgba.as_chunks_mut().0 {
            let [red, green, blue] = colors[usize::from(pixel[0])];
            *pixel = [red, green, blue, 255];
        }
        Ok(())
    }
}
