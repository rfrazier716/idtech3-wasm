//! Targa: 24 and 32 bit colors, plain or run-length encoded, and plain gray.
use super::{Picture, Refusal, area, from_bgr, from_bgra, from_gray, upwards};
use crate::fields::Fields;

const HEADER: usize = 18;

const COLORS: u8 = 2;
const GRAYS: u8 = 3;
const COLOR_RUNS: u8 = 10;

/// Most pixels that one run stands for.
const RUN: u64 = 128;

pub(super) struct Pixels<'a> {
    data: &'a [u8],
    runs: bool,
    /// Bits per pixel: 8, 24 or 32. Runs have no 8.
    depth: u8,
}

pub(super) fn open(file: &[u8]) -> Result<Picture<'_>, Refusal> {
    let (header, rest) = file.split_at_checked(HEADER).ok_or(Refusal::NoHeader)?;
    let (kind, depth) = (header[2], header[16]);
    if !matches!(kind, COLORS | GRAYS | COLOR_RUNS) {
        return Err(Refusal::Variant);
    }
    if header[1] != 0 {
        return Err(Refusal::ColorMap);
    }
    if kind != GRAYS && !matches!(depth, 24 | 32) {
        return Err(Refusal::Depth(depth.into()));
    }
    let mut size = Fields(&header[12..16]);
    let (width, height) = (size.short().into(), size.short().into());
    let area = area(width, height)?;
    let data = rest.get(header[0].into()..).ok_or(Refusal::NoHeader)?;

    let runs = kind == COLOR_RUNS;
    let least = if runs {
        area.div_ceil(RUN) * u64::from(1 + depth / 8)
    } else {
        area * u64::from(depth) / 8
    };
    if least > data.len() as u64 {
        return Err(Refusal::Cut);
    }
    if !matches!(depth, 8 | 24 | 32) {
        return Err(Refusal::Depth(depth.into()));
    }
    let top_down = header[17] & 0x20 != 0;
    let pixels = super::Pixels::Tga(Pixels { data, runs, depth });
    Ok(Picture {
        top_down,
        ..Picture::new(width, height, pixels)
    })
}

impl Pixels<'_> {
    pub(super) fn decode(&self, width: usize, rgba: &mut [u8]) -> Result<(), Refusal> {
        match (self.runs, self.depth) {
            (true, 24) => return unpack(width, self.data, rgba, from_bgr),
            (true, _) => return unpack(width, self.data, rgba, from_bgra),
            (false, 8) => upwards(width, self.data, rgba, from_gray),
            (false, 24) => upwards(width, self.data, rgba, from_bgr),
            (false, _) => upwards(width, self.data, rgba, from_bgra),
        }
        Ok(())
    }
}

/// Runs go on from one row to the next. What the last one has too much is
/// dropped, but has to be in the file.
fn unpack<const N: usize>(
    width: usize,
    mut data: &[u8],
    rgba: &mut [u8],
    color: impl Fn(&[u8; N]) -> [u8; 4],
) -> Result<(), Refusal> {
    let mut rows = rgba.rchunks_exact_mut(width * 4);
    let mut row: &mut [[u8; 4]] = &mut [];
    let mut next_row = move || rows.next().map(|row| row.as_chunks_mut().0);
    loop {
        if row.is_empty() {
            let Some(next) = next_row() else {
                return Ok(());
            };
            row = next;
        }
        let (&head, rest) = data.split_first().ok_or(Refusal::Cut)?;
        let mut left = usize::from(head & 0x7f) + 1;
        let repeated = head & 0x80 != 0;
        let stored = if repeated { 1 } else { left };
        let (mut stored, rest) = rest.split_at_checked(stored * N).ok_or(Refusal::Cut)?;
        data = rest;
        loop {
            let count = left.min(row.len());
            let (now, later) = row.split_at_mut(count);
            if repeated {
                now.fill(color(stored.first_chunk().expect("one pixel")));
            } else {
                let (line, rest) = stored.split_at(count * N);
                for (pixel, stored) in now.iter_mut().zip(line.as_chunks().0) {
                    *pixel = color(stored);
                }
                stored = rest;
            }
            (row, left) = (later, left - count);
            if left == 0 {
                break;
            }
            let Some(next) = next_row() else {
                return Ok(());
            };
            row = next;
        }
    }
}
