//! Huffman-coded scans: sequential, and the four kinds of progressive scan.
//!
//! Damage is part of the behavior. A code longer than 16 bits reads as zero,
//! running into a marker feeds zeros and leaves the rest of the segment's
//! blocks untouched, and coefficients wrap to 16 bits.
use alloc::boxed::Box;

use super::input::Input;
use super::message::Message;
use super::{Block, HuffmanSpec, Kind, NATURAL, Scan, Setup};

/// Whole-number masks: `MASK[n]` keeps the lowest `n` bits.
const MASK: [i32; 17] = {
    let mut mask = [0; 17];
    let mut n = 1;
    while n < 17 {
        mask[n] = (1 << n) - 1;
        n += 1;
    }
    mask
};

/// How many bits a lookup resolves at once.
const LOOKAHEAD: i32 = 8;
/// The buffer is refilled to at least this many bits.
const MIN_BITS: i32 = 25;

/// A table ready for decoding.
struct Decoding {
    /// The largest code of each length, -1 if there is none.
    largest: [i32; 18],
    /// Index of the first value of each length, less its first code.
    offset: [i32; 17],
    /// For the next eight bits: the length of the code they start, 0 if it is
    /// longer; and its value.
    short_length: [u8; 256],
    short_value: [u8; 256],
    values: [u8; 256],
}

impl Decoding {
    fn new(spec: &HuffmanSpec, dc: bool) -> Result<Box<Self>, Message> {
        let mut lengths = [0u8; 257];
        let mut count = 0;
        for (length, &count_byte) in spec.counts.iter().enumerate().skip(1) {
            let codes = usize::from(count_byte);
            if count + codes > 256 {
                return Err(Message::BadHuffmanTable);
            }
            lengths[count..count + codes].fill(length as u8);
            count += codes;
        }
        // Canonical codes; none may be all ones.
        let mut codes = [0u32; 257];
        let mut code = 0u32;
        let mut size = lengths[0];
        let mut p = 0;
        while lengths[p] != 0 {
            while lengths[p] == size {
                codes[p] = code;
                p += 1;
                code += 1;
            }
            if code >= 1 << size {
                return Err(Message::BadHuffmanTable);
            }
            code <<= 1;
            size += 1;
        }
        let mut table = Box::new(Self {
            largest: [-1; 18],
            offset: [0; 17],
            short_length: [0; 256],
            short_value: [0; 256],
            values: spec.values,
        });
        let mut p = 0;
        for length in 1..=16 {
            let codes_here = usize::from(spec.counts[length]);
            if codes_here != 0 {
                table.offset[length] = p as i32 - codes[p] as i32;
                p += codes_here;
                table.largest[length] = codes[p - 1] as i32;
            }
        }
        table.largest[17] = 0xFFFFF;
        let mut p = 0;
        for length in 1..=LOOKAHEAD as usize {
            for _ in 0..spec.counts[length] {
                let first = (codes[p] as usize) << (LOOKAHEAD as usize - length);
                let span = 1 << (LOOKAHEAD as usize - length);
                table.short_length[first..first + span].fill(length as u8);
                table.short_value[first..first + span].fill(spec.values[p]);
                p += 1;
            }
        }
        if dc && spec.values[..count].iter().any(|&value| value > 15) {
            return Err(Message::BadHuffmanTable);
        }
        Ok(table)
    }
}

/// The table a scan names: the file's, or the standard one for 0 and 1.
fn decoding(
    specs: &mut [Option<HuffmanSpec>; 4],
    number: u8,
    dc: bool,
) -> Result<Box<Decoding>, Message> {
    let missing = Message::NoHuffmanTable(number.into());
    let spec = specs.get_mut(usize::from(number)).ok_or(missing)?;
    if spec.is_none() {
        *spec = Some(HuffmanSpec::standard(dc, number).ok_or(missing)?);
    }
    Decoding::new(spec.as_ref().ok_or(missing)?, dc)
}

/// Bits waiting to be read.
#[derive(Default)]
struct Bits {
    buffer: i32,
    left: i32,
    /// A marker ended the segment early and the warning was given.
    starved: bool,
}

impl Bits {
    fn fill(&mut self, input: &mut Input, wanted: i32) {
        if input.cursor.unread_marker == 0 {
            while self.left < MIN_BITS {
                let mut byte = input.byte();
                if byte == 0xFF {
                    byte = input.byte();
                    while byte == 0xFF {
                        byte = input.byte();
                    }
                    if byte == 0 {
                        byte = 0xFF;
                    } else {
                        input.cursor.unread_marker = byte;
                        break;
                    }
                }
                self.buffer = self.buffer.wrapping_shl(8) | i32::from(byte);
                self.left += 8;
            }
            if input.cursor.unread_marker == 0 {
                return;
            }
        }
        if wanted > self.left {
            if !self.starved {
                input.log.warn(Message::HitMarker);
                self.starved = true;
            }
            self.buffer = self.buffer.wrapping_shl((MIN_BITS - self.left) as u32);
            self.left = MIN_BITS;
        }
    }

    fn ensure(&mut self, input: &mut Input, count: i32) {
        if self.left < count {
            self.fill(input, count);
        }
    }

    fn take(&mut self, input: &mut Input, count: i32) -> i32 {
        self.ensure(input, count);
        self.left -= count;
        (self.buffer >> self.left) & MASK[count as usize]
    }

    /// A number of `size` bits, negative if its top bit is clear.
    fn signed(&mut self, input: &mut Input, size: i32) -> i32 {
        let bits = self.take(input, size);
        if bits <= MASK[size as usize - 1] {
            bits - MASK[size as usize]
        } else {
            bits
        }
    }

    fn symbol(&mut self, input: &mut Input, table: &Decoding) -> i32 {
        let mut length = LOOKAHEAD + 1;
        if self.left < LOOKAHEAD {
            self.fill(input, 0);
            if self.left < LOOKAHEAD {
                length = 1;
            }
        }
        if length > LOOKAHEAD {
            let look = ((self.buffer >> (self.left - LOOKAHEAD)) & 0xFF) as usize;
            let short = table.short_length[look];
            if short != 0 {
                self.left -= i32::from(short);
                return table.short_value[look].into();
            }
        }
        let mut code = self.take(input, length);
        while length <= 16 && code > table.largest[length as usize] {
            code = (code << 1) | self.take(input, 1);
            length += 1;
        }
        if length > 16 {
            input.log.warn(Message::BadHuffmanCode);
            return 0;
        }
        let index = code.wrapping_add(table.offset[length as usize]);
        table
            .values
            .get(index as usize)
            .map_or(0, |&value| value.into())
    }
}

pub struct Huffman {
    bits: Bits,
    restarts_left: u32,
    end_of_bands: u32,
    last_dc: [i32; 4],
    /// Tables of the scan's blocks, in the order of an MCU.
    dc: [Option<Box<Decoding>>; 4],
    ac: [Option<Box<Decoding>>; 4],
}

impl Huffman {
    pub fn new() -> Self {
        Self {
            bits: Bits::default(),
            restarts_left: 0,
            end_of_bands: 0,
            last_dc: [0; 4],
            dc: [None, None, None, None],
            ac: [None, None, None, None],
        }
    }

    pub fn start(&mut self, setup: &mut Setup) -> Result<(), Message> {
        let scan = setup.scan;
        self.dc = [None, None, None, None];
        self.ac = [None, None, None, None];
        for (slot, &index) in setup.scan.components[..scan.count].iter().enumerate() {
            let component = &setup.components[index];
            match scan.kind {
                Kind::DcFirst => {
                    self.dc[slot] = Some(decoding(&mut setup.tables.dc, component.dc_table, true)?);
                }
                Kind::DcRefine => {}
                Kind::AcFirst | Kind::AcRefine => {
                    self.ac[slot] =
                        Some(decoding(&mut setup.tables.ac, component.ac_table, false)?);
                }
                Kind::Sequential => {
                    self.dc[slot] = Some(decoding(&mut setup.tables.dc, component.dc_table, true)?);
                    self.ac[slot] =
                        Some(decoding(&mut setup.tables.ac, component.ac_table, false)?);
                }
            }
        }
        self.last_dc = [0; 4];
        self.end_of_bands = 0;
        self.bits = Bits::default();
        self.restarts_left = setup.restart_interval;
        Ok(())
    }

    /// Ends a scan: what is left of the current byte is dropped.
    pub fn finish(&mut self, input: &mut Input) {
        input.cursor.discarded = input
            .cursor
            .discarded
            .wrapping_add((self.bits.left / 8) as u32);
        self.bits.left = 0;
    }

    fn restart(&mut self, input: &mut Input, scan: &Scan, interval: u32) {
        self.finish(input);
        input.restart();
        self.last_dc[..scan.count].fill(0);
        self.end_of_bands = 0;
        self.restarts_left = interval;
        // Right at another marker, the next segment is empty too.
        if input.cursor.unread_marker == 0 {
            self.bits.starved = false;
        }
    }

    pub fn decode(
        &mut self,
        input: &mut Input,
        scan: &Scan,
        interval: u32,
        blocks: &mut [Block],
        owners: &[u8],
    ) {
        if interval != 0 && self.restarts_left == 0 {
            self.restart(input, scan, interval);
        }
        let bits = &mut self.bits;
        match scan.kind {
            Kind::Sequential if !bits.starved => {
                for (block, &owner) in blocks.iter_mut().zip(owners) {
                    let owner = usize::from(owner);
                    let (Some(dc), Some(ac)) = (&self.dc[owner], &self.ac[owner]) else {
                        continue;
                    };
                    let size = bits.symbol(input, dc);
                    let difference = if size != 0 {
                        bits.signed(input, size)
                    } else {
                        0
                    };
                    self.last_dc[owner] = self.last_dc[owner].wrapping_add(difference);
                    block[0] = self.last_dc[owner] as i16;
                    let mut k = 1;
                    while k < 64 {
                        let symbol = bits.symbol(input, ac);
                        let (run, size) = (symbol >> 4, symbol & 15);
                        if size != 0 {
                            k += run as usize;
                            block[NATURAL[k]] = bits.signed(input, size) as i16;
                        } else if run == 15 {
                            k += 15;
                        } else {
                            break;
                        }
                        k += 1;
                    }
                }
            }
            Kind::DcFirst if !bits.starved => {
                for (block, &owner) in blocks.iter_mut().zip(owners) {
                    let owner = usize::from(owner);
                    let Some(dc) = &self.dc[owner] else { continue };
                    let size = bits.symbol(input, dc);
                    let difference = if size != 0 {
                        bits.signed(input, size)
                    } else {
                        0
                    };
                    self.last_dc[owner] = self.last_dc[owner].wrapping_add(difference);
                    block[0] = self.last_dc[owner].wrapping_shl(scan.al.into()) as i16;
                }
            }
            Kind::AcFirst if !bits.starved => {
                if self.end_of_bands > 0 {
                    self.end_of_bands -= 1;
                } else if let Some(ac) = &self.ac[0] {
                    let block = &mut blocks[0];
                    let mut k = usize::from(scan.ss);
                    while k <= usize::from(scan.se) {
                        let symbol = bits.symbol(input, ac);
                        let (run, size) = (symbol >> 4, symbol & 15);
                        if size != 0 {
                            k += run as usize;
                            let value = bits.signed(input, size);
                            block[NATURAL[k]] = value.wrapping_shl(scan.al.into()) as i16;
                        } else if run == 15 {
                            k += 15;
                        } else {
                            if run != 0 {
                                self.end_of_bands = (1 << run) + bits.take(input, run) as u32 - 1;
                            }
                            break;
                        }
                        k += 1;
                    }
                }
            }
            Kind::DcRefine => {
                let bit = 1i16.wrapping_shl(scan.al.into());
                for block in blocks.iter_mut() {
                    if bits.take(input, 1) != 0 {
                        block[0] |= bit;
                    }
                }
            }
            Kind::AcRefine if !bits.starved => {
                if let Some(ac) = &self.ac[0] {
                    self.end_of_bands =
                        refine(bits, input, ac, scan, &mut blocks[0], self.end_of_bands);
                }
            }
            // Out of data: the blocks stay as they are.
            _ => {}
        }
        if interval != 0 {
            self.restarts_left = self.restarts_left.wrapping_sub(1);
        }
    }
}

/// One more bit for the coefficients of a band; returns the run of bands
/// that have nothing new.
fn refine(
    bits: &mut Bits,
    input: &mut Input,
    ac: &Decoding,
    scan: &Scan,
    block: &mut Block,
    mut run_left: u32,
) -> u32 {
    let one = 1i16.wrapping_shl(scan.al.into());
    let minus_one = one.wrapping_neg();
    let last = usize::from(scan.se);
    // A correction bit for a coefficient that is already nonzero.
    let correct = |bits: &mut Bits, input: &mut Input, coefficient: &mut i16| {
        if bits.take(input, 1) != 0 && *coefficient & one == 0 {
            *coefficient =
                coefficient.wrapping_add(if *coefficient >= 0 { one } else { minus_one });
        }
    };
    let mut k = usize::from(scan.ss);
    if run_left == 0 {
        while k <= last {
            let symbol = bits.symbol(input, ac);
            let (mut zeros, size) = (symbol >> 4, symbol & 15);
            let mut new = 0;
            if size != 0 {
                if size != 1 {
                    input.log.warn(Message::BadHuffmanCode);
                }
                new = if bits.take(input, 1) != 0 {
                    one
                } else {
                    minus_one
                };
            } else if zeros != 15 {
                run_left = 1 << zeros;
                if zeros != 0 {
                    run_left += bits.take(input, zeros) as u32;
                }
                break;
            }
            // Skip nonzero coefficients, correcting them, and `zeros` zeros.
            while k <= last {
                let coefficient = &mut block[NATURAL[k]];
                if *coefficient != 0 {
                    correct(bits, input, coefficient);
                } else {
                    zeros -= 1;
                    if zeros < 0 {
                        break;
                    }
                }
                k += 1;
            }
            if new != 0 {
                block[NATURAL[k]] = new;
            }
            k += 1;
        }
    }
    if run_left > 0 {
        while k <= last {
            let coefficient = &mut block[NATURAL[k]];
            if *coefficient != 0 {
                correct(bits, input, coefficient);
            }
            k += 1;
        }
        run_left -= 1;
    }
    run_left
}
