# Attempt 2026-12-20-phase-5-3-sound-rescue-kept-attempt-2026

- Branch: `attempt/2026-12-20-phase-5-3-sound-rescue-kept-attempt-2026`
- Baseline: `59e2e547a294`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `9f394a74-09cb-4157-be10-de22df3fbb98`
- Agent time: 1110s
- Tokens: in 2,963, cache read 2,867,030, cache write 211,077, out 34,967
- Cost, imputed API-equivalent, not billed (subscription plans): $2.9732 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-20T11:39:05+00:00

Progress (ours vs legacy C): 52.686% legacy execution eliminated vs fixed baseline (ours share 38.158%, perf ratio 0.7651); 2.544% static LOC proxy (ours 10557 + shim 2594 vs legacy 503775 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Phase 5.3: Sound in Rust (rescue of 2026-12-20-neon-xhigh-ae3100)

Behavior: 9. Sound (snd_*.c, qal.c), substitution order #5

Earliest unsubstituted behavior in the order; the kept attempt had it linked and failed only in its own oracle. Cheap in executed instructions (the demo baseline played through OpenAL, so almost no mixing ran in legacy code). Clean, output-only boundary, medium validation risk because the demo does not observe the mixer. The oracle hung because an injected fault that drops raw samples made S_UpdateBackgroundTrack loop forever; unplayable music files do the same in the product.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.03% legacy eliminated. Actual measured: 52.686 (error +52.656 pts)

## Review questions

**What can a player, guest, or peer observe?** Which sounds play, their panning, distance attenuation, Doppler, priority, music and voice streams. Two changes: the C Wasm build played through OpenAL by default and the product now uses software mixing (as C with s_useOpenAL 0), so positional sound is not identical to the reference build (difference not measured); and music the mixer cannot play (24-bit, more than two channels, under one frame) is stopped where the C software mixer froze the game. Nobody has listened to it in a browser.

**Which C structures were not carried over, and what replaced them?** The soundInterface_t backend table is gone: one Mixer. channel_t with its pointer-punned freelist became VoicePool of Option<ActiveVoice> with typed origin and start timing. loopSounds/loop_channels became EntityAudio with Option<ActiveLoop> plus a rebuilt MergedLoop list. sfx_t, its hash chains and the sndBuffer chunk lists became SoundBank with one contiguous clip per sound and a name index. The static 17 MB s_rawsamples became streams allocated on first use. Global paintbuffer and clocks became owned MixScratch and ClockState; cvars arrive as plain MixSettings.

**Which quirks were kept, and which test covers each?** All in harness/oracles/sound. voices: 50 ms duplicate window (dedup_only, fault 10), cap of allowed+1 voices, announcer protected from eviction. spatial: 48-unit first-person test. loops: stopping a loop keeps the entity position, equal loops merge and clamp at 255, ambient loops survive a non-kill clear, Doppler cursor relative to 1024-sample blocks with a padded last block, stereo side swap and float rounding with the mix (doppler_* cases). streams: 8-bit stereo is signed and mono unsigned, s_muted alone is undone by S_Update. register: a missing sound gives handle 0.

**Which C files left the product build?** snd_main.c, snd_dma.c, snd_mix.c, snd_mem.c, snd_adpcm.c, snd_wavelet.c, snd_codec.c, snd_codec_wav.c, snd_openal.c, qal.c; also snd_altivec.c, which compiled to nothing on Wasm. snd_codec_ogg.c, snd_codec_opus.c and sdl_snd.c stay. The sources stay in the tree as the oracle.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 0.6 |
| build | pass | 0 | 31.1 |
| smoke | pass | 0 | 15.6 |
| seeded-compare | pass | 0 | 71.6 |
| reference-compare | pass | 0 | 37.5 |
| oracles | pass | 0 | 710.2 |
| measure-progress | pass | 0 | 83.0 |
