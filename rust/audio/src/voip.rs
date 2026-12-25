//! VoIP capture, encode, receive decode, and meter values
//! (Emscripten removal E3.3).
//!
//! Voice is broken in the shipped product in both
//! directions; C source is the spec, not shipped behavior.
//! Capture state machine, VAD, targets, and gain rules
//! match `CL_CaptureVoip`, `CL_VoipParseTargets`, and
//! `CL_Voip_f` in retained C. Receive decode matches
//! `CL_ParseVoip` and `CL_ShouldIgnoreVoipSender` in
//! `cl_parse.c`: one decoder per sender, reset on
//! generation change, misordered sequence, or excessive
//! drop, sequence gaps filled with packet-loss
//! concealment, direct and spatial raw-stream legs as
//! values for the mixer. Host capture arrivals and packet
//! transport are wiring; this module owns the state.

use alloc::vec::Vec;

use formats::opus::{
    OpusDecoder, OpusError, VOIP_FRAME_SAMPLES, VOIP_MAX_PACKET_SAMPLES, VoipEncoder,
};

pub const MAX_CLIENTS: usize = 64;
pub const VOIP_SPATIAL: i32 = 0x01;
pub const VOIP_DIRECT: i32 = 0x02;

/// Cvar-shaped capture settings, defaults from retained C
/// registration.
#[derive(Clone, Debug, PartialEq)]
pub struct VoipSettings {
    pub enabled: bool,
    pub send: bool,
    pub use_vad: bool,
    pub vad_threshold: f32,
    pub capture_mult: f32,
    pub gain_during_capture: f32,
    pub show_meter: bool,
    pub send_target: alloc::string::String,
    /// Mumble in use suppresses VoIP capture entirely.
    pub mumble_active: bool,
}

impl Default for VoipSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            send: false,
            use_vad: false,
            vad_threshold: 0.25,
            capture_mult: 2.0,
            gain_during_capture: 0.2,
            show_meter: true,
            send_target: alloc::string::String::from("spatial"),
            mumble_active: false,
        }
    }
}

/// One outgoing packet value, wire fields named as in
/// `clc_voipOpus` writing in `cl_input.c`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoipPacket {
    pub generation: i32,
    pub sequence: i32,
    pub frames: i32,
    pub targets: [u8; MAX_CLIENTS.div_ceil(8)],
    pub flags: i32,
    pub data: Vec<u8>,
}

/// What one capture intake produced.
#[derive(Clone, Debug, PartialEq)]
pub enum CaptureOutcome {
    /// Not capturing, suppressed, or not enough samples.
    Idle,
    /// VAD dropped the packet and bumped the generation.
    VadDropped { power: f32 },
    /// Packet ready for the send leg; sequence advances
    /// when wiring transmits, as in C.
    Packet { packet: VoipPacket, power: f32 },
}

/// Parse `cl_voipSendTarget` matching
/// `CL_VoipParseTargets`: comma or space separated client
/// numbers, `all` fills every target and returns at once
/// (spatial flag already cleared), `spatial` sets the
/// flag, `attacker` and `crosshair` resolve through the
/// supplied facts, unknown words are skipped, out-of-range
/// numbers are skipped with the warning left to wiring.
pub fn parse_targets(
    target: &str,
    last_attacker: i32,
    crosshair_player: i32,
) -> ([u8; MAX_CLIENTS.div_ceil(8)], i32) {
    let mut targets = [0u8; MAX_CLIENTS.div_ceil(8)];
    let mut flags = 0i32;
    let bytes = target.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        while pos < bytes.len() && (bytes[pos] == b',' || bytes[pos] == b' ') {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let rest = &target[pos..];
        let value: i32;
        if bytes[pos].is_ascii_digit() {
            let mut end = pos;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            value = target[pos..end].parse().unwrap_or(-1);
            pos = end;
        } else if rest.len() >= 3 && rest[..3].eq_ignore_ascii_case("all") {
            return ([0xff; MAX_CLIENTS.div_ceil(8)], flags & !VOIP_SPATIAL);
        } else if rest.len() >= 7 && rest[..7].eq_ignore_ascii_case("spatial") {
            flags |= VOIP_SPATIAL;
            pos += 7;
            continue;
        } else if rest.len() >= 8 && rest[..8].eq_ignore_ascii_case("attacker") {
            value = last_attacker;
            pos += 8;
            if value < 0 {
                continue;
            }
        } else if rest.len() >= 9 && rest[..9].eq_ignore_ascii_case("crosshair") {
            value = crosshair_player;
            pos += 9;
            if value < 0 {
                continue;
            }
        } else {
            while pos < bytes.len() && bytes[pos] != b',' && bytes[pos] != b' ' {
                pos += 1;
            }
            continue;
        }
        if value < 0 || value >= MAX_CLIENTS as i32 {
            continue;
        }
        targets[value as usize / 8] |= 1 << (value % 8);
    }
    (targets, flags)
}

/// Outgoing capture and encode state.
pub struct VoipCapture {
    encoder: VoipEncoder,
    generation: i32,
    sequence: i32,
    power: f32,
    targets: [u8; MAX_CLIENTS.div_ceil(8)],
    flags: i32,
    pending: Vec<i16>,
}

impl VoipCapture {
    pub fn new() -> Result<Self, OpusError> {
        Ok(Self {
            encoder: VoipEncoder::new()?,
            generation: 0,
            sequence: 0,
            power: 0.0,
            targets: [0xff; MAX_CLIENTS.div_ceil(8)],
            flags: 0,
            pending: Vec::new(),
        })
    }

    /// `CL_VoipNewGeneration`: never zero, never negative,
    /// power cleared, sequence reset, encoder reset.
    pub fn new_generation(&mut self) {
        self.generation += 1;
        if self.generation <= 0 {
            self.generation = 1;
        }
        self.power = 0.0;
        self.sequence = 0;
        self.encoder.reset();
    }

    pub fn generation(&self) -> i32 {
        self.generation
    }

    pub fn power(&self) -> f32 {
        self.power
    }

    /// Meter bar count matching `SCR_DrawVoipMeter`:
    /// power times ten, capped at ten stars.
    pub fn meter_stars(&self) -> usize {
        let limit = (self.power * 10.0) as i32;
        limit.clamp(0, 10) as usize
    }

    /// Begin a capture burst: new generation and target
    /// parse, matching the initial-frame leg. Returns the
    /// master gain wiring applies during capture.
    pub fn begin(
        &mut self,
        settings: &VoipSettings,
        last_attacker: i32,
        crosshair_player: i32,
    ) -> f32 {
        self.new_generation();
        let (targets, flags) =
            parse_targets(&settings.send_target, last_attacker, crosshair_player);
        self.targets = targets;
        self.flags = flags;
        settings.gain_during_capture.clamp(0.0, 1.0)
    }

    /// Feed captured mono 48 kHz samples. Packets form at
    /// 1 to 3 frames; `final_frame` flushes one frame, as
    /// the C final-frame leg lowers the packet threshold.
    /// Capture multiplier applies before encode, power is
    /// computed on the raw samples, VAD compares against
    /// threshold and bumps generation on drop.
    pub fn capture(
        &mut self,
        settings: &VoipSettings,
        samples: &[i16],
        final_frame: bool,
    ) -> Result<CaptureOutcome, OpusError> {
        if settings.mumble_active || !settings.enabled {
            return Ok(CaptureOutcome::Idle);
        }
        if !settings.send && !final_frame && !settings.use_vad {
            return Ok(CaptureOutcome::Idle);
        }
        self.pending.extend_from_slice(samples);
        let threshold = if final_frame {
            VOIP_FRAME_SAMPLES
        } else {
            VOIP_MAX_PACKET_SAMPLES
        };
        if self.pending.len() < threshold {
            return Ok(CaptureOutcome::Idle);
        }
        let take = self.pending.len().min(VOIP_MAX_PACKET_SAMPLES) / VOIP_FRAME_SAMPLES
            * VOIP_FRAME_SAMPLES;
        let raw: Vec<i16> = self.pending.drain(..take).collect();
        let mut power_sum = 0.0f32;
        let scaled: Vec<i16> = raw
            .iter()
            .map(|&s| {
                let f = s as f32;
                power_sum += f * f;
                (f * settings.capture_mult) as i16
            })
            .collect();
        self.power = (power_sum / (32768.0 * 32768.0 * take as f32)) * 100.0;
        let data = self.encoder.encode(&scaled)?;
        if settings.use_vad && self.power < settings.vad_threshold {
            let power = self.power;
            self.new_generation();
            return Ok(CaptureOutcome::VadDropped { power });
        }
        let frames = (take / VOIP_FRAME_SAMPLES) as i32;
        let packet = VoipPacket {
            generation: self.generation,
            sequence: self.sequence,
            frames,
            targets: self.targets,
            flags: self.flags,
            data,
        };
        self.sequence += frames;
        Ok(CaptureOutcome::Packet {
            packet,
            power: self.power,
        })
    }

    /// End capture: power forced to zero so the meter does
    /// not linger, pending samples dropped.
    pub fn end(&mut self) {
        self.power = 0.0;
        self.pending.clear();
    }
}

/// One raw-stream playback leg value for the mixer.
#[derive(Clone, Debug, PartialEq)]
pub struct VoipPlayback {
    pub stream: usize,
    pub samples: Vec<i16>,
    pub sample_rate: u32,
    pub gain: f32,
    /// Spatial entity, -1 for direct.
    pub entity: i32,
}

struct SenderState {
    decoder: Option<Box<OpusDecoder>>,
    generation: i32,
    sequence: i32,
    gain: f32,
    ignore: bool,
}

use alloc::boxed::Box;

/// Incoming decode state for every sender slot.
pub struct VoipReceive {
    senders: Vec<SenderState>,
    mute_all: bool,
    enabled: bool,
    own_client_num: i32,
    demo_playing: bool,
}

impl VoipReceive {
    pub fn new(own_client_num: i32) -> Self {
        Self {
            senders: (0..MAX_CLIENTS)
                .map(|_| SenderState {
                    decoder: None,
                    generation: 0,
                    sequence: 0,
                    gain: 1.0,
                    ignore: false,
                })
                .collect(),
            mute_all: false,
            enabled: true,
            own_client_num,
            demo_playing: false,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn set_demo_playing(&mut self, demo: bool) {
        self.demo_playing = demo;
    }

    pub fn set_mute_all(&mut self, mute: bool) {
        self.mute_all = mute;
    }

    pub fn mute_all(&self) -> bool {
        self.mute_all
    }

    /// `voip ignore` and `unignore` legs.
    pub fn set_ignore(&mut self, sender: i32, ignore: bool) -> bool {
        if sender < 0 || sender >= MAX_CLIENTS as i32 {
            return false;
        }
        self.senders[sender as usize].ignore = ignore;
        true
    }

    /// `voip gain` leg: negative clamps to zero.
    pub fn set_gain(&mut self, sender: i32, gain: f32) -> bool {
        if sender < 0 || sender >= MAX_CLIENTS as i32 {
            return false;
        }
        self.senders[sender as usize].gain = gain.max(0.0);
        true
    }

    pub fn gain(&self, sender: i32) -> Option<f32> {
        self.senders.get(sender as usize).map(|s| s.gain)
    }

    fn should_ignore(&self, sender: usize) -> bool {
        if !self.enabled {
            return true;
        }
        if sender as i32 == self.own_client_num && !self.demo_playing {
            return true;
        }
        if self.mute_all {
            return true;
        }
        let state = &self.senders[sender];
        state.ignore || state.gain == 0.0
    }

    /// Decode one received packet into playback legs.
    /// Empty legs mean ignored, bogus, or undecodable,
    /// matching C early returns. Sequence gaps fill with
    /// PLC decodes of one packet each, as C fills.
    pub fn receive(
        &mut self,
        sender: i32,
        generation: i32,
        sequence: i32,
        frames: i32,
        flags: i32,
        data: &[u8],
    ) -> Vec<VoipPlayback> {
        if sender < 0 || sender >= MAX_CLIENTS as i32 || data.len() > 4000 {
            return Vec::new();
        }
        let sender = sender as usize;
        if self.should_ignore(sender) {
            return Vec::new();
        }
        let state = &mut self.senders[sender];
        if state.decoder.is_none() {
            match OpusDecoder::new(1) {
                Ok(decoder) => state.decoder = Some(Box::new(decoder)),
                Err(_) => return Vec::new(),
            }
        }
        let mut seqdiff = sequence - state.sequence;
        // Decoded buffer cap in C is 4 packets of samples.
        if generation != state.generation
            || seqdiff < 0
            || seqdiff as usize * VOIP_MAX_PACKET_SAMPLES * 2 >= VOIP_MAX_PACKET_SAMPLES * 4 * 2
        {
            if let Some(decoder) = state.decoder.as_mut() {
                decoder.reset();
            }
            state.generation = generation;
            seqdiff = 0;
        }
        let decoder = state.decoder.as_mut().unwrap();
        let mut samples: Vec<i16> = Vec::new();
        for _ in 0..seqdiff {
            // Sequence counts frames; conceal one frame per
            // missing frame for sample-accurate fill. C
            // requests a full packet per iteration, which
            // overfills by the packet frame count.
            match decoder.decode(&[], 1) {
                Ok(concealed) => samples.extend_from_slice(&concealed),
                Err(_) => continue,
            }
        }
        if let Ok(decoded) = decoder.decode(data, 1) {
            samples.extend_from_slice(&decoded);
        }
        state.sequence = sequence + frames;
        if samples.is_empty() {
            return Vec::new();
        }
        let gain = state.gain;
        let mut legs = Vec::new();
        if flags & VOIP_DIRECT != 0 {
            legs.push(VoipPlayback {
                stream: sender + 1,
                samples: samples.clone(),
                sample_rate: 48000,
                gain,
                entity: -1,
            });
        }
        if flags & VOIP_SPATIAL != 0 {
            legs.push(VoipPlayback {
                stream: sender + MAX_CLIENTS + 1,
                samples,
                sample_rate: 48000,
                gain: 1.0,
                entity: sender as i32,
            });
        }
        legs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;
    use alloc::vec;

    fn tone(frames: usize) -> Vec<i16> {
        (0..frames)
            .map(|i| {
                let phase = 2.0 * core::f32::consts::PI * 440.0 * i as f32 / 48000.0;
                (phase.sin() * 16000.0) as i16
            })
            .collect()
    }

    #[test]
    fn target_parsing_matches_c() {
        let (targets, flags) = parse_targets("spatial", -1, -1);
        assert_eq!(flags, VOIP_SPATIAL);
        assert_eq!(targets, [0; 8]);
        let (targets, flags) = parse_targets("all", -1, -1);
        assert_eq!(targets, [0xff; 8]);
        assert_eq!(flags, 0);
        // all returns at once and clears spatial parsed before.
        let (targets, flags) = parse_targets("spatial,all,3", -1, -1);
        assert_eq!(targets, [0xff; 8]);
        assert_eq!(flags, 0);
        let (targets, flags) = parse_targets("1, 9 spatial attacker crosshair bogus 99", 2, 3);
        assert_eq!(flags, VOIP_SPATIAL);
        for id in [1usize, 2, 3, 9] {
            assert_ne!(targets[id / 8] & (1 << (id % 8)), 0, "target {id}");
        }
        assert_eq!(targets[0] & 1, 0);
        // Negative attacker and crosshair are skipped.
        let (targets, _) = parse_targets("attacker crosshair", -1, -1);
        assert_eq!(targets, [0; 8]);
    }

    #[test]
    fn capture_vad_and_packet_shape() {
        let mut settings = VoipSettings {
            send: true,
            use_vad: true,
            send_target: String::from("spatial"),
            ..Default::default()
        };
        let mut capture = VoipCapture::new().unwrap();
        let gain = capture.begin(&settings, -1, -1);
        assert_eq!(gain, 0.2);
        assert_eq!(capture.generation(), 1);
        // Silence under VAD threshold drops and bumps.
        let outcome = capture
            .capture(&settings, &vec![0i16; VOIP_MAX_PACKET_SAMPLES], false)
            .unwrap();
        assert!(matches!(outcome, CaptureOutcome::VadDropped { .. }));
        assert_eq!(capture.generation(), 2);
        // Loud tone passes with spatial flag and 3 frames.
        let outcome = capture
            .capture(&settings, &tone(VOIP_MAX_PACKET_SAMPLES), false)
            .unwrap();
        match outcome {
            CaptureOutcome::Packet { packet, power } => {
                assert_eq!(packet.frames, 3);
                assert_eq!(packet.generation, 2);
                assert_eq!(packet.sequence, 0);
                assert_eq!(packet.flags, VOIP_SPATIAL);
                assert!(!packet.data.is_empty());
                assert!(power > settings.vad_threshold);
            }
            other => panic!("expected packet, got {other:?}"),
        }
        assert!(capture.meter_stars() > 0);
        // Mumble suppresses capture.
        settings.mumble_active = true;
        assert_eq!(
            capture
                .capture(&settings, &tone(VOIP_MAX_PACKET_SAMPLES), false)
                .unwrap(),
            CaptureOutcome::Idle
        );
        capture.end();
        assert_eq!(capture.power(), 0.0);
        assert_eq!(capture.meter_stars(), 0);
    }

    #[test]
    fn receive_plc_reset_and_ignore_rules() {
        // Produce two packets from a capture leg.
        let settings = VoipSettings {
            send: true,
            ..Default::default()
        };
        let mut capture = VoipCapture::new().unwrap();
        capture.begin(&settings, -1, -1);
        let first = match capture
            .capture(&settings, &tone(VOIP_MAX_PACKET_SAMPLES), false)
            .unwrap()
        {
            CaptureOutcome::Packet { packet, .. } => packet,
            other => panic!("{other:?}"),
        };
        let second = match capture
            .capture(&settings, &tone(VOIP_MAX_PACKET_SAMPLES), false)
            .unwrap()
        {
            CaptureOutcome::Packet { packet, .. } => packet,
            other => panic!("{other:?}"),
        };
        let mut receive = VoipReceive::new(0);
        // Own voice ignored outside demo playback.
        assert!(
            receive
                .receive(0, 1, 0, 3, VOIP_DIRECT, &first.data)
                .is_empty()
        );
        let legs = receive.receive(5, 1, 0, 3, VOIP_DIRECT | VOIP_SPATIAL, &first.data);
        assert_eq!(legs.len(), 2);
        assert_eq!(legs[0].stream, 6);
        assert_eq!(legs[0].entity, -1);
        assert_eq!(legs[1].stream, 5 + MAX_CLIENTS + 1);
        assert_eq!(legs[1].entity, 5);
        assert_eq!(legs[0].samples.len(), VOIP_MAX_PACKET_SAMPLES);
        // Gap of one packet sequence: PLC fill precedes
        // the real packet, doubling sample count.
        let legs = receive.receive(5, 1, 6, 3, VOIP_DIRECT, &second.data);
        assert_eq!(legs.len(), 1);
        assert_eq!(legs[0].samples.len(), VOIP_MAX_PACKET_SAMPLES * 2);
        // New generation resets, no PLC fill.
        let legs = receive.receive(5, 2, 0, 3, VOIP_DIRECT, &first.data);
        assert_eq!(legs[0].samples.len(), VOIP_MAX_PACKET_SAMPLES);
        // Ignore, gain zero, and muteall each silence.
        assert!(receive.set_ignore(5, true));
        assert!(
            receive
                .receive(5, 2, 3, 3, VOIP_DIRECT, &second.data)
                .is_empty()
        );
        assert!(receive.set_ignore(5, false));
        assert!(receive.set_gain(5, -1.0));
        assert_eq!(receive.gain(5), Some(0.0));
        assert!(
            receive
                .receive(5, 2, 3, 3, VOIP_DIRECT, &second.data)
                .is_empty()
        );
        assert!(receive.set_gain(5, 0.5));
        receive.set_mute_all(true);
        assert!(
            receive
                .receive(5, 2, 3, 3, VOIP_DIRECT, &second.data)
                .is_empty()
        );
        receive.set_mute_all(false);
        let legs = receive.receive(5, 2, 3, 3, VOIP_DIRECT, &second.data);
        assert_eq!(legs[0].gain, 0.5);
        // Bogus sender and overlarge packet bail.
        assert!(
            receive
                .receive(64, 1, 0, 3, VOIP_DIRECT, &first.data)
                .is_empty()
        );
        assert!(
            receive
                .receive(5, 2, 6, 3, VOIP_DIRECT, &vec![0u8; 4001])
                .is_empty()
        );
    }
}
