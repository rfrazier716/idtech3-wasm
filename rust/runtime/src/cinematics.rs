//! Cinematic player (Emscripten removal E2.2b).
//!
//! Owns the handle table, timing, and the loop/hold/silent/
//! shader/system bits that `cl_cin.c` owns today, answering
//! UI and cgame `CIN_*` traps and the renderer shader
//! callbacks from Rust state. Decoding is
//! `idt3_formats::roq`; file bytes arrive through the VFS
//! read path; frames and audio leave as request values for
//! the renderer upload and raw PCM stream. Nothing here
//! calls retained C.
//!
//! Behavior contract is `cl_cin.c` lifecycle
//! (`CIN_PlayCinematic`, `CIN_RunCinematic`,
//! `CIN_StopCinematic`, `CIN_DrawCinematic`,
//! `CIN_SetExtents`) including `e_status` answers. Bits are
//! `q_shared.h` `CIN_system` 1, `CIN_loop` 2, `CIN_hold` 4,
//! `CIN_silent` 8, `CIN_shader` 16.

use alloc::string::String;
use alloc::vec::Vec;

use formats::roq::RoqFrame;

/// Playback bits, values matching `q_shared.h`.
pub const CIN_SYSTEM: i32 = 1;
pub const CIN_LOOP: i32 = 2;
pub const CIN_HOLD: i32 = 4;
pub const CIN_SILENT: i32 = 8;
pub const CIN_SHADER: i32 = 16;

/// `e_status` answers, values matching `q_shared.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CinStatus {
    Eof = 0,
    Play = 1,
    Idle = 2,
}

/// Work the host settles for the player, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CinRequest {
    /// Upload this frame for handle's next draw. Shader
    /// cinematics resample to 256x256 before upload, as C
    /// does; the resample itself is player work.
    UploadFrame { handle: i32, frame: RoqFrame },
    /// Submit decoded PCM to the raw stream. Silent
    /// cinematics never produce this.
    SubmitAudio {
        handle: i32,
        pcm: Vec<i16>,
        channels: u32,
        sample_rate: u32,
    },
    /// System cinematic started or ended: alter game state
    /// (key catcher, sound stop) as `cl_cin.c` does.
    AlterGameState { active: bool },
}

/// Handle table and playback state. Handles are the small
/// integers guests already pass through traps; -1 is the
/// failure answer, as in C.
pub struct Cinematics {
    // Executor fill: slots, decoders, timing, extents.
    _private: (),
}

impl Default for Cinematics {
    fn default() -> Self {
        Self::new()
    }
}

impl Cinematics {
    pub fn new() -> Self {
        unimplemented!("E2.2b executor fill: cinematic player")
    }

    /// `CIN_PlayCinematic`: start `name` from `bytes` with
    /// playback `bits`. Returns the handle, or -1 when the
    /// stream cannot play. Replaying a live name reuses its
    /// handle the way C does; executor verifies against
    /// `cl_cin.c` and documents the exact rule.
    pub fn play(&mut self, name: &str, bits: i32, bytes: Vec<u8>) -> i32 {
        let _ = (name, bits, bytes);
        unimplemented!("E2.2b executor fill: play")
    }

    /// `CIN_RunCinematic`: advance handle to `now_ms`,
    /// returning status and the requests that fell due.
    pub fn run(&mut self, handle: i32, now_ms: i32) -> (CinStatus, Vec<CinRequest>) {
        let _ = (handle, now_ms);
        unimplemented!("E2.2b executor fill: run")
    }

    /// `CIN_StopCinematic`.
    pub fn stop(&mut self, handle: i32) -> (CinStatus, Vec<CinRequest>) {
        let _ = handle;
        unimplemented!("E2.2b executor fill: stop")
    }

    /// `CIN_SetExtents`: draw rectangle for handle.
    pub fn set_extents(&mut self, handle: i32, x: i32, y: i32, w: i32, h: i32) {
        let _ = (handle, x, y, w, h);
        unimplemented!("E2.2b executor fill: set extents")
    }

    /// Extents and current frame size for draw, when handle
    /// has a frame ready.
    pub fn draw_info(&self, handle: i32) -> Option<(i32, i32, i32, i32, u32, u32)> {
        let _ = handle;
        unimplemented!("E2.2b executor fill: draw info")
    }

    /// Name of a live handle, for diagnostics and the
    /// `cinematic` command leg.
    pub fn name(&self, handle: i32) -> Option<String> {
        let _ = handle;
        unimplemented!("E2.2b executor fill: name")
    }
}
