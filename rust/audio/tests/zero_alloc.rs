//! Proves zero heap allocations in steady-state mixing, voice start, looping,
//! respatialization, and raw sample streaming (docs/fix-plan.md performance rule).

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use audio::{
    DEFAULT_SOUND_PATH, MixSettings, Mixer, MixerConfig, OutputSpec, Reservation, SampleFormat,
    SoundId, SpatialVec,
};

struct CountingAlloc;

thread_local! {
    /// Allocations of each thread on its own. The harness's main thread allocates
    /// (its channel and waker) at the moment it starts to wait for the test, which
    /// can be in the middle of the measurement; a count of the whole process then
    /// fails at random. The code under test is `no_std` and starts no threads.
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOC_COUNT.set(ALLOC_COUNT.get() + 1);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

fn make_wav(rate: u32, pcm: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(pcm);
    let sz = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&sz.to_le_bytes());
    out
}

#[test]
fn steady_state_audio_performs_zero_heap_allocations() {
    let spec = OutputSpec {
        sample_rate: 22050,
        channels: 2,
        format: SampleFormat::Signed16,
        ring_frames: 4096,
        submission_chunk: 1,
    };
    let mut mixer = Mixer::new(spec, MixerConfig::default());
    mixer.enable_session();

    let mut pcm = Vec::with_capacity(2048);
    for i in 0..1024i16 {
        pcm.extend_from_slice(&(i.wrapping_mul(17)).to_le_bytes());
    }
    let wav = make_wav(22050, &pcm);
    let Reservation::NeedsLoad(s0) = mixer.reserve_sound(DEFAULT_SOUND_PATH).unwrap() else {
        panic!();
    };
    mixer.install_wav_bytes(s0, &wav, 0).unwrap();
    let Reservation::NeedsLoad(s1) = mixer.reserve_sound("sound/weapons/fire.wav").unwrap() else {
        panic!();
    };
    mixer.install_wav_bytes(s1, &wav, 0).unwrap();

    let axes = [
        SpatialVec([1.0, 0.0, 0.0]),
        SpatialVec([0.0, 1.0, 0.0]),
        SpatialVec([0.0, 0.0, 1.0]),
    ];
    let settings = MixSettings::default();
    let mut ring = vec![0u8; spec.ring_bytes()];
    let mut linear = vec![0u8; 512 * 4];
    let raw_chunk = vec![0x20u8; 512];

    // Warm up stream 0 once (already preallocated, this verifies it).
    mixer.push_raw_samples(0, 128, 22050, 2, 2, &raw_chunk, 0.25, -1, &settings);

    let before = ALLOC_COUNT.get();
    assert!(before > 0, "the setup allocates; is this thread counted?");

    for tick in 0..20 {
        let now = 100 + tick * 60;
        mixer
            .move_entity(5, SpatialVec([100.0 + tick as f32, 30.0, 0.0]))
            .unwrap();
        mixer
            .play_spatial(None, 5, 0, SoundId(1).0 as i32, false, now)
            .unwrap();
        mixer
            .play_local(SoundId(0).0 as i32, 6, now)
            .unwrap();
        mixer.prune_loops(false);
        mixer
            .attach_frame_loop(
                6,
                SpatialVec([80.0, -40.0, 0.0]),
                SpatialVec([10.0, 0.0, 0.0]),
                SoundId(1).0 as i32,
                tick,
                true,
            )
            .unwrap();
        mixer.update_listener(0, SpatialVec::ZERO, axes, now);
        mixer.push_raw_samples(0, 128, 22050, 2, 2, &raw_chunk, 0.25, -1, &settings);
        mixer.clear_tap();
        let dma_pos = ((tick as usize * 512) % spec.ring_frames) as i32 * 2;
        mixer.step_dma(now, dma_pos, None, &settings, &mut ring, None, true);
        mixer.clear_tap();
        mixer.mix_linear(256, &settings, &mut linear, true);
    }

    let after = ALLOC_COUNT.get();
    assert_eq!(
        after - before,
        0,
        "steady-state audio performed {} heap allocations",
        after - before
    );
}
