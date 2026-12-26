//! Sound mixer and WAV decoder FFI, called by `engine/code/client/snd_rust.c`.
//!
//! C owns the opaque `*mut AudioEngine` handle between `idt3_rs_snd_new` and
//! `idt3_rs_snd_free`, and raises any `Com_Error` after Rust returns a status
//! code. Layouts and constants mirror `engine/code/client/snd_rust.h`.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};
use core::mem::offset_of;
use core::slice;

use audio::{
    AudioError, BankError, CodecKind, MixReport, MixSettings, Mixer, MixerConfig, OutputSpec,
    Reservation, SampleFormat, SoundId, SpatialVec, StartStatus, TapKind, build_probe_plan,
};
use formats::opus::decode_opus_file;
use formats::vorbis::VorbisDecoder;
use formats::wav::parse_wav;

/// Opaque sound mixer handle owned by `snd_rust.c`.
pub struct AudioEngine {
    mixer: Mixer,
    avi_pcm: Vec<u8>,
    tap_buf: Vec<CTapEntry>,
    /// E4.5 background track decoded by Rust codecs beside
    /// the C codec bodies: interleaved i16 PCM, read cursor
    /// in samples. Whole-file decode; streaming packet
    /// window is a later optimization, stated in progress.
    bg_pcm: Vec<i16>,
    bg_pos: usize,
    bg_channels: i32,
    bg_rate: i32,
}

/// `idt3_snd_spec_t`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CSoundSpec {
    sample_rate: i32,
    channels: i32,
    sample_bits: i32,
    is_float: i32,
    ring_frames: i32,
    submission_chunk: i32,
}

/// `idt3_snd_settings_t`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CSoundSettings {
    master_volume: f32,
    music_volume: f32,
    muted: i32,
    doppler: i32,
    mix_ahead: f32,
    mix_pre_step: f32,
    test_sound: i32,
}

/// `idt3_snd_wav_info_t`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CWavInfo {
    channels: i32,
    sample_rate: i32,
    sample_width: i32,
    data_offset: i32,
    data_bytes: i32,
    frame_count: i32,
    resampled_frames: i32,
}

/// `idt3_snd_report_t`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CMixReport {
    painted_from: i32,
    painted_to: i32,
    frames_mixed: i32,
    wrapped_reset: i32,
}

/// `idt3_snd_tap_t`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CTapEntry {
    kind: i32,
    slot: u32,
    sound_id: u32,
    entity: i32,
    ent_channel: i32,
    left_gain: i32,
    right_gain: i32,
    sample_pos: i32,
    sample_count: i32,
    doppler_scale: f32,
}

// Asserted identically in engine/code/client/snd_rust.h.
const _: () =
    assert!(size_of::<CSoundSpec>() == 24 && offset_of!(CSoundSpec, submission_chunk) == 20);
const _: () =
    assert!(size_of::<CSoundSettings>() == 28 && offset_of!(CSoundSettings, test_sound) == 24);
const _: () = assert!(size_of::<CWavInfo>() == 28 && offset_of!(CWavInfo, resampled_frames) == 24);
const _: () = assert!(size_of::<CMixReport>() == 16 && offset_of!(CMixReport, wrapped_reset) == 12);
const _: () = assert!(size_of::<CTapEntry>() == 40 && offset_of!(CTapEntry, doppler_scale) == 36);

const ERR_OK: i32 = 0;
const ERR_NULL_ARG: i32 = 1;
const ERR_EMPTY_NAME: i32 = 2;
const ERR_NAME_TOO_LONG: i32 = 3;
const ERR_DIRECT_PLAYER_SOUND: i32 = 4;
const ERR_BANK_FULL: i32 = 5;
const ERR_BAD_ENTITY: i32 = 6;
const ERR_HANDLE_RANGE: i32 = 7;
const ERR_ZERO_LENGTH_LOOP: i32 = 8;
const ERR_INVALID_WAV: i32 = 9;
const ERR_INVALID_PCM: i32 = 10;

const CODEC_WAV: i32 = 0;
const CODEC_OGG: i32 = 1;
const CODEC_OPUS: i32 = 2;

const TAP_DYNAMIC: i32 = 0;
const TAP_LOOPED: i32 = 1;
const TAP_RAW_STREAM: i32 = 2;

fn decode_settings(s: &CSoundSettings) -> MixSettings {
    MixSettings {
        master_volume: s.master_volume,
        music_volume: s.music_volume,
        muted: s.muted != 0,
        doppler: s.doppler != 0,
        mix_ahead: s.mix_ahead,
        mix_pre_step: s.mix_pre_step,
        test_sound: s.test_sound != 0,
    }
}

fn encode_report(r: MixReport) -> CMixReport {
    CMixReport {
        painted_from: r.painted_from,
        painted_to: r.painted_to,
        frames_mixed: r.frames_mixed as i32,
        wrapped_reset: i32::from(r.wrapped_reset),
    }
}

fn map_error(err: AudioError) -> i32 {
    match err {
        AudioError::BadEntity(_) => ERR_BAD_ENTITY,
        AudioError::HandleOutOfRange(_) => ERR_HANDLE_RANGE,
        AudioError::ZeroLengthLoop(_) => ERR_ZERO_LENGTH_LOOP,
        AudioError::Wav(_) => ERR_INVALID_WAV,
        AudioError::Bank(b) => match b {
            BankError::EmptyName => ERR_EMPTY_NAME,
            BankError::NameTooLong => ERR_NAME_TOO_LONG,
            BankError::DirectPlayerSound => ERR_DIRECT_PLAYER_SOUND,
            BankError::BankFull => ERR_BANK_FULL,
            BankError::UnsupportedChannelCount(_)
            | BankError::UnsupportedSampleWidth(_)
            | BankError::InvalidSampleRate => ERR_INVALID_PCM,
        },
    }
}

fn copy_cstr(dst: *mut c_char, cap: usize, text: &str) {
    if dst.is_null() || cap == 0 {
        return;
    }
    let bytes = text.as_bytes();
    let n = bytes.len().min(cap - 1);
    // SAFETY: Caller passes a writable buffer of at least `cap` bytes.
    unsafe {
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), dst.cast::<u8>(), n);
        *dst.add(n) = 0;
    }
}

fn read_str<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: Caller passes a valid NUL-terminated C string for the duration of the call.
    unsafe { CStr::from_ptr(ptr) }.to_str().ok()
}

fn sync_tap(eng: &mut AudioEngine) {
    eng.tap_buf.clear();
    for e in eng.mixer.tap_entries() {
        let kind = match e.kind {
            TapKind::Dynamic => TAP_DYNAMIC,
            TapKind::Looped => TAP_LOOPED,
            TapKind::RawStream => TAP_RAW_STREAM,
        };
        eng.tap_buf.push(CTapEntry {
            kind,
            slot: e.slot,
            sound_id: e.sound_id,
            entity: e.entity,
            ent_channel: e.ent_channel,
            left_gain: e.left_gain,
            right_gain: e.right_gain,
            sample_pos: e.sample_pos,
            sample_count: e.sample_count,
            doppler_scale: e.doppler_scale,
        });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_new(spec: *const CSoundSpec) -> *mut AudioEngine {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_NEW);
    if spec.is_null() {
        return core::ptr::null_mut();
    }
    // SAFETY: Non-null pointer valid for this call.
    let s = unsafe { *spec };
    let format = if s.is_float != 0 && s.sample_bits == 32 {
        SampleFormat::Float32
    } else if s.sample_bits == 8 {
        SampleFormat::Unsigned8
    } else {
        SampleFormat::Signed16
    };
    let output = OutputSpec {
        sample_rate: s.sample_rate.max(1) as u32,
        channels: s.channels.clamp(1, 8) as u16,
        format,
        ring_frames: s.ring_frames.max(0) as usize,
        submission_chunk: s.submission_chunk.max(1) as usize,
    };
    let engine = AudioEngine {
        mixer: Mixer::new(output, MixerConfig::default()),
        avi_pcm: Vec::new(),
        tap_buf: Vec::with_capacity(256),
        bg_pcm: Vec::new(),
        bg_pos: 0,
        bg_channels: 0,
        bg_rate: 0,
    };
    Box::into_raw(Box::new(engine))
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_free(eng: *mut AudioEngine) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_FREE);
    if eng.is_null() {
        return;
    }
    // SAFETY: Returned by `idt3_rs_snd_new` and freed once.
    let mut boxed = unsafe { Box::from_raw(eng) };
    boxed.mixer.close_session();
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_enable_session(eng: *mut AudioEngine) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_ENABLE_SESSION);
    if eng.is_null() {
        return 0;
    }
    // SAFETY: Valid engine pointer for this call.
    let engine = unsafe { &mut *eng };
    i32::from(engine.mixer.enable_session())
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_suspend(eng: *mut AudioEngine) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_SUSPEND);
    if eng.is_null() {
        return;
    }
    // SAFETY: Valid engine pointer for this call.
    unsafe { &mut *eng }.mixer.suspend_playback();
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_flush(eng: *mut AudioEngine) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_FLUSH);
    if eng.is_null() {
        return;
    }
    // SAFETY: Valid engine pointer for this call.
    unsafe { &mut *eng }.mixer.flush_playback();
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_reserve(
    eng: *mut AudioEngine,
    name: *const c_char,
    out_handle: *mut i32,
    needs_load: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_RESERVE);
    if eng.is_null() || name.is_null() || out_handle.is_null() || needs_load.is_null() {
        return ERR_NULL_ARG;
    }
    let Some(name_str) = read_str(name) else {
        return ERR_EMPTY_NAME;
    };
    // SAFETY: Valid pointers for this call.
    let engine = unsafe { &mut *eng };
    match engine.mixer.reserve_sound(name_str) {
        Ok(Reservation::Ready(id)) => {
            unsafe {
                *out_handle = id.0 as i32;
                *needs_load = 0;
            }
            ERR_OK
        }
        Ok(Reservation::NeedsLoad(id)) => {
            unsafe {
                *out_handle = id.0 as i32;
                *needs_load = 1;
            }
            ERR_OK
        }
        Err(e) => map_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_probe_count(name: *const c_char) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_PROBE_COUNT);
    let Some(name_str) = read_str(name) else {
        return 0;
    };
    build_probe_plan(name_str).len() as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_probe_entry(
    name: *const c_char,
    index: i32,
    codec_out: *mut i32,
    fallback_out: *mut i32,
    path_buf: *mut c_char,
    path_cap: usize,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_PROBE_ENTRY);
    let Some(name_str) = read_str(name) else {
        return 0;
    };
    if index < 0 {
        return 0;
    }
    let plan = build_probe_plan(name_str);
    let Some(entry) = plan.get(index as usize) else {
        return 0;
    };
    if !codec_out.is_null() {
        let code = match entry.codec {
            CodecKind::Wav => CODEC_WAV,
            CodecKind::Ogg => CODEC_OGG,
            CodecKind::Opus => CODEC_OPUS,
        };
        // SAFETY: Valid output pointer for this call.
        unsafe { *codec_out = code };
    }
    if !fallback_out.is_null() {
        // SAFETY: Valid output pointer for this call.
        unsafe { *fallback_out = i32::from(entry.is_fallback) };
    }
    copy_cstr(path_buf, path_cap, &entry.path);
    1
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_parse_wav_header(
    data: *const u8,
    len: usize,
    info_out: *mut CWavInfo,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_PARSE_WAV_HEADER);
    if data.is_null() || info_out.is_null() {
        return ERR_NULL_ARG;
    }
    // SAFETY: Caller provides a readable buffer of `len` bytes.
    let bytes = unsafe { slice::from_raw_parts(data, len) };
    match parse_wav(bytes) {
        Ok(wav) => {
            // SAFETY: Valid output pointer for this call.
            unsafe {
                *info_out = CWavInfo {
                    channels: i32::from(wav.meta.channels),
                    sample_rate: wav.meta.sample_rate as i32,
                    sample_width: i32::from(wav.meta.sample_width),
                    data_offset: wav.meta.data_offset as i32,
                    data_bytes: wav.meta.declared_data_bytes as i32,
                    frame_count: wav.meta.frame_count as i32,
                    resampled_frames: 0,
                };
            }
            ERR_OK
        }
        Err(_) => ERR_INVALID_WAV,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_install_wav(
    eng: *mut AudioEngine,
    handle: i32,
    data: *const u8,
    len: usize,
    now_ms: i32,
    info_out: *mut CWavInfo,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_INSTALL_WAV);
    if eng.is_null() || data.is_null() || handle < 0 {
        return ERR_NULL_ARG;
    }
    // SAFETY: Caller provides a readable buffer of `len` bytes and valid engine.
    let bytes = unsafe { slice::from_raw_parts(data, len) };
    let engine = unsafe { &mut *eng };
    let wav = match parse_wav(bytes) {
        Ok(w) => w,
        Err(_) => return ERR_INVALID_WAV,
    };
    let meta = wav.meta;
    match engine
        .mixer
        .install_wav_bytes(SoundId(handle as usize), bytes, now_ms)
    {
        Ok(resampled) => {
            if !info_out.is_null() {
                unsafe {
                    *info_out = CWavInfo {
                        channels: i32::from(meta.channels),
                        sample_rate: meta.sample_rate as i32,
                        sample_width: i32::from(meta.sample_width),
                        data_offset: meta.data_offset as i32,
                        data_bytes: meta.data_bytes as i32,
                        frame_count: meta.frame_count as i32,
                        resampled_frames: resampled as i32,
                    };
                }
            }
            ERR_OK
        }
        Err(e) => map_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_install_pcm(
    eng: *mut AudioEngine,
    handle: i32,
    data: *const u8,
    len: usize,
    channels: i32,
    width: i32,
    rate: i32,
    frames: i32,
    now_ms: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_INSTALL_PCM);
    if eng.is_null() || handle < 0 || channels <= 0 || width <= 0 || rate <= 0 || frames < 0 {
        return ERR_INVALID_PCM;
    }
    let bytes = if data.is_null() || len == 0 {
        &[]
    } else {
        // SAFETY: Caller provides a readable buffer of `len` bytes.
        unsafe { slice::from_raw_parts(data, len) }
    };
    // SAFETY: Valid engine pointer for this call.
    let engine = unsafe { &mut *eng };
    match engine.mixer.install_pcm_bytes(
        SoundId(handle as usize),
        bytes,
        channels as u16,
        width as u8,
        rate as u32,
        frames as usize,
        now_ms,
    ) {
        Ok(_) => ERR_OK,
        Err(e) => map_error(e),
    }
}


/// Decode a whole encoded sound with the Rust codecs
/// (E4.5): Vorbis ours, Opus file over opus-rs. Returns
/// channels, rate, interleaved i16 PCM.
fn decode_encoded(codec: i32, bytes: &[u8]) -> Option<(i32, i32, Vec<i16>)> {
    match codec {
        CODEC_OGG => {
            let mut decoder = VorbisDecoder::new(bytes).ok()?;
            let info = decoder.info();
            let mut pcm = Vec::new();
            loop {
                let chunk = decoder.read(16384).ok()?;
                if chunk.is_empty() {
                    break;
                }
                pcm.extend_from_slice(&chunk);
            }
            Some((info.channels as i32, info.sample_rate as i32, pcm))
        }
        CODEC_OPUS => {
            let (info, pcm) = decode_opus_file(bytes).ok()?;
            Some((info.channels as i32, info.sample_rate as i32, pcm))
        }
        _ => None,
    }
}

fn pcm_bytes(pcm: &[i16]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(pcm.len() * 2);
    for sample in pcm {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    bytes
}

/// E4.5: install an Ogg Vorbis or Opus file into the bank,
/// decoded in Rust. Replaces the C S_OGG_CodecLoad and
/// S_OggOpus_CodecLoad legs in LoadSoundIntoSlot; the C
/// codec bodies stay in the build until Ryan deletion
/// verdict.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_install_encoded(
    eng: *mut AudioEngine,
    handle: i32,
    codec: i32,
    data: *const u8,
    len: usize,
    now_ms: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_INSTALL_ENCODED);
    if eng.is_null() || data.is_null() || handle < 0 {
        return ERR_NULL_ARG;
    }
    // SAFETY: Caller provides a readable buffer of `len` bytes and valid engine.
    let bytes = unsafe { slice::from_raw_parts(data, len) };
    let Some((channels, rate, pcm)) = decode_encoded(codec, bytes) else {
        return ERR_INVALID_PCM;
    };
    let frames = if channels > 0 { pcm.len() / channels as usize } else { 0 };
    let raw = pcm_bytes(&pcm);
    // SAFETY: Valid engine pointer for this call.
    let engine = unsafe { &mut *eng };
    match engine.mixer.install_pcm_bytes(
        SoundId(handle as usize),
        &raw,
        channels as u16,
        2,
        rate as u32,
        frames,
        now_ms,
    ) {
        Ok(_) => ERR_OK,
        Err(e) => map_error(e),
    }
}

/// E4.5: open the background track from encoded bytes,
/// decoded in Rust. Info outs mirror snd_stream_t info
/// (rate, width 2, channels). Returns 1 on success.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_bg_open_encoded(
    eng: *mut AudioEngine,
    codec: i32,
    data: *const u8,
    len: usize,
    rate_out: *mut i32,
    width_out: *mut i32,
    channels_out: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_BG_OPEN_ENCODED);
    if eng.is_null() || data.is_null() {
        return 0;
    }
    // SAFETY: Caller provides a readable buffer of `len` bytes and valid engine.
    let bytes = unsafe { slice::from_raw_parts(data, len) };
    let Some((channels, rate, pcm)) = decode_encoded(codec, bytes) else {
        return 0;
    };
    if pcm.is_empty() || channels <= 0 || rate <= 0 {
        return 0;
    }
    // SAFETY: Valid engine and output pointers for this call.
    let engine = unsafe { &mut *eng };
    engine.bg_pcm = pcm;
    engine.bg_pos = 0;
    engine.bg_channels = channels;
    engine.bg_rate = rate;
    unsafe {
        if !rate_out.is_null() { *rate_out = rate; }
        if !width_out.is_null() { *width_out = 2; }
        if !channels_out.is_null() { *channels_out = channels; }
    }
    1
}

/// E4.5: read background PCM bytes, codec read shape:
/// up to max_bytes, whole frames only, 0 at end.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_bg_read(
    eng: *mut AudioEngine,
    max_bytes: i32,
    out: *mut u8,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_BG_READ);
    if eng.is_null() || out.is_null() || max_bytes <= 0 {
        return 0;
    }
    // SAFETY: Valid engine; caller buffer holds max_bytes.
    let engine = unsafe { &mut *eng };
    let frame_samples = engine.bg_channels.max(1) as usize;
    let avail_frames = engine.bg_pcm.len().saturating_sub(engine.bg_pos) / frame_samples;
    let want_frames = (max_bytes as usize) / (2 * frame_samples);
    let frames = avail_frames.min(want_frames);
    if frames == 0 {
        return 0;
    }
    let samples = &engine.bg_pcm[engine.bg_pos..engine.bg_pos + frames * frame_samples];
    let raw = pcm_bytes(samples);
    unsafe { core::ptr::copy_nonoverlapping(raw.as_ptr(), out, raw.len()) };
    engine.bg_pos += frames * frame_samples;
    raw.len() as i32
}

/// E4.5: close the Rust background track.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_bg_close(eng: *mut AudioEngine) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_BG_CLOSE);
    if eng.is_null() {
        return;
    }
    // SAFETY: Valid engine pointer for this call.
    let engine = unsafe { &mut *eng };
    engine.bg_pcm.clear();
    engine.bg_pos = 0;
    engine.bg_channels = 0;
    engine.bg_rate = 0;
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_mark_missing(eng: *mut AudioEngine, handle: i32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_MARK_MISSING);
    if eng.is_null() || handle < 0 {
        return;
    }
    // SAFETY: Valid engine pointer for this call.
    unsafe { &mut *eng }
        .mixer
        .mark_sound_missing(SoundId(handle as usize));
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_play_spatial(
    eng: *mut AudioEngine,
    origin_opt: *const f32,
    entity: i32,
    ent_channel: i32,
    handle: i32,
    local: i32,
    now_ms: i32,
    out_slot: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_PLAY_SPATIAL);
    if eng.is_null() {
        return ERR_NULL_ARG;
    }
    // SAFETY: Valid engine pointer; `origin_opt` is either null or 3 readable floats.
    let engine = unsafe { &mut *eng };
    let origin = if origin_opt.is_null() {
        None
    } else {
        let p = unsafe { slice::from_raw_parts(origin_opt, 3) };
        Some(SpatialVec([p[0], p[1], p[2]]))
    };
    let res = if local != 0 {
        engine.mixer.play_local(handle, ent_channel, now_ms)
    } else {
        engine
            .mixer
            .play_spatial(origin, entity, ent_channel, handle, false, now_ms)
    };
    match res {
        Ok(StartStatus::Started { slot, .. }) => {
            if !out_slot.is_null() {
                unsafe { *out_slot = slot as i32 };
            }
            ERR_OK
        }
        Ok(StartStatus::Dropped | StartStatus::Ignored) => {
            if !out_slot.is_null() {
                unsafe { *out_slot = -1 };
            }
            ERR_OK
        }
        Err(e) => map_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_attach_loop(
    eng: *mut AudioEngine,
    entity: i32,
    origin: *const f32,
    velocity: *const f32,
    handle: i32,
    frame_count: i32,
    doppler: i32,
    persistent: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_ATTACH_LOOP);
    if eng.is_null() || origin.is_null() || velocity.is_null() {
        return ERR_NULL_ARG;
    }
    // SAFETY: Non-null pointers to 3 floats each and valid engine.
    let engine = unsafe { &mut *eng };
    let o = unsafe { slice::from_raw_parts(origin, 3) };
    let v = unsafe { slice::from_raw_parts(velocity, 3) };
    let origin_vec = SpatialVec([o[0], o[1], o[2]]);
    let vel_vec = SpatialVec([v[0], v[1], v[2]]);
    let res = if persistent != 0 {
        engine
            .mixer
            .attach_ambient_loop(entity, origin_vec, vel_vec, handle)
    } else {
        engine.mixer.attach_frame_loop(
            entity,
            origin_vec,
            vel_vec,
            handle,
            frame_count,
            doppler != 0,
        )
    };
    match res {
        Ok(()) => ERR_OK,
        Err(e) => map_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_halt_loop(eng: *mut AudioEngine, entity: i32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_HALT_LOOP);
    if eng.is_null() {
        return;
    }
    // SAFETY: Valid engine pointer for this call.
    unsafe { &mut *eng }.mixer.halt_entity_loop(entity);
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_prune_loops(eng: *mut AudioEngine, kill_all: i32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_PRUNE_LOOPS);
    if eng.is_null() {
        return;
    }
    // SAFETY: Valid engine pointer for this call.
    unsafe { &mut *eng }.mixer.prune_loops(kill_all != 0);
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_move_entity(
    eng: *mut AudioEngine,
    entity: i32,
    origin: *const f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_MOVE_ENTITY);
    if eng.is_null() || origin.is_null() {
        return ERR_NULL_ARG;
    }
    // SAFETY: Non-null pointer to 3 floats and valid engine.
    let engine = unsafe { &mut *eng };
    let o = unsafe { slice::from_raw_parts(origin, 3) };
    match engine
        .mixer
        .move_entity(entity, SpatialVec([o[0], o[1], o[2]]))
    {
        Ok(()) => ERR_OK,
        Err(e) => map_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_update_listener(
    eng: *mut AudioEngine,
    entity: i32,
    origin: *const f32,
    axes9: *const f32,
    now_ms: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_UPDATE_LISTENER);
    if eng.is_null() || origin.is_null() || axes9.is_null() {
        return;
    }
    // SAFETY: Non-null pointers to 3 and 9 floats and valid engine.
    let engine = unsafe { &mut *eng };
    let o = unsafe { slice::from_raw_parts(origin, 3) };
    let a = unsafe { slice::from_raw_parts(axes9, 9) };
    engine.mixer.update_listener(
        entity,
        SpatialVec([o[0], o[1], o[2]]),
        [
            SpatialVec([a[0], a[1], a[2]]),
            SpatialVec([a[3], a[4], a[5]]),
            SpatialVec([a[6], a[7], a[8]]),
        ],
        now_ms,
    );
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_push_raw(
    eng: *mut AudioEngine,
    stream: i32,
    frames: i32,
    rate: i32,
    width: i32,
    channels: i32,
    data: *const u8,
    data_len: usize,
    volume: f32,
    entity: i32,
    settings: *const CSoundSettings,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_PUSH_RAW);
    if eng.is_null()
        || settings.is_null()
        || stream < 0
        || frames <= 0
        || rate <= 0
        || width <= 0
        || channels <= 0
    {
        return 0;
    }
    let bytes = if data.is_null() || data_len == 0 {
        &[]
    } else {
        // SAFETY: Caller provides readable buffer of `data_len` bytes.
        unsafe { slice::from_raw_parts(data, data_len) }
    };
    // SAFETY: Valid pointers for this call.
    let engine = unsafe { &mut *eng };
    let cfg = decode_settings(unsafe { &*settings });
    i32::from(engine.mixer.push_raw_samples(
        stream as usize,
        frames as usize,
        rate as u32,
        width as u8,
        channels as u16,
        bytes,
        volume,
        entity,
        &cfg,
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_reset_raw(eng: *mut AudioEngine, stream: i32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_RESET_RAW);
    if eng.is_null() || stream < 0 {
        return;
    }
    // SAFETY: Valid engine pointer for this call.
    unsafe { &mut *eng }.mixer.reset_raw_stream(stream as usize);
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_raw_end(eng: *const AudioEngine, stream: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_RAW_END);
    if eng.is_null() || stream < 0 {
        return 0;
    }
    // SAFETY: Valid engine pointer for this call.
    unsafe { &*eng }.mixer.raw_stream_end(stream as usize)
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_music_pull_frames(
    eng: *mut AudioEngine,
    rate: i32,
    width: i32,
    channels: i32,
    max_bytes: usize,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_MUSIC_PULL_FRAMES);
    if eng.is_null() || rate <= 0 || width <= 0 || channels <= 0 {
        return 0;
    }
    // SAFETY: Valid engine pointer for this call.
    unsafe { &mut *eng }.mixer.music_pull_frames(
        rate as u32,
        width as u8,
        channels as u16,
        max_bytes,
    ) as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_step_dma(
    eng: *mut AudioEngine,
    now_ms: i32,
    dma_pos: i32,
    avi_fps: f32,
    linear_frames: i32,
    settings: *const CSoundSettings,
    ring_buf: *mut u8,
    ring_bytes: usize,
    record_tap: i32,
    report_out: *mut CMixReport,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_STEP_DMA);
    if eng.is_null() || settings.is_null() {
        return;
    }
    // SAFETY: Valid pointers for this call.
    let engine = unsafe { &mut *eng };
    let cfg = decode_settings(unsafe { &*settings });
    let buf = if ring_buf.is_null() || ring_bytes == 0 {
        &mut [][..]
    } else {
        unsafe { slice::from_raw_parts_mut(ring_buf, ring_bytes) }
    };
    engine.avi_pcm.clear();
    let want_tap = record_tap != 0;
    if want_tap {
        engine.mixer.clear_tap();
    }
    let report = if linear_frames > 0 {
        engine
            .mixer
            .mix_linear(linear_frames as usize, &cfg, buf, want_tap)
    } else {
        let avi_opt = if avi_fps > 0.0 { Some(avi_fps) } else { None };
        let avi_sink = if avi_opt.is_some() {
            Some(&mut engine.avi_pcm)
        } else {
            None
        };
        engine
            .mixer
            .step_dma(now_ms, dma_pos, avi_opt, &cfg, buf, avi_sink, want_tap)
    };
    if want_tap {
        sync_tap(engine);
    }
    if !report_out.is_null() {
        unsafe { *report_out = encode_report(report) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_avi_pcm(eng: *const AudioEngine, len_out: *mut usize) -> *const u8 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_AVI_PCM);
    if eng.is_null() {
        if !len_out.is_null() {
            unsafe { *len_out = 0 };
        }
        return core::ptr::null();
    }
    // SAFETY: Valid engine pointer for this call.
    let engine = unsafe { &*eng };
    if !len_out.is_null() {
        unsafe { *len_out = engine.avi_pcm.len() };
    }
    engine.avi_pcm.as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_tap_entries(
    eng: *const AudioEngine,
    count_out: *mut usize,
) -> *const CTapEntry {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_TAP_ENTRIES);
    if eng.is_null() {
        if !count_out.is_null() {
            unsafe { *count_out = 0 };
        }
        return core::ptr::null();
    }
    // SAFETY: Valid engine pointer for this call.
    let engine = unsafe { &*eng };
    if !count_out.is_null() {
        unsafe { *count_out = engine.tap_buf.len() };
    }
    engine.tap_buf.as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_info(
    eng: *const AudioEngine,
    sound_time: *mut i32,
    painted_time: *mut i32,
    num_sfx: *mut i32,
    total_frames: *mut i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_INFO);
    if eng.is_null() {
        return;
    }
    // SAFETY: Valid pointers for this call.
    let engine = unsafe { &*eng };
    if !sound_time.is_null() {
        unsafe { *sound_time = engine.mixer.sound_time() };
    }
    if !painted_time.is_null() {
        unsafe { *painted_time = engine.mixer.painted_time() };
    }
    if !num_sfx.is_null() {
        unsafe { *num_sfx = engine.mixer.bank().len() as i32 };
    }
    if !total_frames.is_null() {
        unsafe { *total_frames = engine.mixer.bank().total_frames() as i32 };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_asset_info(
    eng: *const AudioEngine,
    index: i32,
    frames_out: *mut i32,
    loaded_out: *mut i32,
    name_buf: *mut c_char,
    name_cap: usize,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_ASSET_INFO);
    if eng.is_null() || index < 0 {
        return 0;
    }
    // SAFETY: Valid pointers for this call.
    let engine = unsafe { &*eng };
    let Some(asset) = engine.mixer.bank().get(SoundId(index as usize)) else {
        return 0;
    };
    if !frames_out.is_null() {
        unsafe { *frames_out = asset.frame_count() as i32 };
    }
    if !loaded_out.is_null() {
        unsafe { *loaded_out = i32::from(asset.loaded) };
    }
    copy_cstr(name_buf, name_cap, &asset.name);
    1
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_snd_active_voice(
    eng: *const AudioEngine,
    slot: i32,
    left_out: *mut i32,
    right_out: *mut i32,
    handle_out: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SND_ACTIVE_VOICE);
    if eng.is_null() || slot < 0 {
        return 0;
    }
    // SAFETY: Valid pointers for this call.
    let engine = unsafe { &*eng };
    let Some(voice) = engine.mixer.voices().get(slot as usize) else {
        return 0;
    };
    if !left_out.is_null() {
        unsafe { *left_out = voice.gain.left };
    }
    if !right_out.is_null() {
        unsafe { *right_out = voice.gain.right };
    }
    if !handle_out.is_null() {
        unsafe { *handle_out = voice.sound.0 as i32 };
    }
    1
}
