//! Push-cube UI module as a safe Rust SDK crate.
//!
//! This is not a menu system. It is the same minimal
//! scaffold as `guest/pushcube-ui`, at the typed boundary:
//! init and shutdown are accepted, refresh and the connect
//! screen draw nothing, console commands are declined, the
//! module is never fullscreen, and it has no unique CD
//! key. The push-cube pk3 deliberately ships no UI module
//! so the engine menu stays; a native SDK app registers
//! this in the UI slot because the slot exists, and a real
//! menu grows from here against the typed UI host (cvars,
//! renderer registration, keys, clipboard, client state)
//! instead of the legacy string protocols, which stay in
//! the QVM adapter.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;

use ui_api::{ModuleFault, UiAnswer, UiCall, UiHost, UiModule};

#[derive(Default)]
pub struct PushcubeUi {
    initialized: bool,
    active_menu: i32,
}

impl PushcubeUi {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn initialized(&self) -> bool {
        self.initialized
    }

    pub fn active_menu(&self) -> i32 {
        self.active_menu
    }
}

/// Constructor for the app `ModuleSpec` UI slot.
pub fn module() -> Box<dyn UiModule> {
    Box::new(PushcubeUi::new())
}

impl UiModule for PushcubeUi {
    fn dispatch(&mut self, host: &mut dyn UiHost, call: UiCall) -> Result<UiAnswer, ModuleFault> {
        match call {
            UiCall::Init { .. } => {
                self.initialized = true;
                host.print("pushcube ui: initialized\n");
                Ok(UiAnswer::Done)
            }
            UiCall::Shutdown => {
                self.initialized = false;
                Ok(UiAnswer::Done)
            }
            UiCall::KeyEvent { .. } | UiCall::MouseEvent { .. } => Ok(UiAnswer::Done),
            // Draw nothing: the scaffold has no menu to
            // refresh and no connect screen of its own.
            UiCall::Refresh { .. } | UiCall::DrawConnectScreen { .. } => Ok(UiAnswer::Done),
            UiCall::IsFullscreen => Ok(UiAnswer::IsFullscreen(false)),
            UiCall::SetActiveMenu { menu } => {
                self.active_menu = menu;
                Ok(UiAnswer::Done)
            }
            UiCall::ConsoleCommand { .. } => Ok(UiAnswer::ConsoleCommand { handled: false }),
            UiCall::HasUniqueCdKey => Ok(UiAnswer::HasUniqueCdKey(false)),
        }
    }
}
