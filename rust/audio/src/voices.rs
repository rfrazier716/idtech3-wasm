//! Dynamic one-shot voices, per-entity spatial state, and merged looping sounds.
//!
//! Replaces C's pointer-punned `s_channels` freelist, static `loopSounds` array,
//! and `loop_channels` duplicate array with typed, bounds-checked pools sized at
//! runtime.

use alloc::vec;
use alloc::vec::Vec;

use crate::bank::SoundId;
use crate::spatial::{SpatialVec, StereoGain};

/// Quake's `CHAN_ANNOUNCER` entity channel, protected from voice eviction.
pub const ANNOUNCER_CHANNEL: i32 = 6;

/// Minimum milliseconds before the same `(entity, sound)` may start again.
pub const DUPLICATE_WINDOW_MS: i32 = 50;

/// Default master gain for dynamic one-shots and 3D looping sounds.
pub const DYNAMIC_MASTER_GAIN: i32 = 127;

/// Default master gain for persistent ambient ("real") looping sounds.
pub const AMBIENT_MASTER_GAIN: i32 = 90;

/// Where a dynamic voice draws its world position during respatialization.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VoiceOrigin {
    Fixed(SpatialVec),
    AttachedEntity(i32),
}

/// When a dynamic voice begins mixing on the output timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartTiming {
    /// Start at the beginning of the next mix pass (`START_SAMPLE_IMMEDIATE`).
    Immediate,
    /// Started at this output frame index.
    Scheduled(i32),
}

/// One actively playing one-shot or local voice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActiveVoice {
    pub alloc_time_ms: i32,
    pub timing: StartTiming,
    pub entity: i32,
    pub ent_channel: i32,
    pub gain: StereoGain,
    pub master_gain: i32,
    pub origin: VoiceOrigin,
    pub sound: SoundId,
    pub full_volume: bool,
}

/// Pool of dynamic voices with LIFO slot reuse and priority eviction.
#[derive(Clone, Debug)]
pub struct VoicePool {
    slots: Vec<Option<ActiveVoice>>,
    free_indices: Vec<usize>,
}

impl VoicePool {
    pub fn new(capacity: usize) -> Self {
        let mut pool = Self {
            slots: vec![None; capacity],
            free_indices: Vec::with_capacity(capacity),
        };
        pool.reset();
        pool
    }

    /// Clear all active voices and rebuild the LIFO free stack (`capacity-1` down to `0`).
    pub fn reset(&mut self) {
        for slot in &mut self.slots {
            *slot = None;
        }
        self.free_indices.clear();
        for i in 0..self.slots.len() {
            self.free_indices.push(i);
        }
    }

    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    pub fn get(&self, index: usize) -> Option<&ActiveVoice> {
        self.slots.get(index).and_then(Option::as_ref)
    }

    pub fn slots(&self) -> &[Option<ActiveVoice>] {
        &self.slots
    }

    pub fn slots_mut(&mut self) -> &mut [Option<ActiveVoice>] {
        &mut self.slots
    }

    pub fn release(&mut self, index: usize) {
        if let Some(slot) = self.slots.get_mut(index) {
            if slot.take().is_some() {
                self.free_indices.push(index);
            }
        }
    }

    /// Check deduplication and per-entity voice cap (`allowed + 1` max).
    pub fn admits_start(
        &self,
        entity: i32,
        sound: SoundId,
        listener_entity: i32,
        now_ms: i32,
    ) -> bool {
        let allowed = if entity == listener_entity { 8 } else { 4 };
        let mut in_play = 0usize;
        for voice in self.slots.iter().flatten() {
            if voice.entity == entity && voice.sound == sound {
                if now_ms.wrapping_sub(voice.alloc_time_ms) < DUPLICATE_WINDOW_MS {
                    return false;
                }
                in_play += 1;
            }
        }
        in_play <= allowed
    }

    /// Allocate a free voice slot or evict the lowest-priority oldest voice.
    pub fn acquire_slot(
        &mut self,
        entity: i32,
        listener_entity: i32,
        now_ms: i32,
    ) -> Option<usize> {
        if let Some(index) = self.free_indices.pop() {
            return Some(index);
        }

        let mut oldest = now_ms;
        let mut chosen = None;

        // Pass 1: oldest voice on the same non-listener entity (protecting announcer).
        for (i, slot) in self.slots.iter().enumerate() {
            if let Some(v) = slot {
                if v.entity != listener_entity
                    && v.entity == entity
                    && v.alloc_time_ms < oldest
                    && v.ent_channel != ANNOUNCER_CHANNEL
                {
                    oldest = v.alloc_time_ms;
                    chosen = Some(i);
                }
            }
        }
        if chosen.is_some() {
            return chosen;
        }

        // Pass 2: oldest voice on any non-listener entity (protecting announcer).
        for (i, slot) in self.slots.iter().enumerate() {
            if let Some(v) = slot {
                if v.entity != listener_entity
                    && v.alloc_time_ms < oldest
                    && v.ent_channel != ANNOUNCER_CHANNEL
                {
                    oldest = v.alloc_time_ms;
                    chosen = Some(i);
                }
            }
        }
        if chosen.is_some() {
            return chosen;
        }

        // Pass 3: preserve Quake 3's quirk checking slot 0's entity against listener.
        let slot0_is_listener = self
            .slots
            .first()
            .and_then(Option::as_ref)
            .is_some_and(|v| v.entity == listener_entity);
        if slot0_is_listener {
            for (i, slot) in self.slots.iter().enumerate() {
                if let Some(v) = slot {
                    if v.alloc_time_ms < oldest {
                        oldest = v.alloc_time_ms;
                        chosen = Some(i);
                    }
                }
            }
        }
        chosen
    }

    pub fn install(&mut self, index: usize, voice: ActiveVoice) {
        if let Some(slot) = self.slots.get_mut(index) {
            *slot = Some(voice);
        }
    }

    /// Resolve pending voice starts to `painted_time` and release completed voices.
    /// Returns whether any new voice was armed on this scan.
    pub fn advance_starts(&mut self, painted_time: i32, clip_len: impl Fn(SoundId) -> i32) -> bool {
        let mut armed_any = false;
        for index in 0..self.slots.len() {
            let Some(voice) = self.slots[index].as_mut() else {
                continue;
            };
            match voice.timing {
                StartTiming::Immediate => {
                    voice.timing = StartTiming::Scheduled(painted_time);
                    armed_any = true;
                }
                StartTiming::Scheduled(start) => {
                    let length = clip_len(voice.sound);
                    if start.saturating_add(length) <= painted_time {
                        self.slots[index] = None;
                        self.free_indices.push(index);
                    }
                }
            }
        }
        armed_any
    }
}

/// Whether a looping sound expires automatically each frame or persists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopKind {
    /// Per-frame 3D loop (`AddLoopingSound`): master gain 127, cleared unless `kill_all` is skipped.
    Frame3d,
    /// Persistent ambient sphere (`AddRealLoopingSound`): master gain 90, survives non-killall clear.
    AmbientSphere,
}

impl LoopKind {
    pub const fn nominal_level(self) -> i32 {
        match self {
            Self::Frame3d => DYNAMIC_MASTER_GAIN,
            Self::AmbientSphere => AMBIENT_MASTER_GAIN,
        }
    }
}

/// Active looping sound attached to an entity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActiveLoop {
    pub sound: SoundId,
    pub velocity: SpatialVec,
    pub kind: LoopKind,
    pub doppler: Option<f32>,
    pub prev_doppler: f32,
}

/// Per-entity spatial audio state (position + optional active loop).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntityAudio {
    pub origin: SpatialVec,
    pub active_loop: Option<ActiveLoop>,
    pub last_loop_frame: i32,
}

/// Merged looping channel emitted by respatialization for mixing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MergedLoop {
    pub sound: SoundId,
    pub gain: StereoGain,
    pub doppler: Option<f32>,
    pub prev_doppler: f32,
}
