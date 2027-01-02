//! Ogg Vorbis decoder, ours (Emscripten removal E3.2).
//!
//! Ryan declined `rustb-vorbis` on 2026-12-25: five weeks
//! old, 388 downloads, no ecosystem validation to inherit.
//! This decoder is an stb_vorbis-shaped port owned here,
//! validated differentially against libvorbis. Ogg container
//! demux is `crate::ogg`; this module owns Vorbis headers,
//! codebooks, floor and residue decode, and PCM output.
//!
//! Content contract from `snd_codec_ogg.c`: seekable
//! single stream, mono or stereo, arbitrary rate, signed
//! 16-bit interleaved output, looping by seek or reopen.
//!
//! Floor type 0 setup parses, but floor 0 packet decode
//! returns `Unsupported`: encoders have emitted floor 1
//! exclusively since libvorbis 1.0, and the LSP curve
//! synthesis is named remainder rather than guessed.

use alloc::vec;
use alloc::vec::Vec;

use crate::ogg::{OggError, OggPacket, OggReader};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VorbisError {
    BadMagic,
    Truncated,
    BadHeader,
    Unsupported,
    BadPacket,
}

impl From<OggError> for VorbisError {
    fn from(e: OggError) -> Self {
        match e {
            OggError::BadMagic => VorbisError::BadMagic,
            OggError::Truncated => VorbisError::Truncated,
            OggError::BadCrc | OggError::BadPage => VorbisError::BadPacket,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VorbisInfo {
    pub channels: u32,
    pub sample_rate: u32,
    /// Total PCM frames when the stream declares it.
    pub total_frames: Option<u64>,
}

fn ilog(mut x: u32) -> u32 {
    let mut r = 0;
    while x > 0 {
        r += 1;
        x >>= 1;
    }
    r
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    fn read(&mut self, bits: u32) -> Result<u32, VorbisError> {
        if bits == 0 {
            return Ok(0);
        }
        let mut value = 0u32;
        for i in 0..bits {
            let byte = self.pos / 8;
            if byte >= self.data.len() {
                return Err(VorbisError::Truncated);
            }
            let bit = (self.data[byte] >> (self.pos % 8)) & 1;
            value |= (bit as u32) << i;
            self.pos += 1;
        }
        Ok(value)
    }
    fn read_bool(&mut self) -> Result<bool, VorbisError> {
        Ok(self.read(1)? != 0)
    }
}

fn float32_unpack(x: u32) -> f32 {
    let mantissa = (x & 0x001f_ffff) as i32;
    let mantissa = if x & 0x8000_0000 != 0 {
        -mantissa
    } else {
        mantissa
    };
    let exponent = ((x & 0x7fe0_0000) >> 21) as i32;
    // ldexp(mantissa, exponent - 788) per spec helper.
    let mut v = mantissa as f32;
    let mut e = exponent - 788;
    while e > 0 {
        v *= 2.0;
        e -= 1;
    }
    while e < 0 {
        v /= 2.0;
        e += 1;
    }
    v
}

fn lookup1_values(entries: u32, dimensions: u32) -> u32 {
    let mut r = 0u32;
    loop {
        let next = r + 1;
        let mut acc = 1u64;
        for _ in 0..dimensions {
            acc = acc.saturating_mul(next as u64);
        }
        if acc <= entries as u64 {
            r = next;
        } else {
            return r;
        }
    }
}

#[derive(Clone, Debug)]
struct Codebook {
    dimensions: usize,
    entries: usize,
    lengths: Vec<u8>,
    lookup_type: u32,
    minimum: f32,
    delta: f32,
    sequence_p: bool,
    lookup_values: Vec<u32>,
    lookup_count: usize,
    /// Huffman tree nodes: (child0, child1, entry).
    tree: Vec<(i32, i32, i32)>,
}

impl Codebook {
    fn build_tree(&mut self) -> Result<(), VorbisError> {
        self.tree = vec![(-1, -1, -1)];
        for entry in 0..self.entries {
            let len = self.lengths[entry] as usize;
            if len == 0 {
                continue;
            }
            if !self.insert(0, 0, len, entry as i32) {
                return Err(VorbisError::BadHeader);
            }
        }
        Ok(())
    }

    fn insert(&mut self, node: usize, depth: usize, len: usize, entry: i32) -> bool {
        if depth == len {
            if self.tree[node].2 >= 0 || self.tree[node].0 >= 0 || self.tree[node].1 >= 0 {
                return false;
            }
            self.tree[node].2 = entry;
            return true;
        }
        if self.tree[node].2 >= 0 {
            return false;
        }
        for side in 0..2 {
            let child = if side == 0 {
                self.tree[node].0
            } else {
                self.tree[node].1
            };
            if child < 0 {
                self.tree.push((-1, -1, -1));
                let idx = (self.tree.len() - 1) as i32;
                if side == 0 {
                    self.tree[node].0 = idx;
                } else {
                    self.tree[node].1 = idx;
                }
                if self.insert(idx as usize, depth + 1, len, entry) {
                    return true;
                }
                // Roll back the fresh node and try other side.
                if side == 0 {
                    self.tree[node].0 = -1;
                } else {
                    self.tree[node].1 = -1;
                }
                self.tree.pop();
            } else if self.insert(child as usize, depth + 1, len, entry) {
                return true;
            }
        }
        false
    }

    fn decode_scalar(&self, br: &mut BitReader) -> Result<usize, VorbisError> {
        if self.entries == 1 && self.lengths[0] == 0 {
            return Ok(0);
        }
        let mut node = 0usize;
        loop {
            if self.tree[node].2 >= 0 {
                return Ok(self.tree[node].2 as usize);
            }
            let bit = br.read(1)? as usize;
            let child = if bit == 0 {
                self.tree[node].0
            } else {
                self.tree[node].1
            };
            if child < 0 {
                return Err(VorbisError::BadPacket);
            }
            node = child as usize;
        }
    }

    fn decode_vector(&self, br: &mut BitReader, out: &mut [f32]) -> Result<(), VorbisError> {
        let entry = self.decode_scalar(br)?;
        if self.lookup_type == 0 {
            return Err(VorbisError::BadPacket);
        }
        let mut last = 0.0f32;
        if self.lookup_type == 1 {
            let mut divisor = 1usize;
            for slot in out.iter_mut().take(self.dimensions) {
                let offset = (entry / divisor) % self.lookup_count;
                let mut value = self.minimum + self.delta * self.lookup_values[offset] as f32;
                if self.sequence_p {
                    value += last;
                }
                *slot = value;
                last = value;
                divisor *= self.lookup_count;
            }
        } else {
            for (j, slot) in out.iter_mut().take(self.dimensions).enumerate() {
                let offset = entry * self.dimensions + j;
                let mut value = self.minimum + self.delta * self.lookup_values[offset] as f32;
                if self.sequence_p {
                    value += last;
                }
                *slot = value;
                last = value;
            }
        }
        Ok(())
    }
}

fn parse_codebook(br: &mut BitReader) -> Result<Codebook, VorbisError> {
    if br.read(24)? != 0x56_43_42 {
        return Err(VorbisError::BadHeader);
    }
    let dimensions = br.read(16)? as usize;
    let entries = br.read(24)? as usize;
    if dimensions == 0 || entries == 0 || entries > 1 << 24 {
        return Err(VorbisError::BadHeader);
    }
    let mut lengths = vec![0u8; entries];
    if br.read_bool()? {
        // Ordered lengths.
        let mut current_length = br.read(5)? as u8 + 1;
        let mut current_entry = 0usize;
        while current_entry < entries {
            let number = br.read(ilog((entries - current_entry) as u32))? as usize;
            if current_entry + number > entries {
                return Err(VorbisError::BadHeader);
            }
            for slot in lengths.iter_mut().skip(current_entry).take(number) {
                *slot = current_length;
            }
            current_entry += number;
            current_length += 1;
            if current_length > 32 {
                return Err(VorbisError::BadHeader);
            }
        }
    } else if br.read_bool()? {
        // Sparse.
        for slot in lengths.iter_mut() {
            if br.read_bool()? {
                *slot = br.read(5)? as u8 + 1;
            }
        }
    } else {
        for slot in lengths.iter_mut() {
            *slot = br.read(5)? as u8 + 1;
        }
    }
    let lookup_type = br.read(4)?;
    let (minimum, delta, sequence_p, lookup_values, lookup_count) = if lookup_type == 0 {
        (0.0, 0.0, false, Vec::new(), 0)
    } else if lookup_type == 1 || lookup_type == 2 {
        let minimum = float32_unpack(br.read(32)?);
        let delta = float32_unpack(br.read(32)?);
        let value_bits = br.read(4)? + 1;
        let sequence_p = br.read_bool()?;
        let count = if lookup_type == 1 {
            lookup1_values(entries as u32, dimensions as u32) as usize
        } else {
            entries * dimensions
        };
        if count > 1 << 24 {
            return Err(VorbisError::BadHeader);
        }
        let mut values = Vec::with_capacity(count);
        for _ in 0..count {
            values.push(br.read(value_bits)?);
        }
        (minimum, delta, sequence_p, values, count)
    } else {
        return Err(VorbisError::BadHeader);
    };
    let lookup_count = if lookup_type == 1 { lookup_count } else { 0 };
    let mut book = Codebook {
        dimensions,
        entries,
        lengths,
        lookup_type,
        minimum,
        delta,
        sequence_p,
        lookup_values,
        lookup_count,
        tree: Vec::new(),
    };
    book.build_tree()?;
    Ok(book)
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
enum Floor {
    Type0 {
        order: usize,
        books: Vec<usize>,
        amplitude_bits: u32,
    },
    Type1 {
        partitions: usize,
        partition_class: Vec<usize>,
        class_dim: Vec<usize>,
        class_subclasses: Vec<usize>,
        class_masterbooks: Vec<i32>,
        subclass_books: Vec<Vec<i32>>,
        multiplier: usize,
        rangebits: u32,
        x_list: Vec<i32>,
        values: usize,
    },
}

fn parse_floor(br: &mut BitReader, codebooks: usize) -> Result<Floor, VorbisError> {
    match br.read(16)? {
        0 => {
            let order = br.read(8)? as usize;
            let _rate = br.read(16)?;
            let _bark_map_size = br.read(16)?;
            let amplitude_bits = br.read(8)?;
            let _amplitude_offset = br.read(8)?;
            let number_of_books = br.read(4)? as usize + 1;
            let mut books = Vec::new();
            for _ in 0..number_of_books {
                let book = br.read(8)? as usize;
                if book >= codebooks {
                    return Err(VorbisError::BadHeader);
                }
                books.push(book);
            }
            Ok(Floor::Type0 {
                order,
                books,
                amplitude_bits,
            })
        }
        1 => {
            let partitions = br.read(5)? as usize;
            let mut partition_class = Vec::new();
            let mut maximum_class = 0usize;
            for _ in 0..partitions {
                let class = br.read(4)? as usize;
                maximum_class = maximum_class.max(class);
                partition_class.push(class);
            }
            let mut class_dim = vec![0usize; maximum_class + 1];
            let mut class_subclasses = vec![0usize; maximum_class + 1];
            let mut class_masterbooks = vec![-1i32; maximum_class + 1];
            let mut subclass_books = vec![Vec::new(); maximum_class + 1];
            for class in 0..=maximum_class {
                class_dim[class] = br.read(3)? as usize + 1;
                class_subclasses[class] = br.read(2)? as usize;
                if class_subclasses[class] != 0 {
                    let book = br.read(8)? as i32;
                    if book as usize >= codebooks {
                        return Err(VorbisError::BadHeader);
                    }
                    class_masterbooks[class] = book;
                }
                let mut books = Vec::new();
                for _ in 0..(1usize << class_subclasses[class]) {
                    let book = br.read(8)? as i32 - 1;
                    if book >= codebooks as i32 {
                        return Err(VorbisError::BadHeader);
                    }
                    books.push(book);
                }
                subclass_books[class] = books;
            }
            let multiplier = br.read(2)? as usize + 1;
            let rangebits = br.read(4)?;
            let mut x_list = vec![0i32, 1i32 << rangebits];
            let mut values = 2usize;
            for &class in &partition_class {
                for _ in 0..class_dim[class] {
                    x_list.push(br.read(rangebits)? as i32);
                    values += 1;
                }
            }
            Ok(Floor::Type1 {
                partitions,
                partition_class,
                class_dim,
                class_subclasses,
                class_masterbooks,
                subclass_books,
                multiplier,
                rangebits,
                x_list,
                values,
            })
        }
        _ => Err(VorbisError::BadHeader),
    }
}

#[derive(Clone, Debug)]
struct Residue {
    residue_type: u32,
    begin: usize,
    end: usize,
    partition_size: usize,
    classifications: usize,
    classbook: usize,
    books: Vec<Vec<i32>>,
}

fn parse_residue(br: &mut BitReader, codebooks: usize) -> Result<Residue, VorbisError> {
    let residue_type = br.read(16)?;
    if residue_type > 2 {
        return Err(VorbisError::BadHeader);
    }
    let begin = br.read(24)? as usize;
    let end = br.read(24)? as usize;
    let partition_size = br.read(24)? as usize + 1;
    let classifications = br.read(6)? as usize + 1;
    let classbook = br.read(8)? as usize;
    if classbook >= codebooks {
        return Err(VorbisError::BadHeader);
    }
    let mut cascade = vec![0u32; classifications];
    for slot in cascade.iter_mut() {
        let low = br.read(3)?;
        let high = if br.read_bool()? { br.read(5)? } else { 0 };
        *slot = (high << 3) | low;
    }
    let mut books = vec![vec![-1i32; 8]; classifications];
    for (class, &bits) in cascade.iter().enumerate() {
        for (stage, slot) in books[class].iter_mut().enumerate() {
            if bits & (1 << stage) != 0 {
                let book = br.read(8)? as i32;
                if book as usize >= codebooks {
                    return Err(VorbisError::BadHeader);
                }
                *slot = book;
            }
        }
    }
    Ok(Residue {
        residue_type,
        begin,
        end,
        partition_size,
        classifications,
        classbook,
        books,
    })
}

#[derive(Clone, Debug)]
struct Mapping {
    submaps: usize,
    coupling: Vec<(usize, usize)>,
    mux: Vec<usize>,
    submap_floor: Vec<usize>,
    submap_residue: Vec<usize>,
}

fn parse_mapping(
    br: &mut BitReader,
    channels: usize,
    floors: usize,
    residues: usize,
) -> Result<Mapping, VorbisError> {
    if br.read(16)? != 0 {
        return Err(VorbisError::BadHeader);
    }
    let submaps = if br.read_bool()? {
        br.read(4)? as usize + 1
    } else {
        1
    };
    let mut coupling = Vec::new();
    if br.read_bool()? {
        let steps = br.read(8)? as usize + 1;
        let bits = ilog(channels.saturating_sub(1) as u32);
        for _ in 0..steps {
            let magnitude = br.read(bits)? as usize;
            let angle = br.read(bits)? as usize;
            if magnitude >= channels || angle >= channels || magnitude == angle {
                return Err(VorbisError::BadHeader);
            }
            coupling.push((magnitude, angle));
        }
    }
    if br.read(2)? != 0 {
        return Err(VorbisError::BadHeader);
    }
    let mut mux = vec![0usize; channels];
    if submaps > 1 {
        for slot in mux.iter_mut() {
            *slot = br.read(4)? as usize;
            if *slot >= submaps {
                return Err(VorbisError::BadHeader);
            }
        }
    }
    let mut submap_floor = Vec::new();
    let mut submap_residue = Vec::new();
    for _ in 0..submaps {
        let _time_config = br.read(8)?;
        let floor = br.read(8)? as usize;
        let residue = br.read(8)? as usize;
        if floor >= floors || residue >= residues {
            return Err(VorbisError::BadHeader);
        }
        submap_floor.push(floor);
        submap_residue.push(residue);
    }
    Ok(Mapping {
        submaps,
        coupling,
        mux,
        submap_floor,
        submap_residue,
    })
}

#[derive(Clone, Copy, Debug)]
struct Mode {
    blockflag: bool,
    mapping: usize,
}

struct Setup {
    codebooks: Vec<Codebook>,
    floors: Vec<Floor>,
    residues: Vec<Residue>,
    mappings: Vec<Mapping>,
    modes: Vec<Mode>,
}

fn parse_setup(packet: &[u8], channels: usize) -> Result<Setup, VorbisError> {
    let mut br = BitReader::new(packet);
    if br.read(8)? != 5 || packet.get(1..7) != Some(b"vorbis".as_slice()) {
        return Err(VorbisError::BadMagic);
    }
    br.pos = 7 * 8;
    let codebook_count = br.read(8)? as usize + 1;
    let mut codebooks = Vec::new();
    for _ in 0..codebook_count {
        codebooks.push(parse_codebook(&mut br)?);
    }
    let time_count = br.read(6)? as usize + 1;
    for _ in 0..time_count {
        if br.read(16)? != 0 {
            return Err(VorbisError::BadHeader);
        }
    }
    let floor_count = br.read(6)? as usize + 1;
    let mut floors = Vec::new();
    for _ in 0..floor_count {
        floors.push(parse_floor(&mut br, codebook_count)?);
    }
    let residue_count = br.read(6)? as usize + 1;
    let mut residues = Vec::new();
    for _ in 0..residue_count {
        residues.push(parse_residue(&mut br, codebook_count)?);
    }
    let mapping_count = br.read(6)? as usize + 1;
    let mut mappings = Vec::new();
    for _ in 0..mapping_count {
        mappings.push(parse_mapping(
            &mut br,
            channels,
            floor_count,
            residue_count,
        )?);
    }
    let mode_count = br.read(6)? as usize + 1;
    let mut modes = Vec::new();
    for _ in 0..mode_count {
        let blockflag = br.read_bool()?;
        let _window_type = br.read(16)?;
        let _transform_type = br.read(16)?;
        let mapping = br.read(8)? as usize;
        if mapping >= mapping_count {
            return Err(VorbisError::BadHeader);
        }
        modes.push(Mode { blockflag, mapping });
    }
    if !br.read_bool()? {
        return Err(VorbisError::BadHeader);
    }
    Ok(Setup {
        codebooks,
        floors,
        residues,
        mappings,
        modes,
    })
}

fn render_point(x0: i32, y0: i32, x1: i32, y1: i32, x: i32) -> i32 {
    let dy = y1 - y0;
    let adx = x1 - x0;
    if adx == 0 {
        return y0;
    }
    let err = dy.abs() * (x - x0);
    let off = err / adx;
    if dy < 0 { y0 - off } else { y0 + off }
}

fn render_line(x0: i32, y0: i32, x1: i32, y1: i32, out: &mut [i32]) {
    let dy = y1 - y0;
    let adx = x1 - x0;
    if adx <= 0 {
        return;
    }
    let ady = dy.abs();
    let base = dy / adx;
    let sy = if dy < 0 { base - 1 } else { base + 1 };
    let ady = ady - base.abs() * adx;
    let mut err = 0i32;
    let mut y = y0;
    for x in x0..x1 {
        if x >= 0 && (x as usize) < out.len() {
            out[x as usize] = y;
        }
        err += ady;
        if err >= adx {
            err -= adx;
            y += sy;
        } else {
            y += base;
        }
    }
}

fn inverse_db(y: i32) -> f32 {
    // floor1_inverse_dB table (spec 10.1): geometric from
    // 1.0649863e-07 at y=0 to 1.0 at y=255.
    let v = (y - 255) as f32 * 0.062_962;
    exp_approx(v)
}

fn exp_approx(x: f32) -> f32 {
    // no_std exp via range reduction; accuracy ample for
    // floor amplitudes (validated differentially).
    let k = (x / core::f32::consts::LN_2) as i32;
    let r = x - k as f32 * core::f32::consts::LN_2;
    let mut sum = 1.0f32;
    let mut term = 1.0f32;
    for i in 1..16 {
        term *= r / i as f32;
        sum += term;
    }
    let mut scale = 1.0f32;
    let mut e = k;
    while e > 0 {
        scale *= 2.0;
        e -= 1;
    }
    while e < 0 {
        scale /= 2.0;
        e += 1;
    }
    sum * scale
}

fn sin_approx(x: f32) -> f32 {
    // f64 range reduction: IMDCT arguments reach thousands
    // of radians, where f32 subtraction destroys phase.
    let pi = core::f64::consts::PI;
    let mut v = x as f64 % (2.0 * pi);
    if v > pi {
        v -= 2.0 * pi;
    } else if v < -pi {
        v += 2.0 * pi;
    }
    if v > pi / 2.0 {
        v = pi - v;
    } else if v < -pi / 2.0 {
        v = -pi - v;
    }
    let x2 = v * v;
    (v * (1.0
        + x2 * (-1.0 / 6.0
            + x2 * (1.0 / 120.0
                + x2 * (-1.0 / 5040.0
                    + x2 * (1.0 / 362_880.0
                        + x2 * (-1.0 / 39_916_800.0 + x2 / 6_227_020_800.0))))))) as f32
}

fn cos_approx(x: f32) -> f32 {
    sin_approx(x + core::f32::consts::FRAC_PI_2)
}

/// Decode one floor curve of length n/2. Returns nonzero flag.
fn decode_floor(
    floor: &Floor,
    setup: &Setup,
    br: &mut BitReader,
    n: usize,
    out: &mut [f32],
) -> Result<bool, VorbisError> {
    match floor {
        Floor::Type0 { .. } => Err(VorbisError::Unsupported),
        Floor::Type1 {
            partitions,
            partition_class,
            class_dim,
            class_subclasses,
            class_masterbooks,
            subclass_books,
            multiplier,
            x_list,
            values,
            ..
        } => {
            for slot in out.iter_mut() {
                *slot = 0.0;
            }
            if !br.read_bool()? {
                return Ok(false);
            }
            let range = [256i32, 128, 86, 64][multiplier - 1];
            let y_bits = ilog((range - 1) as u32);
            let mut y = vec![0i32; *values];
            y[0] = br.read(y_bits)? as i32;
            y[1] = br.read(y_bits)? as i32;
            let mut offset = 2usize;
            for &class in partition_class.iter().take(*partitions) {
                let cdim = class_dim[class];
                let cbits = class_subclasses[class];
                let csub = (1usize << cbits) - 1;
                let mut cval = 0usize;
                if cbits > 0 {
                    let book = class_masterbooks[class];
                    if book < 0 {
                        return Err(VorbisError::BadHeader);
                    }
                    cval = setup.codebooks[book as usize].decode_scalar(br)?;
                }
                for j in 0..cdim {
                    let book = subclass_books[class][cval & csub];
                    cval >>= cbits;
                    y[offset + j] = if book >= 0 {
                        setup.codebooks[book as usize].decode_scalar(br)? as i32
                    } else {
                        0
                    };
                }
                offset += cdim;
            }
            // Step 1: final Y values.
            let mut final_y = vec![0i32; *values];
            let mut step2 = vec![false; *values];
            final_y[0] = y[0];
            final_y[1] = y[1];
            step2[0] = true;
            step2[1] = true;
            for i in 2..*values {
                let mut low = 0usize;
                let mut high = 1usize;
                for j in 0..i {
                    if x_list[j] < x_list[i] && x_list[j] > x_list[low] {
                        low = j;
                    }
                    if x_list[j] > x_list[i]
                        && (x_list[high] <= x_list[i] || x_list[j] < x_list[high])
                    {
                        high = j;
                    }
                }
                let predicted = render_point(
                    x_list[low],
                    final_y[low],
                    x_list[high],
                    final_y[high],
                    x_list[i],
                );
                let val = y[i];
                let highroom = range - predicted;
                let lowroom = predicted;
                let room = if highroom < lowroom {
                    highroom * 2
                } else {
                    lowroom * 2
                };
                if val != 0 {
                    step2[low] = true;
                    step2[high] = true;
                    step2[i] = true;
                    final_y[i] = if val >= room {
                        if highroom > lowroom {
                            val - lowroom + predicted
                        } else {
                            predicted - val + highroom - 1
                        }
                    } else if val % 2 == 1 {
                        predicted - (val + 1) / 2
                    } else {
                        predicted + val / 2
                    };
                } else {
                    final_y[i] = predicted;
                }
            }
            // Step 2: sort by X and render lines.
            let mut order: Vec<usize> = (0..*values).collect();
            order.sort_by_key(|&i| x_list[i]);
            let half = n / 2;
            let mut curve = vec![0i32; half];
            let mut lx = 0i32;
            let mut ly = final_y[order[0]] * *multiplier as i32;
            let mut hx = 0i32;
            let mut hy = ly;
            for &idx in order.iter().skip(1) {
                if step2[idx] {
                    hy = final_y[idx] * *multiplier as i32;
                    hx = x_list[idx];
                    render_line(lx, ly, hx, hy, &mut curve);
                    lx = hx;
                    ly = hy;
                }
            }
            if hx < half as i32 {
                render_line(hx, hy, half as i32, hy, &mut curve);
            }
            for (slot, &v) in out.iter_mut().zip(curve.iter()) {
                *slot = inverse_db(v.clamp(0, 255));
            }
            Ok(true)
        }
    }
}

fn decode_residue_vector(
    book: &Codebook,
    br: &mut BitReader,
    out: &mut [f32],
    residue_type: u32,
) -> Result<(), VorbisError> {
    let n = out.len();
    let dim = book.dimensions;
    if dim == 0 || n == 0 {
        return Ok(());
    }
    let mut vec_buf = vec![0.0f32; dim];
    if residue_type == 0 {
        let step = n / dim;
        for s in 0..step {
            book.decode_vector(br, &mut vec_buf)?;
            for (j, &v) in vec_buf.iter().enumerate() {
                out[s + j * step] += v;
            }
        }
    } else {
        let mut pos = 0;
        while pos < n {
            book.decode_vector(br, &mut vec_buf)?;
            for &v in vec_buf.iter() {
                if pos < n {
                    out[pos] += v;
                    pos += 1;
                }
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn decode_residue(
    residue: &Residue,
    setup: &Setup,
    br: &mut BitReader,
    n: usize,
    channels: &mut [Vec<f32>],
    do_not_decode: &[bool],
    channel_count: usize,
) -> Result<(), VorbisError> {
    let ch = channels.len();
    let actual_size = if residue.residue_type == 2 {
        n / 2 * channel_count
    } else {
        n / 2
    };
    let limit_begin = residue.begin.min(actual_size);
    let limit_end = residue.end.min(actual_size);
    if limit_end <= limit_begin {
        return Ok(());
    }
    let n_to_read = limit_end - limit_begin;
    let partitions_to_read = n_to_read / residue.partition_size;
    if partitions_to_read == 0 {
        return Ok(());
    }
    let classbook = &setup.codebooks[residue.classbook];
    let classwords = classbook.dimensions.max(1);
    let mut classifications = vec![vec![0usize; partitions_to_read]; ch];
    // Spec order: classification words for a group are read
    // during stage 0, immediately before that group's stage 0
    // residue decode. Reading all classifications first would
    // desync the packet.
    for stage in 0..8 {
        let mut partition_count = 0usize;
        while partition_count < partitions_to_read {
            if stage == 0 {
                for (channel, class_row) in classifications.iter_mut().enumerate() {
                    if residue.residue_type == 2 && channel > 0 {
                        continue;
                    }
                    if !do_not_decode[channel] {
                        let mut temp = classbook.decode_scalar(br)?;
                        for j in (0..classwords).rev() {
                            if partition_count + j < partitions_to_read {
                                class_row[partition_count + j] = temp % residue.classifications;
                            }
                            temp /= residue.classifications;
                        }
                    }
                }
            }
            for j in 0..classwords {
                let i = partition_count + j;
                if i >= partitions_to_read {
                    break;
                }
                for channel in 0..ch {
                    if residue.residue_type == 2 && channel > 0 {
                        continue;
                    }
                    if do_not_decode[channel] {
                        continue;
                    }
                    let class = classifications[channel][i];
                    let book_index = residue.books[class][stage];
                    if book_index >= 0 {
                        let book = &setup.codebooks[book_index as usize];
                        let start = limit_begin + i * residue.partition_size;
                        let target = if residue.residue_type == 2 {
                            0
                        } else {
                            channel
                        };
                        let end = (start + residue.partition_size).min(channels[target].len());
                        if start < end {
                            let mut slice = channels[target][start..end].to_vec();
                            let vtype = if residue.residue_type == 2 {
                                1
                            } else {
                                residue.residue_type
                            };
                            decode_residue_vector(book, br, &mut slice, vtype)?;
                            channels[target][start..end].copy_from_slice(&slice);
                        }
                    }
                }
            }
            partition_count += classwords;
        }
    }
    Ok(())
}

fn vorbis_window(i: usize, n: usize, prev_n: usize, next_n: usize) -> f32 {
    let pi = core::f32::consts::PI;
    let left_width = n.min(prev_n) / 2;
    let left_start = n / 4 - left_width / 2;
    let right_width = n.min(next_n) / 2;
    let right_start = 3 * n / 4 - right_width / 2;
    if i < left_start {
        0.0
    } else if i < left_start + left_width {
        let x = (i - left_start) as f32 + 0.5;
        let s = sin_approx(x / left_width as f32 * pi / 2.0);
        sin_approx(pi / 2.0 * s * s)
    } else if i < right_start {
        1.0
    } else if i < right_start + right_width {
        let x = (i - right_start) as f32 + 0.5;
        let s = sin_approx(x / right_width as f32 * pi / 2.0);
        cos_approx(pi / 2.0 * s * s)
    } else {
        0.0
    }
}

/// Precomputed FFT-based IMDCT plan for a power-of-two
/// Vorbis block size `n` (`n >= 64`).
///
/// Reduces the unscaled Vorbis inverse MDCT (spec 4.3.7)
/// from O(n²) with per-term software trig to an O(n log n)
/// complex FFT of length `n / 4` using precomputed twiddles.
struct ImdctPlan {
    n: usize,
    m: usize,
    bitrev: Vec<usize>,
    /// Pre-twiddle factors for k = 0..m: exp(i * pi / (2m) * (k + 0.25))
    pre: Vec<(f32, f32)>,
    /// Post-twiddle factors for q = 0..m: exp(i * pi / (2m) * q)
    post: Vec<(f32, f32)>,
    /// Stage twiddle factors: `stage_twiddles[s][j]` for
    /// butterfly half-size `1 << s`, offset `j`.
    stage_twiddles: Vec<Vec<(f32, f32)>>,
}

impl ImdctPlan {
    fn new(n: usize) -> Self {
        let m = n / 4;
        let bits = m.trailing_zeros();
        let bitrev: Vec<usize> = (0..m)
            .map(|i| {
                if bits == 0 {
                    0
                } else {
                    i.reverse_bits() >> (usize::BITS - bits)
                }
            })
            .collect();
        let pi = core::f64::consts::PI;
        let pre: Vec<(f32, f32)> = (0..m)
            .map(|k| {
                let angle = pi / (2.0 * m as f64) * (k as f64 + 0.25);
                (cos_f64(angle) as f32, sin_f64(angle) as f32)
            })
            .collect();
        let post: Vec<(f32, f32)> = (0..m)
            .map(|q| {
                let angle = pi / (2.0 * m as f64) * q as f64;
                (cos_f64(angle) as f32, sin_f64(angle) as f32)
            })
            .collect();
        let mut stage_twiddles = Vec::new();
        let mut half = 1usize;
        while half < m {
            let step = half * 2;
            let row: Vec<(f32, f32)> = (0..half)
                .map(|j| {
                    let angle = 2.0 * pi * j as f64 / step as f64;
                    (cos_f64(angle) as f32, sin_f64(angle) as f32)
                })
                .collect();
            stage_twiddles.push(row);
            half = step;
        }
        Self {
            n,
            m,
            bitrev,
            pre,
            post,
            stage_twiddles,
        }
    }

    fn run(&self, spectrum: &[f32], out: &mut [f32]) {
        debug_assert_eq!(out.len(), self.n);
        let m = self.m;
        let n2 = 2 * m;
        // Pre-twiddle and pack even/odd spectrum bins into
        // a length-m complex buffer in bit-reversed order.
        let mut buf = vec![(0.0f32, 0.0f32); m];
        for (k, &rev) in self.bitrev.iter().enumerate() {
            let xr = spectrum[2 * k];
            let xi = -spectrum[n2 - 1 - 2 * k];
            let (pr, pi) = self.pre[k];
            buf[rev] = (xr * pr - xi * pi, xr * pi + xi * pr);
        }
        // Iterative radix-2 Cooley-Tukey FFT (+2pi*q*k/m).
        let mut half = 1usize;
        for row in &self.stage_twiddles {
            let step = half * 2;
            let mut start = 0usize;
            while start < m {
                for (j, &(wr, wi)) in row.iter().enumerate() {
                    let (ar, ai) = buf[start + j];
                    let (br, bi) = buf[start + j + half];
                    let tr = br * wr - bi * wi;
                    let ti = br * wi + bi * wr;
                    buf[start + j] = (ar + tr, ai + ti);
                    buf[start + j + half] = (ar - tr, ai - ti);
                }
                start += step;
            }
            half = step;
        }
        // Post-twiddle into t[0..2m], then unfold symmetry
        // and apply the n/4 Vorbis phase shift.
        let mut t = vec![0.0f32; n2];
        for q in 0..m {
            let (zr, zi) = buf[q];
            let (pr, pi) = self.post[q];
            t[2 * q] = zr * pr - zi * pi;
            t[n2 - 1 - 2 * q] = zr * pi + zi * pr;
        }
        // out[i] = t[i + m] (mod 4m with anti-periodicity):
        //   t[2m + r] = -t[2m - 1 - r]  for 0 <= r < 2m
        //   t[4m + s] = -t[s]           for 0 <= s < m
        for i in 0..m {
            out[i] = t[m + i];
        }
        for r in 0..n2 {
            out[m + r] = -t[n2 - 1 - r];
        }
        for s in 0..m {
            out[3 * m + s] = -t[s];
        }
    }
}

/// High-precision `sin` for one-time IMDCT twiddle setup.
fn sin_f64(x: f64) -> f64 {
    let pi = core::f64::consts::PI;
    let mut v = x % (2.0 * pi);
    if v > pi {
        v -= 2.0 * pi;
    } else if v < -pi {
        v += 2.0 * pi;
    }
    if v > pi / 2.0 {
        v = pi - v;
    } else if v < -pi / 2.0 {
        v = -pi - v;
    }
    let x2 = v * v;
    v * (1.0
        + x2 * (-1.0 / 6.0
            + x2 * (1.0 / 120.0
                + x2 * (-1.0 / 5040.0
                    + x2 * (1.0 / 362_880.0
                        + x2 * (-1.0 / 39_916_800.0
                            + x2 * (1.0 / 6_227_020_800.0
                                + x2 * (-1.0 / 1_307_674_368_000.0
                                    + x2 / 355_687_428_096_000.0))))))))
}

fn cos_f64(x: f64) -> f64 {
    sin_f64(x + core::f64::consts::FRAC_PI_2)
}

#[cfg(test)]
fn imdct_naive(spectrum: &[f32], out: &mut [f32]) {
    let n = out.len();
    let half = n / 2;
    let pi = core::f32::consts::PI;
    for (i, slot) in out.iter_mut().enumerate() {
        let mut sum = 0.0f32;
        let phase_i = i as f32 + 0.5 + n as f32 / 4.0;
        for (k, &x) in spectrum.iter().take(half).enumerate() {
            if x != 0.0 {
                sum += x * cos_approx(2.0 * pi / n as f32 * phase_i * (k as f32 + 0.5));
            }
        }
        *slot = sum;
    }
}

/// Streaming decoder owning parsed Ogg packets.
pub struct VorbisDecoder {
    info: VorbisInfo,
    blocksize: [usize; 2],
    imdct_plans: [ImdctPlan; 2],
    setup: Setup,
    packets: Vec<OggPacket>,
    packet_index: usize,
    /// Overlap-add accumulator per channel, absolute frame
    /// positions starting at `accum_base` (may be negative
    /// for the first block).
    accum: Vec<Vec<f32>>,
    accum_base: i64,
    emitted: u64,
    next_block_start: i64,
    prev_blocksize: Option<usize>,
    pending: Vec<i16>,
    finished: bool,
}

impl VorbisDecoder {
    pub fn new(bytes: &[u8]) -> Result<Self, VorbisError> {
        let mut reader = OggReader::new(bytes);
        let mut packets = Vec::new();
        while let Some(packet) = reader.next_packet()? {
            packets.push(packet);
        }
        if packets.len() < 3 {
            return Err(VorbisError::Truncated);
        }
        let serial = packets[0].stream_serial;
        if packets.iter().any(|p| p.stream_serial != serial) {
            return Err(VorbisError::Unsupported);
        }
        // Identification header.
        let id = &packets[0].data;
        if id.len() < 30 || id[0] != 1 || &id[1..7] != b"vorbis" {
            return Err(VorbisError::BadMagic);
        }
        let channels = id[11] as u32;
        let sample_rate = u32::from_le_bytes(id[12..16].try_into().unwrap());
        if channels == 0 || channels > 2 || sample_rate == 0 {
            return Err(VorbisError::Unsupported);
        }
        let blocksize0 = 1usize << (id[28] & 0x0f);
        let blocksize1 = 1usize << (id[28] >> 4);
        if blocksize0 < 64 || blocksize1 < blocksize0 || blocksize1 > 8192 {
            return Err(VorbisError::BadHeader);
        }
        // Comment header.
        let comment = &packets[1].data;
        if comment.len() < 7 || comment[0] != 3 || &comment[1..7] != b"vorbis" {
            return Err(VorbisError::BadMagic);
        }
        let setup = parse_setup(&packets[2].data, channels as usize)?;
        let total_frames = packets
            .iter()
            .rev()
            .find(|p| p.granule != u64::MAX)
            .map(|p| p.granule);
        Ok(Self {
            info: VorbisInfo {
                channels,
                sample_rate,
                total_frames,
            },
            blocksize: [blocksize0, blocksize1],
            imdct_plans: [ImdctPlan::new(blocksize0), ImdctPlan::new(blocksize1)],
            setup,
            packets,
            packet_index: 3,
            accum: vec![Vec::new(); channels as usize],
            accum_base: -(blocksize1 as i64) / 2,
            emitted: 0,
            next_block_start: 0,
            prev_blocksize: None,
            pending: Vec::new(),
            finished: false,
        })
    }

    pub fn info(&self) -> VorbisInfo {
        self.info
    }

    fn reset(&mut self) {
        self.packet_index = 3;
        self.accum = vec![Vec::new(); self.info.channels as usize];
        self.accum_base = -(self.blocksize[1] as i64) / 2;
        self.emitted = 0;
        self.next_block_start = 0;
        self.prev_blocksize = None;
        self.pending.clear();
        self.finished = false;
    }

    fn decode_packet(&mut self, packet: &[u8]) -> Result<(), VorbisError> {
        let channels = self.info.channels as usize;
        let mut br = BitReader::new(packet);
        if br.read_bool()? {
            return Err(VorbisError::BadPacket);
        }
        let mode_bits = ilog((self.setup.modes.len() - 1) as u32);
        let mode_index = br.read(mode_bits)? as usize;
        if mode_index >= self.setup.modes.len() {
            return Err(VorbisError::BadPacket);
        }
        let mode = self.setup.modes[mode_index];
        let n = self.blocksize[mode.blockflag as usize];
        let (prev_flag, next_flag) = if mode.blockflag {
            (br.read_bool()?, br.read_bool()?)
        } else {
            (false, false)
        };
        let prev_n = if mode.blockflag && !prev_flag {
            self.blocksize[0]
        } else {
            n
        };
        let next_n = if mode.blockflag && !next_flag {
            self.blocksize[0]
        } else {
            n
        };
        let mapping = &self.setup.mappings[mode.mapping];
        // Floor decode per channel.
        let mut floors: Vec<Vec<f32>> = Vec::new();
        let mut nonzero = vec![false; channels];
        for channel in 0..channels {
            let submap = mapping.mux[channel];
            let floor = &self.setup.floors[mapping.submap_floor[submap]];
            let mut curve = vec![0.0f32; n / 2];
            nonzero[channel] = decode_floor(floor, &self.setup, &mut br, n, &mut curve)?;
            floors.push(curve);
        }
        // Coupling nonzero propagation, reverse order.
        for &(magnitude, angle) in mapping.coupling.iter().rev() {
            if nonzero[magnitude] || nonzero[angle] {
                nonzero[magnitude] = true;
                nonzero[angle] = true;
            }
        }
        // Residue per submap.
        let mut residue: Vec<Vec<f32>> = vec![vec![0.0; n / 2]; channels];
        for submap in 0..mapping.submaps {
            let residue_cfg = &self.setup.residues[mapping.submap_residue[submap]];
            if residue_cfg.residue_type == 2 {
                let mut combined = vec![vec![0.0f32; n / 2 * channels]];
                let do_not = [nonzero.iter().all(|&v| !v)];
                decode_residue(
                    residue_cfg,
                    &self.setup,
                    &mut br,
                    n,
                    &mut combined,
                    &do_not,
                    channels,
                )?;
                for channel in 0..channels {
                    for i in 0..n / 2 {
                        residue[channel][i] = combined[0][i * channels + channel];
                    }
                }
            } else {
                let members: Vec<usize> = (0..channels)
                    .filter(|&c| mapping.mux[c] == submap)
                    .collect();
                let mut buffers: Vec<Vec<f32>> =
                    members.iter().map(|&c| residue[c].clone()).collect();
                let do_not: Vec<bool> = members.iter().map(|&c| !nonzero[c]).collect();
                decode_residue(
                    residue_cfg,
                    &self.setup,
                    &mut br,
                    n,
                    &mut buffers,
                    &do_not,
                    channels,
                )?;
                for (idx, &c) in members.iter().enumerate() {
                    residue[c] = buffers[idx].clone();
                }
            }
        }
        // Inverse coupling.
        for &(magnitude, angle) in mapping.coupling.iter().rev() {
            for i in 0..n / 2 {
                let m = residue[magnitude][i];
                let a = residue[angle][i];
                let (new_m, new_a) = if m > 0.0 && a > 0.0 {
                    (m, m - a)
                } else if m > 0.0 && a <= 0.0 {
                    (m + a, m)
                } else if m <= 0.0 && a > 0.0 {
                    (m, m + a)
                } else {
                    (m - a, m)
                };
                residue[magnitude][i] = new_m;
                residue[angle][i] = new_a;
            }
        }
        // Dot product, IMDCT, window, overlap-add.
        // Block centers advance by (prev + curr) / 4; the
        // first block is centered at frame zero.
        let center = match self.prev_blocksize {
            None => 0,
            Some(prev) => self.next_block_start + ((prev + n) / 4) as i64,
        };
        let block_start = center - (n as i64) / 2;
        let offset = (block_start - self.accum_base) as usize;
        for channel in 0..channels {
            let mut spectrum = vec![0.0f32; n / 2];
            if nonzero[channel] {
                for i in 0..n / 2 {
                    spectrum[i] = floors[channel][i] * residue[channel][i];
                }
            }
            let mut time = vec![0.0f32; n];
            self.imdct_plans[mode.blockflag as usize].run(&spectrum, &mut time);
            if self.accum[channel].len() < offset + n {
                self.accum[channel].resize(offset + n, 0.0);
            }
            for i in 0..n {
                self.accum[channel][offset + i] += time[i] * vorbis_window(i, n, prev_n, next_n);
            }
        }
        self.prev_blocksize = Some(n);
        self.next_block_start = center;
        // Emit up to this block's center.
        let emit_until = center;
        self.emit_until(emit_until);
        Ok(())
    }

    fn emit_until(&mut self, until: i64) {
        let channels = self.info.channels as usize;
        let total = self.info.total_frames;
        while (self.emitted as i64) < until {
            if let Some(total) = total
                && self.emitted >= total
            {
                break;
            }
            let index = (self.emitted as i64 - self.accum_base) as usize;
            for channel in 0..channels {
                let sample = self.accum[channel].get(index).copied().unwrap_or(0.0);
                let clamped = (sample * 32768.0).clamp(-32768.0, 32767.0);
                self.pending.push(clamped as i16);
            }
            self.emitted += 1;
        }
        // Keep overlap-add memory bounded while preserving
        // room for a short-to-long block transition.
        let keep_from = self.emitted as i64 - self.blocksize[1] as i64;
        if keep_from > self.accum_base {
            let drop = (keep_from - self.accum_base) as usize;
            for ch in &mut self.accum {
                let take = drop.min(ch.len());
                ch.drain(..take);
            }
            self.accum_base += drop as i64;
        }
    }

    fn fill(&mut self) -> Result<(), VorbisError> {
        while self.pending.is_empty() && !self.finished {
            if self.packet_index >= self.packets.len() {
                // Flush accumulator to total or end.
                let until = match self.info.total_frames {
                    Some(total) => total as i64,
                    None => self.accum_base + self.accum[0].len() as i64,
                };
                self.emit_until(until);
                self.finished = true;
                break;
            }
            let packet = self.packets[self.packet_index].data.clone();
            self.packet_index += 1;
            if packet.is_empty() {
                continue;
            }
            self.decode_packet(&packet)?;
        }
        Ok(())
    }

    /// Next interleaved i16 samples; empty at clean end.
    pub fn read(&mut self, max_frames: usize) -> Result<Vec<i16>, VorbisError> {
        let channels = self.info.channels as usize;
        let mut out = Vec::new();
        while out.len() / channels < max_frames {
            if self.pending.is_empty() {
                self.fill()?;
                if self.pending.is_empty() {
                    break;
                }
            }
            let want = (max_frames - out.len() / channels) * channels;
            let take = want.min(self.pending.len());
            out.extend_from_slice(&self.pending[..take]);
            self.pending.drain(..take);
        }
        Ok(out)
    }

    /// Seek to PCM frame, matching vorbisfile seek used
    /// for music looping.
    pub fn seek(&mut self, frame: u64) -> Result<(), VorbisError> {
        if let Some(total) = self.info.total_frames
            && frame > total
        {
            return Err(VorbisError::BadPacket);
        }
        // Seek by redecode from start: simple, exact, and
        // music looping seeks to zero or near it. Granule
        // guided packet skipping is a later optimization.
        self.reset();
        let mut remaining = frame;
        while remaining > 0 {
            let chunk = self.read(remaining.min(4096) as usize)?;
            if chunk.is_empty() {
                break;
            }
            remaining -= (chunk.len() / self.info.channels as usize) as u64;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mono_fixture() -> Vec<u8> {
        // Fixtures are committed base64 text in the check.
        let text = include_str!("../../../harness/checks/vorbis/fixtures/mono.ogg.b64");
        let mut out = Vec::new();
        let mut acc = 0u32;
        let mut bits = 0;
        for ch in text.bytes() {
            let value = match ch {
                b'A'..=b'Z' => ch - b'A',
                b'a'..=b'z' => ch - b'a' + 26,
                b'0'..=b'9' => ch - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => continue,
            };
            acc = (acc << 6) | value as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
            }
        }
        out
    }

    #[test]
    fn header_faults_are_values() {
        assert!(matches!(
            VorbisDecoder::new(b""),
            Err(VorbisError::Truncated)
        ));
        assert!(matches!(
            VorbisDecoder::new(b"not ogg, padded to a page header length...."),
            Err(VorbisError::BadMagic)
        ));
        assert!(matches!(
            VorbisDecoder::new(&mono_fixture()[..200]),
            Err(VorbisError::Truncated)
        ));
    }

    #[test]
    fn decode_seek_and_loop_shape() {
        let mono = mono_fixture();
        let mut decoder = VorbisDecoder::new(&mono).unwrap();
        let info = decoder.info();
        assert_eq!(info.channels, 1);
        assert_eq!(info.sample_rate, 22050);
        assert_eq!(info.total_frames, Some(11025));
        let all = decoder.read(20000).unwrap();
        assert_eq!(all.len(), 11025);
        assert!(decoder.read(16).unwrap().is_empty());
        // Seek back to start (music loop) reproduces PCM.
        decoder.seek(0).unwrap();
        let again = decoder.read(20000).unwrap();
        assert_eq!(all, again);
        // Seek into the middle lands on the same samples.
        decoder.seek(5000).unwrap();
        let tail = decoder.read(100).unwrap();
        assert_eq!(tail.as_slice(), &all[5000..5100]);
        assert!(matches!(decoder.seek(99999), Err(VorbisError::BadPacket)));
    }

    #[test]
    fn fft_imdct_matches_naive() {
        for &n in &[64usize, 256, 2048] {
            let half = n / 2;
            let mut spectrum = vec![0.0f32; half];
            for (k, slot) in spectrum.iter_mut().enumerate() {
                // Deterministic pseudo-spectrum spanning low and high bins.
                let phase = (k as f32 * 1.618_034 + 0.37) % 1.0 - 0.5;
                *slot = phase / (1.0 + (k as f32 / half as f32) * 3.0);
            }
            let mut expected = vec![0.0f32; n];
            let mut actual = vec![0.0f32; n];
            imdct_naive(&spectrum, &mut expected);
            ImdctPlan::new(n).run(&spectrum, &mut actual);
            let max_err = expected
                .iter()
                .zip(actual.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_err < 1e-2,
                "n={n}: FFT IMDCT diverged from naive by {max_err}"
            );
        }
    }
}
