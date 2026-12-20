//! Append-only sound asset registry and fixed-point PCM resampler.
//!
//! Replaces C's `s_knownSfx[MAX_SFX]`, `sfxHash` linked buckets, and
//! `sndBuffer` chunked slab/freelist with a flat vector of clips and a
//! deterministic ASCII-case-insensitive name index.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use formats::wav::WavAudio;

/// Checked index into [`SoundBank`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SoundId(pub usize);

/// Channel layout of a loaded, resampled clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelLayout {
    Mono,
    Stereo,
}

impl ChannelLayout {
    pub const fn count(self) -> usize {
        match self {
            Self::Mono => 1,
            Self::Stereo => 2,
        }
    }

    pub fn from_count(channels: u16) -> Option<Self> {
        match channels {
            1 => Some(Self::Mono),
            2 => Some(Self::Stereo),
            _ => None,
        }
    }
}

/// Contiguous 16-bit PCM clip resampled to the mixer's output sample rate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PcmClip {
    pub channels: ChannelLayout,
    pub frame_count: usize,
    pub samples: Vec<i16>,
}

/// One registered sound slot in [`SoundBank`].
#[derive(Clone, Debug)]
pub struct SoundAsset {
    pub name: String,
    pub loaded: bool,
    pub fallback_default: bool,
    pub clip: Option<PcmClip>,
    pub last_used_ms: i32,
}

impl SoundAsset {
    pub fn frame_count(&self) -> usize {
        self.clip.as_ref().map_or(0, |c| c.frame_count)
    }
}

/// Result of looking up or reserving a name in [`SoundBank`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reservation {
    /// Already loaded with usable PCM samples.
    Ready(SoundId),
    /// Reserved slot that still needs audio data installed (or marked default).
    NeedsLoad(SoundId),
}

/// Errors from sound registration or clip decoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BankError {
    EmptyName,
    NameTooLong,
    DirectPlayerSound,
    BankFull,
    UnsupportedChannelCount(u16),
    UnsupportedSampleWidth(u8),
    InvalidSampleRate,
}

/// Maximum path length accepted for a registered sound name (`MAX_QPATH`).
pub const SOUND_NAME_LIMIT: usize = 64;

/// Append-only storage for registered sounds.
#[derive(Clone, Debug)]
pub struct SoundBank {
    assets: Vec<SoundAsset>,
    by_lower_name: BTreeMap<String, usize>,
    capacity: usize,
}

impl SoundBank {
    pub fn new(capacity: usize) -> Self {
        Self {
            assets: Vec::new(),
            by_lower_name: BTreeMap::new(),
            capacity,
        }
    }

    pub fn reset(&mut self) {
        self.assets.clear();
        self.by_lower_name.clear();
    }

    pub fn len(&self) -> usize {
        self.assets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.assets.is_empty()
    }

    pub fn get(&self, id: SoundId) -> Option<&SoundAsset> {
        self.assets.get(id.0)
    }

    pub fn get_mut(&mut self, id: SoundId) -> Option<&mut SoundAsset> {
        self.assets.get_mut(id.0)
    }

    pub fn iter(&self) -> core::slice::Iter<'_, SoundAsset> {
        self.assets.iter()
    }

    /// Look up `name` case-insensitively or reserve the next append-only slot.
    pub fn reserve(&mut self, name: &str) -> Result<Reservation, BankError> {
        if name.is_empty() {
            return Err(BankError::EmptyName);
        }
        if name.len() >= SOUND_NAME_LIMIT {
            return Err(BankError::NameTooLong);
        }
        if name.starts_with('*') {
            return Err(BankError::DirectPlayerSound);
        }

        let key = ascii_lowercase(name);
        if let Some(&slot) = self.by_lower_name.get(&key) {
            let asset = &self.assets[slot];
            if asset.clip.is_some() {
                if asset.fallback_default {
                    return Ok(Reservation::Ready(SoundId(0)));
                }
                return Ok(Reservation::Ready(SoundId(slot)));
            }
            return Ok(Reservation::NeedsLoad(SoundId(slot)));
        }

        if self.assets.len() >= self.capacity {
            return Err(BankError::BankFull);
        }

        let slot = self.assets.len();
        self.assets.push(SoundAsset {
            name: String::from(name),
            loaded: false,
            fallback_default: false,
            clip: None,
            last_used_ms: 0,
        });
        self.by_lower_name.insert(key, slot);
        Ok(Reservation::NeedsLoad(SoundId(slot)))
    }

    /// Install decoded and resampled PCM samples into `id`.
    pub fn install_clip(&mut self, id: SoundId, clip: PcmClip, now_ms: i32) -> bool {
        let Some(asset) = self.assets.get_mut(id.0) else {
            return false;
        };
        asset.clip = Some(clip);
        asset.loaded = true;
        asset.fallback_default = false;
        asset.last_used_ms = now_ms.wrapping_add(1);
        true
    }

    /// Mark `id` as failed-to-load so registration returns handle 0.
    pub fn mark_missing(&mut self, id: SoundId) {
        if let Some(asset) = self.assets.get_mut(id.0) {
            asset.clip = None;
            asset.loaded = true;
            asset.fallback_default = true;
        }
    }

    pub fn touch(&mut self, id: SoundId, now_ms: i32) {
        if let Some(asset) = self.assets.get_mut(id.0) {
            asset.last_used_ms = now_ms;
        }
    }

    /// Total resampled frames resident across all clips.
    pub fn total_frames(&self) -> usize {
        self.assets.iter().map(SoundAsset::frame_count).sum()
    }
}

/// Resample decoded WAV audio directly to `target_rate`.
pub fn resample_wav(wav: &WavAudio<'_>, target_rate: u32) -> Result<PcmClip, BankError> {
    resample_pcm(
        wav.pcm,
        wav.meta.channels,
        wav.meta.sample_width,
        wav.meta.sample_rate,
        wav.meta.frame_count,
        target_rate,
    )
}

/// Fixed-point sample-rate conversion from 8-bit unsigned or 16-bit signed LE
/// PCM to contiguous 16-bit PCM at `target_rate`.
///
/// Preserves Quake 3's `stepscale = in_rate / out_rate`, 8-bit fractional
/// stepping (`fracstep = (stepscale * 256 * channels) as i32`), and 8-to-16-bit
/// `(byte - 128) << 8` expansion so resampled waveforms match C bit-for-bit.
pub fn resample_pcm(
    raw: &[u8],
    channels: u16,
    sample_width: u8,
    in_rate: u32,
    in_frames: usize,
    target_rate: u32,
) -> Result<PcmClip, BankError> {
    let layout =
        ChannelLayout::from_count(channels).ok_or(BankError::UnsupportedChannelCount(channels))?;
    if sample_width != 1 && sample_width != 2 {
        return Err(BankError::UnsupportedSampleWidth(sample_width));
    }
    if in_rate == 0 || target_rate == 0 {
        return Err(BankError::InvalidSampleRate);
    }

    let ch = layout.count();
    let step_scale = (in_rate as f32) / (target_rate as f32);
    let out_frames = ((in_frames as f32) / step_scale) as usize;
    let frac_step = (step_scale * 256.0_f32 * (ch as f32)) as i32;

    let mut samples = Vec::with_capacity(out_frames.saturating_mul(ch));
    let total_in_samples = in_frames.saturating_mul(ch);

    let mut src_sample: usize = 0;
    let mut sample_frac: i32 = 0;

    for _ in 0..out_frames {
        src_sample = src_sample.wrapping_add((sample_frac >> 8) as usize);
        sample_frac &= 255;
        sample_frac += frac_step;

        for j in 0..ch {
            let idx = src_sample + j;
            let sample = if idx < total_in_samples {
                if sample_width == 2 {
                    let off = idx * 2;
                    if off + 1 < raw.len() {
                        i16::from_le_bytes([raw[off], raw[off + 1]])
                    } else {
                        0
                    }
                } else if idx < raw.len() {
                    ((i32::from(raw[idx]) - 128) << 8) as i16
                } else {
                    0
                }
            } else {
                0
            };
            samples.push(sample);
        }
    }

    Ok(PcmClip {
        channels: layout,
        frame_count: out_frames,
        samples,
    })
}

fn ascii_lowercase(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        out.push(b.to_ascii_lowercase() as char);
    }
    out
}
