use audio::{
    ANNOUNCER_CHANNEL, AudioError, BankError, CodecKind, DEFAULT_SOUND_PATH, MixSettings, Mixer,
    MixerConfig, OutputSpec, Reservation, SampleFormat, SoundId, SpatialVec, StartStatus, TapKind,
    build_probe_plan,
};

fn make_wav(channels: u16, rate: u32, bits: u16, pcm: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    let byte_rate = rate * u32::from(channels) * u32::from(bits / 8);
    out.extend_from_slice(&byte_rate.to_le_bytes());
    let block_align = channels * (bits / 8);
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(pcm);
    let sz = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&sz.to_le_bytes());
    out
}

fn const_pcm16(val: i16, count: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(count * 2);
    for _ in 0..count {
        out.extend_from_slice(&val.to_le_bytes());
    }
    out
}

fn make_mixer(rate: u32, channels: u16, format: SampleFormat) -> Mixer {
    let spec = OutputSpec {
        sample_rate: rate,
        channels,
        format,
        ring_frames: 4096,
        submission_chunk: 1,
    };
    let mut m = Mixer::new(spec, MixerConfig::default());
    assert!(m.enable_session());
    let Reservation::NeedsLoad(slot0) = m.reserve_sound(DEFAULT_SOUND_PATH).unwrap() else {
        panic!("expected NeedsLoad for slot 0");
    };
    assert_eq!(slot0, SoundId(0));
    let wav = make_wav(1, rate, 16, &const_pcm16(8000, 128));
    m.install_wav_bytes(slot0, &wav, 0).unwrap();
    m
}

fn identity_axes() -> [SpatialVec; 3] {
    [
        SpatialVec([1.0, 0.0, 0.0]),
        SpatialVec([0.0, 1.0, 0.0]),
        SpatialVec([0.0, 0.0, 1.0]),
    ]
}

#[test]
fn probe_plan_follows_wav_ogg_opus_order() {
    let no_ext = build_probe_plan("sound/weapons/rocket");
    let got: Vec<_> = no_ext
        .iter()
        .map(|c| (c.codec, c.path.as_str(), c.is_fallback))
        .collect();
    assert_eq!(
        got,
        vec![
            (CodecKind::Wav, "sound/weapons/rocket.wav", false),
            (CodecKind::Ogg, "sound/weapons/rocket.ogg", false),
            (CodecKind::Opus, "sound/weapons/rocket.opus", false),
        ]
    );

    let with_ogg = build_probe_plan("music/track.OGG");
    let got: Vec<_> = with_ogg
        .iter()
        .map(|c| (c.codec, c.path.as_str(), c.is_fallback))
        .collect();
    assert_eq!(
        got,
        vec![
            (CodecKind::Ogg, "music/track.OGG", false),
            (CodecKind::Wav, "music/track.wav", true),
            (CodecKind::Opus, "music/track.opus", true),
        ]
    );

    let dot_in_dir = build_probe_plan("sound/v1.0/hit");
    assert_eq!(dot_in_dir[0].path, "sound/v1.0/hit.wav");
}

#[test]
fn registration_dedup_missing_and_validation() {
    let mut m = make_mixer(22050, 2, SampleFormat::Signed16);

    assert_eq!(
        m.reserve_sound(""),
        Err(AudioError::Bank(BankError::EmptyName))
    );
    assert_eq!(
        m.reserve_sound("*death1.wav"),
        Err(AudioError::Bank(BankError::DirectPlayerSound))
    );
    assert_eq!(
        m.reserve_sound(&"a".repeat(64)),
        Err(AudioError::Bank(BankError::NameTooLong))
    );

    let Reservation::NeedsLoad(s1) = m.reserve_sound("sound/Test.wav").unwrap() else {
        panic!("expected NeedsLoad");
    };
    assert_eq!(s1, SoundId(1));
    let wav = make_wav(1, 22050, 16, &const_pcm16(10000, 64));
    m.install_wav_bytes(s1, &wav, 100).unwrap();

    // Case-insensitive hit returns existing handle.
    assert_eq!(
        m.reserve_sound("SOUND/test.WAV").unwrap(),
        Reservation::Ready(SoundId(1))
    );

    // Missing sound allocates slot 2, returns 0 on re-registration attempts.
    let Reservation::NeedsLoad(s2) = m.reserve_sound("sound/missing.wav").unwrap() else {
        panic!("expected NeedsLoad");
    };
    assert_eq!(s2, SoundId(2));
    m.mark_sound_missing(s2);
    // Still occupies slot 2; next distinct sound gets slot 3.
    let Reservation::NeedsLoad(s3) = m.reserve_sound("sound/other.wav").unwrap() else {
        panic!("expected NeedsLoad");
    };
    assert_eq!(s3, SoundId(3));
}

#[test]
fn stereo_panning_and_attenuation_produce_expected_pcm_and_tap() {
    let mut m = make_mixer(22050, 2, SampleFormat::Signed16);
    let Reservation::NeedsLoad(id) = m.reserve_sound("sound/beep.wav").unwrap() else {
        panic!();
    };
    let wav = make_wav(1, 22050, 16, &const_pcm16(16000, 100));
    m.install_wav_bytes(id, &wav, 0).unwrap();

    // Source directly to listener's RIGHT (-Y in Quake since axes[1] is +Y left) at dist 60 (inside 80 full-vol radius).
    m.update_listener(0, SpatialVec::ZERO, identity_axes(), 10);
    let st = m
        .play_spatial(
            Some(SpatialVec([0.0, -60.0, 0.0])),
            5,
            0,
            id.0 as i32,
            false,
            100,
        )
        .unwrap();
    assert!(matches!(st, StartStatus::Started { .. }));
    m.update_listener(0, SpatialVec::ZERO, identity_axes(), 100);

    let settings = MixSettings {
        master_volume: 1.0,
        ..MixSettings::default()
    };
    let mut pcm = vec![0u8; 64 * 4];
    let rep = m.mix_linear(64, &settings, &mut pcm, true);
    assert_eq!(rep.frames_mixed, 64);

    // Tap should show 1 dynamic contribution panned completely right (left_gain=0, right_gain=127*255).
    assert_eq!(m.tap_entries().len(), 1);
    let t = m.tap_entries()[0];
    assert_eq!(t.kind, TapKind::Dynamic);
    assert_eq!(t.sound_id, id.0 as u32);
    assert_eq!(t.left_gain, 0);
    assert_eq!(t.right_gain, 127 * 255);
    assert_eq!(t.sample_pos, 0);
    assert_eq!(t.sample_count, 64);

    // Every stereo16 frame has left == 0 and right > 0.
    for i in 0..64 {
        let l = i16::from_le_bytes([pcm[i * 4], pcm[i * 4 + 1]]);
        let r = i16::from_le_bytes([pcm[i * 4 + 2], pcm[i * 4 + 3]]);
        assert_eq!(l, 0);
        assert!(r > 7000, "expected strong right signal, got {r}");
    }
}

#[test]
fn dedup_window_and_eviction_protect_announcer() {
    let mut m = make_mixer(22050, 2, SampleFormat::Signed16);
    let Reservation::NeedsLoad(id) = m.reserve_sound("sound/shot.wav").unwrap() else {
        panic!();
    };
    let wav = make_wav(1, 22050, 16, &const_pcm16(4000, 10000));
    m.install_wav_bytes(id, &wav, 0).unwrap();

    // First start succeeds; second within 50ms on same entity+sound is dropped.
    assert!(matches!(
        m.play_spatial(None, 2, 0, id.0 as i32, false, 100).unwrap(),
        StartStatus::Started { .. }
    ));
    assert_eq!(
        m.play_spatial(None, 2, 0, id.0 as i32, false, 149).unwrap(),
        StartStatus::Dropped
    );
    assert!(matches!(
        m.play_spatial(None, 2, 0, id.0 as i32, false, 150).unwrap(),
        StartStatus::Started { .. }
    ));

    // Saturate all 96 channels: 1 announcer at t=200 + 95 normal voices across entities at t=300+.
    m.flush_playback();
    assert!(matches!(
        m.play_spatial(None, 3, ANNOUNCER_CHANNEL, id.0 as i32, false, 200)
            .unwrap(),
        StartStatus::Started { .. }
    ));
    for k in 0..95 {
        let ent = 10 + (k % 50);
        let t = 300 + k * 60;
        assert!(matches!(
            m.play_spatial(None, ent, 0, id.0 as i32, false, t).unwrap(),
            StartStatus::Started { .. }
        ));
    }
    // 97th sound must evict an old normal voice, NOT the announcer at slot 95!
    let evicted = m
        .play_spatial(None, 99, 0, id.0 as i32, false, 99999)
        .unwrap();
    let StartStatus::Started { slot, .. } = evicted else {
        panic!("expected eviction");
    };
    assert_ne!(slot, 95, "announcer voice must not be evicted");
    assert_eq!(m.voices().get(95).unwrap().ent_channel, ANNOUNCER_CHANNEL);
}

#[test]
fn looping_merge_doppler_and_float32_output() {
    let mut m = make_mixer(44100, 2, SampleFormat::Float32);
    let Reservation::NeedsLoad(id) = m.reserve_sound("sound/hum.wav").unwrap() else {
        panic!();
    };
    let wav = make_wav(1, 22050, 16, &const_pcm16(12000, 512));
    let resampled_frames = m.install_wav_bytes(id, &wav, 0).unwrap();
    assert_eq!(resampled_frames, 1024);

    // Two identical non-doppler ambient loops should merge into 1 MergedLoop with summed gains.
    m.attach_ambient_loop(
        10,
        SpatialVec([40.0, 0.0, 0.0]),
        SpatialVec::ZERO,
        id.0 as i32,
    )
    .unwrap();
    m.attach_ambient_loop(
        11,
        SpatialVec([40.0, 0.0, 0.0]),
        SpatialVec::ZERO,
        id.0 as i32,
    )
    .unwrap();
    m.update_listener(0, SpatialVec::ZERO, identity_axes(), 100);
    assert_eq!(m.merged_loops().len(), 1);
    assert_eq!(m.merged_loops()[0].gain.left, 90); // 45 + 45

    // Non-killall clear preserves AmbientSphere loops.
    m.prune_loops(false);
    m.update_listener(0, SpatialVec::ZERO, identity_axes(), 150);
    assert_eq!(m.merged_loops().len(), 1);

    let settings = MixSettings {
        master_volume: 1.0,
        ..MixSettings::default()
    };
    let mut f32_pcm = vec![0u8; 32 * 8];
    m.mix_linear(32, &settings, &mut f32_pcm, true);
    let sample_l = f32::from_le_bytes(f32_pcm[0..4].try_into().unwrap());
    let sample_r = f32::from_le_bytes(f32_pcm[4..8].try_into().unwrap());
    assert!(sample_l > 0.1 && sample_l < 0.5);
    assert_eq!(sample_l, sample_r);

    // Killall clears AmbientSphere too.
    m.prune_loops(true);
    m.update_listener(0, SpatialVec::ZERO, identity_axes(), 200);
    assert!(m.merged_loops().is_empty());
}

#[test]
fn raw_stream_takes_nothing_from_layouts_it_does_not_have() {
    let mut m = make_mixer(22050, 2, SampleFormat::Signed16);
    let settings = MixSettings::default();
    let data = [0x11u8; 600];
    // The host stops a music track when the end does not move.
    for (width, channels) in [(3, 2), (2, 6)] {
        assert!(!m.push_raw_samples(0, 50, 22050, width, channels, &data, 1.0, -1, &settings));
        assert_eq!(m.raw_stream_end(0), 0);
    }
    m.push_raw_samples(0, 50, 22050, 2, 2, &data, 1.0, -1, &settings);
    assert_eq!(m.raw_stream_end(0), 50);
}

#[test]
fn doppler_loop_plays_the_padding_of_its_last_block() {
    let mut m = make_mixer(22050, 2, SampleFormat::Signed16);
    let Reservation::NeedsLoad(id) = m.reserve_sound("sound/engine.wav").unwrap() else {
        panic!();
    };
    // 1500 samples: the second block of 1024 has 548 samples of silence.
    let wav = make_wav(1, 22050, 16, &const_pcm16(12000, 1500));
    m.install_wav_bytes(id, &wav, 0).unwrap();
    m.attach_frame_loop(
        9,
        SpatialVec([100.0, 0.0, 0.0]),
        SpatialVec([1500.0, 0.0, 0.0]),
        id.0 as i32,
        1,
        true,
    )
    .unwrap();
    m.update_listener(0, SpatialVec::ZERO, identity_axes(), 100);

    let mut pcm = vec![0u8; 800 * 4];
    m.mix_linear(800, &MixSettings::default(), &mut pcm, true);
    assert_eq!(m.tap_entries()[0].doppler_scale, 2.56);
    let left = |frame: usize| i16::from_le_bytes([pcm[frame * 4], pcm[frame * 4 + 1]]);
    // At 2.56 samples per frame, 1500 is reached at frame 586 and 2048 at frame 800.
    assert!(left(580) > 0);
    assert!((590..795).all(|frame| left(frame) == 0));
}

#[test]
fn float32_stereo_ring_wrap_matches_encode_sample_bit_exact() {
    let spec = OutputSpec {
        sample_rate: 44100,
        channels: 2,
        format: SampleFormat::Float32,
        ring_frames: 512,
        submission_chunk: 1,
    };
    let mut m = Mixer::new(spec, MixerConfig::default());
    assert!(m.enable_session());

    // Stereo clip with varying signed values, including extreme clamping cases.
    let mut stereo_pcm = Vec::with_capacity(300 * 4);
    for i in 0..300i32 {
        let l = ((i * 521) % 65535 - 32767) as i16;
        let r = (((i * 997) % 65535) - 32767) as i16;
        stereo_pcm.extend_from_slice(&l.to_le_bytes());
        stereo_pcm.extend_from_slice(&r.to_le_bytes());
    }
    let wav_stereo = make_wav(2, 44100, 16, &stereo_pcm);
    let Reservation::NeedsLoad(s0) = m.reserve_sound(DEFAULT_SOUND_PATH).unwrap() else {
        panic!();
    };
    m.install_wav_bytes(s0, &wav_stereo, 0).unwrap();

    // Mono clip stacked on top so accumulation exercises both mono and stereo paths.
    let mut mono_pcm = Vec::with_capacity(300 * 2);
    for i in 0..300i32 {
        let s = (((i * 733) % 65535) - 32767) as i16;
        mono_pcm.extend_from_slice(&s.to_le_bytes());
    }
    let wav_mono = make_wav(1, 44100, 16, &mono_pcm);
    let Reservation::NeedsLoad(s1) = m.reserve_sound("sound/mono.wav").unwrap() else {
        panic!();
    };
    m.install_wav_bytes(s1, &wav_mono, 0).unwrap();

    m.update_listener(0, SpatialVec::ZERO, identity_axes(), 10);
    m.play_local(s0.0 as i32, 0, 100).unwrap();
    m.play_local(s1.0 as i32, 1, 100).unwrap();
    m.update_listener(0, SpatialVec::ZERO, identity_axes(), 100);

    let settings = MixSettings {
        master_volume: 1.0,
        mix_ahead: 0.02,
        mix_pre_step: 0.001,
        ..MixSettings::default()
    };

    // Position DMA near ring wraparound (400 of 512 frames -> 800 samples).
    let mut ring = vec![0xAAu8; spec.ring_bytes()];
    let rep = m.step_dma(200, 400 * 2, None, &settings, &mut ring, None, true);
    assert!(rep.frames_mixed > 200);
    assert_eq!(m.tap_entries().len(), 2);

    // Compare ring output bit-for-bit against linear Float32 encoding of the same frames.
    let mut m_lin = Mixer::new(spec, MixerConfig::default());
    assert!(m_lin.enable_session());
    let Reservation::NeedsLoad(ls0) = m_lin.reserve_sound(DEFAULT_SOUND_PATH).unwrap() else {
        panic!();
    };
    m_lin.install_wav_bytes(ls0, &wav_stereo, 0).unwrap();
    let Reservation::NeedsLoad(ls1) = m_lin.reserve_sound("sound/mono.wav").unwrap() else {
        panic!();
    };
    m_lin.install_wav_bytes(ls1, &wav_mono, 0).unwrap();
    m_lin.update_listener(0, SpatialVec::ZERO, identity_axes(), 10);
    m_lin.play_local(ls0.0 as i32, 0, 100).unwrap();
    m_lin.play_local(ls1.0 as i32, 1, 100).unwrap();
    m_lin.update_listener(0, SpatialVec::ZERO, identity_axes(), 100);

    let mut linear = vec![0u8; rep.frames_mixed * 8];
    let rep_lin = m_lin.mix_linear(rep.frames_mixed, &settings, &mut linear, false);
    assert_eq!(rep_lin.frames_mixed, rep.frames_mixed);

    for k in 0..rep.frames_mixed {
        let ring_frame = ((rep.painted_from as usize) + k) % spec.ring_frames;
        let ring_bytes = &ring[ring_frame * 8..(ring_frame + 1) * 8];
        let lin_bytes = &linear[k * 8..(k + 1) * 8];
        assert_eq!(ring_bytes, lin_bytes, "mismatch at mixed frame {k}");
    }
}

#[test]
fn muted_mix_preserves_tap_and_writes_silence() {
    let mut m = make_mixer(44100, 2, SampleFormat::Float32);
    m.update_listener(0, SpatialVec::ZERO, identity_axes(), 10);
    m.play_local(0, 0, 100).unwrap();
    m.update_listener(0, SpatialVec::ZERO, identity_axes(), 100);

    let settings = MixSettings {
        muted: true,
        ..MixSettings::default()
    };
    let mut ring = vec![0x55u8; m.output_spec().ring_bytes()];
    let rep = m.step_dma(200, 512 * 2, None, &settings, &mut ring, None, true);
    assert!(rep.frames_mixed > 0);
    assert_eq!(m.tap_entries().len(), 1);
    assert_eq!(m.tap_entries()[0].left_gain, 0);
    assert_eq!(m.tap_entries()[0].right_gain, 0);

    let zero_f32 = 0.0_f32.to_le_bytes();
    for k in 0..rep.frames_mixed {
        let ring_frame = ((rep.painted_from as usize) + k) % m.output_spec().ring_frames;
        assert_eq!(&ring[ring_frame * 8..ring_frame * 8 + 4], &zero_f32);
        assert_eq!(&ring[ring_frame * 8 + 4..ring_frame * 8 + 8], &zero_f32);
    }
}
