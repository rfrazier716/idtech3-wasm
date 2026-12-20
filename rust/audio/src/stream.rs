//! Lazily allocated raw PCM streaming ring buffers (music, cinematics, VoIP).
//!
//! Replaces C's static 16.9 MB `s_rawsamples[MAX_RAW_STREAMS][MAX_RAW_SAMPLES]`
//! 2D array with sparse `Option<RawStream>` slots allocated only when a stream
//! is actually used.

use alloc::vec;
use alloc::vec::Vec;

use crate::spatial::StereoGain;

/// Ring buffer length per raw stream (must stay a power of two).
pub const RAW_RING_FRAMES: usize = 16384;
const RAW_RING_MASK: usize = RAW_RING_FRAMES - 1;

/// Stereo integer accumulation frame (matches Quake's `portable_samplepair_t`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StereoFrame {
    pub left: i32,
    pub right: i32,
}

impl StereoFrame {
    pub const ZERO: Self = Self { left: 0, right: 0 };
}

/// Parameters describing a push of raw PCM samples onto a stream.
#[derive(Clone, Copy, Debug)]
pub struct RawPush<'a> {
    pub stream: usize,
    pub frames: usize,
    pub sample_rate: u32,
    pub sample_width: u8,
    pub channels: u16,
    pub data: &'a [u8],
    pub gain: StereoGain,
}

/// One active raw PCM ring buffer.
#[derive(Clone, Debug)]
pub struct RawStream {
    end_frame: i32,
    ring: Vec<StereoFrame>,
}

impl RawStream {
    fn allocated() -> Self {
        Self {
            end_frame: 0,
            ring: vec![StereoFrame::ZERO; RAW_RING_FRAMES],
        }
    }

    pub fn end_frame(&self) -> i32 {
        self.end_frame
    }

    pub fn reset(&mut self) {
        self.end_frame = 0;
    }

    pub fn frame_at(&self, timeline_frame: i32) -> StereoFrame {
        self.ring[(timeline_frame as usize) & RAW_RING_MASK]
    }
}

/// Sparse pool of raw PCM streams (stream 0 = music/cinematics; 1.. = VoIP).
#[derive(Clone, Debug)]
pub struct RawStreamPool {
    streams: Vec<Option<RawStream>>,
}

impl RawStreamPool {
    pub fn new(capacity: usize) -> Self {
        Self {
            streams: vec![None; capacity],
        }
    }

    /// Pre-allocate stream 0 (music/cinematics) so steady-state music streaming
    /// performs zero heap allocations.
    pub fn preallocate_stream(&mut self, stream: usize) {
        if let Some(slot) = self.streams.get_mut(stream) {
            if slot.is_none() {
                *slot = Some(RawStream::allocated());
            }
        }
    }

    pub fn capacity(&self) -> usize {
        self.streams.len()
    }

    pub fn reset_all(&mut self) {
        for slot in &mut self.streams {
            if let Some(stream) = slot {
                stream.reset();
            }
        }
    }

    pub fn reset_stream(&mut self, stream: usize) {
        if let Some(Some(s)) = self.streams.get_mut(stream) {
            s.reset();
        }
    }

    pub fn end_frame(&self, stream: usize) -> i32 {
        self.streams
            .get(stream)
            .and_then(Option::as_ref)
            .map_or(0, RawStream::end_frame)
    }

    pub fn clamp_min_end(&mut self, stream: usize, min_frame: i32) {
        if let Some(slot) = self.streams.get_mut(stream) {
            if slot.is_none() {
                *slot = Some(RawStream::allocated());
            }
            if let Some(s) = slot {
                if s.end_frame < min_frame {
                    s.end_frame = min_frame;
                }
            }
        }
    }

    pub fn active_streams(&self) -> impl Iterator<Item = (usize, &RawStream)> {
        self.streams
            .iter()
            .enumerate()
            .filter_map(|(idx, slot)| slot.as_ref().map(|s| (idx, s)))
    }

    /// Resample and append raw PCM samples into `push.stream`.
    /// Returns `true` if the stream overflowed past `sound_time + RAW_RING_FRAMES`.
    pub fn push(&mut self, push: RawPush<'_>, sound_time: i32, output_rate: u32) -> bool {
        let Some(slot) = self.streams.get_mut(push.stream) else {
            return false;
        };
        if push.frames == 0 || output_rate == 0 || push.sample_rate == 0 {
            return false;
        }
        let stream = slot.get_or_insert_with(RawStream::allocated);
        if stream.end_frame < sound_time {
            stream.end_frame = sound_time;
        }

        let scale = (push.sample_rate as f32) / (output_rate as f32);
        let mut vol_l = push.gain.left;
        let mut vol_r = push.gain.right;

        match (push.channels, push.sample_width) {
            (2, 2) => {
                if scale == 1.0 {
                    for i in 0..push.frames {
                        let off = i * 4;
                        if off + 3 >= push.data.len() {
                            break;
                        }
                        let l = i16::from_le_bytes([push.data[off], push.data[off + 1]]);
                        let r = i16::from_le_bytes([push.data[off + 2], push.data[off + 3]]);
                        let dst = (stream.end_frame as usize) & RAW_RING_MASK;
                        stream.end_frame = stream.end_frame.wrapping_add(1);
                        stream.ring[dst] = StereoFrame {
                            left: i32::from(l).wrapping_mul(vol_l),
                            right: i32::from(r).wrapping_mul(vol_r),
                        };
                    }
                } else {
                    let mut i = 0usize;
                    loop {
                        let src = ((i as f32) * scale) as usize;
                        if src >= push.frames {
                            break;
                        }
                        let off = src * 4;
                        if off + 3 >= push.data.len() {
                            break;
                        }
                        let l = i16::from_le_bytes([push.data[off], push.data[off + 1]]);
                        let r = i16::from_le_bytes([push.data[off + 2], push.data[off + 3]]);
                        let dst = (stream.end_frame as usize) & RAW_RING_MASK;
                        stream.end_frame = stream.end_frame.wrapping_add(1);
                        stream.ring[dst] = StereoFrame {
                            left: i32::from(l).wrapping_mul(vol_l),
                            right: i32::from(r).wrapping_mul(vol_r),
                        };
                        i += 1;
                    }
                }
            }
            (1, 2) => {
                let mut i = 0usize;
                loop {
                    let src = ((i as f32) * scale) as usize;
                    if src >= push.frames {
                        break;
                    }
                    let off = src * 2;
                    if off + 1 >= push.data.len() {
                        break;
                    }
                    let s = i16::from_le_bytes([push.data[off], push.data[off + 1]]);
                    let dst = (stream.end_frame as usize) & RAW_RING_MASK;
                    stream.end_frame = stream.end_frame.wrapping_add(1);
                    stream.ring[dst] = StereoFrame {
                        left: i32::from(s).wrapping_mul(vol_l),
                        right: i32::from(s).wrapping_mul(vol_r),
                    };
                    i += 1;
                }
            }
            (2, 1) => {
                // Quake 3 treats 8-bit stereo raw streams as signed bytes (`char *`).
                vol_l = vol_l.wrapping_mul(256);
                vol_r = vol_r.wrapping_mul(256);
                let mut i = 0usize;
                loop {
                    let src = ((i as f32) * scale) as usize;
                    if src >= push.frames {
                        break;
                    }
                    let off = src * 2;
                    if off + 1 >= push.data.len() {
                        break;
                    }
                    let l = i32::from(push.data[off] as i8);
                    let r = i32::from(push.data[off + 1] as i8);
                    let dst = (stream.end_frame as usize) & RAW_RING_MASK;
                    stream.end_frame = stream.end_frame.wrapping_add(1);
                    stream.ring[dst] = StereoFrame {
                        left: l.wrapping_mul(vol_l),
                        right: r.wrapping_mul(vol_r),
                    };
                    i += 1;
                }
            }
            (1, 1) => {
                // Quake 3 treats 8-bit mono raw streams as unsigned bytes centered at 128.
                vol_l = vol_l.wrapping_mul(256);
                vol_r = vol_r.wrapping_mul(256);
                let mut i = 0usize;
                loop {
                    let src = ((i as f32) * scale) as usize;
                    if src >= push.frames {
                        break;
                    }
                    if src >= push.data.len() {
                        break;
                    }
                    let s = i32::from(push.data[src]) - 128;
                    let dst = (stream.end_frame as usize) & RAW_RING_MASK;
                    stream.end_frame = stream.end_frame.wrapping_add(1);
                    stream.ring[dst] = StereoFrame {
                        left: s.wrapping_mul(vol_l),
                        right: s.wrapping_mul(vol_r),
                    };
                    i += 1;
                }
            }
            _ => {}
        }

        stream.end_frame > sound_time.wrapping_add(RAW_RING_FRAMES as i32)
    }
}
