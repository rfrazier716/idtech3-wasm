//! RoQ cinematic decoder (Emscripten removal E2.2).
//!
//! Behavior contract is `engine/code/client/cl_cin.c`: chunk
//! walk, codebook, quad decode with motion compensation, YUV
//! to RGBA, and DPCM audio, producing frames and PCM as values.
//! The runtime cinematic player owns handles, timing, and
//! extents; this module owns only the format.
//!
//! Coverage today is UNKNOWN and the harness pack has no
//! `.roq`, so this decoder lands check-first: synthetic
//! fixtures with known pixels, fault cases for truncated and
//! malformed chunks, and a differential check against the C
//! decoder before `cl_cin.c` leaves the build.
//!
//! C quirks preserved where guest-visible:
//! - The codebook chroma bytes are read as `cr` then `cb` and
//!   passed to `yuv_to_rgb24(y, u, v)` in that order, so the
//!   first chroma byte is U (`cl_cin.c` decodeCodeBook).
//! - Frames decode into alternating buffers. A skip code
//!   leaves the current buffer untouched, which holds the
//!   frame from two frames ago, not the previous frame
//!   (`blitVQQuad32fs` code 0, `RoQInterrupt` buffer parity).
//!   Motion compensation copies from the other buffer.
//! - Chunk payload size is 24 bits; the fourth size byte is
//!   ignored, and payloads over 65536 bytes end playback in C
//!   (`RoQInterrupt`), here a `BadChunk` value.
//! - Mono sound decodes to duplicated stereo pairs
//!   (`RllDecodeMonoToStereo`). The C submission passes
//!   `channels` 1 to `S_RawSamples` for that buffer; what the
//!   player submits is the player slice's call, this module
//!   returns the decoded buffer as stereo.

use alloc::borrow::Cow;
use alloc::vec;
use alloc::vec::Vec;

/// Why a RoQ stream cannot be decoded. Malformed input is a
/// value, never a panic: guests supply these files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoqError {
    /// Not a RoQ stream (bad signature or chunk id).
    BadMagic,
    /// Stream ends inside a chunk header or payload.
    Truncated,
    /// Chunk declares sizes the format forbids.
    BadChunk,
    /// Video dimensions missing or out of range.
    BadDimensions,
}

/// One decoded video frame with the audio that accompanied it.
/// `rgba` is `width * height * 4`, row-major, top row first.
/// `pcm` is interleaved 16-bit samples at `sample_rate`,
/// `channels` wide; empty when the frame carried no audio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoqFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub pcm: Vec<i16>,
    pub channels: u32,
    pub sample_rate: u32,
}

const ROQ_QUAD_INFO: u16 = 0x1001;
const ROQ_CODEBOOK: u16 = 0x1002;
const ROQ_QUAD_VQ: u16 = 0x1011;
const ROQ_QUAD_JPEG: u16 = 0x1012;
const ROQ_QUAD_HANG: u16 = 0x1013;
const ROQ_PACKET: u16 = 0x1030;
const ZA_SOUND_MONO: u16 = 0x1020;
const ZA_SOUND_STEREO: u16 = 0x1021;
const ROQ_SIGNATURE: u16 = 0x1084;

/// C stops playback on a larger chunk (`RoQInterrupt`).
const MAX_CHUNK_PAYLOAD: usize = 65536;
/// C decodes into a fixed 512x512 double buffer; valid RoQ
/// cinematics are at most that. The cap here is looser, only
/// bounding allocation from a hostile header.
const MAX_PIXELS: usize = 1024 * 1024;
const SAMPLE_RATE: u32 = 22050;

/// YUV conversion tables, built exactly as `ROQ_GenYUVTables`
/// builds them, float constants and truncation included.
struct YuvTables {
    yy: [i32; 256],
    ub: [i32; 256],
    ug: [i32; 256],
    vg: [i32; 256],
    vr: [i32; 256],
}

impl YuvTables {
    fn new() -> Self {
        let t_ub = (1.77200f32 / 2.0) * 64.0 + 0.5;
        let t_vr = (1.40200f32 / 2.0) * 64.0 + 0.5;
        let t_ug = (0.34414f32 / 2.0) * 64.0 + 0.5;
        let t_vg = (0.71414f32 / 2.0) * 64.0 + 0.5;
        let mut tables = YuvTables {
            yy: [0; 256],
            ub: [0; 256],
            ug: [0; 256],
            vg: [0; 256],
            vr: [0; 256],
        };
        for i in 0..256 {
            let x = (2 * i as i32 - 255) as f32;
            tables.ub[i] = (t_ub * x + 32.0) as i32;
            tables.vr[i] = (t_vr * x + 32.0) as i32;
            tables.ug[i] = (-t_ug * x) as i32;
            tables.vg[i] = (-t_vg * x + 32.0) as i32;
            tables.yy[i] = ((i as i32) << 6) | ((i as i32) >> 2);
        }
        tables
    }

    /// `yuv_to_rgb24`: RGBA bytes packed little-endian in C,
    /// returned here as a byte array in R, G, B, A order.
    fn pixel(&self, y: u8, u: u8, v: u8) -> [u8; 4] {
        let yy = self.yy[y as usize];
        let r = ((yy + self.vr[v as usize]) >> 6).clamp(0, 255);
        let g = ((yy + self.ug[u as usize] + self.vg[v as usize]) >> 6).clamp(0, 255);
        let b = ((yy + self.ub[u as usize]) >> 6).clamp(0, 255);
        [r as u8, g as u8, b as u8, 255]
    }
}

/// DPCM delta table (`RllSetupTable`): `z*z` below 128,
/// `-(z-128)^2` at and above.
fn dpcm_delta(byte: u8) -> i32 {
    let z = i32::from(byte & 0x7f);
    if byte < 128 { z * z } else { -(z * z) }
}

/// Streaming RoQ decoder over borrowed file bytes. Frames
/// decode in stream order; motion compensation state lives
/// here, playback timing lives in the runtime player.
pub struct RoqDecoder<'a> {
    bytes: Cow<'a, [u8]>,
    cursor: usize,
    /// Frames per second from the signature chunk argument.
    fps: u32,
    width: u32,
    height: u32,
    /// C `numQuads`: -1 before the info chunk, then the VQ
    /// frame count whose parity picks the decode buffer.
    num_quads: i64,
    /// 2x2 codebook entries, four RGBA pixels each.
    vq2: [[[u8; 4]; 4]; 256],
    /// 4x4 codebook entries, sixteen RGBA pixels each. The
    /// 8x8 entry of the same index is its 2x nearest upscale,
    /// which is how C builds `vq8` beside `vq4`.
    vq4: [[[u8; 4]; 16]; 256],
    /// Alternating decode buffers, RGBA, `width * height * 4`.
    buffers: [Vec<u8>; 2],
    /// Audio decoded since the last video frame.
    pending_pcm: Vec<i16>,
    tables: YuvTables,
}

impl<'a> RoqDecoder<'a> {
    /// Parse the stream header. Fails on bad magic or a
    /// truncated first chunk; dimension validation happens
    /// when the video info chunk arrives.
    pub fn new(bytes: &'a [u8]) -> Result<Self, RoqError> {
        Self::with_bytes(Cow::Borrowed(bytes))
    }

    fn with_bytes(bytes: Cow<'a, [u8]>) -> Result<Self, RoqError> {
        if bytes.len() < 8 {
            return Err(RoqError::Truncated);
        }
        let signature = u16::from_le_bytes([bytes[0], bytes[1]]);
        if signature != ROQ_SIGNATURE {
            return Err(RoqError::BadMagic);
        }
        // `RoQ_init`: frame rate is the signature argument,
        // defaulting to 30; the chunk walk starts at byte 8
        // whatever the signature chunk declares.
        let fps = u32::from(u16::from_le_bytes([bytes[6], bytes[7]]));
        Ok(RoqDecoder {
            bytes,
            cursor: 8,
            fps: if fps == 0 { 30 } else { fps },
            width: 0,
            height: 0,
            num_quads: -1,
            vq2: [[[0; 4]; 4]; 256],
            vq4: [[[0; 4]; 16]; 256],
            buffers: [Vec::new(), Vec::new()],
            pending_pcm: Vec::new(),
            tables: YuvTables::new(),
        })
    }

    /// Owned-bytes constructor for owners that keep the
    /// decoder beside the stream (the runtime player slot).
    /// Same header validation as `new`.
    pub fn from_owned(bytes: Vec<u8>) -> Result<RoqDecoder<'static>, RoqError> {
        RoqDecoder::with_bytes(Cow::Owned(bytes))
    }

    /// Frames per second declared in the signature chunk,
    /// defaulting to 30 when the stream declares zero
    /// (`RoQ_init`). Note the C player timing ignores this
    /// and advances at a hardcoded 30 fps; the accessor
    /// exists so timing facts cross explicitly.
    pub fn frame_rate(&self) -> u32 {
        self.fps
    }

    /// Decode the next frame. `Ok(None)` at clean end of
    /// stream; malformed chunks are errors, not end of stream.
    ///
    /// Audio chunks accumulate and attach to the next video
    /// frame. Audio after the last video frame has no frame
    /// to accompany and is dropped at end of stream.
    pub fn next_frame(&mut self) -> Result<Option<RoqFrame>, RoqError> {
        loop {
            if self.cursor == self.bytes.len() {
                return Ok(None);
            }
            if self.bytes.len() - self.cursor < 8 {
                return Err(RoqError::Truncated);
            }
            let header = &self.bytes[self.cursor..self.cursor + 8];
            let id = u16::from_le_bytes([header[0], header[1]]);
            // 24-bit size; C ignores the fourth size byte.
            let size = usize::from(header[2])
                | (usize::from(header[3]) << 8)
                | (usize::from(header[4]) << 16);
            let flags = u16::from_le_bytes([header[6], header[7]]);
            if size > MAX_CHUNK_PAYLOAD {
                return Err(RoqError::BadChunk);
            }
            let payload_start = self.cursor + 8;
            if self.bytes.len() - payload_start < size {
                return Err(RoqError::Truncated);
            }
            // Copied so chunk processing can take `&mut self`
            // while reading the payload; payloads are capped
            // at 64 KiB by the chunk size check above.
            let payload: Vec<u8> = self.bytes[payload_start..payload_start + size].to_vec();
            // Advance before processing: a malformed payload
            // is one error value, the walk can continue.
            self.cursor = payload_start + size;

            match id {
                ROQ_QUAD_INFO => self.read_quad_info(&payload)?,
                ROQ_CODEBOOK => self.decode_codebook(&payload, flags)?,
                ZA_SOUND_MONO => self.decode_mono(&payload, flags),
                ZA_SOUND_STEREO => self.decode_stereo(&payload, flags)?,
                ROQ_QUAD_VQ => {
                    let frame = self.decode_vq(&payload, flags)?;
                    return Ok(Some(frame));
                }
                // C ignores JPEG quads and hangs; a packet
                // chunk's payload is itself a chunk stream,
                // which this walk reaches by not skipping it.
                ROQ_QUAD_JPEG | ROQ_QUAD_HANG => {}
                ROQ_PACKET => {
                    self.cursor = payload_start;
                }
                _ => return Err(RoqError::BadMagic),
            }
        }
    }

    /// Video dimensions once the info chunk has been read,
    /// `(0, 0)` before that.
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn read_quad_info(&mut self, payload: &[u8]) -> Result<(), RoqError> {
        // `RoQInterrupt` reads dimensions only from the first
        // info chunk; later ones only reset the frame count
        // (unless it is exactly 1).
        if self.num_quads == -1 {
            if payload.len() < 8 {
                return Err(RoqError::BadChunk);
            }
            let width = u32::from(u16::from_le_bytes([payload[0], payload[1]]));
            let height = u32::from(u16::from_le_bytes([payload[2], payload[3]]));
            // Quad recursion assumes whole 16x16 blocks; C
            // desyncs its status list on partial blocks and
            // overflows its buffer past 512x512. Reject what
            // C cannot represent instead of emulating garbage.
            if width == 0
                || height == 0
                || !width.is_multiple_of(16)
                || !height.is_multiple_of(16)
                || (width as usize) * (height as usize) > MAX_PIXELS
            {
                return Err(RoqError::BadDimensions);
            }
            self.width = width;
            self.height = height;
            let frame_bytes = (width * height * 4) as usize;
            self.buffers = [vec![0; frame_bytes], vec![0; frame_bytes]];
        }
        if self.num_quads != 1 {
            self.num_quads = 0;
        }
        Ok(())
    }

    fn decode_codebook(&mut self, payload: &[u8], flags: u16) -> Result<(), RoqError> {
        // `decodeCodeBook`: flags 0 means 256 of each; else
        // the high byte counts 2x2 entries (0 meaning 256)
        // and the low byte counts 4x4 entries.
        let (two, four) = if flags == 0 {
            (256usize, 256usize)
        } else {
            let two = usize::from(flags >> 8);
            (if two == 0 { 256 } else { two }, usize::from(flags & 0xff))
        };
        if payload.len() < two * 6 + four * 4 {
            return Err(RoqError::BadChunk);
        }
        let mut at = 0;
        for entry in self.vq2.iter_mut().take(two) {
            let (y, cr, cb) = (
                [
                    payload[at],
                    payload[at + 1],
                    payload[at + 2],
                    payload[at + 3],
                ],
                payload[at + 4],
                payload[at + 5],
            );
            at += 6;
            // C passes (y, cr, cb) into (y, u, v): the first
            // chroma byte is U. Preserved, not corrected.
            for (pixel, y) in entry.iter_mut().zip(y) {
                *pixel = self.tables.pixel(y, cr, cb);
            }
        }
        for entry in self.vq4.iter_mut().take(four) {
            // Four 2x2 indices: top-left, top-right,
            // bottom-left, bottom-right quadrants.
            let quadrants = [
                self.vq2[payload[at] as usize],
                self.vq2[payload[at + 1] as usize],
                self.vq2[payload[at + 2] as usize],
                self.vq2[payload[at + 3] as usize],
            ];
            at += 4;
            for (q, quadrant) in quadrants.iter().enumerate() {
                let (qx, qy) = ((q % 2) * 2, (q / 2) * 2);
                for (p, pixel) in quadrant.iter().enumerate() {
                    entry[(qy + p / 2) * 4 + qx + p % 2] = *pixel;
                }
            }
        }
        Ok(())
    }

    fn decode_mono(&mut self, payload: &[u8], flags: u16) {
        // `RllDecodeMonoToStereo`, unsigned output: the
        // predictor starts at the flag value itself.
        let mut prev = i32::from(flags);
        for &byte in payload {
            prev = (prev + dpcm_delta(byte)) as i16 as i32;
            self.pending_pcm.push(prev as i16);
            self.pending_pcm.push(prev as i16);
        }
    }

    fn decode_stereo(&mut self, payload: &[u8], flags: u16) -> Result<(), RoqError> {
        if !payload.len().is_multiple_of(2) {
            return Err(RoqError::BadChunk);
        }
        // `RllDecodeStereoToStereo`, unsigned output: left
        // predictor is the flag high byte shifted, right is
        // the low byte shifted.
        let mut prev_l = i32::from(flags & 0xff00);
        let mut prev_r = i32::from(flags & 0x00ff) << 8;
        for pair in payload.as_chunks::<2>().0 {
            prev_l = (prev_l + dpcm_delta(pair[0])) as i16 as i32;
            prev_r = (prev_r + dpcm_delta(pair[1])) as i16 as i32;
            self.pending_pcm.push(prev_l as i16);
            self.pending_pcm.push(prev_r as i16);
        }
        Ok(())
    }

    fn decode_vq(&mut self, payload: &[u8], flags: u16) -> Result<RoqFrame, RoqError> {
        if self.width == 0 {
            return Err(RoqError::BadDimensions);
        }
        // Mean motion offsets: `roqF0` is the signed high
        // flag byte, `roqF1` the signed low byte.
        let x_off = i32::from(flags.to_be_bytes()[0] as i8);
        let y_off = i32::from(flags.to_be_bytes()[1] as i8);

        let current = (self.num_quads & 1) as usize;
        let mut reader = VqReader {
            payload,
            at: 0,
            code_word: 0,
            codes_left: 0,
        };
        let width = self.width as usize;
        let height = self.height as usize;
        for block_y in (0..height).step_by(16) {
            for block_x in (0..width).step_by(16) {
                // `recurseQuad` order: 8x8 quadrants
                // top-left, top-right, bottom-left,
                // bottom-right.
                for (qx, qy) in [(0, 0), (8, 0), (0, 8), (8, 8)] {
                    let (x, y) = (block_x + qx, block_y + qy);
                    match reader.code()? {
                        0 => {} // skip: stale buffer stands
                        1 => {
                            let arg = reader.arg()?;
                            self.motion_copy(current, x, y, 8, arg, (x_off, y_off));
                        }
                        2 => {
                            let arg = reader.arg()?;
                            self.blit8(current, x, y, arg);
                        }
                        _ => {
                            for (sx, sy) in [(0, 0), (4, 0), (0, 4), (4, 4)] {
                                let (x, y) = (x + sx, y + sy);
                                match reader.code()? {
                                    0 => {}
                                    1 => {
                                        let arg = reader.arg()?;
                                        self.motion_copy(current, x, y, 4, arg, (x_off, y_off));
                                    }
                                    2 => {
                                        let arg = reader.arg()?;
                                        self.blit4(current, x, y, arg);
                                    }
                                    _ => {
                                        for (tx, ty) in [(0, 0), (2, 0), (0, 2), (2, 2)] {
                                            let arg = reader.arg()?;
                                            self.blit2(current, x + tx, y + ty, arg);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let rgba = self.buffers[current].clone();
        if self.num_quads == 0 {
            // First frame seeds the other buffer, so motion
            // and skip in frame two read frame one.
            self.buffers[1 - current].clone_from(&rgba);
        }
        self.num_quads += 1;
        Ok(RoqFrame {
            width: self.width,
            height: self.height,
            rgba,
            pcm: core::mem::take(&mut self.pending_pcm),
            channels: 2,
            sample_rate: SAMPLE_RATE,
        })
    }

    fn blit2(&mut self, buffer: usize, x: usize, y: usize, index: u8) {
        let entry = self.vq2[index as usize];
        let width = self.width as usize;
        for (p, pixel) in entry.iter().enumerate() {
            let at = ((y + p / 2) * width + x + p % 2) * 4;
            self.buffers[buffer][at..at + 4].copy_from_slice(pixel);
        }
    }

    fn blit4(&mut self, buffer: usize, x: usize, y: usize, index: u8) {
        let entry = self.vq4[index as usize];
        let width = self.width as usize;
        for (p, pixel) in entry.iter().enumerate() {
            let at = ((y + p / 4) * width + x + p % 4) * 4;
            self.buffers[buffer][at..at + 4].copy_from_slice(pixel);
        }
    }

    fn blit8(&mut self, buffer: usize, x: usize, y: usize, index: u8) {
        // The 8x8 entry is the 4x4 entry upscaled 2x.
        let entry = self.vq4[index as usize];
        let width = self.width as usize;
        for p in 0..64 {
            let pixel = entry[(p / 8 / 2) * 4 + (p % 8) / 2];
            let at = ((y + p / 8) * width + x + p % 8) * 4;
            self.buffers[buffer][at..at + 4].copy_from_slice(&pixel);
        }
    }

    fn motion_copy(
        &mut self,
        buffer: usize,
        x: usize,
        y: usize,
        size: usize,
        arg: u8,
        mean_offset: (i32, i32),
    ) {
        let (x_off, y_off) = mean_offset;
        // `RoQPrepMcomp`: the argument byte packs x in its
        // high nibble and y in its low nibble; the source in
        // the previous frame sits at destination minus
        // (nibble + mean offset - 8) on each axis. C reads
        // out-of-frame sources from adjacent buffer memory;
        // here coordinates clamp to the frame edge, which
        // differs only where C reads garbage.
        let width = self.width as i32;
        let height = self.height as i32;
        let src_x = x as i32 - (i32::from(arg >> 4) + x_off - 8);
        let src_y = y as i32 - (i32::from(arg & 0x0f) + y_off - 8);
        let (done, source) = self.buffers.split_at_mut(1);
        let (dst, src) = if buffer == 0 {
            (&mut done[0], &source[0])
        } else {
            (&mut source[0], &done[0])
        };
        for row in 0..size {
            for col in 0..size {
                let sx = (src_x + col as i32).clamp(0, width - 1) as usize;
                let sy = (src_y + row as i32).clamp(0, height - 1) as usize;
                let from = (sy * width as usize + sx) * 4;
                let to = ((y + row) * width as usize + x + col) * 4;
                dst[to..to + 4].copy_from_slice(&src[from..from + 4]);
            }
        }
    }
}

/// The interleaved code/argument stream of a VQ chunk:
/// 16-bit little-endian code words, two bits per code from
/// the top, argument bytes consumed as codes demand them
/// (`blitVQQuad32fs`).
struct VqReader<'a> {
    payload: &'a [u8],
    at: usize,
    code_word: u16,
    codes_left: u32,
}

impl VqReader<'_> {
    fn code(&mut self) -> Result<u16, RoqError> {
        if self.codes_left == 0 {
            if self.payload.len() - self.at < 2 {
                return Err(RoqError::Truncated);
            }
            self.code_word = u16::from_le_bytes([self.payload[self.at], self.payload[self.at + 1]]);
            self.at += 2;
            self.codes_left = 8;
        }
        let code = self.code_word >> 14;
        self.code_word <<= 2;
        self.codes_left -= 1;
        Ok(code)
    }

    fn arg(&mut self) -> Result<u8, RoqError> {
        let byte = *self.payload.get(self.at).ok_or(RoqError::Truncated)?;
        self.at += 1;
        Ok(byte)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic RoQ encoder for fixtures. Chunk layout is
    // the C walk: u16 id, 24-bit size plus an ignored byte,
    // u16 flags, payload (`RoQInterrupt` header parse).
    fn chunk(id: u16, flags: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn stream(chunks: &[Vec<u8>]) -> Vec<u8> {
        let mut out = chunk(ROQ_SIGNATURE, 30, &[]);
        for c in chunks {
            out.extend_from_slice(c);
        }
        out
    }

    fn info(width: u16, height: u16) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&width.to_le_bytes());
        payload.extend_from_slice(&height.to_le_bytes());
        payload.extend_from_slice(&8u16.to_le_bytes());
        payload.extend_from_slice(&4u16.to_le_bytes());
        chunk(ROQ_QUAD_INFO, 0, &payload)
    }

    /// One 2x2 entry and one 4x4 entry built from it four
    /// times. Flags: high byte 1 (one 2x2), low byte 1 (one
    /// 4x4), per `decodeCodeBook`.
    fn codebook_one(y: [u8; 4], chroma: [u8; 2]) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&y);
        payload.extend_from_slice(&chroma);
        payload.extend_from_slice(&[0, 0, 0, 0]);
        chunk(ROQ_CODEBOOK, 0x0101, &payload)
    }

    /// VQ payload from a code/argument script: codes pack
    /// eight to a little-endian word from the top two bits,
    /// argument bytes follow the word that carried their
    /// code. The script is consumed in stream order, so a
    /// word is flushed when full or at the end; arguments
    /// for codes in a word must be listed after that word,
    /// which the interleaving below reproduces by grouping
    /// the script into runs of eight codes.
    fn vq_payload(script: &[(u16, Option<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for group in script.chunks(8) {
            let mut word = 0u16;
            for (i, (code, _)) in group.iter().enumerate() {
                word |= code << (14 - 2 * i);
            }
            out.extend_from_slice(&word.to_le_bytes());
            for (_, arg) in group {
                if let Some(arg) = arg {
                    out.push(*arg);
                }
            }
        }
        out
    }

    /// 16x16 frame, four 8x8 codebook blits of entry 0.
    fn solid_frame() -> Vec<u8> {
        chunk(
            ROQ_QUAD_VQ,
            0,
            &vq_payload(&[(2, Some(0)), (2, Some(0)), (2, Some(0)), (2, Some(0))]),
        )
    }

    #[test]
    fn bad_magic_is_an_error_not_a_panic() {
        assert!(matches!(
            RoqDecoder::new(b"not a roq file at all"),
            Err(RoqError::BadMagic) | Err(RoqError::Truncated)
        ));
        assert!(matches!(RoqDecoder::new(b""), Err(RoqError::Truncated)));
    }

    #[test]
    fn frame_rate_accessor_and_owned_constructor() {
        // Signature argument is the declared fps (`RoQ_init`
        // reads cin.file[6..8]); zero defaults to 30.
        let bytes = chunk(ROQ_SIGNATURE, 15, &[]);
        assert_eq!(RoqDecoder::new(&bytes).unwrap().frame_rate(), 15);
        let bytes = chunk(ROQ_SIGNATURE, 0, &[]);
        assert_eq!(RoqDecoder::from_owned(bytes).unwrap().frame_rate(), 30);
        assert!(matches!(
            RoqDecoder::from_owned(vec![0; 8]),
            Err(RoqError::BadMagic)
        ));
    }

    #[test]
    fn solid_color_frame_has_known_rgba() {
        // Y=128, chroma 128/128. `yuv_to_rgb24` with the
        // `ROQ_GenYUVTables` constants gives (129, 128, 129),
        // not neutral gray: YY[128] is 8224, VR[128] is 77,
        // UG[128] is -11, VG[128] is 8, UB[128] is 89, so
        // r=(8224+77)>>6=129, g=(8224-11+8)>>6=128,
        // b=(8224+89)>>6=129.
        let bytes = stream(&[
            info(16, 16),
            codebook_one([128; 4], [128, 128]),
            solid_frame(),
        ]);
        let mut decoder = RoqDecoder::new(&bytes).unwrap();
        assert_eq!(decoder.dimensions(), (0, 0));
        let frame = decoder.next_frame().unwrap().unwrap();
        assert_eq!(decoder.dimensions(), (16, 16));
        assert_eq!((frame.width, frame.height), (16, 16));
        assert_eq!(frame.rgba.len(), 16 * 16 * 4);
        assert!(
            frame
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p == &[129, 128, 129, 255])
        );
        assert!(frame.pcm.is_empty());
        assert_eq!(decoder.next_frame().unwrap(), None);
    }

    #[test]
    fn codebook_frame_places_quadrants_and_2x2_entries() {
        // Two 2x2 entries with distinct luma, neutral
        // chroma. Expected RGBA from the table math above:
        // Y=0 gives YY 0, r=77>>6=1, g=(-11+8)>>6=-1 clamped
        // to 0, b=89>>6=1. Y=255 gives YY 16383,
        // r=(16383+77)>>6=257 clamped 255,
        // g=(16383-3)>>6=255, b=(16383+89)>>6=257 clamped.
        let black = [1, 0, 1, 255];
        let white = [255, 255, 255, 255];
        let mut payload = Vec::new();
        payload.extend_from_slice(&[0, 0, 0, 0, 128, 128]); // entry 0 black
        payload.extend_from_slice(&[255, 255, 255, 255, 128, 128]); // entry 1 white
        payload.extend_from_slice(&[0, 1, 1, 0]); // 4x4 entry 0 quadrants
        let codebook = chunk(ROQ_CODEBOOK, 0x0201, &payload);
        // Top-left 8x8 subdivides: first 4x4 blits entry 0,
        // second subdivides to 2x2 blits alternating entries,
        // remaining 4x4s skip; other 8x8s blit entry 0.
        let mut vq = Vec::new();
        // Codes consumed in order: 3 (subdivide 8x8), 2 (4x4
        // blit, arg 0), 3 (subdivide 4x4), then four 2x2
        // args 1,0,0,1, then 0, 0 (skip 4x4s), then 2,2,2
        // for the other 8x8s with args 0,0,0. Eight codes
        // fill word0: [3,2,3,0,0,2,2,2]; their arguments in
        // consumption order: 0 (4x4), 1,0,0,1 (2x2s, consumed
        // while decoding code 3), 0,0,0 (8x8s). The reader
        // consumes arguments from the byte stream as codes
        // demand them, so all argument bytes simply follow
        // word0 in consumption order.
        let word0: u16 = (3 << 14) | (2 << 12) | (3 << 10) | (2 << 4) | (2 << 2) | 2;
        vq.extend_from_slice(&word0.to_le_bytes());
        vq.extend_from_slice(&[0, 1, 0, 0, 1, 0, 0, 0]);
        let bytes = stream(&[info(16, 16), codebook, chunk(ROQ_QUAD_VQ, 0, &vq)]);
        let mut decoder = RoqDecoder::new(&bytes).unwrap();
        let frame = decoder.next_frame().unwrap().unwrap();
        let pixel = |x: usize, y: usize| {
            let at = (y * 16 + x) * 4;
            [
                frame.rgba[at],
                frame.rgba[at + 1],
                frame.rgba[at + 2],
                frame.rgba[at + 3],
            ]
        };
        // 4x4 entry 0 quadrants: TL black, TR white, BL
        // white, BR black.
        assert_eq!(pixel(0, 0), black);
        assert_eq!(pixel(3, 0), white);
        assert_eq!(pixel(0, 3), white);
        assert_eq!(pixel(3, 3), black);
        // 2x2 blits in the top-right 4x4: TL white, TR
        // black, BL black, BR white.
        assert_eq!(pixel(4, 0), white);
        assert_eq!(pixel(6, 0), black);
        assert_eq!(pixel(4, 2), black);
        assert_eq!(pixel(6, 2), white);
        // Skipped 4x4s in the first frame read the zeroed
        // buffer.
        assert_eq!(pixel(0, 4), [0, 0, 0, 0]);
        // Other 8x8s are the 2x upscale of entry 0: pixel
        // (8,0) is quadrant TL, (15,15) quadrant BR.
        assert_eq!(pixel(8, 0), black);
        assert_eq!(pixel(15, 15), black);
        assert_eq!(pixel(12, 8), white);
    }

    #[test]
    fn motion_compensated_second_frame_and_skip_staleness() {
        // Frame 1: solid gray entry. Frame 2: new codebook
        // (white), top-left 8x8 motion-copies with argument
        // 0x88 (nibbles 8,8, mean offsets 0: source equals
        // destination in the previous frame), other 8x8s
        // blit white. Frame 3: all skip. C alternates
        // buffers, so frame 3 shows frame 1 again in the
        // skipped blocks: the stale-buffer quirk.
        let gray = codebook_one([128; 4], [128, 128]);
        let white = codebook_one([255; 4], [128, 128]);
        let motion = chunk(
            ROQ_QUAD_VQ,
            0,
            &vq_payload(&[(1, Some(0x88)), (2, Some(0)), (2, Some(0)), (2, Some(0))]),
        );
        let skip = chunk(
            ROQ_QUAD_VQ,
            0,
            &vq_payload(&[(0, None), (0, None), (0, None), (0, None)]),
        );
        let bytes = stream(&[info(16, 16), gray, solid_frame(), white, motion, skip]);
        let mut decoder = RoqDecoder::new(&bytes).unwrap();
        let first = decoder.next_frame().unwrap().unwrap();
        assert!(
            first
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p == &[129, 128, 129, 255])
        );
        let second = decoder.next_frame().unwrap().unwrap();
        let pixel = |frame: &RoqFrame, x: usize, y: usize| {
            let at = (y * 16 + x) * 4;
            frame.rgba[at..at + 4].to_vec()
        };
        assert_eq!(pixel(&second, 0, 0), vec![129, 128, 129, 255]);
        assert_eq!(pixel(&second, 8, 0), vec![255, 255, 255, 255]);
        let third = decoder.next_frame().unwrap().unwrap();
        // All-skip frame reads the first buffer again.
        assert_eq!(third.rgba, first.rgba);
    }

    #[test]
    fn motion_offset_shifts_source() {
        // Frame 1 has a white top-left 8x8 and gray
        // elsewhere via two entries; frame 2 motion-copies
        // the top-right 8x8 from 8 pixels left: argument
        // nibble x=0 gives source x = dest - (0+0-8) =
        // dest+8, wrong direction; x=16 does not fit a
        // nibble, so use mean offset instead: flags high
        // byte (roqF0, x mean) = 8, argument 0x88, source
        // x = dest - (8+8-8) = dest-8.
        let mut payload = Vec::new();
        payload.extend_from_slice(&[255, 255, 255, 255, 128, 128]);
        payload.extend_from_slice(&[128, 128, 128, 128, 128, 128]);
        payload.extend_from_slice(&[0, 0, 0, 0]);
        payload.extend_from_slice(&[1, 1, 1, 1]);
        let codebook = chunk(ROQ_CODEBOOK, 0x0202, &payload);
        let first_vq = chunk(
            ROQ_QUAD_VQ,
            0,
            &vq_payload(&[(2, Some(0)), (2, Some(1)), (2, Some(1)), (2, Some(1))]),
        );
        // Flags: high byte 8 (x mean), low byte 0 (y mean).
        let second_vq = chunk(
            ROQ_QUAD_VQ,
            0x0800,
            &vq_payload(&[(0, None), (1, Some(0x88)), (0, None), (0, None)]),
        );
        let bytes = stream(&[info(16, 16), codebook, first_vq, second_vq]);
        let mut decoder = RoqDecoder::new(&bytes).unwrap();
        decoder.next_frame().unwrap().unwrap();
        let second = decoder.next_frame().unwrap().unwrap();
        let at = 8 * 4;
        assert_eq!(&second.rgba[at..at + 4], &[255, 255, 255, 255]);
    }

    #[test]
    fn dpcm_audio_chunks_have_known_pcm() {
        // Mono: flag 0 predictor start, bytes [10, 128+5,
        // 0]: deltas 100, -25, 0 (`RllSetupTable`), samples
        // 100, 75, 75 duplicated to stereo.
        let mono = chunk(ZA_SOUND_MONO, 0, &[10, 128 + 5, 0]);
        // Stereo: flag 0x0102, left predictor 0x0100=256,
        // right 0x0200=512. Bytes L=2,R=128+3: deltas 4,-9,
        // samples (260, 503). Next pair 0,0 holds.
        let stereo = chunk(ZA_SOUND_STEREO, 0x0102, &[2, 128 + 3, 0, 0]);
        let bytes = stream(&[
            info(16, 16),
            codebook_one([128; 4], [128, 128]),
            mono,
            stereo,
            solid_frame(),
        ]);
        let mut decoder = RoqDecoder::new(&bytes).unwrap();
        let frame = decoder.next_frame().unwrap().unwrap();
        assert_eq!(frame.channels, 2);
        assert_eq!(frame.sample_rate, 22050);
        assert_eq!(
            frame.pcm,
            vec![100, 100, 75, 75, 75, 75, 260, 503, 260, 503]
        );
    }

    #[test]
    fn malformed_inputs_are_error_values() {
        // Truncated chunk header after the signature.
        let mut bytes = stream(&[info(16, 16)]);
        bytes.extend_from_slice(&[0x11, 0x10, 4]);
        let mut decoder = RoqDecoder::new(&bytes).unwrap();
        assert_eq!(decoder.next_frame(), Err(RoqError::Truncated));

        // Truncated payload: header declares 100 bytes.
        let mut bytes = stream(&[]);
        bytes.extend_from_slice(&chunk(ROQ_CODEBOOK, 0, &[0; 4])[..8]);
        bytes[10] = 100;
        bytes.extend_from_slice(&[0; 4]);
        let mut decoder = RoqDecoder::new(&bytes).unwrap();
        assert_eq!(decoder.next_frame(), Err(RoqError::Truncated));

        // Bad chunk size: over the C 65536 cap.
        let mut bytes = stream(&[]);
        let mut header = Vec::new();
        header.extend_from_slice(&ROQ_CODEBOOK.to_le_bytes());
        header.extend_from_slice(&70000u32.to_le_bytes());
        header.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&header);
        let mut decoder = RoqDecoder::new(&bytes).unwrap();
        assert_eq!(decoder.next_frame(), Err(RoqError::BadChunk));

        // Codebook payload too short for its flags.
        let bytes = stream(&[chunk(ROQ_CODEBOOK, 0, &[0; 10])]);
        let mut decoder = RoqDecoder::new(&bytes).unwrap();
        assert_eq!(decoder.next_frame(), Err(RoqError::BadChunk));

        // Odd stereo payload.
        let bytes = stream(&[chunk(ZA_SOUND_STEREO, 0, &[1, 2, 3])]);
        let mut decoder = RoqDecoder::new(&bytes).unwrap();
        assert_eq!(decoder.next_frame(), Err(RoqError::BadChunk));

        // Bad dimensions: zero, partial block, oversize.
        for (w, h) in [(0, 16), (16, 0), (24, 16), (16, 8), (2048, 2048)] {
            let bytes = stream(&[info(w, h)]);
            let mut decoder = RoqDecoder::new(&bytes).unwrap();
            assert_eq!(
                decoder.next_frame(),
                Err(RoqError::BadDimensions),
                "{w}x{h}"
            );
        }

        // VQ before any info chunk.
        let bytes = stream(&[solid_frame()]);
        let mut decoder = RoqDecoder::new(&bytes).unwrap();
        assert_eq!(decoder.next_frame(), Err(RoqError::BadDimensions));

        // Unknown chunk id.
        let bytes = stream(&[chunk(0x9999, 0, &[])]);
        let mut decoder = RoqDecoder::new(&bytes).unwrap();
        assert_eq!(decoder.next_frame(), Err(RoqError::BadMagic));

        // VQ payload ends mid-frame.
        let bytes = stream(&[
            info(16, 16),
            codebook_one([128; 4], [128, 128]),
            chunk(ROQ_QUAD_VQ, 0, &[0xaa]),
        ]);
        let mut decoder = RoqDecoder::new(&bytes).unwrap();
        assert_eq!(decoder.next_frame(), Err(RoqError::Truncated));
    }
}
