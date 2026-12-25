//! E2.1 UI guest ownership and trap dispatch.
//!
//! C spec: `cl_ui.c` `CL_UISystemCalls` and the shim LAN
//! adapter in `cl_rust.c`. Same shape as `QvmCgame`: the
//! guest suspends on each trap, domain traps are answered
//! from client state, service traps route to
//! `RetainedServices` so one service surface serves both
//! guests. PC parser traps answer from `rust/script`;
//! cinematic traps answer from the runtime player; CD key
//! traps answer empty state, a named cut with no storage.
//! Server browser traps answer from the Rust browser
//! domain; cache seed/save legs are named in the ledger.
//!
//! Beside the product until the 7.2 `cl_rust.c` collision
//! clears; wiring deletes `cl_ui.c` and the shim LAN
//! adapter from the build.

/// One entry into the UI module (`uiExport_t`, ui_public.h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiCall {
    Init { in_game_load: bool },
    Shutdown,
    KeyEvent { key: i32, down: bool },
    MouseEvent { dx: i32, dy: i32 },
    Refresh { time_ms: i32 },
    IsFullscreen,
    SetActiveMenu { menu: i32 },
    ConsoleCommand { real_time_ms: i32 },
    DrawConnectScreen { overlay: bool },
    HasUniqueCdKey,
}

impl UiCall {
    /// Export number and arguments, `uiExport_t` order.
    /// Executor verifies numbers against ui_public.h and
    /// pins them by test.
    pub fn export(self) -> (i32, [i32; 3], usize) {
        let _ = self;
        unimplemented!("E2.1 executor fill: UI export table")
    }
}

// Executor fill: QvmUi guest holder mirroring QvmCgame,
// trap classification table covering all 96 traps from the
// E2 ledger grouped by service, domain answers, service
// routing, PC and cinematic legs, CD key empty answers,
// and crates-native dispatch tests with a fake guest or
// trap-level harness following the cgame test pattern.
