//! Shared test fixtures: a fake `Draw2d` that records every call, and
//! stock-shaped inputs.
//!
//! Oracles live beside the tests that use them and are transcribed
//! from the C each names (C is the spec), in f32 where the C ran as
//! QVM code (q3lcc's `double` is 4 bytes), never from the crate docs.
#![allow(dead_code)]

use ui::{DisplayConfig, Draw2d, KeyEvent, ShaderHandle};

/// One recorded `Draw2d` call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Call {
    SetColor(Option<[f32; 4]>),
    Pic {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        st: [f32; 4],
        shader: ShaderHandle,
    },
}

/// A `Draw2d` over a fixed display that records calls in order.
#[derive(Clone, Debug)]
pub struct RecordingDraw {
    pub display: DisplayConfig,
    pub calls: Vec<Call>,
}

impl RecordingDraw {
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            display: DisplayConfig {
                width,
                height,
                window_aspect: width as f32 / height as f32,
                display_frequency: 60,
                fullscreen: false,
                stereo_enabled: false,
            },
            calls: Vec::new(),
        }
    }

    /// Only the quads, in order.
    pub fn pics(&self) -> Vec<Call> {
        self.calls
            .iter()
            .copied()
            .filter(|c| matches!(c, Call::Pic { .. }))
            .collect()
    }

    /// The last color set, `None` when reset or never set.
    pub fn final_color(&self) -> Option<[f32; 4]> {
        self.calls.iter().rev().find_map(|c| match c {
            Call::SetColor(color) => Some(*color),
            Call::Pic { .. } => None,
        })?
    }
}

impl Draw2d for RecordingDraw {
    fn set_color(&mut self, color: Option<[f32; 4]>) {
        self.calls.push(Call::SetColor(color));
    }

    fn draw_pic(&mut self, x: f32, y: f32, w: f32, h: f32, st: [f32; 4], shader: ShaderHandle) {
        self.calls.push(Call::Pic {
            x,
            y,
            w,
            h,
            st,
            shader,
        });
    }

    fn display(&self) -> DisplayConfig {
        self.display
    }
}

/// Displays the layout tests sweep: 4:3, wide, ultra-wide, tall (5:4),
/// portrait, and the journey viewports (#132).
pub const DISPLAYS: [(i32, i32); 8] = [
    (640, 480),
    (800, 600),
    (1024, 768),
    (1280, 720),
    (1600, 900),
    (2560, 1080),
    (1280, 1024),
    (720, 1280),
];

pub const WHITE: ShaderHandle = ShaderHandle(1);
pub const CHARSET: ShaderHandle = ShaderHandle(2);

/// A stock key press.
pub fn press(key: i32) -> KeyEvent {
    KeyEvent {
        key,
        down: true,
        time_ms: 0,
    }
}

/// A stock char event (`key | K_CHAR_FLAG`).
pub fn typed(ch: u8) -> KeyEvent {
    KeyEvent {
        key: ch as i32 | 1024,
        down: true,
        time_ms: 0,
    }
}

/// Deterministic seeded values for sweeps.
pub fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state >> 33
}

/// FNV-1a 64, for digests. Lengths and counts are fed as u64 so the
/// digest does not depend on the target's pointer width.
pub fn fnv(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= b as u64;
        *hash = hash.wrapping_mul(0x100000001b3);
    }
}

/// FNV-1a 64 offset basis.
pub const FNV_START: u64 = 0xcbf29ce484222325;
