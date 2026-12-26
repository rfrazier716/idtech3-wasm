//! Stereo PCM mixing, below-API tap recording, and output format encoding.
//!
//! Replaces C's global `paintbuffer`, `snd_p`/`snd_linear_count`/`snd_out`
//! globals, and linked-chunk painters with a reusable owned [`MixScratch`] and
//! typed PCM encoders.

use alloc::vec;
use alloc::vec::Vec;

use crate::bank::{PcmClip, SoundBank};
use crate::spatial::sine_f64;
use crate::stream::{RawStreamPool, StereoFrame};
use crate::voices::{ActiveVoice, MergedLoop, StartTiming};

/// Maximum stereo frames accumulated per mix chunk (`PAINTBUFFER_SIZE`).
pub const MIX_CHUNK_FRAMES: usize = 4096;

/// Samples per block of the reference's clip storage (`SND_CHUNK_SIZE`). Clips are
/// contiguous here; only the Doppler cursor still depends on the block size.
const DOPPLER_BLOCK_SAMPLES: usize = 1024;

/// Sample encoding written to the host audio buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleFormat {
    Unsigned8,
    Signed16,
    Float32,
}

impl SampleFormat {
    pub const fn bytes_per_sample(self) -> usize {
        match self {
            Self::Unsigned8 => 1,
            Self::Signed16 => 2,
            Self::Float32 => 4,
        }
    }

    pub const fn sample_bits(self) -> i32 {
        (self.bytes_per_sample() * 8) as i32
    }

    pub const fn is_float(self) -> bool {
        matches!(self, Self::Float32)
    }

    /// Encode one shifted 16-bit-range sample into little-endian bytes plus length.
    pub fn encode_sample(self, shifted_val: i32) -> ([u8; 4], usize) {
        match self {
            Self::Float32 => {
                // Clamp to [-32767, 32767] matching Quake 3 so float output peaks at +/-1.0.
                let sample = (shifted_val.clamp(-32767, 32767) as f32) / 32767.0_f32;
                (sample.to_le_bytes(), 4)
            }
            Self::Signed16 => {
                let bytes = (shifted_val.clamp(-32768, 32767) as i16).to_le_bytes();
                ([bytes[0], bytes[1], 0, 0], 2)
            }
            Self::Unsigned8 => {
                let clamped = shifted_val.clamp(-32768, 32767);
                ([((clamped >> 8) + 128) as u8, 0, 0, 0], 1)
            }
        }
    }
}

/// Output hardware/host PCM layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputSpec {
    pub sample_rate: u32,
    pub channels: u16,
    pub format: SampleFormat,
    /// Total multi-channel sample frames in the host ring buffer (`dma.fullsamples`).
    pub ring_frames: usize,
    /// Alignment granularity for DMA submissions (`dma.submission_chunk`).
    pub submission_chunk: usize,
}

impl OutputSpec {
    pub const fn frame_bytes(self) -> usize {
        self.format.bytes_per_sample() * (self.channels as usize)
    }

    pub const fn ring_bytes(self) -> usize {
        self.ring_frames * self.frame_bytes()
    }
}

/// Category of an active source observed by the below-API mixer tap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapKind {
    Dynamic,
    Looped,
    RawStream,
}

/// One resolved mixing contribution captured below the sound API.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TapEntry {
    pub kind: TapKind,
    /// Channel slot index (dynamic/loop) or raw stream index.
    pub slot: u32,
    /// Sound handle (`SoundId`) for voices/loops, or stream index for raw streams.
    pub sound_id: u32,
    /// Source entity number (`-1` for loops and non-entity raw streams).
    pub entity: i32,
    /// Source entity channel (`0` for loops and raw streams).
    pub ent_channel: i32,
    /// Effective left gain (`left_vol * snd_vol` for voices/loops, `0` for raw streams).
    pub left_gain: i32,
    /// Effective right gain (`right_vol * snd_vol` for voices/loops, `0` for raw streams).
    pub right_gain: i32,
    /// Sample frame position inside the clip (or timeline frame for raw streams).
    pub sample_pos: i32,
    /// Number of output frames mixed from this source in the current chunk.
    pub sample_count: i32,
    /// Active Doppler scale (`1.0` when Doppler is inactive).
    pub doppler_scale: f32,
}

/// Target destination for encoded PCM output.
pub enum OutputSink<'a> {
    /// Circular host DMA buffer (`dma.buffer`) indexed modulo `spec.ring_frames`.
    Ring {
        buffer: &'a mut [u8],
        avi_stereo16: Option<&'a mut Vec<u8>>,
    },
    /// Contiguous linear PCM buffer starting at offset 0 (used by tests and one-call hosts).
    Linear {
        buffer: &'a mut [u8],
        written: usize,
    },
}

/// Reusable scratch storage for mixing chunks and tap entries (zero steady-state allocs).
#[derive(Clone, Debug)]
pub struct MixScratch {
    frames: Vec<StereoFrame>,
    tap: Vec<TapEntry>,
}

impl MixScratch {
    pub fn new() -> Self {
        Self {
            frames: vec![StereoFrame::ZERO; MIX_CHUNK_FRAMES],
            tap: Vec::with_capacity(256),
        }
    }

    pub fn clear_tap(&mut self) {
        self.tap.clear();
    }

    pub fn tap_entries(&self) -> &[TapEntry] {
        &self.tap
    }

    /// Mix `[start_frame, end_frame)` in chunks of at most `MIX_CHUNK_FRAMES`
    /// and write formatted PCM into `sink`. Returns the number of frames mixed.
    #[allow(clippy::too_many_arguments)]
    pub fn mix_range(
        &mut self,
        start_frame: i32,
        end_frame: i32,
        master_scale: i32,
        test_tone: bool,
        spec: OutputSpec,
        bank: &SoundBank,
        voices: &[Option<ActiveVoice>],
        loops: &[MergedLoop],
        raw_streams: &RawStreamPool,
        record_tap: bool,
        mut sink: OutputSink<'_>,
    ) -> usize {
        if end_frame <= start_frame {
            return 0;
        }
        let mut cursor = start_frame;
        let mut total_frames = 0usize;

        while cursor < end_frame {
            let chunk_end = if end_frame - cursor > MIX_CHUNK_FRAMES as i32 {
                cursor + MIX_CHUNK_FRAMES as i32
            } else {
                end_frame
            };
            let chunk_len = (chunk_end - cursor) as usize;
            self.frames[..chunk_len].fill(StereoFrame::ZERO);

            // 1. Mix active raw PCM streams.
            for (stream_idx, stream) in raw_streams.active_streams() {
                if stream.end_frame() >= cursor {
                    let stop = chunk_end.min(stream.end_frame());
                    let count = (stop - cursor).max(0) as usize;
                    if record_tap && count > 0 {
                        self.tap.push(TapEntry {
                            kind: TapKind::RawStream,
                            slot: stream_idx as u32,
                            sound_id: stream_idx as u32,
                            entity: -1,
                            ent_channel: 0,
                            left_gain: 0,
                            right_gain: 0,
                            sample_pos: cursor,
                            sample_count: count as i32,
                            doppler_scale: 1.0,
                        });
                    }
                    for (i, frame) in self.frames.iter_mut().enumerate().take(count) {
                        let s = stream.frame_at(cursor + i as i32);
                        frame.left = frame.left.wrapping_add(s.left);
                        frame.right = frame.right.wrapping_add(s.right);
                    }
                }
            }

            // 2. Mix active dynamic voices.
            for (slot_idx, slot) in voices.iter().enumerate() {
                let Some(voice) = slot else {
                    continue;
                };
                if voice.gain.is_silent() {
                    continue;
                }
                let StartTiming::Scheduled(start_sample) = voice.timing else {
                    continue;
                };
                let Some(clip) = bank.get(voice.sound).and_then(|a| a.clip.as_ref()) else {
                    continue;
                };
                if clip.frame_count == 0 {
                    continue;
                }

                let sample_offset = cursor - start_sample;
                if sample_offset < 0 {
                    continue;
                }
                let clip_len = clip.frame_count as i32;
                let mut count = chunk_end - cursor;
                if sample_offset + count > clip_len {
                    count = clip_len - sample_offset;
                }
                if count <= 0 {
                    continue;
                }

                let left_vol = voice.gain.left.wrapping_mul(master_scale);
                let right_vol = voice.gain.right.wrapping_mul(master_scale);

                if record_tap {
                    self.tap.push(TapEntry {
                        kind: TapKind::Dynamic,
                        slot: slot_idx as u32,
                        sound_id: voice.sound.0 as u32,
                        entity: voice.entity,
                        ent_channel: voice.ent_channel,
                        left_gain: left_vol,
                        right_gain: right_vol,
                        sample_pos: sample_offset,
                        sample_count: count,
                        doppler_scale: 1.0,
                    });
                }

                self.accumulate_clip(
                    clip,
                    left_vol,
                    right_vol,
                    None,
                    1.0,
                    sample_offset as usize,
                    0,
                    count as usize,
                );
            }

            // 3. Mix merged looping channels (wrapping around clip boundaries).
            for (slot_idx, lp) in loops.iter().enumerate() {
                if lp.gain.is_silent() {
                    continue;
                }
                let Some(clip) = bank.get(lp.sound).and_then(|a| a.clip.as_ref()) else {
                    continue;
                };
                if clip.frame_count == 0 {
                    continue;
                }

                let clip_len = clip.frame_count as i32;
                let left_vol = lp.gain.left.wrapping_mul(master_scale);
                let right_vol = lp.gain.right.wrapping_mul(master_scale);

                let mut ltime = cursor;
                while ltime < chunk_end {
                    let sample_offset = ltime.rem_euclid(clip_len);
                    let mut count = chunk_end - ltime;
                    if sample_offset + count > clip_len {
                        count = clip_len - sample_offset;
                    }
                    if count <= 0 {
                        break;
                    }

                    if record_tap {
                        self.tap.push(TapEntry {
                            kind: TapKind::Looped,
                            slot: slot_idx as u32,
                            sound_id: lp.sound.0 as u32,
                            entity: -1,
                            ent_channel: 0,
                            left_gain: left_vol,
                            right_gain: right_vol,
                            sample_pos: sample_offset,
                            sample_count: count,
                            doppler_scale: lp.doppler.unwrap_or(1.0),
                        });
                    }

                    self.accumulate_clip(
                        clip,
                        left_vol,
                        right_vol,
                        lp.doppler,
                        lp.prev_doppler,
                        sample_offset as usize,
                        (ltime - cursor) as usize,
                        count as usize,
                    );
                    ltime += count;
                }
            }

            // 4. Optional sine-wave diagnostic tone (`s_testsound`).
            if test_tone {
                for (i, frame) in self.frames.iter_mut().enumerate().take(chunk_len) {
                    let v = (sine_f64(((cursor + i as i32) as f64) * 0.1) * 20000.0 * 256.0) as i32;
                    *frame = StereoFrame { left: v, right: v };
                }
            }

            // 5. Encode accumulated frames into the target sink.
            sink = self.encode_chunk(cursor, chunk_len, spec, sink);

            cursor = chunk_end;
            total_frames += chunk_len;
        }

        total_frames
    }

    #[allow(clippy::too_many_arguments)]
    fn accumulate_clip(
        &mut self,
        clip: &PcmClip,
        left_vol: i32,
        right_vol: i32,
        doppler: Option<f32>,
        prev_doppler: f32,
        sample_offset: usize,
        buffer_offset: usize,
        count: usize,
    ) {
        let ch = clip.channels.count();
        let total_samples = clip.samples.len();
        if total_samples == 0 {
            return;
        }

        match doppler {
            None => {
                if count == 0 || (left_vol == 0 && right_vol == 0) {
                    return;
                }
                let dst = &mut self.frames[buffer_offset..buffer_offset + count];
                if ch == 2 {
                    if let Some(src) = sample_offset.checked_mul(2).and_then(|start| {
                        count
                            .checked_mul(2)
                            .and_then(|len| start.checked_add(len))
                            .and_then(|end| clip.samples.get(start..end))
                    }) {
                        for (frame, pair) in dst.iter_mut().zip(src.as_chunks::<2>().0) {
                            let l = i32::from(pair[0]);
                            let r = i32::from(pair[1]);
                            frame.left = frame.left.wrapping_add(l.wrapping_mul(left_vol) >> 8);
                            frame.right = frame.right.wrapping_add(r.wrapping_mul(right_vol) >> 8);
                        }
                    } else {
                        let mut idx = sample_offset.wrapping_mul(2) & !1;
                        for frame in dst {
                            let l = i32::from(clip.samples[idx % total_samples]);
                            let r = i32::from(clip.samples[(idx + 1) % total_samples]);
                            frame.left = frame.left.wrapping_add(l.wrapping_mul(left_vol) >> 8);
                            frame.right = frame.right.wrapping_add(r.wrapping_mul(right_vol) >> 8);
                            idx += 2;
                        }
                    }
                } else if let Some(src) = sample_offset
                    .checked_add(count)
                    .and_then(|end| clip.samples.get(sample_offset..end))
                {
                    for (frame, &sample) in dst.iter_mut().zip(src) {
                        let s = i32::from(sample);
                        frame.left = frame.left.wrapping_add(s.wrapping_mul(left_vol) >> 8);
                        frame.right = frame.right.wrapping_add(s.wrapping_mul(right_vol) >> 8);
                    }
                } else {
                    let mut idx = sample_offset % total_samples;
                    for frame in dst {
                        let s = i32::from(clip.samples[idx]);
                        frame.left = frame.left.wrapping_add(s.wrapping_mul(left_vol) >> 8);
                        frame.right = frame.right.wrapping_add(s.wrapping_mul(right_vol) >> 8);
                        idx += 1;
                        if idx == total_samples {
                            idx = 0;
                        }
                    }
                }
            }
            Some(scale) => {
                // Quirks of the reference that can be heard, or seen in the PCM:
                // the cursor is a float relative to a block of 1024 samples, so
                // its rounding depends on the block; a loop runs on to the end
                // of its last block, which is padded with silence; with stereo,
                // an odd cursor swaps the sides and does not see the block end;
                // and the sum is rounded together with what is already mixed.
                let f_left = left_vol as f32;
                let f_right = right_vol as f32;
                let blocks = total_samples.div_ceil(DOPPLER_BLOCK_SAMPLES);
                let start = ((sample_offset as f32) * prev_doppler) as usize * ch;
                let mut block = (start / DOPPLER_BLOCK_SAMPLES) % blocks;
                let mut cursor = (start % DOPPLER_BLOCK_SAMPLES) as f32;
                let sample = |block: usize, j: usize| {
                    let at = block * DOPPLER_BLOCK_SAMPLES + j % DOPPLER_BLOCK_SAMPLES;
                    clip.samples.get(at).map_or(0.0, |&s| f32::from(s))
                };

                for frame in &mut self.frames[buffer_offset..buffer_offset + count] {
                    let from = cursor as usize;
                    cursor += scale * (ch as f32);
                    let to = cursor as usize;
                    let (mut sum_l, mut sum_r) = (0.0_f32, 0.0_f32);
                    for j in (from..to).step_by(ch) {
                        if j == DOPPLER_BLOCK_SAMPLES {
                            block = (block + 1) % blocks;
                            cursor -= DOPPLER_BLOCK_SAMPLES as f32;
                        }
                        sum_l += sample(block, j);
                        sum_r += sample(block, j + ch - 1);
                    }
                    // Doppler only ever speeds up, so `to > from`.
                    let divisor = (256 * (to - from) / ch) as f32;
                    frame.left = (frame.left as f32 + sum_l * f_left / divisor) as i32;
                    frame.right = (frame.right as f32 + sum_r * f_right / divisor) as i32;
                }
            }
        }
    }

    fn encode_chunk<'a>(
        &self,
        start_frame: i32,
        chunk_len: usize,
        spec: OutputSpec,
        sink: OutputSink<'a>,
    ) -> OutputSink<'a> {
        let channels = usize::from(spec.channels.max(1));
        let bps = spec.format.bytes_per_sample();

        match sink {
            OutputSink::Ring {
                buffer,
                mut avi_stereo16,
            } => {
                if spec.ring_frames == 0 || buffer.is_empty() {
                    return OutputSink::Ring {
                        buffer,
                        avi_stereo16,
                    };
                }
                let total_ring_samples = spec.ring_frames * channels;
                if total_ring_samples * bps > buffer.len() {
                    return OutputSink::Ring {
                        buffer,
                        avi_stereo16,
                    };
                }

                if spec.format == SampleFormat::Signed16 && channels == 2 {
                    let mut painted = start_frame;
                    let end = start_frame + chunk_len as i32;
                    let mut src_idx = 0usize;
                    while painted < end {
                        let lpos = (painted as usize) % spec.ring_frames;
                        let linear_frames = (spec.ring_frames - lpos).min((end - painted) as usize);
                        let byte_start = lpos * 4;
                        let dst_chunks = buffer[byte_start..byte_start + linear_frames * 4]
                            .as_chunks_mut::<4>()
                            .0;
                        for (out, f) in dst_chunks
                            .iter_mut()
                            .zip(&self.frames[src_idx..src_idx + linear_frames])
                        {
                            let l = ((f.left >> 8).clamp(-32768, 32767) as i16).to_le_bytes();
                            let r = ((f.right >> 8).clamp(-32768, 32767) as i16).to_le_bytes();
                            out[0] = l[0];
                            out[1] = l[1];
                            out[2] = r[0];
                            out[3] = r[1];
                        }
                        if let Some(avi) = avi_stereo16.as_deref_mut() {
                            avi.extend_from_slice(
                                &buffer[byte_start..byte_start + linear_frames * 4],
                            );
                        }
                        src_idx += linear_frames;
                        painted += linear_frames as i32;
                    }
                } else if spec.format == SampleFormat::Float32 && channels == 2 && start_frame >= 0
                {
                    let mut painted = start_frame;
                    let end = start_frame + chunk_len as i32;
                    let mut src_idx = 0usize;
                    while painted < end {
                        let lpos = (painted as usize) % spec.ring_frames;
                        let linear_frames = (spec.ring_frames - lpos).min((end - painted) as usize);
                        let byte_start = lpos * 8;
                        let dst_chunks = buffer[byte_start..byte_start + linear_frames * 8]
                            .as_chunks_mut::<8>()
                            .0;
                        for (out, f) in dst_chunks
                            .iter_mut()
                            .zip(&self.frames[src_idx..src_idx + linear_frames])
                        {
                            let l = (((f.left >> 8).clamp(-32767, 32767) as f32) / 32767.0_f32)
                                .to_le_bytes();
                            let r = (((f.right >> 8).clamp(-32767, 32767) as f32) / 32767.0_f32)
                                .to_le_bytes();
                            out[..4].copy_from_slice(&l);
                            out[4..].copy_from_slice(&r);
                        }
                        src_idx += linear_frames;
                        painted += linear_frames as i32;
                    }
                } else {
                    let mut out_sample =
                        ((start_frame as u32 as usize) * channels) % total_ring_samples;
                    for f in &self.frames[..chunk_len] {
                        for ch_idx in 0..channels {
                            let raw_val = match ch_idx {
                                0 => f.left >> 8,
                                1 => f.right >> 8,
                                _ => 0,
                            };
                            let (encoded, len) = spec.format.encode_sample(raw_val);
                            let dst = out_sample * bps;
                            buffer[dst..dst + len].copy_from_slice(&encoded[..len]);
                            out_sample += 1;
                            if out_sample == total_ring_samples {
                                out_sample = 0;
                            }
                        }
                    }
                }

                OutputSink::Ring {
                    buffer,
                    avi_stereo16,
                }
            }
            OutputSink::Linear {
                buffer,
                mut written,
            } => {
                let frame_bytes = channels * bps;
                for f in &self.frames[..chunk_len] {
                    if written + frame_bytes > buffer.len() {
                        break;
                    }
                    for ch_idx in 0..channels {
                        let raw_val = match ch_idx {
                            0 => f.left >> 8,
                            1 => f.right >> 8,
                            _ => 0,
                        };
                        let (encoded, len) = spec.format.encode_sample(raw_val);
                        buffer[written..written + len].copy_from_slice(&encoded[..len]);
                        written += len;
                    }
                }
                OutputSink::Linear { buffer, written }
            }
        }
    }
}

impl Default for MixScratch {
    fn default() -> Self {
        Self::new()
    }
}
