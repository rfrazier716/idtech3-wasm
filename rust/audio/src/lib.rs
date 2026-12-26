//! Software sound mixer, 3D spatialization, looping sound merger, and raw
//! PCM streaming for id Tech 3.
//!
//! Pure `#![no_std]` + `alloc`, `#![forbid(unsafe_code)]`: no clocks, no file
//! I/O, no platform audio APIs, no global state. Time and DMA cursor positions
//! are passed in; mixed PCM samples and below-API tap records come out.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod bank;
pub mod probe;
pub mod render;
pub mod spatial;
pub mod stream;
pub mod voices;
pub mod voip;

use alloc::vec;
use alloc::vec::Vec;

use abi::DEFAULT_ENTITY_CAPACITY;
use formats::wav::{WavError, parse_wav};

pub use bank::{
    BankError, ChannelLayout, PcmClip, Reservation, SOUND_NAME_LIMIT, SoundAsset, SoundBank,
    SoundId, resample_pcm, resample_wav,
};
pub use probe::{CodecKind, ProbeCandidate, build_probe_plan, split_extension};
pub use render::{
    MIX_CHUNK_FRAMES, MixScratch, OutputSink, OutputSpec, SampleFormat, TapEntry, TapKind,
};
pub use spatial::{
    ATTENUATION_RATE, DOPPLER_CLAMP, FIRST_PERSON_DISTANCE_SQ, FULL_VOLUME_RADIUS, Listener,
    SpatialVec, StereoGain, compute_doppler_scale, compute_stereo_gain, heard_through_listener,
    sine_f64, square_root,
};
pub use stream::{RAW_RING_FRAMES, RawPush, RawStream, RawStreamPool, StereoFrame};
pub use voices::{
    AMBIENT_MASTER_GAIN, ANNOUNCER_CHANNEL, ActiveLoop, ActiveVoice, DUPLICATE_WINDOW_MS,
    DYNAMIC_MASTER_GAIN, EntityAudio, LoopKind, MergedLoop, StartTiming, VoiceOrigin, VoicePool,
};

/// Default dynamic and loop channel pool capacity (`MAX_CHANNELS`).
pub const DEFAULT_CHANNEL_CAPACITY: usize = 96;

/// Default registered sound asset capacity (`MAX_SFX`).
pub const DEFAULT_SOUND_CAPACITY: usize = 4096;

/// Default raw stream count (`MAX_CLIENTS * 2 + 1`).
pub const DEFAULT_RAW_STREAMS: usize = 129;

/// Default sound path registered into slot 0 on `begin_registration`.
pub const DEFAULT_SOUND_PATH: &str = "sound/feedback/hit.wav";

/// Runtime capacities for [`Mixer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MixerConfig {
    pub channels: usize,
    pub entities: usize,
    pub sounds: usize,
    pub raw_streams: usize,
}

impl Default for MixerConfig {
    fn default() -> Self {
        Self {
            channels: DEFAULT_CHANNEL_CAPACITY,
            entities: DEFAULT_ENTITY_CAPACITY as usize,
            sounds: DEFAULT_SOUND_CAPACITY,
            raw_streams: DEFAULT_RAW_STREAMS,
        }
    }
}

/// Plain-value runtime audio settings passed in by the host (never `cvar_t *`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MixSettings {
    pub master_volume: f32,
    pub music_volume: f32,
    pub muted: bool,
    pub doppler: bool,
    pub mix_ahead: f32,
    pub mix_pre_step: f32,
    pub test_sound: bool,
}

impl Default for MixSettings {
    fn default() -> Self {
        Self {
            master_volume: 0.8,
            music_volume: 0.25,
            muted: false,
            doppler: true,
            mix_ahead: 0.2,
            mix_pre_step: 0.05,
            test_sound: false,
        }
    }
}

/// Errors reported by [`Mixer`] to the host (which decides whether to warn or `ERR_DROP`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioError {
    BadEntity(i32),
    HandleOutOfRange(i32),
    ZeroLengthLoop(SoundId),
    Bank(BankError),
    Wav(WavError),
}

/// Outcome of a sound start request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartStatus {
    Ignored,
    Dropped,
    Started { slot: usize, sound: SoundId },
}

/// Summary returned by each mixing step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MixReport {
    pub painted_from: i32,
    pub painted_to: i32,
    pub frames_mixed: usize,
    pub wrapped_reset: bool,
}

/// Sound clock tracking DMA buffer wraparound and AVI capture pacing.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ClockState {
    sound_time: i32,
    painted_time: i32,
    buffers_wrapped: i32,
    prev_dma_pos: i32,
    last_sound_time: i32,
    last_update_ms: f32,
    avi_remainder: f32,
}

impl Default for ClockState {
    fn default() -> Self {
        Self {
            sound_time: 0,
            painted_time: 0,
            buffers_wrapped: 0,
            prev_dma_pos: 0,
            last_sound_time: -1,
            last_update_ms: 0.0,
            avi_remainder: 0.0,
        }
    }
}

/// Complete software sound mixer state.
#[derive(Clone, Debug)]
pub struct Mixer {
    output: OutputSpec,
    bank: SoundBank,
    listener: Listener,
    voices: VoicePool,
    entities: Vec<EntityAudio>,
    merged_loops: Vec<MergedLoop>,
    merge_visited: Vec<bool>,
    raw_streams: RawStreamPool,
    scratch: MixScratch,
    clock: ClockState,
    started: bool,
    disabled: bool,
}

impl Mixer {
    pub fn new(output: OutputSpec, config: MixerConfig) -> Self {
        let mut raw_streams = RawStreamPool::new(config.raw_streams);
        // Pre-allocate music/cinematic stream 0 so steady-state music mixing allocates nothing.
        raw_streams.preallocate_stream(0);
        Self {
            output,
            bank: SoundBank::new(config.sounds),
            listener: Listener::default(),
            voices: VoicePool::new(config.channels),
            entities: vec![EntityAudio::default(); config.entities],
            merged_loops: Vec::with_capacity(config.channels),
            merge_visited: vec![false; config.entities],
            raw_streams,
            scratch: MixScratch::new(),
            clock: ClockState::default(),
            started: true,
            disabled: true,
        }
    }

    pub fn output_spec(&self) -> OutputSpec {
        self.output
    }

    pub fn is_started(&self) -> bool {
        self.started
    }

    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    pub fn sound_time(&self) -> i32 {
        self.clock.sound_time
    }

    pub fn painted_time(&self) -> i32 {
        self.clock.painted_time
    }

    pub fn avi_remainder(&self) -> f32 {
        self.clock.avi_remainder
    }

    pub fn bank(&self) -> &SoundBank {
        &self.bank
    }

    pub fn voices(&self) -> &VoicePool {
        &self.voices
    }

    pub fn merged_loops(&self) -> &[MergedLoop] {
        &self.merged_loops
    }

    pub fn tap_entries(&self) -> &[TapEntry] {
        self.scratch.tap_entries()
    }

    pub fn clear_tap(&mut self) {
        self.scratch.clear_tap();
    }

    /// Re-enable sound playback at map/registration start.
    /// Returns `true` if the bank is empty and the caller should register [`DEFAULT_SOUND_PATH`].
    pub fn enable_session(&mut self) -> bool {
        self.disabled = false;
        self.bank.is_empty()
    }

    /// Mute playback and clear buffers until the next [`Self::enable_session`].
    pub fn suspend_playback(&mut self) {
        self.flush_playback();
        self.disabled = true;
    }

    /// Clear all active dynamic voices, entity loops/origins, and raw stream cursors.
    pub fn flush_playback(&mut self) {
        if !self.started {
            return;
        }
        for ent in &mut self.entities {
            *ent = EntityAudio::default();
        }
        self.merged_loops.clear();
        self.voices.reset();
        self.raw_streams.reset_all();
    }

    /// Reset sound bank and playback state for shutdown.
    pub fn close_session(&mut self) {
        self.flush_playback();
        self.bank.reset();
        self.clock = ClockState::default();
        self.started = false;
        self.disabled = true;
    }

    /// Reserve or look up a sound handle by name.
    pub fn reserve_sound(&mut self, name: &str) -> Result<Reservation, AudioError> {
        if !self.started {
            return Ok(Reservation::Ready(SoundId(0)));
        }
        self.bank.reserve(name).map_err(AudioError::Bank)
    }

    /// Parse a WAV file buffer, resample it to the mixer output rate, and install it at `id`.
    pub fn install_wav_bytes(
        &mut self,
        id: SoundId,
        wav_bytes: &[u8],
        now_ms: i32,
    ) -> Result<usize, AudioError> {
        let wav = parse_wav(wav_bytes).map_err(AudioError::Wav)?;
        let clip = resample_wav(&wav, self.output.sample_rate).map_err(AudioError::Bank)?;
        let frames = clip.frame_count;
        self.bank.install_clip(id, clip, now_ms);
        Ok(frames)
    }

    /// Resample already-decoded PCM (e.g. from Ogg Vorbis / Opus) and install it at `id`.
    #[allow(clippy::too_many_arguments)]
    pub fn install_pcm_bytes(
        &mut self,
        id: SoundId,
        raw: &[u8],
        channels: u16,
        sample_width: u8,
        in_rate: u32,
        in_frames: usize,
        now_ms: i32,
    ) -> Result<usize, AudioError> {
        let clip = resample_pcm(
            raw,
            channels,
            sample_width,
            in_rate,
            in_frames,
            self.output.sample_rate,
        )
        .map_err(AudioError::Bank)?;
        let frames = clip.frame_count;
        self.bank.install_clip(id, clip, now_ms);
        Ok(frames)
    }

    /// Record that `id` failed to load so future queries treat it as default handle 0.
    pub fn mark_sound_missing(&mut self, id: SoundId) {
        self.bank.mark_missing(id);
    }

    /// Start a spatialized or local one-shot sound effect.
    pub fn play_spatial(
        &mut self,
        origin: Option<SpatialVec>,
        entity: i32,
        ent_channel: i32,
        handle: i32,
        local: bool,
        now_ms: i32,
    ) -> Result<StartStatus, AudioError> {
        if !self.started || self.disabled {
            return Ok(StartStatus::Ignored);
        }
        if origin.is_none() && (entity < 0 || (entity as usize) >= self.entities.len()) {
            return Err(AudioError::BadEntity(entity));
        }
        if handle < 0 || (handle as usize) >= self.bank.len() {
            return Err(AudioError::HandleOutOfRange(handle));
        }

        let sound = SoundId(handle as usize);
        let source_origin = match origin {
            Some(pos) => pos,
            None => self.entities[entity as usize].origin,
        };
        let full_volume = local || heard_through_listener(&self.listener, entity, source_origin);

        if !self
            .voices
            .admits_start(entity, sound, self.listener.entity, now_ms)
        {
            return Ok(StartStatus::Dropped);
        }

        self.bank.touch(sound, now_ms);

        let Some(slot) = self
            .voices
            .acquire_slot(entity, self.listener.entity, now_ms)
        else {
            return Ok(StartStatus::Dropped);
        };

        let voice_origin = match origin {
            Some(pos) => VoiceOrigin::Fixed(pos),
            None => VoiceOrigin::AttachedEntity(entity),
        };

        self.voices.install(
            slot,
            ActiveVoice {
                alloc_time_ms: now_ms,
                timing: StartTiming::Immediate,
                entity,
                ent_channel,
                gain: StereoGain::uniform(DYNAMIC_MASTER_GAIN),
                master_gain: DYNAMIC_MASTER_GAIN,
                origin: voice_origin,
                sound,
                full_volume,
            },
        );

        Ok(StartStatus::Started { slot, sound })
    }

    /// Start a local full-volume sound attached to the listener entity.
    pub fn play_local(
        &mut self,
        handle: i32,
        ent_channel: i32,
        now_ms: i32,
    ) -> Result<StartStatus, AudioError> {
        if !self.started || self.disabled {
            return Ok(StartStatus::Ignored);
        }
        if handle < 0 || (handle as usize) >= self.bank.len() {
            return Err(AudioError::HandleOutOfRange(handle));
        }
        self.play_spatial(
            None,
            self.listener.entity,
            ent_channel,
            handle,
            true,
            now_ms,
        )
    }

    /// Stop the active looping sound on `entity`, preserving its stored world position.
    pub fn halt_entity_loop(&mut self, entity: i32) {
        if entity >= 0
            && let Some(ent) = self.entities.get_mut(entity as usize)
        {
            ent.active_loop = None;
        }
    }

    /// Clear per-frame loops (`kill_all = false`) or all loops (`kill_all = true`).
    pub fn prune_loops(&mut self, kill_all: bool) {
        for ent in &mut self.entities {
            if let Some(lp) = ent.active_loop {
                let zero_len = self
                    .bank
                    .get(lp.sound)
                    .is_some_and(|asset| asset.frame_count() == 0);
                if kill_all || lp.kind == LoopKind::Frame3d || zero_len {
                    ent.active_loop = None;
                }
            }
        }
        self.merged_loops.clear();
    }

    /// Add or refresh a per-frame 3D looping sound (master gain 127, optional Doppler).
    #[allow(clippy::too_many_arguments)]
    pub fn attach_frame_loop(
        &mut self,
        entity: i32,
        origin: SpatialVec,
        velocity: SpatialVec,
        handle: i32,
        frame_count: i32,
        doppler_enabled: bool,
    ) -> Result<(), AudioError> {
        if !self.started || self.disabled {
            return Ok(());
        }
        if entity < 0 || (entity as usize) >= self.entities.len() {
            return Err(AudioError::BadEntity(entity));
        }
        if handle < 0 || (handle as usize) >= self.bank.len() {
            return Err(AudioError::HandleOutOfRange(handle));
        }
        let sound = SoundId(handle as usize);
        if self
            .bank
            .get(sound)
            .is_none_or(|asset| asset.frame_count() == 0)
        {
            return Err(AudioError::ZeroLengthLoop(sound));
        }

        let listener_ent_origin = self
            .entities
            .get(self.listener.entity as usize)
            .map_or(SpatialVec::ZERO, |e| e.origin);

        // Preserve Quake 3's exact Doppler computation (note C resets dopplerScale=1.0
        // before assigning oldDopplerScale, so prev_doppler is always 1.0).
        let doppler = if doppler_enabled {
            compute_doppler_scale(listener_ent_origin, origin, velocity)
        } else {
            None
        };

        let ent = &mut self.entities[entity as usize];
        ent.origin = origin;
        ent.active_loop = Some(ActiveLoop {
            sound,
            velocity,
            kind: LoopKind::Frame3d,
            doppler,
            prev_doppler: 1.0,
        });
        ent.last_loop_frame = frame_count;
        Ok(())
    }

    /// Add a persistent ambient looping sound (master gain 90, no Doppler).
    pub fn attach_ambient_loop(
        &mut self,
        entity: i32,
        origin: SpatialVec,
        velocity: SpatialVec,
        handle: i32,
    ) -> Result<(), AudioError> {
        if !self.started || self.disabled {
            return Ok(());
        }
        if entity < 0 || (entity as usize) >= self.entities.len() {
            return Err(AudioError::BadEntity(entity));
        }
        if handle < 0 || (handle as usize) >= self.bank.len() {
            return Err(AudioError::HandleOutOfRange(handle));
        }
        let sound = SoundId(handle as usize);
        if self
            .bank
            .get(sound)
            .is_none_or(|asset| asset.frame_count() == 0)
        {
            return Err(AudioError::ZeroLengthLoop(sound));
        }

        let ent = &mut self.entities[entity as usize];
        ent.origin = origin;
        ent.active_loop = Some(ActiveLoop {
            sound,
            velocity,
            kind: LoopKind::AmbientSphere,
            doppler: None,
            prev_doppler: 1.0,
        });
        Ok(())
    }

    /// Update an entity's world position for attached dynamic voices and spatialized streams.
    pub fn move_entity(&mut self, entity: i32, origin: SpatialVec) -> Result<(), AudioError> {
        if entity < 0 || (entity as usize) >= self.entities.len() {
            return Err(AudioError::BadEntity(entity));
        }
        self.entities[entity as usize].origin = origin;
        Ok(())
    }

    /// Update the listener pose, respatialize all dynamic voices, and merge looping sounds.
    pub fn update_listener(
        &mut self,
        listener_entity: i32,
        origin: SpatialVec,
        axes: [SpatialVec; 3],
        now_ms: i32,
    ) {
        if !self.started || self.disabled {
            return;
        }
        self.listener = Listener {
            entity: listener_entity,
            origin,
            axes,
        };
        let mono_output = self.output.channels == 1;

        for voice in self.voices.slots_mut().iter_mut().flatten() {
            if voice.full_volume {
                voice.gain = StereoGain::uniform(voice.master_gain);
            } else {
                let src_origin = match voice.origin {
                    VoiceOrigin::Fixed(pos) => pos,
                    VoiceOrigin::AttachedEntity(ent) => self
                        .entities
                        .get(ent as usize)
                        .map_or(SpatialVec::ZERO, |e| e.origin),
                };
                voice.gain =
                    compute_stereo_gain(&self.listener, src_origin, voice.master_gain, mono_output);
            }
        }

        self.merge_looping_channels(now_ms, mono_output);
    }

    fn merge_looping_channels(&mut self, now_ms: i32, mono_output: bool) {
        self.merged_loops.clear();
        self.merge_visited.fill(false);
        let max_loops = self.voices.capacity();
        let entity_count = self.entities.len();

        for i in 0..entity_count {
            if self.merge_visited[i] {
                continue;
            }
            let Some(lp) = self.entities[i].active_loop else {
                continue;
            };
            let first_origin = self.entities[i].origin;
            let first_gain = compute_stereo_gain(
                &self.listener,
                first_origin,
                lp.kind.nominal_level(),
                mono_output,
            );
            let mut left_total = first_gain.left;
            let mut right_total = first_gain.right;
            self.bank.touch(lp.sound, now_ms);

            for j in (i + 1)..entity_count {
                let Some(other) = self.entities[j].active_loop else {
                    continue;
                };
                if other.doppler.is_some() || other.sound != lp.sound {
                    continue;
                }
                self.merge_visited[j] = true;
                let g = compute_stereo_gain(
                    &self.listener,
                    self.entities[j].origin,
                    other.kind.nominal_level(),
                    mono_output,
                );
                self.bank.touch(other.sound, now_ms);
                left_total += g.left;
                right_total += g.right;
            }

            if left_total == 0 && right_total == 0 {
                continue;
            }

            self.merged_loops.push(MergedLoop {
                sound: lp.sound,
                gain: StereoGain {
                    left: left_total.min(255),
                    right: right_total.min(255),
                },
                doppler: lp.doppler,
                prev_doppler: lp.prev_doppler,
            });
            if self.merged_loops.len() == max_loops {
                return;
            }
        }
    }

    /// Push raw PCM samples (music, cinematics, or spatialized VoIP) into `stream`.
    /// Returns `true` if the stream overflowed its ring buffer.
    #[allow(clippy::too_many_arguments)]
    pub fn push_raw_samples(
        &mut self,
        stream: usize,
        frames: usize,
        rate: u32,
        width: u8,
        channels: u16,
        data: &[u8],
        volume: f32,
        entity: i32,
        settings: &MixSettings,
    ) -> bool {
        if !self.started || self.disabled {
            return false;
        }
        let gain = if settings.muted {
            StereoGain::SILENT
        } else {
            let base = if entity >= 0 && (entity as usize) < self.entities.len() {
                compute_stereo_gain(
                    &self.listener,
                    self.entities[entity as usize].origin,
                    256,
                    self.output.channels == 1,
                )
            } else {
                StereoGain::uniform(256)
            };
            StereoGain {
                left: ((base.left as f32) * volume * settings.master_volume) as i32,
                right: ((base.right as f32) * volume * settings.master_volume) as i32,
            }
        };

        self.raw_streams.push(
            RawPush {
                stream,
                frames,
                sample_rate: rate,
                sample_width: width,
                channels,
                data,
                gain,
            },
            self.clock.sound_time,
            self.output.sample_rate,
        )
    }

    /// Timeline frame up to which `stream` has samples.
    pub fn raw_stream_end(&self, stream: usize) -> i32 {
        self.raw_streams.end_frame(stream)
    }

    pub fn reset_raw_stream(&mut self, stream: usize) {
        self.raw_streams.reset_stream(stream);
    }

    /// Compute how many source frames should be read from a background track at
    /// `track_rate` to keep stream 0 topped up (capped by `max_chunk_bytes`).
    pub fn music_pull_frames(
        &mut self,
        track_rate: u32,
        track_width: u8,
        track_channels: u16,
        max_chunk_bytes: usize,
    ) -> usize {
        if !self.started || self.disabled || track_rate == 0 || self.output.sample_rate == 0 {
            return 0;
        }
        let frame_bytes = usize::from(track_width) * usize::from(track_channels);
        if frame_bytes == 0 {
            return 0;
        }
        self.raw_streams.clamp_min_end(0, self.clock.sound_time);
        let raw_end = self.raw_streams.end_frame(0);
        let target = self.clock.sound_time.wrapping_add(RAW_RING_FRAMES as i32);
        if raw_end >= target {
            return 0;
        }
        let buffer_samples = (target - raw_end) as i64;
        let mut file_samples =
            (buffer_samples * i64::from(track_rate) / i64::from(self.output.sample_rate)) as usize;
        if file_samples == 0 {
            return 0;
        }
        let file_bytes = file_samples * frame_bytes;
        if file_bytes > max_chunk_bytes {
            file_samples = max_chunk_bytes / frame_bytes;
        }
        file_samples
    }

    /// Advance the DMA sound clock from host cursor `dma_pos` (or AVI capture fps)
    /// and mix into the host's circular DMA ring buffer.
    #[allow(clippy::too_many_arguments)]
    pub fn step_dma(
        &mut self,
        now_ms: i32,
        dma_pos: i32,
        avi_fps: Option<f32>,
        settings: &MixSettings,
        ring_buffer: &mut [u8],
        avi_stereo16: Option<&mut Vec<u8>>,
        record_tap: bool,
    ) -> MixReport {
        if !self.started || self.disabled {
            return MixReport::default();
        }

        let this_time = now_ms as f32;
        let wrapped_reset = self.advance_sound_clock(dma_pos, avi_fps, settings.mix_pre_step);

        if self.clock.sound_time == self.clock.last_sound_time {
            return MixReport {
                painted_from: self.clock.painted_time,
                painted_to: self.clock.painted_time,
                frames_mixed: 0,
                wrapped_reset,
            };
        }
        self.clock.last_sound_time = self.clock.sound_time;

        let bank = &self.bank;
        self.voices.advance_starts(self.clock.painted_time, |id| {
            bank.get(id).map_or(0, |a| a.frame_count() as i32)
        });

        let mut sane = this_time - self.clock.last_update_ms;
        if sane < 11.0 {
            sane = 11.0;
        }

        let speed = self.output.sample_rate as f32;
        let mut ma = settings.mix_ahead * speed;
        let op = settings.mix_pre_step + sane * speed * 0.01;
        if op < ma {
            ma = op;
        }

        let mut endtime = (self.clock.sound_time as f32 + ma) as u32;
        let chunk = (self.output.submission_chunk.max(1)) as u32;
        endtime = (endtime.wrapping_add(chunk - 1)) & !(chunk - 1);

        let full = self.output.ring_frames as u32;
        if endtime.wrapping_sub(self.clock.sound_time as u32) > full {
            endtime = (self.clock.sound_time as u32).wrapping_add(full);
        }
        let end_frame = endtime as i32;

        let painted_from = self.clock.painted_time;
        let master_scale = if settings.muted {
            0
        } else {
            (settings.master_volume * 255.0_f32) as i32
        };

        let frames_mixed = self.scratch.mix_range(
            painted_from,
            end_frame,
            master_scale,
            settings.test_sound,
            self.output,
            &self.bank,
            self.voices.slots(),
            &self.merged_loops,
            &self.raw_streams,
            record_tap,
            OutputSink::Ring {
                buffer: ring_buffer,
                avi_stereo16,
            },
        );
        if end_frame > self.clock.painted_time {
            self.clock.painted_time = end_frame;
        }
        self.clock.last_update_ms = this_time;

        MixReport {
            painted_from,
            painted_to: self.clock.painted_time,
            frames_mixed,
            wrapped_reset,
        }
    }

    /// Mix exactly `frame_count` frames linearly from the current `painted_time`
    /// into `pcm_buffer`, advancing `sound_time` and `painted_time` together.
    ///
    /// This is the single-call host output path used directly in native tests
    /// and headless verification without any DMA ring buffer.
    pub fn mix_linear(
        &mut self,
        frame_count: usize,
        settings: &MixSettings,
        pcm_buffer: &mut [u8],
        record_tap: bool,
    ) -> MixReport {
        if !self.started || self.disabled || frame_count == 0 {
            return MixReport::default();
        }
        let bank = &self.bank;
        self.voices.advance_starts(self.clock.painted_time, |id| {
            bank.get(id).map_or(0, |a| a.frame_count() as i32)
        });

        let painted_from = self.clock.painted_time;
        let end_frame = painted_from.wrapping_add(frame_count as i32);
        let master_scale = if settings.muted {
            0
        } else {
            (settings.master_volume * 255.0_f32) as i32
        };

        let frames_mixed = self.scratch.mix_range(
            painted_from,
            end_frame,
            master_scale,
            settings.test_sound,
            self.output,
            &self.bank,
            self.voices.slots(),
            &self.merged_loops,
            &self.raw_streams,
            record_tap,
            OutputSink::Linear {
                buffer: pcm_buffer,
                written: 0,
            },
        );

        self.clock.painted_time = end_frame;
        self.clock.sound_time = end_frame;

        MixReport {
            painted_from,
            painted_to: end_frame,
            frames_mixed,
            wrapped_reset: false,
        }
    }

    fn advance_sound_clock(
        &mut self,
        dma_pos: i32,
        avi_fps: Option<f32>,
        mix_pre_step: f32,
    ) -> bool {
        if let Some(raw_fps) = avi_fps {
            let fps = raw_fps.min(1000.0_f32);
            let duration =
                ((self.output.sample_rate as f32) / fps).max(1.0_f32) + self.clock.avi_remainder;
            let msec = duration as i32;
            self.clock.sound_time = self.clock.sound_time.wrapping_add(msec);
            self.clock.avi_remainder = duration - (msec as f32);
            return false;
        }
        self.clock.avi_remainder = 0.0;

        let mut wrapped_reset = false;
        if dma_pos < self.clock.prev_dma_pos {
            self.clock.buffers_wrapped += 1;
            if self.clock.painted_time > 0x4000_0000 {
                self.clock.buffers_wrapped = 0;
                self.clock.painted_time = self.output.ring_frames as i32;
                self.flush_playback();
                wrapped_reset = true;
            }
        }
        self.clock.prev_dma_pos = dma_pos;

        let ch = i32::from(self.output.channels.max(1));
        self.clock.sound_time = self
            .clock
            .buffers_wrapped
            .wrapping_mul(self.output.ring_frames as i32)
            .wrapping_add(dma_pos / ch);

        if self.output.submission_chunk < 256 {
            self.clock.painted_time = self
                .clock
                .sound_time
                .wrapping_add((mix_pre_step * (self.output.sample_rate as f32)) as i32);
        } else {
            self.clock.painted_time = self
                .clock
                .sound_time
                .wrapping_add(self.output.submission_chunk as i32);
        }
        wrapped_reset
    }
}
