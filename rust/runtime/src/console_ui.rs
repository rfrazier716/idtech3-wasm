//! Console presentation state (Emscripten removal E2.3).
//!
//! The console engine (cvars, commands, command buffer) is
//! already Rust in `console.rs`. This module owns what
//! `cl_console.c` and the retained adapter still own:
//! scrollback with notify lines, the edit field, command
//! history, chat field, and the key catcher bits. Drawing
//! leaves as line values; the renderer leg settles them.
//! Completion dispatch stays with the E4 common.c engine
//! move; name sources are already Rust.
//!
//! Behavior contract is `cl_console.c` plus `Console_Key`
//! and field editing in the retained adapter, including
//! widths, history size, and catcher values from
//! `q_shared.h`: console 0x0001, UI 0x0002, message 0x0004,
//! cgame 0x0008.

use alloc::string::String;
use alloc::vec::Vec;

pub const KEYCATCH_CONSOLE: i32 = 0x0001;
pub const KEYCATCH_UI: i32 = 0x0002;
pub const KEYCATCH_MESSAGE: i32 = 0x0004;
pub const KEYCATCH_CGAME: i32 = 0x0008;

/// What a key delivered to the console produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsoleEffect {
    /// Nothing guest-visible.
    None,
    /// A command line to execute through the console engine.
    Execute(String),
    /// A chat line to send, with team flag.
    Chat { team: bool, text: String },
    /// Catcher bits changed; host mirrors for guests.
    CatcherChanged(i32),
}

/// One visible console line with its color codes intact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleLine {
    pub text: String,
    /// Milliseconds when printed, for notify expiry.
    pub time_ms: i32,
}

/// Scrollback, edit field, history, chat, catcher.
pub struct ConsoleUi {
    // Executor fill.
    _private: (),
}

impl Default for ConsoleUi {
    fn default() -> Self {
        Self::new()
    }
}

impl ConsoleUi {
    pub fn new() -> Self {
        unimplemented!("E2.3 executor fill: console presentation")
    }

    /// Print text into scrollback, splitting and wrapping
    /// the way `Con_Print` does at `width` columns.
    pub fn print(&mut self, text: &str, time_ms: i32, width: usize) {
        let _ = (text, time_ms, width);
        unimplemented!("E2.3 executor fill: print")
    }

    /// Visible scrollback lines, oldest first, honoring
    /// scroll offset.
    pub fn lines(&self, count: usize) -> Vec<ConsoleLine> {
        let _ = count;
        unimplemented!("E2.3 executor fill: lines")
    }

    /// Notify lines still inside their display window.
    pub fn notify_lines(&self, now_ms: i32) -> Vec<ConsoleLine> {
        let _ = now_ms;
        unimplemented!("E2.3 executor fill: notify")
    }

    /// Toggle console catcher the way `Con_ToggleConsole_f`
    /// does, given disconnected state.
    pub fn toggle_console(&mut self, disconnected: bool) -> ConsoleEffect {
        let _ = disconnected;
        unimplemented!("E2.3 executor fill: toggle")
    }

    /// Deliver a key to console or chat field per catcher.
    /// `key` is the engine key number, `ch` the typed
    /// character when printable.
    pub fn key(&mut self, key: i32, ch: Option<char>, down: bool) -> ConsoleEffect {
        let _ = (key, ch, down);
        unimplemented!("E2.3 executor fill: key")
    }

    pub fn catcher(&self) -> i32 {
        unimplemented!("E2.3 executor fill: catcher")
    }

    pub fn set_catcher(&mut self, bits: i32) {
        let _ = bits;
        unimplemented!("E2.3 executor fill: set catcher")
    }

    /// Current edit field text and cursor, for drawing.
    pub fn field(&self) -> (String, usize) {
        unimplemented!("E2.3 executor fill: field")
    }

    /// History lines for save, oldest first; load replaces.
    pub fn history(&self) -> Vec<String> {
        unimplemented!("E2.3 executor fill: history")
    }

    pub fn load_history(&mut self, lines: Vec<String>) {
        let _ = lines;
        unimplemented!("E2.3 executor fill: load history")
    }

    /// Scrollback dump for condump.
    pub fn dump(&self) -> String {
        unimplemented!("E2.3 executor fill: dump")
    }
}
