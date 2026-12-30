//! The qagame.qvm adapter: QVM OpenArena's server game as a
//! [`ServerGame`], so the typed host (`engine::server::ServerHost`)
//! drives it like any native game. Legacy tier: it runs the QVM.
//!
//! Each entry point enters `vmMain` with the stock export
//! (`GAME_INIT`, `GAME_RUN_FRAME`, ...) and serves the traps the guest
//! makes by decoding the trap frame into capability calls on the
//! [`ServerCtx`] it was given:
//!
//! - Contract traps (print, cvars, argv, files, configstrings, server
//!   commands, userinfo, usercmd, world) become `ctx.world()`,
//!   `ctx.net()`, ... calls. World traps run inside
//!   `ServerState::guest_world`, so entities are read from, and linked
//!   into, guest memory at the moment of the trap, as C read
//!   `sv.gentities`.
//! - Adapter-only traps go to [`legacy::LegacySet`], reached through
//!   `ServerCtx::legacy`: botlib (every `BOTLIB_*` number but the three
//!   host-answered ones), `EXEC_NOW`/`EXEC_INSERT` console text, file
//!   writes (`g_log`), bot seat allocation, debug polygons, and the
//!   two re-entrant traps (`G_DROP_CLIENT` and an overflowing post run
//!   `GAME_CLIENT_DISCONNECT` nested; `BOTLIB_USER_COMMAND` runs
//!   `GAME_CLIENT_THINK` nested). Re-entry stays inside the adapter: it
//!   enters a second activation below the suspended trap, exactly as
//!   `runtime::server_host::QvmGame` does today. No capability call
//!   re-enters a module.
//! - Pure traps (`TRAP_*` math and memory, `G_SNAPVECTOR`,
//!   `G_LOCATE_GAME_DATA`'s layout, the entity-token parse point) are
//!   answered here.
//!
//! After every outermost entry point the adapter applies the host's
//! pending guest writes first and mirrors the located entity and
//! player arrays into the host's store last (`World::set_entity`,
//! `World::set_player`), which is what snapshots read between calls.
//!
//! Scaffold (S2): shapes only. The trap decoding moves here from
//! `runtime::server_host::traps` (Dispatch), the activation stack from
//! `server_host::qvm_game`; both are deleted with the legacy
//! `ServerHost` leg in the fill. Not registered in the product yet.

pub mod legacy;

use alloc::boxed::Box;
use alloc::vec::Vec;

use contracts::{
    Admission, ConnectInfo, FrameStep, GameFault, InitInfo, Seat, ServerCtx, ServerGame,
};

use crate::server_host::{LocatedData, QvmGame};

/// Where the adapter reads its module (`VM_Create("qagame")`).
pub const MODULE_PATH: &[u8] = b"vm/qagame.qvm";

/// The composition constructor: `Composition { server: qagame::new }`.
/// Non-capturing; the image is read through `vfs` at `init`.
pub fn new() -> Box<dyn ServerGame> {
    Box::new(Qagame::default())
}

/// The adapter's state: the loaded module and what the guest told the
/// host through traps that stay adapter-side.
#[derive(Default)]
#[allow(dead_code)] // S2 fill: every field is read by trap dispatch
pub struct Qagame {
    /// The QVM, loaded at the first `init` and re-imaged in place on a
    /// restart (`VM_Restart`). S2 fill moves `QvmGame` into this module.
    module: Option<QvmGame>,
    /// `G_LOCATE_GAME_DATA`'s layout, for the guest world view and the
    /// store mirror.
    located: Option<LocatedData>,
    /// Read handles `G_FS_FOPEN_FILE` opened, served from the bytes
    /// `Vfs::read` returned; index + 1 is the guest's handle.
    files: Vec<Option<OpenFile>>,
    /// `G_GET_ENTITY_TOKEN`'s parse point into `World::map_entities`,
    /// reset at each spawn (`sv.entityParsePoint`).
    entity_parse: usize,
}

/// One read handle: the file's bytes and the read position.
#[allow(dead_code)] // S2 fill: G_FS_READ / G_FS_SEEK
struct OpenFile {
    bytes: Vec<u8>,
    at: usize,
}

impl ServerGame for Qagame {
    fn init(&mut self, _ctx: &mut ServerCtx<'_>, _info: InitInfo) -> Result<(), GameFault> {
        todo!(
            "S2 fill: load MODULE_PATH through vfs (restart: re-image in place), then vmMain(GAME_INIT)"
        )
    }

    fn frame(&mut self, _ctx: &mut ServerCtx<'_>, _step: FrameStep) -> Result<(), GameFault> {
        todo!("S2 fill: Tick -> vmMain(GAME_RUN_FRAME), Begin -> vmMain(BOTAI_START_FRAME)")
    }

    fn client_connect(
        &mut self,
        _ctx: &mut ServerCtx<'_>,
        _seat: Seat,
        _info: ConnectInfo,
    ) -> Result<Admission, GameFault> {
        todo!("S2 fill: vmMain(GAME_CLIENT_CONNECT); a nonzero answer is the denial text pointer")
    }

    fn client_begin(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        todo!("S2 fill: vmMain(GAME_CLIENT_BEGIN)")
    }

    fn client_command(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        todo!(
            "S2 fill: argv[0] == userinfo -> GAME_CLIENT_USERINFO_CHANGED, else GAME_CLIENT_COMMAND"
        )
    }

    fn client_think(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        todo!("S2 fill: vmMain(GAME_CLIENT_THINK)")
    }

    fn client_disconnect(
        &mut self,
        _ctx: &mut ServerCtx<'_>,
        _seat: Seat,
    ) -> Result<(), GameFault> {
        todo!("S2 fill: vmMain(GAME_CLIENT_DISCONNECT)")
    }

    fn console_command(&mut self, _ctx: &mut ServerCtx<'_>) -> Result<bool, GameFault> {
        todo!("S2 fill: vmMain(GAME_CONSOLE_COMMAND); the answer is the claim")
    }

    fn shutdown(&mut self, _ctx: &mut ServerCtx<'_>, _restart: bool) -> Result<(), GameFault> {
        todo!("S2 fill: vmMain(GAME_SHUTDOWN); a final shutdown frees the module (VM_Free)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructor_registers_with_the_typed_host() {
        // The non-capturing constructor is what composition takes.
        let composition = engine::Composition { server: new };
        let host = engine::server::ServerHost::new(composition);
        assert!(!host.game_loaded());
    }

    #[test]
    #[ignore = "S2 fill: needs the trap decoding and a qagame.qvm image"]
    fn runs_qagame_init_through_the_typed_host() {}
}
