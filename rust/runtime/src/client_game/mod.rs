//! The cgame.qvm + ui.qvm adapter: QVM OpenArena's client game as
//! one application-lifetime [`ClientGame`], so the typed host
//! (`engine::client::ClientHost`) drives it like any native game.
//! Legacy tier: it runs the QVMs. S3 scaffold (#199): shapes only,
//! bodies `todo!` for the fill; nothing in the product constructs
//! it yet and host-web still runs the old `runtime::ClientHost`
//! leg, which the fill deletes.
//!
//! Phase mapping the fill implements:
//!
//! - `init` / `shell_frame` / `shell_request` / `shutdown` drive
//!   ui.qvm (`UI_INIT` inGameLoad=false, `UI_REFRESH` /
//!   `UI_DRAW_CONNECT_SCREEN` while loading, `UI_SET_ACTIVE_MENU`,
//!   `UI_SHUTDOWN`); `shell_frame`'s return folds
//!   `UI_IS_FULLSCREEN`.
//! - `session_begin` loads cgame.qvm and drives `CG_INIT` plus
//!   `UI_INIT` inGameLoad=true; `session_frame` drives
//!   `CG_DRAW_ACTIVE_FRAME`; `session_end` drives `CG_SHUTDOWN`
//!   and discards session-only adapter state while the ui module
//!   and shell state persist across sessions.
//! - `key_event` / `pointer_event` / `console_command` route to
//!   cgame or ui by key catcher and phase, as stock does
//!   (`CG_KEY_EVENT` / `UI_KEY_EVENT`, `CG_CONSOLE_COMMAND` /
//!   `UI_CONSOLE_COMMAND`).
//!
//! Re-entry stays inside the adapter: `CG_UPDATESCREEN` and
//! `UI_UPDATESCREEN` run their nested draw/refresh activation
//! below the suspended trap, and `EXEC_NOW` / `EXEC_INSERT`
//! console text is queued in stock order and run after the entry
//! point returns. No native capability call re-enters a module.
//! Trap dispatch decodes each trap frame into a capability call
//! (contract traps) or into the legacy set ([`legacy`]).

pub mod legacy;

use alloc::boxed::Box;

use contracts::{
    ClientCtx, ClientGame, GameFault, KeyEvent, PointerEvent, SessionBeginInfo, SessionCtx,
    SessionEndInfo, SessionFrame, ShellCtx, ShellFrame, ShellOutcome, ShellRequest,
};

use crate::client_host::{QvmCgame, QvmUi};

/// Where the adapter reads its modules (`VM_Create("cgame")`,
/// `VM_Create("ui")`).
pub const CGAME_MODULE_PATH: &[u8] = b"vm/cgame.qvm";
pub const UI_MODULE_PATH: &[u8] = b"vm/ui.qvm";

/// The composition constructor: `Composition { client:
/// Some(client_game::new), .. }`. Non-capturing; the images are
/// read through `vfs` at `init` (ui) and `session_begin` (cgame).
pub fn new() -> Box<dyn ClientGame> {
    Box::new(QvmClient::new())
}

/// The adapter's state: both modules inside the one client game.
/// The ui module is application-lifetime (shell state preserved
/// across sessions); the cgame module is session-lifetime.
pub struct QvmClient {
    ui: QvmUi,
    cgame: QvmCgame,
}

impl QvmClient {
    pub fn new() -> Self {
        QvmClient {
            ui: QvmUi::empty(),
            cgame: QvmCgame::empty(),
        }
    }

    pub fn ui(&self) -> &QvmUi {
        &self.ui
    }

    pub fn cgame(&self) -> &QvmCgame {
        &self.cgame
    }
}

impl Default for QvmClient {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientGame for QvmClient {
    fn init(&mut self, _ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        todo!("S3 fill: load ui.qvm, UI_INIT inGameLoad=false")
    }

    fn shell_frame(
        &mut self,
        _ctx: &mut ShellCtx<'_>,
        _frame: ShellFrame,
    ) -> Result<ShellOutcome, GameFault> {
        todo!("S3 fill: UI_REFRESH / UI_DRAW_CONNECT_SCREEN, UI_IS_FULLSCREEN")
    }

    fn session_begin(
        &mut self,
        _ctx: &mut SessionCtx<'_>,
        _info: SessionBeginInfo,
    ) -> Result<(), GameFault> {
        todo!("S3 fill: load cgame.qvm, CG_INIT, UI_INIT inGameLoad=true")
    }

    fn session_frame(
        &mut self,
        _ctx: &mut SessionCtx<'_>,
        _frame: SessionFrame,
    ) -> Result<(), GameFault> {
        todo!("S3 fill: CG_DRAW_ACTIVE_FRAME")
    }

    fn session_end(
        &mut self,
        _ctx: &mut ShellCtx<'_>,
        _info: SessionEndInfo,
    ) -> Result<(), GameFault> {
        todo!("S3 fill: CG_SHUTDOWN, discard session-only state")
    }

    fn key_event(&mut self, _ctx: &mut ClientCtx<'_>, _event: KeyEvent) -> Result<(), GameFault> {
        todo!("S3 fill: CG_KEY_EVENT / UI_KEY_EVENT by catcher")
    }

    fn pointer_event(
        &mut self,
        _ctx: &mut ClientCtx<'_>,
        _event: PointerEvent,
    ) -> Result<(), GameFault> {
        todo!("S3 fill: CG_MOUSE_EVENT / UI_MOUSE_EVENT by catcher")
    }

    fn console_command(&mut self, _ctx: &mut ClientCtx<'_>) -> Result<bool, GameFault> {
        todo!("S3 fill: CG_CONSOLE_COMMAND / UI_CONSOLE_COMMAND")
    }

    fn shell_request(
        &mut self,
        _ctx: &mut ShellCtx<'_>,
        _request: ShellRequest,
    ) -> Result<(), GameFault> {
        todo!("S3 fill: UI_SET_ACTIVE_MENU")
    }

    fn shutdown(&mut self, _ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        todo!("S3 fill: UI_SHUTDOWN")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructor_registers_with_the_typed_host() {
        // The non-capturing constructor is what composition takes;
        // building it runs no module (images load at init/begin).
        let composition = engine::Composition {
            server: crate::qagame::new,
            client: Some(new),
        };
        let host = engine::client::ClientHost::new(composition);
        assert!(!host.game_loaded());
        assert_eq!(host.phase(), engine::client::ClientPhase::NoGame);
    }
}
