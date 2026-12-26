//! Opus codec and Ogg Opus file decode (Emscripten removal
//! E3.3).
//!
//! Ryan approved `opus-rs` 0.1.42 plus `libm` on
//! 2026-12-25; the dependency audit lives in
//! `rust/DEPENDENCIES.md`. This module is the only place
//! that names the crate: mono 48 kHz encode for VoIP,
//! decode with packet-loss concealment, reset by recreate
//! (the crate has no reset call), and `.opus` file decode
//! over our Ogg demux matching `snd_codec_opus.c`:
//! seekable single stream, mono or stereo, 48 kHz signed
//! 16-bit interleaved output, pre-skip trimmed, granule
//! position giving total length.
//!
//! Decoder and encoder state are boxed: without the
//! crate's heap feature a decoder is about 175 KB and must
//! never travel through the stack by value more than once.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use crate::ogg::{OggError, OggReader};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpusError {
    BadMagic,
    Truncated,
    BadHeader,
    Unsupported,
    BadPacket,
    EncodeFailed,
}

impl From<OggError> for OpusError {
    fn from(e: OggError) -> Self {
        match e {
            OggError::BadMagic => OpusError::BadMagic,
            OggError::Truncated => OpusError::Truncated,
            OggError::BadCrc | OggError::BadPage => OpusError::BadPacket,
        }
    }
}

pub const OPUS_SAMPLE_RATE: u32 = 48_000;
/// 20 ms at 48 kHz (`VOIP_MAX_FRAME_SAMPLES`).
pub const VOIP_FRAME_SAMPLES: usize = 960;
/// Up to 3 frames per VoIP packet (`VOIP_MAX_PACKET_FRAMES`).
pub const VOIP_MAX_PACKET_FRAMES: usize = 3;
pub const VOIP_MAX_PACKET_SAMPLES: usize = VOIP_FRAME_SAMPLES * VOIP_MAX_PACKET_FRAMES;

fn f32_to_i16(sample: f32) -> i16 {
    // libopus float to i16: scale by 32768, round, clamp.
    let scaled = sample * 32768.0;
    let rounded = if scaled >= 0.0 {
        scaled + 0.5
    } else {
        scaled - 0.5
    };
    if rounded > 32767.0 {
        32767
    } else if rounded < -32768.0 {
        -32768
    } else {
        rounded as i16
    }
}

/// Mono 48 kHz VoIP encoder, application VOIP, default
/// bitrate and complexity, matching retained C which makes
/// no control calls beyond reset.
pub struct VoipEncoder {
    inner: Box<opus_rs::OpusEncoder>,
}

impl VoipEncoder {
    pub fn new() -> Result<Self, OpusError> {
        Ok(Self {
            inner: Box::new(
                opus_rs::OpusEncoder::new(OPUS_SAMPLE_RATE as i32, 1, opus_rs::Application::Voip)
                    .map_err(|_| OpusError::EncodeFailed)?,
            ),
        })
    }

    /// Reset is recreate: the crate exposes no reset call,
    /// and C resets on every new generation.
    pub fn reset(&mut self) {
        if let Ok(fresh) = Self::new() {
            *self = fresh;
        }
    }

    /// Encode 1 to 3 frames of 960 mono samples into one
    /// packet. Output buffer is the C 1024-byte outgoing
    /// buffer size.
    pub fn encode(&mut self, samples: &[i16]) -> Result<Vec<u8>, OpusError> {
        if samples.is_empty()
            || !samples.len().is_multiple_of(VOIP_FRAME_SAMPLES)
            || samples.len() > VOIP_MAX_PACKET_SAMPLES
        {
            return Err(OpusError::BadPacket);
        }
        let mut out = vec![0u8; 1024];
        let written = self
            .inner
            .encode_i16(samples, samples.len(), &mut out)
            .map_err(|_| OpusError::EncodeFailed)?;
        out.truncate(written);
        Ok(out)
    }
}

/// Opus decoder for one channel count at 48 kHz. VoIP
/// receive keeps one per sender; file decode keeps one
/// per stream.
pub struct OpusDecoder {
    inner: Box<opus_rs::OpusDecoder>,
    channels: usize,
}

impl OpusDecoder {
    pub fn new(channels: usize) -> Result<Self, OpusError> {
        if channels != 1 && channels != 2 {
            return Err(OpusError::Unsupported);
        }
        Ok(Self {
            inner: Box::new(
                opus_rs::OpusDecoder::new(OPUS_SAMPLE_RATE as i32, channels)
                    .map_err(|_| OpusError::BadPacket)?,
            ),
            channels,
        })
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Reset by recreate, matching `OPUS_RESET_STATE` legs
    /// on generation change, misorder, and excessive drop.
    pub fn reset(&mut self) {
        if let Ok(fresh) = Self::new(self.channels) {
            *self = fresh;
        }
    }

    /// Decode one packet to interleaved i16. An empty
    /// packet is packet-loss concealment for
    /// `conceal_frames` mono frames, matching C
    /// `opus_decode(decoder, NULL, 0, ..., 2880, 0)` gap
    /// fill. Returns samples per channel written.
    pub fn decode(&mut self, packet: &[u8], conceal_frames: usize) -> Result<Vec<i16>, OpusError> {
        let capacity = if packet.is_empty() {
            conceal_frames.max(1) * VOIP_FRAME_SAMPLES
        } else {
            // Longest Opus packet is 120 ms: 5760 per channel.
            5760
        };
        let mut float_out = vec![0.0f32; capacity * self.channels];
        let frames = self
            .inner
            .decode(packet, capacity, &mut float_out)
            .map_err(|_| OpusError::BadPacket)?;
        float_out.truncate(frames * self.channels);
        Ok(float_out.iter().map(|&s| f32_to_i16(s)).collect())
    }
}

/// `OpusHead` facts the sound contract needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpusFileInfo {
    pub channels: u32,
    pub sample_rate: u32,
    pub pre_skip: u32,
    /// Total PCM frames from final granule minus pre-skip,
    /// when the stream declares it.
    pub total_frames: Option<u64>,
}

fn parse_head(packet: &[u8]) -> Result<(u32, u32), OpusError> {
    if packet.len() < 19 || &packet[0..8] != b"OpusHead" {
        return Err(OpusError::BadMagic);
    }
    let version = packet[8];
    if version >> 4 != 0 {
        return Err(OpusError::Unsupported);
    }
    let channels = packet[9] as u32;
    if channels != 1 && channels != 2 {
        return Err(OpusError::Unsupported);
    }
    let pre_skip = u16::from_le_bytes(packet[10..12].try_into().unwrap()) as u32;
    let mapping_family = packet[18];
    if mapping_family != 0 {
        // Family 0 is mono/stereo; multistream families are
        // outside the snd_codec_opus.c contract, which
        // rejects stream_count other than 1.
        return Err(OpusError::Unsupported);
    }
    Ok((channels, pre_skip))
}

/// Decode a whole `.opus` file: header, tags skipped,
/// audio packets decoded, pre-skip trimmed from the head,
/// tail trimmed to granule total. Faults are values.
pub fn decode_opus_file(bytes: &[u8]) -> Result<(OpusFileInfo, Vec<i16>), OpusError> {
    let mut reader = OggReader::new(bytes);
    let head = reader.next_packet()?.ok_or(OpusError::Truncated)?;
    if !head.beginning_of_stream {
        return Err(OpusError::BadHeader);
    }
    let serial = head.stream_serial;
    let (channels, pre_skip) = parse_head(&head.data)?;
    let tags = reader.next_packet()?.ok_or(OpusError::Truncated)?;
    if tags.stream_serial != serial || !tags.data.starts_with(b"OpusTags") {
        return Err(OpusError::BadHeader);
    }
    let mut decoder = OpusDecoder::new(channels as usize)?;
    let mut pcm: Vec<i16> = Vec::new();
    let mut final_granule: Option<u64> = None;
    while let Some(packet) = reader.next_packet()? {
        if packet.stream_serial != serial {
            // Chained or multiplexed: C rejects stream_count
            // other than 1 at open.
            return Err(OpusError::Unsupported);
        }
        if packet.data.is_empty() {
            continue;
        }
        let decoded = decoder.decode(&packet.data, 1)?;
        pcm.extend_from_slice(&decoded);
        if packet.granule != u64::MAX {
            final_granule = Some(packet.granule);
        }
    }
    let ch = channels as usize;
    let skip = (pre_skip as usize).min(pcm.len() / ch);
    pcm.drain(..skip * ch);
    let total_frames = final_granule.map(|g| g.saturating_sub(pre_skip as u64));
    if let Some(total) = total_frames {
        let keep = (total as usize).min(pcm.len() / ch);
        pcm.truncate(keep * ch);
    }
    Ok((
        OpusFileInfo {
            channels,
            sample_rate: OPUS_SAMPLE_RATE,
            pre_skip,
            total_frames,
        },
        pcm,
    ))
}

/// Build an Ogg Opus file from mono or stereo packets.
/// Test and fixture support; the product never writes
/// `.opus` files.
#[cfg(test)]
pub(crate) fn mux_opus_file(
    channels: u8,
    pre_skip: u16,
    packets: &[Vec<u8>],
    granule_step: u64,
) -> Vec<u8> {
    fn page(serial: u32, seq: u32, granule: u64, flags: u8, packets: &[&[u8]]) -> Vec<u8> {
        let mut segments: Vec<u8> = Vec::new();
        let mut data: Vec<u8> = Vec::new();
        for packet in packets {
            let mut rest = *packet;
            loop {
                let take = rest.len().min(255);
                segments.push(take as u8);
                data.extend_from_slice(&rest[..take]);
                rest = &rest[take..];
                if take < 255 {
                    break;
                }
            }
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"OggS");
        out.push(0);
        out.push(flags);
        out.extend_from_slice(&granule.to_le_bytes());
        out.extend_from_slice(&serial.to_le_bytes());
        out.extend_from_slice(&seq.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.push(segments.len() as u8);
        out.extend_from_slice(&segments);
        out.extend_from_slice(&data);
        // Ogg CRC, polynomial 0x04c11db7, crc field zeroed.
        let mut table = [0u32; 256];
        for (i, entry) in table.iter_mut().enumerate() {
            let mut r = (i as u32) << 24;
            for _ in 0..8 {
                r = if r & 0x8000_0000 != 0 {
                    (r << 1) ^ 0x04c1_1db7
                } else {
                    r << 1
                };
            }
            *entry = r;
        }
        let mut crc = 0u32;
        for &b in &out {
            crc = (crc << 8) ^ table[(((crc >> 24) as u8) ^ b) as usize];
        }
        out[22..26].copy_from_slice(&crc.to_le_bytes());
        out
    }
    let serial = 0x0975_u32;
    let mut head = Vec::new();
    head.extend_from_slice(b"OpusHead");
    head.push(1);
    head.push(channels);
    head.extend_from_slice(&pre_skip.to_le_bytes());
    head.extend_from_slice(&48000u32.to_le_bytes());
    head.extend_from_slice(&0i16.to_le_bytes());
    head.push(0);
    let mut out = page(serial, 0, 0, 0x02, &[&head]);
    out.extend(page(serial, 1, 0, 0, &[b"OpusTags\x04\0\0\0test\0\0\0\0"]));
    let mut granule = 0u64; // final granule counts pre-skip samples
    for (i, packet) in packets.iter().enumerate() {
        granule += granule_step;
        let flags = if i + 1 == packets.len() { 0x04 } else { 0 };
        out.extend(page(serial, 2 + i as u32, granule, flags, &[packet]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn tone(frames: usize, freq: f32) -> Vec<i16> {
        (0..frames)
            .map(|i| {
                let phase = 2.0 * core::f32::consts::PI * freq * i as f32 / 48000.0;
                (phase.sin() * 12000.0) as i16
            })
            .collect()
    }

    #[test]
    fn voip_roundtrip_within_tolerance() {
        let mut encoder = VoipEncoder::new().unwrap();
        let mut decoder = OpusDecoder::new(1).unwrap();
        let input = tone(VOIP_FRAME_SAMPLES * 3, 440.0);
        let packet = encoder.encode(&input).unwrap();
        assert!(!packet.is_empty() && packet.len() <= 1024);
        let output = decoder.decode(&packet, 1).unwrap();
        assert_eq!(output.len(), VOIP_FRAME_SAMPLES * 3);
        // Lossy codec: energy preserved, waveform correlated.
        let in_energy: f64 = input.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let out_energy: f64 = output.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let ratio = out_energy / in_energy;
        assert!(ratio > 0.5 && ratio < 2.0, "energy ratio {ratio}");
    }

    #[test]
    fn plc_on_empty_packet_and_reset() {
        let mut encoder = VoipEncoder::new().unwrap();
        let mut decoder = OpusDecoder::new(1).unwrap();
        let packet = encoder.encode(&tone(VOIP_FRAME_SAMPLES, 220.0)).unwrap();
        let _ = decoder.decode(&packet, 1).unwrap();
        // Empty packet conceals one frame, C gap-fill shape.
        let concealed = decoder.decode(&[], 1).unwrap();
        assert_eq!(concealed.len(), VOIP_FRAME_SAMPLES);
        // Reset by recreate: same packet decodes as fresh.
        decoder.reset();
        let again = decoder.decode(&packet, 1).unwrap();
        let mut fresh = OpusDecoder::new(1).unwrap();
        assert_eq!(again, fresh.decode(&packet, 1).unwrap());
        encoder.reset();
        let repacket = encoder.encode(&tone(VOIP_FRAME_SAMPLES, 220.0)).unwrap();
        assert_eq!(repacket, packet);
    }

    #[test]
    fn opus_file_decode_trims_pre_skip_and_tail() {
        let mut encoder = VoipEncoder::new().unwrap();
        let packets: Vec<Vec<u8>> = (0..4)
            .map(|_| encoder.encode(&tone(VOIP_FRAME_SAMPLES, 330.0)).unwrap())
            .collect();
        // Pre-skip 312 is the usual libopus encoder delay;
        // granule total declares 4*960-312 audible frames.
        let bytes = mux_opus_file(1, 312, &packets, VOIP_FRAME_SAMPLES as u64);
        let (info, pcm) = decode_opus_file(&bytes).unwrap();
        assert_eq!(info.channels, 1);
        assert_eq!(info.sample_rate, 48000);
        assert_eq!(info.pre_skip, 312);
        assert_eq!(info.total_frames, Some(4 * 960 - 312));
        assert_eq!(pcm.len(), 4 * 960 - 312);
        assert!(pcm.iter().any(|&s| s != 0));
    }

    #[test]
    fn opus_file_faults_are_values() {
        assert_eq!(decode_opus_file(b""), Err(OpusError::Truncated));
        assert_eq!(
            decode_opus_file(b"not ogg at all, padded to twenty seven bytes.."),
            Err(OpusError::BadMagic)
        );
        // Bad head magic inside a valid page.
        let bytes = mux_opus_file(1, 0, &[], 960);
        let mut corrupted = bytes.clone();
        let pos = corrupted.windows(8).position(|w| w == b"OpusHead").unwrap();
        corrupted[pos] = b'X';
        // CRC now fails first; either fault is a value.
        assert!(decode_opus_file(&corrupted).is_err());
        // Unsupported channel count in head.
        let bytes = mux_opus_file(6, 0, &[], 960);
        assert_eq!(decode_opus_file(&bytes), Err(OpusError::Unsupported));
        // Encode shape faults.
        let mut encoder = VoipEncoder::new().unwrap();
        assert_eq!(encoder.encode(&[]), Err(OpusError::BadPacket));
        assert_eq!(encoder.encode(&[0i16; 100]), Err(OpusError::BadPacket));
        assert_eq!(
            encoder.encode(&vec![0i16; VOIP_FRAME_SAMPLES * 4]),
            Err(OpusError::BadPacket)
        );
        assert_eq!(OpusDecoder::new(3).err(), Some(OpusError::Unsupported));
    }
}
