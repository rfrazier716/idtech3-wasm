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

use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VorbisError {
    BadMagic,
    Truncated,
    BadHeader,
    Unsupported,
    BadPacket,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VorbisInfo {
    pub channels: u32,
    pub sample_rate: u32,
    /// Total PCM frames when the stream declares it.
    pub total_frames: Option<u64>,
}

/// Streaming decoder over borrowed file bytes.
pub struct VorbisDecoder<'a> {
    bytes: &'a [u8],
    _private: (),
}

impl<'a> VorbisDecoder<'a> {
    pub fn new(bytes: &'a [u8]) -> Result<Self, VorbisError> {
        let _ = bytes;
        unimplemented!("E3.2 executor fill: Vorbis open")
    }

    pub fn info(&self) -> VorbisInfo {
        unimplemented!("E3.2 executor fill: Vorbis info")
    }

    /// Next interleaved i16 samples; empty at clean end.
    pub fn read(&mut self, max_frames: usize) -> Result<Vec<i16>, VorbisError> {
        let _ = max_frames;
        unimplemented!("E3.2 executor fill: Vorbis read")
    }

    /// Seek to PCM frame, matching vorbisfile seek used
    /// for music looping.
    pub fn seek(&mut self, frame: u64) -> Result<(), VorbisError> {
        let _ = frame;
        unimplemented!("E3.2 executor fill: Vorbis seek")
    }
}
