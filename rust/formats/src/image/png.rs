//! PNG: all color types and depths, interlaced or not. Of 16 bits the upper
//! eight are used. Checksums are ignored.
use alloc::{vec, vec::Vec};

use miniz_oxide::inflate::TINFLStatus as Status;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags};

use super::{Picture, Refusal, area};

const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const CHECKSUM: u32 = 4;

/// In front of the deflated data, and behind it.
const ZLIB_HEADER: usize = 2;
const ZLIB_CHECK: usize = 4;

/// Deflated data grows by no more than this.
const DEFLATE_RATIO: u64 = 1032;

/// The start and step of the pixels of a pass, across and down.
type Pass = [usize; 4];
const WHOLE: &[Pass] = &[[0, 1, 0, 1]];
const INTERLACED: &[Pass] = &[
    [0, 8, 0, 8],
    [4, 8, 0, 8],
    [0, 4, 4, 8],
    [2, 4, 0, 4],
    [0, 2, 2, 4],
    [1, 2, 0, 2],
    [0, 1, 1, 2],
];

#[derive(Clone, Copy, PartialEq)]
enum Color {
    Gray,
    Rgb,
    Indexed,
    GrayAlpha,
    Rgba,
}

impl Color {
    /// With the bits of one sample.
    fn read(color: u8, depth: u8) -> Option<Self> {
        Some(match (color, depth) {
            (0, 1 | 2 | 4 | 8 | 16) => Self::Gray,
            (2, 8 | 16) => Self::Rgb,
            (3, 1 | 2 | 4 | 8) => Self::Indexed,
            (4, 8 | 16) => Self::GrayAlpha,
            (6, 8 | 16) => Self::Rgba,
            _ => return None,
        })
    }

    fn samples(self) -> usize {
        match self {
            Self::Gray | Self::Indexed => 1,
            Self::GrayAlpha => 2,
            Self::Rgb => 3,
            Self::Rgba => 4,
        }
    }
}

/// What is left of the file.
#[derive(Clone, Copy)]
struct Chunks<'a>(&'a [u8]);

impl<'a> Chunks<'a> {
    fn take(&mut self, bytes: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(bytes)?;
        self.0 = rest;
        Some(taken)
    }

    fn number(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(*self.take(4)?.first_chunk()?))
    }

    /// The length and the name of the next chunk.
    fn head(&mut self) -> Option<(u32, &'a [u8])> {
        Some((self.number()?, self.take(4)?))
    }

    /// The contents of the next chunk. An empty one counts as damaged.
    fn body(&mut self, length: u32) -> Option<&'a [u8]> {
        let body = self.take(length as usize)?;
        self.take(CHECKSUM as usize)?;
        (length > 0).then_some(body)
    }

    /// Goes on until after the head of a chunk of this name. Its length.
    ///
    /// An empty chunk is taken to have no checksum, so what follows one is
    /// not found. Files that the original did not read stay unread.
    fn find(&mut self, name: &[u8; 4]) -> Option<u32> {
        loop {
            let (length, found) = self.head()?;
            if found == name {
                return Some(length);
            }
            if length > 0 {
                self.take(length.wrapping_add(CHECKSUM) as usize)?;
            }
        }
    }

    /// The deflated data: the first chunks of this kind that have no other
    /// between them. Something has to follow.
    fn deflated(mut self) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        let mut length = self.find(b"IDAT")?;
        loop {
            if length > 0 {
                data.extend_from_slice(self.body(length)?);
            }
            let name;
            (length, name) = self.head()?;
            if name != b"IDAT" {
                break;
            }
        }
        data.truncate(data.len().checked_sub(ZLIB_CHECK)?);
        (data.len() >= ZLIB_HEADER).then_some(data)
    }
}

pub(super) struct Pixels<'a> {
    chunks: Chunks<'a>,
    height: usize,
    color: Color,
    depth: usize,
    passes: &'static [Pass],
    /// The color that is transparent, as it is stored.
    hole: Option<&'a [u8]>,
    palette: Palette<'a>,
}

/// Colors, and the alpha of the first of them.
#[derive(Clone, Copy, Default)]
struct Palette<'a>(&'a [u8], &'a [u8]);

impl Palette<'_> {
    fn color(&self, index: u8) -> [u8; 4] {
        let index = usize::from(index);
        let [red, green, blue] = self.0.as_chunks().0.get(index).copied().unwrap_or_default();
        [red, green, blue, self.1.get(index).copied().unwrap_or(255)]
    }
}

pub(super) fn open(file: &[u8]) -> Result<Picture<'_>, Refusal> {
    let chunks = Chunks(file.strip_prefix(SIGNATURE).ok_or(Refusal::Damaged)?);
    let mut rest = chunks;
    let Some((13, b"IHDR")) = rest.head() else {
        return Err(Refusal::Damaged);
    };
    let header = rest.body(13).ok_or(Refusal::Damaged)?;
    let mut size = Chunks(header);
    let (width, height) = (size.number().unwrap_or(0), size.number().unwrap_or(0));
    area(width, height)?;

    let pixels = Pixels::open(chunks, rest, height, &size.0[..5]).ok_or(Refusal::Damaged)?;
    let picture = Picture::new(width, height, super::Pixels::Png(pixels));
    Ok(picture)
}

impl<'a> Pixels<'a> {
    fn open(chunks: Chunks<'a>, mut rest: Chunks<'a>, height: u32, kind: &[u8]) -> Option<Self> {
        let &[depth, color, 0, 0, interlace @ (0 | 1)] = kind else {
            return None;
        };
        let color = Color::read(color, depth)?;
        let mut palette = Palette::default();
        if color == Color::Indexed {
            let length = rest.find(b"PLTE")?;
            palette.0 = rest.body(length)?;
            if length % 3 != 0 || length > 256 * 3 {
                return None;
            }
        }
        let mut hole = None;
        // Also behind the pixels.
        if let Some(length) = rest.find(b"tRNS") {
            let body = rest.body(length)?;
            match (color, length) {
                (Color::Gray, 2) | (Color::Rgb, 6) => hole = Some(body),
                (Color::Indexed, ..=256) => palette.1 = body,
                _ => return None,
            }
        }
        let passes = if interlace == 1 { INTERLACED } else { WHOLE };
        Some(Self {
            chunks,
            height: height as usize,
            color,
            depth: depth.into(),
            passes,
            hole,
            palette,
        })
    }

    /// The pixels in each direction of a pass, and the bytes of a row.
    fn layout(&self, width: usize, &[x, across, y, down]: &Pass) -> (usize, usize, u64) {
        let columns = width.saturating_sub(x).div_ceil(across);
        let rows = self.height.saturating_sub(y).div_ceil(down);
        let bits = columns as u64 * (self.depth * self.color.samples()) as u64;
        (columns, rows, bits.div_ceil(8))
    }

    pub(super) fn decode(&self, width: usize, rgba: &mut [u8]) -> Result<(), Refusal> {
        self.fill(width, rgba).ok_or(Refusal::Damaged)
    }

    fn fill(&self, width: usize, rgba: &mut [u8]) -> Option<()> {
        // Each row has a byte for its filter in front, unless it is empty.
        let size = self
            .passes
            .iter()
            .map(|pass| match self.layout(width, pass) {
                (0, ..) => 0,
                (_, rows, bytes) => (bytes + 1) * rows as u64,
            });
        let deflated = self.chunks.deflated()?;
        let mut data = inflate(&deflated[ZLIB_HEADER..], size.sum())?;

        let step = (self.depth * self.color.samples()).div_ceil(8);
        let mut rest = &mut data[..];
        for pass in self.passes {
            let (columns, rows, bytes) = self.layout(width, pass);
            if columns == 0 {
                continue;
            }
            let &[x, across, y, down] = pass;
            let mut above: &[u8] = &[];
            for row in 0..rows {
                let (line, later) = rest.split_at_mut(bytes as usize + 1);
                rest = later;
                let (filter, line) = line.split_first_mut()?;
                unfilter(*filter, step, line, above)?;
                above = line;
                let start = (y + row * down) * width;
                let pixels = &mut rgba.as_chunks_mut().0[start..start + width];
                self.convert(line, pixels[x..].iter_mut().step_by(across));
            }
        }
        Some(())
    }

    fn convert<'p>(&self, line: &[u8], pixels: impl Iterator<Item = &'p mut [u8; 4]>) {
        // The upper byte of a sample comes first.
        let wide = self.depth / 8;
        match self.color {
            Color::Gray | Color::Indexed if self.depth <= 8 => {
                let most = 0xff >> (8 - self.depth);
                let hole = self.hole.map(|hole| hole[1]);
                for (at, pixel) in pixels.enumerate() {
                    let bit = at * self.depth;
                    let value = line[bit / 8] >> (8 - self.depth - bit % 8) & most;
                    *pixel = if self.color == Color::Indexed {
                        self.palette.color(value)
                    } else {
                        let gray = value * (255 / most);
                        [gray, gray, gray, if hole == Some(value) { 0 } else { 255 }]
                    };
                }
            }
            Color::Gray | Color::Indexed | Color::GrayAlpha => {
                let samples = self.color.samples();
                for (pixel, stored) in pixels.zip(line.chunks_exact(wide * samples)) {
                    let gray = stored[0];
                    let alpha = if samples == 2 {
                        stored[wide]
                    } else {
                        self.alpha(stored)
                    };
                    *pixel = [gray, gray, gray, alpha];
                }
            }
            Color::Rgb | Color::Rgba => {
                let samples = self.color.samples();
                for (pixel, stored) in pixels.zip(line.chunks_exact(wide * samples)) {
                    let alpha = if samples == 4 {
                        stored[wide * 3]
                    } else {
                        self.alpha(stored)
                    };
                    *pixel = [stored[0], stored[wide], stored[wide * 2], alpha];
                }
            }
        }
    }

    /// Of a pixel that has none itself. The hole is always given with 16 bits
    /// per sample; with 8, the lower half counts.
    fn alpha(&self, stored: &[u8]) -> u8 {
        let Some(hole) = self.hole else { return 255 };
        let hit = if self.depth == 16 {
            stored == hole
        } else {
            stored.iter().eq(hole.iter().skip(1).step_by(2))
        };
        if hit { 0 } else { 255 }
    }
}

/// `None` unless exactly `size` bytes come out.
fn inflate(deflated: &[u8], size: u64) -> Option<Vec<u8>> {
    if size > deflated.len() as u64 * DEFLATE_RATIO {
        return None;
    }
    let mut data = vec![0; size as usize];
    let flags = inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
    let (status, _, written) =
        decompress(&mut DecompressorOxide::new(), deflated, &mut data, 0, flags);
    (status == Status::Done && written == data.len()).then_some(data)
}

/// Every byte was stored as the difference to a guess, made from the pixel to
/// the left, `step` bytes back, and the row above. Where there is none, 0.
fn unfilter(filter: u8, step: usize, line: &mut [u8], above: &[u8]) -> Option<()> {
    let up = |at: usize| above.get(at).copied().unwrap_or(0);
    for at in 0..line.len() {
        let left = if at < step { 0 } else { line[at - step] };
        let guess = match filter {
            0 => return Some(()),
            1 => left,
            2 => up(at),
            3 => left.midpoint(up(at)),
            4 => paeth(left, up(at), if at < step { 0 } else { up(at - step) }),
            _ => return None,
        };
        line[at] = line[at].wrapping_add(guess);
    }
    Some(())
}

/// The one nearest to `left + up - corner`.
fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let [a, b, c] = [left, up, corner].map(i16::from);
    let distances = [(b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs()];
    if distances[0] <= distances[1] && distances[0] <= distances[2] {
        left
    } else if distances[1] <= distances[2] {
        up
    } else {
        corner
    }
}
