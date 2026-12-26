//! Picture files, decoded to four bytes per pixel: red, green, blue, alpha,
//! the top row first.
//!
//! [`Picture::open`] checks what can be known without decoding, above all the
//! size, so that the caller can provide the memory. [`Picture::decode`] fills
//! it.
mod bmp;
pub mod encode;
pub mod jpeg;
mod pcx;
mod png;
mod pvr;
mod tga;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Tga,
    Pcx,
    Bmp,
    Pvr,
}

/// Why there is no picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The file ends inside its header.
    NoHeader,
    /// The file ends before the picture does.
    Cut,
    /// No pixels, or too many.
    Size,
    /// A variant of the format that is not supported.
    Variant,
    /// A color table where none is supported.
    ColorMap,
    /// This many bits per pixel are not supported.
    Depth(u16),
    /// The header says that the file has this many bytes, and it has not.
    FileSize(u32),
    /// The pixels start behind the end of the file.
    Offset,
    Compressed,
    /// There is no color table where one is needed.
    NoPalette,
    /// Anything else that contradicts the format.
    Damaged,
    /// This way of storing a color is not supported.
    Coding(u8),
    /// This order of pixels is not supported.
    Arrangement(u8),
}

/// A file that looks like a picture.
pub struct Picture<'a> {
    pub width: u32,
    pub height: u32,
    /// The file wants its first row on top, but is read like any other.
    pub top_down: bool,
    pixels: Pixels<'a>,
}

enum Pixels<'a> {
    Png(png::Pixels<'a>),
    Tga(tga::Pixels<'a>),
    Pcx(pcx::Pixels<'a>),
    Bmp(bmp::Pixels<'a>),
    Pvr(pvr::Pixels<'a>),
}

impl<'a> Picture<'a> {
    pub fn open(format: Format, file: &'a [u8]) -> Result<Self, Refusal> {
        match format {
            Format::Png => png::open(file),
            Format::Tga => tga::open(file),
            Format::Pcx => pcx::open(file),
            Format::Bmp => bmp::open(file),
            Format::Pvr => pvr::open(file),
        }
    }

    fn new(width: u32, height: u32, pixels: Pixels<'a>) -> Self {
        Self {
            width,
            height,
            top_down: false,
            pixels,
        }
    }

    /// Bytes of the decoded picture.
    pub fn size(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }

    /// `rgba` has [`size`](Self::size) bytes. After a refusal its contents
    /// mean nothing. A PVR picture may leave some pixels as they were.
    pub fn decode(&self, rgba: &mut [u8]) -> Result<(), Refusal> {
        assert!(rgba.len() == self.size());
        let width = self.width as usize;
        match &self.pixels {
            Pixels::Png(pixels) => pixels.decode(width, rgba),
            Pixels::Tga(pixels) => pixels.decode(width, rgba),
            Pixels::Pcx(pixels) => pixels.decode(rgba),
            Pixels::Bmp(pixels) => pixels.decode(width, rgba),
            Pixels::Pvr(pixels) => pixels.decode(width, self.height as usize, rgba),
        }
    }
}

/// The largest picture, in pixels: its bytes have to fit an `i32`.
const MOST_PIXELS: u64 = 0x1fff_ffff;

fn area(width: u32, height: u32) -> Result<u64, Refusal> {
    let area = u64::from(width) * u64::from(height);
    if (1..=MOST_PIXELS).contains(&area) {
        Ok(area)
    } else {
        Err(Refusal::Size)
    }
}

/// Decodes rows of `N` bytes per pixel that start at the bottom.
fn upwards<const N: usize>(
    width: usize,
    data: &[u8],
    rgba: &mut [u8],
    color: impl Fn(&[u8; N]) -> [u8; 4],
) {
    let rows = rgba.rchunks_exact_mut(width * 4);
    for (row, line) in rows.zip(data.chunks_exact(width * N)) {
        for (pixel, stored) in row.as_chunks_mut().0.iter_mut().zip(line.as_chunks().0) {
            *pixel = color(stored);
        }
    }
}

fn from_gray(&[gray]: &[u8; 1]) -> [u8; 4] {
    [gray, gray, gray, 255]
}

fn from_bgr(&[blue, green, red]: &[u8; 3]) -> [u8; 4] {
    [red, green, blue, 255]
}

fn from_bgra(&[blue, green, red, alpha]: &[u8; 4]) -> [u8; 4] {
    [red, green, blue, alpha]
}
