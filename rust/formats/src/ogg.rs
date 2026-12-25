//! Ogg container demux, ours (Emscripten removal E3.2).
//!
//! RFC 3533 page walk: capture pattern, header, segment
//! table, packet reassembly across pages, granule
//! positions, CRC validation. Serves Vorbis and Opus file
//! decode; tedious rather than hard, so no crate.

use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OggError {
    BadMagic,
    Truncated,
    BadCrc,
    BadPage,
}

/// One reassembled packet with its granule position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OggPacket {
    pub data: Vec<u8>,
    pub granule: u64,
    pub stream_serial: u32,
    pub beginning_of_stream: bool,
    pub end_of_stream: bool,
}

/// Page and packet reader over borrowed bytes.
pub struct OggReader<'a> {
    bytes: &'a [u8],
    _private: (),
}

impl<'a> OggReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        let _ = bytes;
        unimplemented!("E3.2 executor fill: Ogg reader")
    }

    /// Next packet in stream order; `Ok(None)` at clean end.
    pub fn next_packet(&mut self) -> Result<Option<OggPacket>, OggError> {
        unimplemented!("E3.2 executor fill: Ogg packet")
    }
}
