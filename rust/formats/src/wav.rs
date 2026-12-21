//! RIFF/WAVE PCM reader.
//!
//! Parses standard uncompressed RIFF/WAVE containers (8-bit unsigned and 16-bit
//! signed little-endian PCM, mono or stereo) by borrowing the file slice without
//! allocating.

/// Metadata describing the PCM stream inside a WAV container.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WavMeta {
    pub format_tag: u16,
    pub channels: u16,
    pub sample_rate: u32,
    pub sample_width: u8,
    pub data_offset: usize,
    pub declared_data_bytes: usize,
    pub data_bytes: usize,
    pub frame_count: usize,
}

/// A parsed WAV container borrowing its raw PCM payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WavAudio<'a> {
    pub meta: WavMeta,
    pub pcm: &'a [u8],
}

/// Reasons a byte slice cannot be decoded as a supported WAV container.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WavError {
    TruncatedHeader,
    NegativeChunkSize,
    MissingFormatChunk,
    InvalidFormatChunk,
    UnsupportedBitDepth(u16),
    InvalidStreamLayout,
    MissingDataChunk,
}

/// Parse a WAV file from an in-memory byte slice.
pub fn parse_wav(bytes: &[u8]) -> Result<WavAudio<'_>, WavError> {
    if bytes.len() < 12 {
        return Err(WavError::TruncatedHeader);
    }
    let mut cursor = 12usize;

    let (fmt_start, fmt_len) =
        find_chunk(bytes, cursor, *b"fmt ")?.ok_or(WavError::MissingFormatChunk)?;
    if fmt_len < 16
        || fmt_start
            .checked_add(16)
            .is_none_or(|end| end > bytes.len())
    {
        return Err(WavError::InvalidFormatChunk);
    }

    let fmt = &bytes[fmt_start..fmt_start + 16];
    let format_tag = u16::from_le_bytes([fmt[0], fmt[1]]);
    let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
    let sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
    let bits_per_sample = u16::from_le_bytes([fmt[14], fmt[15]]);

    if bits_per_sample < 8 {
        return Err(WavError::UnsupportedBitDepth(bits_per_sample));
    }
    let sample_width = (bits_per_sample / 8) as u8;
    if channels == 0 || sample_rate == 0 || sample_width == 0 {
        return Err(WavError::InvalidStreamLayout);
    }

    // Match id Tech 3's chunk advance: move past the exact fmt chunk length.
    cursor = fmt_start
        .checked_add(fmt_len)
        .ok_or(WavError::InvalidFormatChunk)?;
    if cursor > bytes.len() {
        return Err(WavError::InvalidFormatChunk);
    }

    let (data_offset, data_len) =
        find_chunk(bytes, cursor, *b"data")?.ok_or(WavError::MissingDataChunk)?;
    let available = bytes.len().saturating_sub(data_offset);
    let data_bytes = data_len.min(available);
    let bytes_per_frame = usize::from(sample_width) * usize::from(channels);
    let frame_count = data_bytes / bytes_per_frame;

    Ok(WavAudio {
        meta: WavMeta {
            format_tag,
            channels,
            sample_rate,
            sample_width,
            data_offset,
            declared_data_bytes: data_len,
            data_bytes,
            frame_count,
        },
        pcm: &bytes[data_offset..data_offset + data_bytes],
    })
}

/// Scan RIFF chunks from `start` until `target` is found.
fn find_chunk(
    bytes: &[u8],
    mut pos: usize,
    target: [u8; 4],
) -> Result<Option<(usize, usize)>, WavError> {
    while pos.checked_add(8).is_some_and(|end| end <= bytes.len()) {
        let tag = [bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]];
        let raw_len = i32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]);
        if raw_len < 0 {
            return Err(WavError::NegativeChunkSize);
        }
        let chunk_len = raw_len as usize;
        let payload_start = pos + 8;
        if tag == target {
            return Ok(Some((payload_start, chunk_len)));
        }
        // Odd-sized chunks are padded to a 2-byte boundary in RIFF.
        let padded = chunk_len
            .checked_add(1)
            .ok_or(WavError::NegativeChunkSize)?
            & !1;
        pos = match payload_start.checked_add(padded) {
            Some(next) if next <= bytes.len() => next,
            _ => return Ok(None),
        };
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    use alloc::vec::Vec;

    use super::*;

    fn build_wav(
        channels: u16,
        rate: u32,
        bits: u16,
        extra_fmt: &[u8],
        junk_before_data: Option<&[u8]>,
        pcm: &[u8],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(b"WAVE");

        out.extend_from_slice(b"fmt ");
        let fmt_len = (16 + extra_fmt.len()) as u32;
        out.extend_from_slice(&fmt_len.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        let byte_rate = rate * u32::from(channels) * u32::from(bits / 8);
        out.extend_from_slice(&byte_rate.to_le_bytes());
        let block_align = channels * (bits / 8);
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(extra_fmt);

        if let Some(junk) = junk_before_data {
            out.extend_from_slice(b"JUNK");
            out.extend_from_slice(&(junk.len() as u32).to_le_bytes());
            out.extend_from_slice(junk);
            if junk.len() & 1 == 1 {
                out.push(0);
            }
        }

        out.extend_from_slice(b"data");
        out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
        out.extend_from_slice(pcm);
        let riff_size = (out.len() - 8) as u32;
        out[4..8].copy_from_slice(&riff_size.to_le_bytes());
        out
    }

    #[test]
    fn parses_16bit_mono_and_extended_fmt_with_odd_junk() {
        let pcm = [1u8, 2, 3, 4, 5, 6];
        let wav = build_wav(1, 22050, 16, &[0, 0], Some(b"odd"), &pcm);
        let parsed = parse_wav(&wav).expect("valid wav");
        assert_eq!(parsed.meta.channels, 1);
        assert_eq!(parsed.meta.sample_rate, 22050);
        assert_eq!(parsed.meta.sample_width, 2);
        assert_eq!(parsed.meta.frame_count, 3);
        assert_eq!(parsed.pcm, &pcm);
    }

    #[test]
    fn parses_8bit_stereo() {
        let pcm = [128u8, 64, 192, 0];
        let wav = build_wav(2, 11025, 8, &[], None, &pcm);
        let parsed = parse_wav(&wav).expect("valid 8-bit stereo wav");
        assert_eq!(parsed.meta.channels, 2);
        assert_eq!(parsed.meta.sample_rate, 11025);
        assert_eq!(parsed.meta.sample_width, 1);
        assert_eq!(parsed.meta.frame_count, 2);
        assert_eq!(parsed.pcm, &pcm);
    }

    #[test]
    fn rejects_malformed_inputs() {
        assert_eq!(parse_wav(b"RIFF"), Err(WavError::TruncatedHeader));

        let bad_bits = build_wav(1, 22050, 4, &[], None, &[0, 0]);
        assert_eq!(parse_wav(&bad_bits), Err(WavError::UnsupportedBitDepth(4)));

        let mut neg = build_wav(1, 22050, 16, &[], None, &[0, 0]);
        neg[16..20].copy_from_slice(&(-4i32).to_le_bytes());
        assert_eq!(parse_wav(&neg), Err(WavError::NegativeChunkSize));

        let no_data = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x22\x56\x00\x00\x44\xac\x00\x00\x02\x00\x10\x00";
        assert_eq!(parse_wav(no_data), Err(WavError::MissingDataChunk));
    }
}
