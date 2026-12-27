# Sound mixer, spatialization, streaming, and WAV decoding: Rust against C

Fix-plan 5.3. Builds two Wasm programs from the same `driver.c` and `host.c`:
one with the C software mixer (`snd_main.c`, `snd_dma.c`, `snd_mix.c`,
`snd_mem.c`, `snd_adpcm.c`, `snd_wavelet.c`, `snd_codec.c`, `snd_codec_wav.c`
plus `c_tap.c` wrapping `S_PaintChannels`), and one with `snd_rust.c`
(reference) over the check-local shim in `shim/`, which calls the
rust/audio and rust/formats APIs directly (E5 re-root; this check never
links the binder). Sections, faults, and the stub are unchanged. Both run in Node on generated synthetic
WAV assets and real OpenArena `.wav` files extracted from the build's packs.

At every mix step, both builds record:

1. **Below-API tap**: resolved channel slots, sound handles, entity/channel
   metadata, effective left/right gains, sample positions, painted counts, and
   Doppler scales.
2. **Mixed PCM**: exact PCM buffer digests, peak amplitudes, non-zero sample
   counts, and spot-checked samples across Stereo16, Float32 (Emscripten SDL2
   format), Mono16, Stereo8, ring-buffer wraparound, and AVI audio capture
   frames (`CL_WriteAVIAudioFrame`).

```sh
.venv/bin/python harness/checks/sound/check.py --negative-test
```

| Section | What |
|---|---|
| `register` | Slot 0 default sound, case-insensitive lookup, missing sound fallback to handle 0, empty/`*`/overlong names, NULL fatal error, malformed WAV rejection, extension probing without `.wav`, `S_DisableSounds`/`S_BeginRegistration` |
| `spatial` | 22050/44100 Hz mixing, 8-bit/16-bit mono/stereo WAV resampling (11025/22050/44100 Hz), stereo panning (left/right/front/back/rotated listener), distance attenuation, first-person vs third-person 48-unit threshold, `S_UpdateEntityPosition`, `S_StartLocalSound` |
| `voices` | 50 ms duplicate suppression, per-entity voice cap (4 vs 8 for listener), 96-channel saturation and 3-pass eviction protecting `CHAN_ANNOUNCER` and listener, voice completion/slot reuse, `S_ClearSoundBuffer`/`S_StopAllSounds` |
| `loops` | `S_AddLoopingSound` (3D vol 127) vs `S_AddRealLoopingSound` (ambient vol 90), `S_ClearLoopingSounds(false/true)`, duplicate-SFX merging & 255 clamp, `S_StopLoopingSound` preserving entity origin, Doppler pitch scaling (several chunks, padded last chunk, stereo, on top of a voice) and `s_doppler 0`, zero-length loop `ERR_DROP` |
| `streams` | `S_RawSamples` (8/16-bit, mono/stereo, rate scaling, spatialized VoIP entity stream, multi-stream mixing, 16384-frame ring wrap), `S_StartBackgroundTrack` intro->loop transition and `S_StopBackgroundTrack`, `s_muted`, muting while minimized, `s_volume`, `s_testsound` |
| `fmt_*` | Output format parity across Float32 stereo 44100 Hz, Stereo16 ring wraparound, Mono16, Stereo8, AVI audio frame capture (`CL_WriteAVIAudioFrame`), and every real OpenArena `.wav` asset in the build's packs |

`unplayable_music` runs on Rust only: music the mixer takes nothing from
(24-bit samples, less than one frame, no samples). C never returns from
`S_UpdateBackgroundTrack` there. The product has to return, stay silent, and
go on playing other sounds.

A run takes about half a minute. Every section has 60 seconds; one that does
not end fails the check and is never counted as a caught fault.

`corpus.py` generates all synthetic WAV assets into `{out}/corpus/`; no assets
are committed.

## Negative test

`--negative-test` proves the check has teeth:

- `stub.c`, a silent mixer stub (accepts every `S_*` call and returns valid
  sequential handles, but emits no tap activity and writes silence to PCM),
  must fail in every section (`register`, `spatial`, `voices`, `loops`,
  `streams`, `fmt_*`).
- `faults.c` wraps `idt3_rs_snd_*` seams between `snd_rust.c` and the shim
  library, injecting 20 targeted faults one at a time (silent PCM, swapped L/R
  channels, dropped tap gain, ignored mute/volume/test_sound/doppler, broken
  loop clear/halt/merge, broken entity move/listener respatialize, broken raw
  samples/music pull/AVI PCM/WAV header/reserve dedup/flush/suspend). Every
  fault must be caught.

## What is not compared

- OpenAL. The all-C Wasm build played through `snd_openal.c` by default; the
  comparison is with the software mixer in the same sources (`s_useOpenAL 0`).
- Ogg Vorbis and Opus decoding, which is still C, and the SDL output device.
- Compressed sample storage (ADPCM, wavelet, mu-law), which C only uses if a
  guest asks for it, and the reloading of sounds evicted by `com_soundMegs`.
  Rust keeps all sounds as 16-bit PCM.
