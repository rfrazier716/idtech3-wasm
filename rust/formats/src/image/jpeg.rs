//! JPEG pictures, decoded as libjpeg 9f decodes them for the C build: the same
//! pixels, the same picture from a damaged file, and the same first warning
//! and error, worded the same way.
//!
//! Decoding happens in two steps because that is where a caller can see
//! it fail. [`start`] reads the headers, and for files with more than one
//! scan (progressive ones) all the data; after it the size is known.
//! [`Jpeg::finish`] makes the pixels and then reads to the end of the file,
//! where an error still leaves a whole picture.
//!
//! Not carried over: libjpeg's suspendable source, its row-by-row buffer
//! controllers, colour quantization and the other output options the engine
//! never asks for. One difference: blocks of other sizes than 8 by 8 (jpeg-9's
//! "SmartScale", [`Message::BlockSize`]) are refused.
use alloc::vec::Vec;

mod arithmetic;
mod huffman;
mod idct;
mod input;
mod message;
mod output;

use arithmetic::Arithmetic;
use huffman::Huffman;
use input::{Cursor, EOI, Input, Log, SOI};
pub use message::Message;

/// Coefficients of one block in natural (row by row) order.
type Block = [i16; 64];

/// Position in a block of the `k`th coefficient in zigzag order. Corrupt data
/// can run 15 past the end, onto the last coefficient.
const NATURAL: [usize; 80] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63,
    63, 63, 63, 63, 63, 63,
];

/// Zigzag orders of the smaller blocks, used only when a quantization table
/// is that short.
const NATURAL_SMALL: [(usize, &[usize]); 6] = [
    (4, &[0, 1, 8, 9]),
    (9, &[0, 1, 8, 16, 9, 2, 10, 17, 18]),
    (
        16,
        &[0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 25, 18, 11, 19, 26, 27],
    ),
    (
        25,
        &[
            0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 12, 19, 26, 33, 34, 27, 20, 28,
            35, 36,
        ],
    ),
    (
        36,
        &[
            0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 41, 34, 27,
            20, 13, 21, 28, 35, 42, 43, 36, 29, 37, 44, 45,
        ],
    ),
    (
        49,
        &[
            0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34,
            27, 20, 13, 6, 14, 21, 28, 35, 42, 49, 50, 43, 36, 29, 22, 30, 37, 44, 51, 52, 45, 38,
            46, 53, 54,
        ],
    ),
];

const MAX_SIDE: u32 = 65500;

/// A Huffman table as the file defines it.
#[derive(Clone)]
struct HuffmanSpec {
    /// Number of codes of each length, 1 to 16; entry 0 is unused.
    counts: [u8; 17],
    values: [u8; 256],
}

impl HuffmanSpec {
    /// The tables of the standard (K.3), which motion JPEG leaves out.
    fn standard(dc: bool, number: u8) -> Option<Self> {
        const DC_COUNTS: [[u8; 17]; 2] = [
            [0, 0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0],
            [0, 0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0],
        ];
        const AC_COUNTS: [[u8; 17]; 2] = [
            [0, 0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d],
            [0, 0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77],
        ];
        const AC_LUMINANCE: [u8; 162] = [
            0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51,
            0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1,
            0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18,
            0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39,
            0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57,
            0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75,
            0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92,
            0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
            0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
            0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8,
            0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2,
            0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
        ];
        const AC_CHROMINANCE: [u8; 162] = [
            0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07,
            0x61, 0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09,
            0x23, 0x33, 0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25,
            0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38,
            0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56,
            0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74,
            0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
            0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
            0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba,
            0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6,
            0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2,
            0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
        ];
        let number = usize::from(number);
        let (counts, values): (&[u8; 17], &[u8]) = match (dc, number) {
            (true, 0 | 1) => (&DC_COUNTS[number], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
            (false, 0) => (&AC_COUNTS[0], &AC_LUMINANCE),
            (false, 1) => (&AC_COUNTS[1], &AC_CHROMINANCE),
            _ => return None,
        };
        let mut spec = Self {
            counts: *counts,
            values: [0; 256],
        };
        spec.values[..values.len()].copy_from_slice(values);
        Some(spec)
    }
}

/// Tables defined by markers; they stay until redefined.
struct Tables {
    quant: [Option<[u16; 64]>; 4],
    dc: [Option<HuffmanSpec>; 4],
    ac: [Option<HuffmanSpec>; 4],
    /// Arithmetic coding conditioning, per table.
    dc_lower: [u8; 16],
    dc_upper: [u8; 16],
    ac_band: [u8; 16],
}

struct Component {
    id: i32,
    h: usize,
    v: usize,
    quant_slot: u8,
    dc_table: u8,
    ac_table: u8,
    /// Size in blocks.
    wide: usize,
    high: usize,
    /// Samples a block becomes, across and down: 8, or 16 where the
    /// component has half the resolution of the picture.
    dct_h: usize,
    dct_v: usize,
    /// The quantization table as it was when the component's first scan began.
    quant: Option<[u16; 64]>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Sequential,
    DcFirst,
    AcFirst,
    DcRefine,
    AcRefine,
}

#[derive(Clone, Copy)]
struct Scan {
    count: usize,
    /// Indexes into the frame's components.
    components: [usize; 4],
    ss: u8,
    se: u8,
    ah: u8,
    al: u8,
    kind: Kind,
}

/// What a coder needs to start a scan.
struct Setup<'a> {
    scan: &'a Scan,
    components: &'a [Component],
    tables: &'a mut Tables,
    restart_interval: u32,
}

// Boxing Arithmetic would allocate per scan; the enum lives on the stack.
#[allow(clippy::large_enum_variant)]
enum Coder {
    Huffman(Huffman),
    Arithmetic(Arithmetic),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Space {
    Gray,
    YCbCr,
    BgYcc,
    Rgb,
    BgRgb,
    Cmyk,
    Ycck,
    Unknown,
}

/// The coefficients of a component: all of them for files with more than
/// one scan, one row of MCUs otherwise.
struct Plane {
    blocks: Vec<Block>,
    /// Blocks per row, rounded up to whole MCUs.
    stride: usize,
    /// The block row that comes first.
    first: usize,
}

impl Plane {
    fn new(stride: usize, rows: usize) -> Result<Self, Message> {
        let mut blocks = Vec::new();
        let count = stride.checked_mul(rows).ok_or(Message::OutOfMemory)?;
        blocks
            .try_reserve_exact(count)
            .map_err(|_| Message::OutOfMemory)?;
        blocks.resize(count, [0; 64]);
        Ok(Self {
            blocks,
            stride,
            first: 0,
        })
    }

    fn block(&mut self, x: usize, y: usize) -> &mut Block {
        &mut self.blocks[(y - self.first) * self.stride + x]
    }
}

/// A picture whose size is known.
pub struct Jpeg {
    cursor: Cursor,
    log: Log,
    tables: Tables,
    restart_interval: u32,
    saw_sof: bool,
    baseline: bool,
    progressive: bool,
    arithmetic: bool,
    precision: u8,
    width: u32,
    height: u32,
    components: Vec<Component>,
    jfif: bool,
    adobe: Option<u8>,
    subtract_green: bool,
    space: Space,
    scan: Scan,
    /// 1 before the first scan, 2 after a scan header that names no
    /// components, 0 once data has begun.
    in_headers: u8,
    end: bool,
    max_h: usize,
    max_v: usize,
    /// Rows of MCUs in the picture.
    rows: usize,
    multi_scan: bool,
    coder: Coder,
    /// For each component and coefficient, the bit the last scan ended at,
    /// -1 before any. Progressive files only.
    coef_bits: Vec<[i32; 64]>,
    planes: Vec<Plane>,
}

/// After [`start`]: the first warning, if there was one, and the picture.
pub struct Started {
    pub warning: Option<Message>,
    pub picture: Result<Jpeg, Message>,
}

/// After [`Jpeg::finish`]: the pixels are there in either case.
pub struct Finished {
    pub warning: Option<Message>,
    pub error: Option<Message>,
}

enum Event {
    Scan,
    End,
}

pub fn start(file: &[u8]) -> Started {
    let mut jpeg = Jpeg::new();
    let result = jpeg.begin(file);
    let warning = jpeg.log.first.take();
    Started {
        warning,
        picture: result.map(|()| jpeg),
    }
}

impl Jpeg {
    fn new() -> Self {
        Self {
            cursor: Cursor::default(),
            log: Log::default(),
            tables: Tables {
                quant: [None; 4],
                dc: Default::default(),
                ac: Default::default(),
                dc_lower: [0; 16],
                dc_upper: [1; 16],
                ac_band: [5; 16],
            },
            restart_interval: 0,
            saw_sof: false,
            baseline: false,
            progressive: false,
            arithmetic: false,
            precision: 0,
            width: 0,
            height: 0,
            components: Vec::new(),
            jfif: false,
            adobe: None,
            subtract_green: false,
            space: Space::Unknown,
            scan: Scan {
                count: 0,
                components: [0; 4],
                ss: 0,
                se: 0,
                ah: 0,
                al: 0,
                kind: Kind::Sequential,
            },
            in_headers: 1,
            end: false,
            max_h: 1,
            max_v: 1,
            rows: 0,
            multi_scan: false,
            coder: Coder::Huffman(Huffman::new()),
            coef_bits: Vec::new(),
            planes: Vec::new(),
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    fn input<'a>(&'a mut self, file: &'a [u8]) -> Input<'a, 'a> {
        Input {
            file,
            cursor: &mut self.cursor,
            log: &mut self.log,
        }
    }

    fn begin(&mut self, file: &[u8]) -> Result<(), Message> {
        if let Event::End = self.next_scan(file)? {
            return Err(Message::NoImage);
        }
        self.choose_space();
        self.prepare()?;
        if self.multi_scan {
            loop {
                for row in 0..self.rows {
                    self.decode_row(file, row, false);
                }
                self.finish_scan(file);
                if let Event::End = self.next_scan(file)? {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Writes the picture as RGBA, top row first, into `rgba`, which has
    /// four bytes for each pixel.
    pub fn finish(mut self, file: &[u8], rgba: &mut [u8]) -> Finished {
        let error = self.output(file, rgba).err();
        Finished {
            warning: self.log.first.take(),
            error,
        }
    }

    fn output(&mut self, file: &[u8], rgba: &mut [u8]) -> Result<(), Message> {
        let smoothing = self.smoothing();
        let mut bands = output::Bands::new(&self.components, self.max_h, self.max_v)?;
        for row in 0..self.rows {
            if !self.multi_scan {
                self.decode_row(file, row, true);
            }
            bands.fill(
                &self.components,
                &self.planes,
                row,
                self.rows,
                smoothing.as_deref(),
            );
            let first = row * self.max_v * 8;
            let last = (first + self.max_v * 8).min(self.height as usize);
            let stride = self.width as usize * 4;
            let rows = &mut rgba[first * stride..last * stride];
            bands.convert(self.space, self.subtract_green, rows, stride);
        }
        if !self.multi_scan {
            self.finish_scan(file);
            while let Event::Scan = self.next_scan(file)? {}
        }
        Ok(())
    }

    /// Markers up to the next scan, or to the end of the image.
    fn next_scan(&mut self, file: &[u8]) -> Result<Event, Message> {
        if self.end {
            return Ok(Event::End);
        }
        loop {
            match self.read_markers(file)? {
                Event::Scan if self.in_headers != 0 => {
                    if self.in_headers == 1 {
                        self.frame_setup()?;
                    }
                    if self.scan.count == 0 {
                        self.in_headers = 2;
                        continue;
                    }
                    self.in_headers = 0;
                    return Ok(Event::Scan);
                }
                Event::Scan => {
                    if !self.multi_scan {
                        return Err(Message::EoiExpected);
                    }
                    if self.scan.count == 0 {
                        continue;
                    }
                    self.start_scan()?;
                    return Ok(Event::Scan);
                }
                Event::End => {
                    self.end = true;
                    if self.in_headers != 0 && self.saw_sof {
                        return Err(Message::SofNoSos);
                    }
                    return Ok(Event::End);
                }
            }
        }
    }

    fn read_markers(&mut self, file: &[u8]) -> Result<Event, Message> {
        loop {
            if self.cursor.unread_marker == 0 {
                let mut input = self.input(file);
                if input.cursor.saw_soi {
                    input.next_marker();
                } else {
                    input.first_marker()?;
                }
            }
            let marker = self.cursor.unread_marker;
            match marker {
                SOI => self.start_of_image()?,
                0xC0 => self.frame(file, true, false, false)?,
                0xC1 => self.frame(file, false, false, false)?,
                0xC2 => self.frame(file, false, true, false)?,
                0xC9 => self.frame(file, false, false, true)?,
                0xCA => self.frame(file, false, true, true)?,
                0xC3 | 0xC5..=0xC8 | 0xCB | 0xCD..=0xCF => {
                    return Err(Message::SofUnsupported(marker));
                }
                0xDA => {
                    self.scan_header(file)?;
                    self.cursor.unread_marker = 0;
                    return Ok(Event::Scan);
                }
                EOI => {
                    self.cursor.unread_marker = 0;
                    return Ok(Event::End);
                }
                0xCC => self.arithmetic_conditioning(file)?,
                0xC4 => self.huffman_tables(file)?,
                0xDB => self.quant_tables(file)?,
                0xDD => {
                    let mut input = self.input(file);
                    if input.word() != 4 {
                        return Err(Message::BadLength);
                    }
                    self.restart_interval = input.word().into();
                }
                0xF8 => self.color_transform(file)?,
                0xE0 | 0xEE => self.app_marker(file, marker),
                0xE1..=0xEF | 0xFE | 0xDC => {
                    let mut input = self.input(file);
                    let length = i32::from(input.word()) - 2;
                    input.skip(length);
                }
                0xD0..=0xD7 | 0x01 => {}
                _ => return Err(Message::UnknownMarker(marker)),
            }
            self.cursor.unread_marker = 0;
        }
    }

    fn start_of_image(&mut self) -> Result<(), Message> {
        if self.cursor.saw_soi {
            return Err(Message::SoiDuplicate);
        }
        self.tables.dc_lower = [0; 16];
        self.tables.dc_upper = [1; 16];
        self.tables.ac_band = [5; 16];
        self.restart_interval = 0;
        self.subtract_green = false;
        self.jfif = false;
        self.adobe = None;
        self.cursor.saw_soi = true;
        Ok(())
    }

    fn frame(
        &mut self,
        file: &[u8],
        baseline: bool,
        progressive: bool,
        arithmetic: bool,
    ) -> Result<(), Message> {
        self.baseline = baseline;
        self.progressive = progressive;
        self.arithmetic = arithmetic;
        let mut input = self.input(file);
        let length = i32::from(input.word()) - 8;
        let precision = input.byte();
        let height = u32::from(input.word());
        let width = u32::from(input.word());
        let count = input.byte();
        (self.precision, self.height, self.width) = (precision, height, width);
        if self.saw_sof {
            return Err(Message::SofDuplicate);
        }
        if height == 0 || width == 0 || count == 0 {
            return Err(Message::EmptyImage);
        }
        if length != i32::from(count) * 3 {
            return Err(Message::BadLength);
        }
        let mut input = self.input(file);
        let mut components: Vec<Component> = Vec::with_capacity(count.into());
        for _ in 0..count {
            let mut id = i32::from(input.byte());
            // A repeated identifier becomes one more than the largest so far.
            if components.iter().any(|other| other.id == id) {
                id = components.iter().map(|other| other.id).max().unwrap_or(0) + 1;
            }
            let sampling = input.byte();
            let quant_slot = input.byte();
            components.push(Component {
                id,
                h: usize::from(sampling >> 4),
                v: usize::from(sampling & 15),
                quant_slot,
                dc_table: 0,
                ac_table: 0,
                wide: 0,
                high: 0,
                dct_h: 8,
                dct_v: 8,
                quant: None,
            });
        }
        self.components = components;
        self.saw_sof = true;
        Ok(())
    }

    fn scan_header(&mut self, file: &[u8]) -> Result<(), Message> {
        if !self.saw_sof {
            return Err(Message::SofBefore("SOS"));
        }
        let progressive = self.progressive;
        let mut input = Input {
            file,
            cursor: &mut self.cursor,
            log: &mut self.log,
        };
        let length = input.word();
        let count = input.byte();
        if i32::from(length) != i32::from(count) * 2 + 6 || count > 4 || count == 0 && !progressive
        {
            return Err(Message::BadLength);
        }
        let mut scan = Scan {
            count: count.into(),
            ..self.scan
        };
        for slot in 0..scan.count {
            let mut id = i32::from(input.byte());
            let earlier = &scan.components[..slot];
            if earlier.iter().any(|&index| self.components[index].id == id) {
                id = earlier
                    .iter()
                    .map(|&index| self.components[index].id)
                    .max()
                    .unwrap_or(0)
                    + 1;
            }
            let index = self
                .components
                .iter()
                .position(|c| c.id == id)
                .ok_or(Message::BadComponentId(id))?;
            scan.components[slot] = index;
            let tables = input.byte();
            self.components[index].dc_table = tables >> 4;
            self.components[index].ac_table = tables & 15;
        }
        scan.ss = input.byte();
        scan.se = input.byte();
        let approximation = input.byte();
        (scan.ah, scan.al) = (approximation >> 4, approximation & 15);
        input.cursor.next_restart = 0;
        self.scan = scan;
        Ok(())
    }

    fn arithmetic_conditioning(&mut self, file: &[u8]) -> Result<(), Message> {
        let mut input = Input {
            file,
            cursor: &mut self.cursor,
            log: &mut self.log,
        };
        let mut length = i32::from(input.word()) - 2;
        while length > 0 {
            let index = input.byte();
            let value = input.byte();
            length -= 2;
            match usize::from(index) {
                index @ 0..16 => {
                    self.tables.dc_lower[index] = value & 15;
                    self.tables.dc_upper[index] = value >> 4;
                    if value & 15 > value >> 4 {
                        return Err(Message::DacValue(value.into()));
                    }
                }
                index @ 16..32 => self.tables.ac_band[index - 16] = value,
                _ => return Err(Message::DacIndex(index.into())),
            }
        }
        if length != 0 {
            Err(Message::BadLength)
        } else {
            Ok(())
        }
    }

    fn huffman_tables(&mut self, file: &[u8]) -> Result<(), Message> {
        let mut input = Input {
            file,
            cursor: &mut self.cursor,
            log: &mut self.log,
        };
        let mut length = i32::from(input.word()) - 2;
        while length > 16 {
            let index = input.byte();
            let mut spec = HuffmanSpec {
                counts: [0; 17],
                values: [0; 256],
            };
            for count in &mut spec.counts[1..] {
                *count = input.byte();
            }
            let count: i32 = spec.counts.iter().map(|&c| i32::from(c)).sum();
            length -= 17;
            if count > 256 || count > length {
                return Err(Message::BadHuffmanTable);
            }
            for value in &mut spec.values[..count as usize] {
                *value = input.byte();
            }
            length -= count;
            let (slots, number) = if index & 0x10 != 0 {
                (&mut self.tables.ac, index - 0x10)
            } else {
                (&mut self.tables.dc, index)
            };
            let slot = slots
                .get_mut(usize::from(number))
                .ok_or(Message::DhtIndex(number.into()))?;
            // Values past the new count keep what an earlier table left.
            let old = slot.get_or_insert(HuffmanSpec {
                counts: [0; 17],
                values: [0; 256],
            });
            old.counts = spec.counts;
            old.values[..count as usize].copy_from_slice(&spec.values[..count as usize]);
        }
        if length != 0 {
            Err(Message::BadLength)
        } else {
            Ok(())
        }
    }

    fn quant_tables(&mut self, file: &[u8]) -> Result<(), Message> {
        let mut input = Input {
            file,
            cursor: &mut self.cursor,
            log: &mut self.log,
        };
        let mut length = i32::from(input.word()) - 2;
        while length > 0 {
            length -= 1;
            let byte = input.byte();
            let (wide, number) = (byte >> 4 != 0, usize::from(byte & 15));
            let table = self
                .tables
                .quant
                .get_mut(number)
                .ok_or(Message::DqtIndex(number as i32))?;
            let table = table.get_or_insert([0; 64]);
            let size = if wide { 2 } else { 1 };
            let count = if length < 64 * size {
                // A short table: what is missing is 1.
                *table = [1; 64];
                (length / size) as usize
            } else {
                64
            };
            let order = NATURAL_SMALL
                .iter()
                .find(|(n, _)| *n == count)
                .map_or(&NATURAL[..64], |(_, order)| order);
            for &position in &order[..count] {
                table[position] = if wide {
                    input.word()
                } else {
                    input.byte().into()
                };
            }
            length -= count as i32 * size;
        }
        if length != 0 {
            Err(Message::BadLength)
        } else {
            Ok(())
        }
    }

    /// JPEG-LS's color transform marker, accepted only as the transform
    /// libjpeg writes: red and blue stored as differences from green.
    fn color_transform(&mut self, file: &[u8]) -> Result<(), Message> {
        if !self.saw_sof {
            return Err(Message::SofBefore("LSE"));
        }
        if self.components.len() < 3 {
            return Err(Message::Conversion);
        }
        let ids = [
            self.components[1].id,
            self.components[0].id,
            self.components[2].id,
        ];
        let mut input = Input {
            file,
            cursor: &mut self.cursor,
            log: &mut self.log,
        };
        if input.word() != 24 {
            return Err(Message::BadLength);
        }
        if input.byte() != 0x0D {
            return Err(Message::UnknownMarker(0xF8));
        }
        let expect_word = |input: &mut Input, value: u16| input.word() == value;
        let ok = expect_word(&mut input, 255)
            && input.byte() == 3
            && ids.iter().all(|&id| i32::from(input.byte()) == id)
            && input.byte() == 0x80
            && expect_word(&mut input, 0)
            && expect_word(&mut input, 0)
            && input.byte() == 0
            && expect_word(&mut input, 1)
            && expect_word(&mut input, 0)
            && input.byte() == 0
            && expect_word(&mut input, 1)
            && expect_word(&mut input, 0);
        if !ok {
            return Err(Message::Conversion);
        }
        self.subtract_green = true;
        Ok(())
    }

    /// APP0 (JFIF) and APP14 (Adobe): only the first 14 bytes matter.
    fn app_marker(&mut self, file: &[u8], marker: u8) {
        let mut input = Input {
            file,
            cursor: &mut self.cursor,
            log: &mut self.log,
        };
        let length = i32::from(input.word()) - 2;
        let mut data = [0u8; 14];
        let read = length.clamp(0, 14) as usize;
        for byte in &mut data[..read] {
            *byte = input.byte();
        }
        if marker == 0xE0 {
            if read >= 14 && data[..5] == *b"JFIF\0" {
                self.jfif = true;
                let (major, minor) = (data[5], data[6]);
                if major != 1 && major != 2 {
                    input.log.warn(Message::JfifRevision(major, minor));
                }
            }
        } else if read >= 12 && data[..5] == *b"Adobe" {
            self.adobe = Some(data[11]);
        }
        input.skip(length - read as i32);
    }

    /// Checks the frame at the first scan and works out its sizes.
    fn frame_setup(&mut self) -> Result<(), Message> {
        if self.height > MAX_SIDE || self.width > MAX_SIDE {
            return Err(Message::ImageTooBig);
        }
        if !(8..=12).contains(&self.precision) {
            return Err(Message::BadPrecision(self.precision.into()));
        }
        if self.components.len() > 10 {
            return Err(Message::ComponentCount(self.components.len() as i32));
        }
        for component in &self.components {
            if !(1..=4).contains(&component.h) || !(1..=4).contains(&component.v) {
                return Err(Message::BadSampling);
            }
            self.max_h = self.max_h.max(component.h);
            self.max_v = self.max_v.max(component.v);
        }
        if !(self.baseline || self.progressive && self.scan.count != 0) {
            let Scan { ss, se, ah, al, .. } = self.scan;
            match se {
                63 => {}
                0 | 3 | 8 | 15 | 24 | 35 | 48 | 80 | 99 | 120 | 143 | 168 | 195 | 224 | 255 => {
                    let side = (1..=16).find(|side| side * side - 1 == se).unwrap_or(8);
                    return Err(Message::BlockSize(side));
                }
                _ => return Err(Message::BadProgression { ss, se, ah, al }),
            }
        }
        let (width, height) = (self.width as usize, self.height as usize);
        for component in &mut self.components {
            component.wide = (width * component.h).div_ceil(self.max_h * 8);
            component.high = (height * component.v).div_ceil(self.max_v * 8);
        }
        self.rows = height.div_ceil(self.max_v * 8);
        self.multi_scan = self.scan.count < self.components.len() || self.progressive;
        Ok(())
    }

    /// The color space, from component identifiers and markers.
    fn choose_space(&mut self) {
        let ids: Vec<i32> = self.components.iter().map(|c| c.id).collect();
        self.space = match ids[..] {
            [_] => Space::Gray,
            [1, 2, 3] => Space::YCbCr,
            [1, 0x22, 0x23] => Space::BgYcc,
            [0x52, 0x47, 0x42] => Space::Rgb,
            [0x72, 0x67, 0x62] => Space::BgRgb,
            [_, _, _] if self.jfif => Space::YCbCr,
            [_, _, _] => match self.adobe {
                Some(0) => Space::Rgb,
                Some(1) | None => Space::YCbCr,
                Some(code) => {
                    self.log.warn(Message::AdobeTransform(code));
                    Space::YCbCr
                }
            },
            [1, 2, 3, 4] => Space::Ycck,
            [0x43, 0x4D, 0x59, 0x4B] => Space::Cmyk,
            [_, _, _, _] => match self.adobe {
                Some(0) | None => Space::Cmyk,
                Some(2) => Space::Ycck,
                Some(code) => {
                    self.log.warn(Message::AdobeTransform(code));
                    Space::Ycck
                }
            },
            _ => Space::Unknown,
        };
    }

    /// Everything libjpeg checks and allocates when decompression starts,
    /// in its order, up to the start of the first scan.
    fn prepare(&mut self) -> Result<(), Message> {
        if self.precision != 8 {
            return Err(Message::BadPrecision(self.precision.into()));
        }
        // Chroma at half resolution is enlarged by its inverse DCT.
        for component in &mut self.components {
            component.dct_h = if self.max_h.is_multiple_of(component.h * 2) {
                16
            } else {
                8
            };
            component.dct_v = if self.max_v.is_multiple_of(component.v * 2) {
                16
            } else {
                8
            };
        }
        let rgb = matches!(self.space, Space::Rgb | Space::BgRgb);
        if self.subtract_green && !rgb
            || !matches!(
                self.space,
                Space::Gray | Space::YCbCr | Space::BgYcc | Space::Rgb
            )
        {
            return Err(Message::Conversion);
        }
        for component in &self.components {
            let h_in = component.h * component.dct_h / 8;
            let v_in = component.v * component.dct_v / 8;
            if !self.max_h.is_multiple_of(h_in) || !self.max_v.is_multiple_of(v_in) {
                return Err(Message::FractionalSampling);
            }
        }
        self.coder = if self.arithmetic {
            Coder::Arithmetic(Arithmetic::new(self.progressive))
        } else {
            Coder::Huffman(Huffman::new())
        };
        if self.progressive {
            self.coef_bits = alloc::vec![[-1; 64]; self.components.len()];
        }
        let mut planes = Vec::with_capacity(self.components.len());
        for component in &self.components {
            let stride = component.wide.next_multiple_of(component.h);
            let rows = if self.multi_scan {
                component.high.next_multiple_of(component.v)
            } else {
                component.v
            };
            planes.push(Plane::new(stride, rows)?);
        }
        self.planes = planes;
        self.start_scan()
    }

    fn start_scan(&mut self) -> Result<(), Message> {
        let scan = &mut self.scan;
        if scan.count > 1 {
            let blocks: usize = scan.components[..scan.count]
                .iter()
                .map(|&i| {
                    let c = &self.components[i];
                    c.h * c.v
                })
                .sum();
            if blocks > 10 {
                return Err(Message::BadMcuSize);
            }
        }
        for &index in &scan.components[..scan.count] {
            let component = &mut self.components[index];
            if component.quant.is_none() {
                let slot = component.quant_slot;
                let table = self.tables.quant.get(usize::from(slot)).copied().flatten();
                component.quant = Some(table.ok_or(Message::NoQuantTable(slot.into()))?);
            }
        }
        let Scan {
            ss,
            se,
            ah,
            al,
            count,
            ..
        } = *scan;
        if self.progressive {
            let bad = if ss == 0 {
                se != 0
            } else {
                se < ss || se > 63 || count != 1
            };
            if bad || ah != 0 && ah - 1 != al || al > 13 {
                return Err(Message::BadProgression { ss, se, ah, al });
            }
            for &index in &scan.components[..count] {
                let bits = &mut self.coef_bits[index];
                if ss != 0 && bits[0] < 0 {
                    self.log.warn(Message::BogusProgression {
                        component: index,
                        coefficient: 0,
                    });
                }
                for (coefficient, bit) in bits
                    .iter_mut()
                    .enumerate()
                    .take(usize::from(se) + 1)
                    .skip(usize::from(ss))
                {
                    if i32::from(ah) != (*bit).max(0) {
                        self.log.warn(Message::BogusProgression {
                            component: index,
                            coefficient,
                        });
                    }
                    *bit = al.into();
                }
            }
            scan.kind = match (ah, ss) {
                (0, 0) => Kind::DcFirst,
                (0, _) => Kind::AcFirst,
                (_, 0) => Kind::DcRefine,
                _ => Kind::AcRefine,
            };
        } else {
            let odd_end = if self.arithmetic {
                se < 64
            } else {
                self.baseline || se < 64
            };
            if ss != 0 || ah != 0 || al != 0 || odd_end && se != 63 {
                self.log.warn(Message::NotSequential);
            }
            scan.kind = Kind::Sequential;
        }
        let mut setup = Setup {
            scan,
            components: &self.components,
            tables: &mut self.tables,
            restart_interval: self.restart_interval,
        };
        match &mut self.coder {
            Coder::Huffman(coder) => coder.start(&mut setup),
            Coder::Arithmetic(coder) => coder.start(&mut setup),
        }
    }

    /// Decodes the MCUs of one row of the current scan. `fresh` clears each
    /// block first: in a file with one scan, blocks are not kept.
    fn decode_row(&mut self, file: &[u8], row: usize, fresh: bool) {
        let scan = self.scan;
        if !self.multi_scan {
            for (plane, component) in self.planes.iter_mut().zip(&self.components) {
                plane.first = row * component.v;
            }
        }
        let mut owners = [0u8; 10];
        let mut places = [(0usize, 0usize, 0usize); 10];
        if scan.count == 1 {
            let index = scan.components[0];
            let component = &self.components[index];
            let top = row * component.v;
            let bottom = (top + component.v).min(component.high);
            let wide = component.wide;
            for y in top..bottom {
                for x in 0..wide {
                    places[0] = (index, x, y);
                    self.decode_mcu(file, fresh, &places[..1], &owners[..1]);
                }
            }
        } else {
            let columns = (self.width as usize).div_ceil(self.max_h * 8);
            for column in 0..columns {
                let mut count = 0;
                for (slot, &index) in scan.components[..scan.count].iter().enumerate() {
                    let component = &self.components[index];
                    for y in 0..component.v {
                        for x in 0..component.h {
                            places[count] =
                                (index, column * component.h + x, row * component.v + y);
                            owners[count] = slot as u8;
                            count += 1;
                        }
                    }
                }
                self.decode_mcu(file, fresh, &places[..count], &owners[..count]);
            }
        }
    }

    /// Decodes one MCU into the blocks at `places` (component, x, y), of
    /// which `owners` gives the position in the scan.
    fn decode_mcu(
        &mut self,
        file: &[u8],
        fresh: bool,
        places: &[(usize, usize, usize)],
        owners: &[u8],
    ) {
        let mut blocks = [[0i16; 64]; 10];
        let blocks = &mut blocks[..places.len()];
        if !fresh {
            for (block, &(component, x, y)) in blocks.iter_mut().zip(places) {
                *block = *self.planes[component].block(x, y);
            }
        }
        let mut input = Input {
            file,
            cursor: &mut self.cursor,
            log: &mut self.log,
        };
        let interval = self.restart_interval;
        match &mut self.coder {
            Coder::Huffman(coder) => coder.decode(&mut input, &self.scan, interval, blocks, owners),
            Coder::Arithmetic(coder) => coder.decode(
                &mut input,
                &self.scan,
                &self.components,
                interval,
                blocks,
                owners,
            ),
        }
        for (block, &(component, x, y)) in blocks.iter().zip(places) {
            *self.planes[component].block(x, y) = *block;
        }
    }

    fn finish_scan(&mut self, file: &[u8]) {
        if let Coder::Huffman(coder) = &mut self.coder {
            let mut input = Input {
                file,
                cursor: &mut self.cursor,
                log: &mut self.log,
            };
            coder.finish(&mut input);
        }
    }

    /// What block smoothing needs, if a progressive file ended before all
    /// its low coefficients were complete: per component, the bits still
    /// missing of coefficients 1 to 5.
    fn smoothing(&self) -> Option<Vec<[i32; 6]>> {
        if !self.progressive {
            return None;
        }
        let mut latched = Vec::with_capacity(self.components.len());
        let mut useful = false;
        for (component, bits) in self.components.iter().zip(&self.coef_bits) {
            let quant = component.quant?;
            if [0, 1, 8, 16, 9, 2].iter().any(|&at| quant[at] == 0) || bits[0] < 0 {
                return None;
            }
            useful |= bits[1..6].iter().any(|&b| b != 0);
            latched.push([0, bits[1], bits[2], bits[3], bits[4], bits[5]]);
        }
        useful.then_some(latched)
    }
}
