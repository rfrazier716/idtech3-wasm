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

/// Streaming RoQ decoder over borrowed file bytes. Frames
/// decode in stream order; motion compensation state lives
/// here, playback timing lives in the runtime player.
pub struct RoqDecoder<'a> {
    bytes: &'a [u8],
    // Executor fill: chunk cursor, codebooks, previous frame,
    // dimensions, audio state.
    _private: (),
}

impl<'a> RoqDecoder<'a> {
    /// Parse the stream header. Fails on bad magic or a
    /// truncated first chunk; dimension validation happens
    /// when the video info chunk arrives.
    pub fn new(bytes: &'a [u8]) -> Result<Self, RoqError> {
        let _ = bytes;
        unimplemented!("E2.2 executor fill: RoQ header parse")
    }

    /// Decode the next frame. `Ok(None)` at clean end of
    /// stream; malformed chunks are errors, not end of stream.
    pub fn next_frame(&mut self) -> Result<Option<RoqFrame>, RoqError> {
        unimplemented!("E2.2 executor fill: RoQ frame decode")
    }

    /// Video dimensions once the info chunk has been read,
    /// `(0, 0)` before that.
    pub fn dimensions(&self) -> (u32, u32) {
        unimplemented!("E2.2 executor fill: RoQ dimensions")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_magic_is_an_error_not_a_panic() {
        assert!(matches!(
            RoqDecoder::new(b"not a roq file at all"),
            Err(RoqError::BadMagic) | Err(RoqError::Truncated)
        ));
        assert!(matches!(RoqDecoder::new(b""), Err(RoqError::Truncated)));
    }
}
