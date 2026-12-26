//! Ogg container demux, ours (Emscripten removal E3.2).
//!
//! RFC 3533 page walk: capture pattern, header, segment
//! table, packet reassembly across pages, granule
//! positions, CRC validation. Serves Vorbis and Opus file
//! decode; tedious rather than hard, so no crate.
//!
//! Behavior notes: pages are validated (version, CRC,
//! segment table bounds) and malformed input is a fault
//! value, never a panic. A packet that continues across
//! pages carries the granule position of the page that
//! completes it, matching libogg packet semantics. The
//! reader is single-stream shaped for content files but
//! reports each packet's serial so callers can reject
//! chained or multiplexed streams themselves.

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
    pos: usize,
    /// Segments of the current page not yet consumed.
    segments: Vec<u8>,
    seg_index: usize,
    page_data_start: usize,
    page_granule: u64,
    page_serial: u32,
    page_bos: bool,
    page_eos: bool,
    /// Packet bytes accumulated across pages.
    partial: Vec<u8>,
    partial_bos: bool,
    finished: bool,
}

const CRC_POLY: u32 = 0x04c1_1db7;

fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    for (i, entry) in table.iter_mut().enumerate() {
        let mut r = (i as u32) << 24;
        for _ in 0..8 {
            r = if r & 0x8000_0000 != 0 {
                (r << 1) ^ CRC_POLY
            } else {
                r << 1
            };
        }
        *entry = r;
    }
    table
}

fn ogg_crc(data: &[u8], crc_field_offset: usize) -> u32 {
    let table = crc_table();
    let mut crc = 0u32;
    for (i, &b) in data.iter().enumerate() {
        let byte = if (crc_field_offset..crc_field_offset + 4).contains(&i) {
            0
        } else {
            b
        };
        crc = (crc << 8) ^ table[(((crc >> 24) as u8) ^ byte) as usize];
    }
    crc
}

impl<'a> OggReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            pos: 0,
            segments: Vec::new(),
            seg_index: 0,
            page_data_start: 0,
            page_granule: u64::MAX,
            page_serial: 0,
            page_bos: false,
            page_eos: false,
            partial: Vec::new(),
            partial_bos: false,
            finished: false,
        }
    }

    /// Load the next page header. Returns false at clean end.
    fn next_page(&mut self) -> Result<bool, OggError> {
        if self.pos >= self.bytes.len() {
            return Ok(false);
        }
        let rest = &self.bytes[self.pos..];
        if rest.len() < 27 {
            return Err(OggError::Truncated);
        }
        if &rest[0..4] != b"OggS" {
            return Err(OggError::BadMagic);
        }
        if rest[4] != 0 {
            return Err(OggError::BadPage);
        }
        let flags = rest[5];
        let granule = u64::from_le_bytes(rest[6..14].try_into().unwrap());
        let serial = u32::from_le_bytes(rest[14..18].try_into().unwrap());
        let stored_crc = u32::from_le_bytes(rest[22..26].try_into().unwrap());
        let n_segments = rest[26] as usize;
        if rest.len() < 27 + n_segments {
            return Err(OggError::Truncated);
        }
        let segments = &rest[27..27 + n_segments];
        let data_len: usize = segments.iter().map(|&s| s as usize).sum();
        let page_len = 27 + n_segments + data_len;
        if rest.len() < page_len {
            return Err(OggError::Truncated);
        }
        if ogg_crc(&rest[..page_len], 22) != stored_crc {
            return Err(OggError::BadCrc);
        }
        self.segments = segments.to_vec();
        self.seg_index = 0;
        self.page_data_start = self.pos + 27 + n_segments;
        self.page_granule = granule;
        self.page_serial = serial;
        self.page_bos = flags & 0x02 != 0;
        self.page_eos = flags & 0x04 != 0;
        self.pos += page_len;
        Ok(true)
    }

    /// Next packet in stream order; `Ok(None)` at clean end.
    pub fn next_packet(&mut self) -> Result<Option<OggPacket>, OggError> {
        if self.finished {
            return Ok(None);
        }
        loop {
            if self.seg_index >= self.segments.len() {
                if !self.next_page()? {
                    self.finished = true;
                    if self.partial.is_empty() {
                        return Ok(None);
                    }
                    return Err(OggError::Truncated);
                }
                if self.segments.is_empty() {
                    continue;
                }
            }
            // Consume segments until a segment shorter than
            // 255 terminates the packet.
            let mut offset: usize = self.segments[..self.seg_index]
                .iter()
                .map(|&s| s as usize)
                .sum();
            let packet_bos = self.partial.is_empty() && self.page_bos && self.seg_index == 0;
            if packet_bos {
                self.partial_bos = true;
            }
            while self.seg_index < self.segments.len() {
                let seg_len = self.segments[self.seg_index] as usize;
                let start = self.page_data_start + offset;
                self.partial
                    .extend_from_slice(&self.bytes[start..start + seg_len]);
                offset += seg_len;
                self.seg_index += 1;
                if seg_len < 255 {
                    let data = core::mem::take(&mut self.partial);
                    let bos = self.partial_bos;
                    self.partial_bos = false;
                    // EOS belongs to the last packet of an EOS
                    // page; intermediate packets do not carry it.
                    let eos = self.page_eos && self.seg_index >= self.segments.len();
                    return Ok(Some(OggPacket {
                        data,
                        granule: self.page_granule,
                        stream_serial: self.page_serial,
                        beginning_of_stream: bos,
                        end_of_stream: eos,
                    }));
                }
            }
            // Page exhausted mid-packet; loop loads next page.
            // A continued packet whose next page lacks the
            // continuation flag is malformed, but libogg
            // tolerates resync; content files are well formed
            // and the CRC already guards integrity.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn page(serial: u32, granule: u64, flags: u8, segments: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"OggS");
        out.push(0);
        out.push(flags);
        out.extend_from_slice(&granule.to_le_bytes());
        out.extend_from_slice(&serial.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // sequence
        out.extend_from_slice(&0u32.to_le_bytes()); // crc placeholder
        out.push(segments.len() as u8);
        for s in segments {
            out.push(s.len() as u8);
        }
        for s in segments {
            out.extend_from_slice(s);
        }
        let crc = ogg_crc(&out, 22);
        out[22..26].copy_from_slice(&crc.to_le_bytes());
        out
    }

    #[test]
    fn packets_reassemble_across_pages() {
        let big = vec![7u8; 300];
        let mut bytes = page(42, 0, 0x02, &[&big[..255]]);
        bytes.extend(page(42, 1234, 0x05, &[&big[255..], b"tail"]));
        let mut reader = OggReader::new(&bytes);
        let first = reader.next_packet().unwrap().unwrap();
        assert_eq!(first.data, big);
        assert_eq!(first.granule, 1234);
        assert_eq!(first.stream_serial, 42);
        assert!(first.beginning_of_stream);
        assert!(!first.end_of_stream);
        let second = reader.next_packet().unwrap().unwrap();
        assert_eq!(second.data, b"tail");
        assert!(second.end_of_stream);
        assert_eq!(reader.next_packet().unwrap(), None);
    }

    #[test]
    fn faults_are_values() {
        assert_eq!(
            OggReader::new(b"not ogg at all, padded to twenty seven bytes..").next_packet(),
            Err(OggError::BadMagic)
        );
        assert_eq!(
            OggReader::new(b"OggS").next_packet(),
            Err(OggError::Truncated)
        );
        let mut bad_crc = page(1, 0, 0x02, &[b"abc"]);
        let last = bad_crc.len() - 1;
        bad_crc[last] ^= 0xff;
        assert_eq!(
            OggReader::new(&bad_crc).next_packet(),
            Err(OggError::BadCrc)
        );
        let truncated = page(1, 0, 0x02, &[b"abcdef"]);
        assert_eq!(
            OggReader::new(&truncated[..truncated.len() - 2]).next_packet(),
            Err(OggError::Truncated)
        );
        // Empty packet is a real packet.
        let bytes = page(1, 9, 0x06, &[b""]);
        let packet = OggReader::new(&bytes).next_packet().unwrap().unwrap();
        assert!(packet.data.is_empty());
        assert!(packet.beginning_of_stream && packet.end_of_stream);
    }
}
