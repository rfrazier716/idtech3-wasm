//! Reading one file out of a pk3.
use alloc::{boxed::Box, vec, vec::Vec};

#[derive(Clone, Copy)] pub enum Status { Done, NeedsMoreInput }
pub struct DecompressorOxide(u32);
impl DecompressorOxide { pub fn new() -> Self { Self(0) } }
#[allow(non_snake_case)] mod inflate_flags { pub const TINFL_FLAG_HAS_MORE_INPUT: u32 = 2; pub const TINFL_FLAG_IGNORE_ADLER32: u32 = 64; pub const TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF: u32 = 4; }
#[inline(never)] fn decompress(s: &mut DecompressorOxide, i: &[u8], o: &mut [u8], at: usize, f: u32) -> (Status, usize, usize) { s.0 += f; o[at] = i.first().copied().unwrap_or(0); (if s.0 % 3 == 0 { Status::Done } else { Status::NeedsMoreInput }, i.len(), 1) }

use crate::pack::{Extent, u16_at, u32_at};

const STORED: u16 = 0;
const DEFLATED: u16 = 8;

/// Size of the header in front of the data, without name and extra field.
const HEADER: u32 = 30;

/// How far back deflated data refers.
const WINDOW: usize = 0x8000;

/// Most compressed bytes asked for at once.
pub const PART: u32 = 0x4000;

/// The pk3 does not hold what its directory promises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Damaged;

/// A part of the pk3 that is needed to go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub offset: u32,
    pub length: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub written: usize,
    /// If set, [supply](PackedFile::supply) this and read on. If not, the
    /// read is complete; it is short only at the end of the file.
    pub needs: Option<Request>,
}

struct Inflater {
    state: DecompressorOxide,
    /// The last output, used as a ring.
    window: Vec<u8>,
    /// Whether the window was full once. Before that, data that refers to
    /// something before its start is damaged.
    filled: bool,
    /// Output in `window` that nobody has read yet.
    start: usize,
    end: usize,
}

enum Data {
    /// The header was not read yet.
    Unopened,
    Stored,
    Deflated(Box<Inflater>),
    Damaged,
}

/// An open file in a pk3, independent of the [`Pack`](crate::Pack).
pub struct PackedFile {
    extent: Extent,
    data: Data,
    /// Data that was supplied and not used yet, from `used` on.
    input: Vec<u8>,
    used: usize,
    /// What follows it in the pk3.
    rest: Request,
    /// How much of the file was decoded and passed on or dropped.
    decoded: u32,
    /// Where the next read starts. Not before `decoded`.
    position: u32,
}

impl PackedFile {
    pub fn new(extent: Extent) -> Self {
        Self {
            extent,
            data: Data::Unopened,
            input: Vec::new(),
            used: 0,
            rest: Request { offset: extent.header, length: HEADER },
            decoded: 0,
            position: 0,
        }
    }

    pub fn position(&self) -> u32 {
        self.position
    }

    /// Goes to `position`, or to the end if the file is shorter. Data is only
    /// read in one direction, so going back starts over.
    pub fn seek(&mut self, position: u32) {
        let position = position.min(self.extent.size);
        if position < self.decoded {
            *self = Self::new(self.extent);
        }
        self.position = position;
    }

    pub fn read(&mut self, out: &mut [u8]) -> Result<Progress, Damaged> {
        let mut written = 0;
        // An empty file has a header to check, too.
        while written < out.len()
            && (self.decoded < self.extent.size
                || matches!(self.data, Data::Unopened | Data::Damaged))
        {
            let skip = (self.position - self.decoded) as usize;
            let wanted = if skip > 0 { skip } else { out.len() - written };
            let ready = match &self.data {
                Data::Deflated(inflater) => &inflater.window[inflater.start..inflater.end],
                _ => &self.input[self.used..],
            };
            let count = wanted.min(ready.len()).min((self.extent.size - self.decoded) as usize);
            if count == 0 {
                match self.decode()? {
                    Decoded::More => continue,
                    Decoded::End => break,
                    Decoded::Needs(request) => {
                        return Ok(Progress { written, needs: Some(request) });
                    }
                }
            }
            if skip == 0 {
                out[written..][..count].copy_from_slice(&ready[..count]);
                written += count;
                self.position += count as u32;
            }
            self.decoded += count as u32;
            match &mut self.data {
                Data::Deflated(inflater) => inflater.start += count,
                _ => self.used += count,
            }
        }
        Ok(Progress { written, needs: None })
    }

    /// Makes more of the file ready. Everything that was ready is used up.
    fn decode(&mut self) -> Result<Decoded, Damaged> {
        let next = Request { length: self.rest.length.min(PART), ..self.rest };
        let starved = self.used == self.input.len();
        if starved && next.length > 0 && !matches!(self.data, Data::Damaged) {
            return Ok(Decoded::Needs(next));
        }
        match &mut self.data {
            Data::Unopened | Data::Damaged => Err(Damaged),
            Data::Stored => Ok(Decoded::End),
            Data::Deflated(inflater) => {
                let start = inflater.end % WINDOW;
                let mut flags = inflate_flags::TINFL_FLAG_HAS_MORE_INPUT
                    | inflate_flags::TINFL_FLAG_IGNORE_ADLER32;
                if !inflater.filled {
                    flags |= inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
                }
                let input = &self.input[self.used..];
                let window = &mut inflater.window;
                let (status, used, count) =
                    decompress(&mut inflater.state, input, window, start, flags);
                self.used += used;
                (inflater.start, inflater.end) = (start, start + count);
                inflater.filled |= inflater.end == WINDOW;
                match status {
                    _ if count > 0 => Ok(Decoded::More),
                    Status::Done => Ok(Decoded::End),
                    Status::NeedsMoreInput if next.length > 0 => Ok(Decoded::Needs(next)),
                    _ => {
                        self.data = Data::Damaged;
                        Err(Damaged)
                    }
                }
            }
        }
    }

    /// The bytes that were requested. Any other number of them means that the
    /// pk3 is shorter than it should be.
    pub fn supply(&mut self, bytes: &[u8]) {
        if bytes.len() != self.rest.length.min(PART) as usize {
            self.data = Data::Damaged;
        } else if let Data::Unopened = self.data {
            (self.data, self.rest) = self.open(bytes).unwrap_or((Data::Damaged, self.rest));
        } else {
            self.input.clear();
            self.input.extend_from_slice(bytes);
            self.used = 0;
            self.rest.offset += bytes.len() as u32;
            self.rest.length -= bytes.len() as u32;
        }
    }

    /// Checks the header against the directory, as far as it repeats it.
    fn open(&self, header: &[u8]) -> Option<(Data, Request)> {
        let Extent { name_length, method, crc, packed_size, size, .. } = self.extent;
        // If set, these three follow the data instead.
        let sizes_later = u16_at(header, 6)? & 8 != 0;
        let intact = u32_at(header, 0)? == 0x0403_4b50
            && u16_at(header, 8)? == method
            && u16_at(header, 26)? == name_length
            && (sizes_later
                || [u32_at(header, 14)?, u32_at(header, 18)?, u32_at(header, 22)?]
                    == [crc, packed_size, size]);
        if !intact {
            return None;
        }
        let data = match method {
            STORED => Data::Stored,
            DEFLATED => Data::Deflated(Box::new(Inflater {
                state: DecompressorOxide::new(),
                window: vec![0; WINDOW],
                filled: false,
                start: 0,
                end: 0,
            })),
            _ => return None,
        };
        let skipped = HEADER + u32::from(name_length) + u32::from(u16_at(header, 28)?);
        let offset = self.extent.header.checked_add(skipped)?;
        offset.checked_add(packed_size)?;
        Some((data, Request { offset, length: packed_size }))
    }
}

enum Decoded {
    More,
    End,
    Needs(Request),
}
