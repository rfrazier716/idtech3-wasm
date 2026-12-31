//! The qagame.qvm adapter: QVM OpenArena's server game as a
//! [`ServerGame`], so the typed host (`engine::server::ServerHost`)
//! drives it like any native game. Legacy tier: it runs the QVM.
//!
//! Each entry point enters `vmMain` with the stock export
//! (`GAME_INIT`, `GAME_RUN_FRAME`, ...) through the module
//! ([`GameModule`], the QVM by default) and serves the traps the
//! guest makes in [`dispatch`], which decodes each trap frame into a
//! capability call on a scope over the guest's own memory (contract
//! traps) or into the legacy set (botlib and the immediate traps).
//! The adapter reaches both through `ServerCtx::legacy` ([`legacy`]).
//!
//! Re-entry stays inside the adapter: `G_DROP_CLIENT`, a post that
//! overflowed a seat, `BOTLIB_USER_COMMAND` and a captured bot client
//! command run their nested `vmMain` (`GAME_CLIENT_DISCONNECT`,
//! `GAME_CLIENT_THINK`, `GAME_CLIENT_COMMAND`) as a second activation
//! below the suspended trap, as C's `VM_Call` recursion did
//! ([`protocol`] module docs). No capability call re-enters a
//! module; console text the guest queues (`G_SEND_CONSOLE_COMMAND`,
//! every exec position) waits in the host until the entry returns.
//!
//! The entity store: before every outermost entry the adapter copies
//! the host's store into the guest when a host write made it dirty
//! (pings, baselines, `s.number`, `SVF_BOT` clears between calls);
//! after it, it mirrors the located entity and player arrays into the
//! store, which snapshots and the host read between calls. A load or
//! restart re-images the guest and forgets the store first, so a
//! stale store is never written into a fresh image.
//!
//! The harness observer (`harness` feature) samples the guest after
//! each `FrameStep::Tick` the host runs inside `SV_Frame`, before the
//! store mirrors it ([`observe`]).

pub mod dispatch;
pub mod legacy;
pub mod module;
#[cfg(feature = "harness")]
pub mod observe;
pub mod protocol;

use alloc::boxed::Box;
use alloc::string::String;

use contracts::{
    Admission, ConnectInfo, FrameStep, GameFault, InitInfo, Seat, ServerCtx, ServerGame,
};
use engine::server::LocatedData;

pub use dispatch::{Dispatch, PendingTrap, TrapOwner, classify};
pub use module::{DENIAL_LIMIT, QvmGame};
pub use protocol::{GameAnswer, GameCall, GameModule, TrapSink, TrapStep};

/// Where the adapter reads its module (`VM_Create("qagame")`).
pub const MODULE_PATH: &[u8] = b"vm/qagame.qvm";

/// The composition constructor: `Composition { server: qagame::new }`.
/// Non-capturing; the image is read through `vfs` at `init`.
pub fn new() -> Box<dyn ServerGame> {
    Box::new(Qagame::new(Box::new(QvmGame::empty())))
}

/// The adapter's state: the module and what the guest told the host
/// through traps that stay adapter-side.
pub struct Qagame {
    module: Box<dyn GameModule>,
    /// `G_LOCATE_GAME_DATA`'s layout, for the guest scopes and the
    /// store mirror; forgotten at every init.
    located: Option<LocatedData>,
    /// `sv.entityParsePoint` into `World::map_entities`, reset at
    /// every init (spawn and in-place restart).
    entity_parse: usize,
}

impl Qagame {
    /// The adapter over any module: the QVM in the product
    /// ([`new`]), a scripted module in tests and drivers.
    pub fn new(module: Box<dyn GameModule>) -> Self {
        Qagame {
            module,
            located: None,
            entity_parse: 0,
        }
    }

    pub fn module(&self) -> &dyn GameModule {
        &*self.module
    }

    pub fn module_mut(&mut self) -> &mut dyn GameModule {
        &mut *self.module
    }

    pub fn located(&self) -> Option<LocatedData> {
        self.located
    }

    /// One outermost `vmMain`: copy-in, the call with its traps
    /// dispatched, the observer after a frame tick, copy-out.
    fn call(&mut self, ctx: &mut ServerCtx<'_>, call: GameCall) -> Result<GameAnswer, GameFault> {
        let state = legacy::reach(ctx)?;
        // No module image (the load failed, or nothing loaded yet):
        // `SV_ShutdownGameProgs` returns early on no `gvm`; any other
        // entry has nothing to run.
        if self.module.guest_mut().is_none() {
            return match call {
                GameCall::Shutdown { .. } => Ok(GameAnswer::Done),
                _ => Err(GameFault::Drop(String::from("game module is not loaded"))),
            };
        }
        if let Some(guest) = self.module.guest_mut() {
            state.store.copy_into(guest.data_mut());
            state
                .core
                .engine
                .transcript_before_call(call.export(), 1, guest.data());
        }
        // The transcript ret is recorded inside the call, at the
        // raw vmMain return (TrapSink::top_exit), as C's VM_Call
        // records it; a fault records no ret.
        let result = {
            let mut dispatch = Dispatch::new(state, &mut self.located, &mut self.entity_parse);
            self.module.call(&mut dispatch, call)
        };
        if let Some(guest) = self.module.guest_mut() {
            #[cfg(feature = "harness")]
            if result.is_ok()
                && state.core.frame_ticks
                && let GameCall::RunFrame { time } = call
            {
                observe::tick(state, guest, self.located, time);
            }
            state.store.mirror_from(guest.data(), self.located);
        }
        result.map_err(GameFault::from)
    }

    /// Loads (`VM_Create`) or re-images (`VM_Restart`) the module and
    /// forgets everything the old image told the host.
    fn image(&mut self, ctx: &mut ServerCtx<'_>, restart: bool) -> Result<(), GameFault> {
        if restart {
            self.module.restart().map_err(GameFault::from)?;
        } else {
            // `VM_Create` failure is ERR_FATAL with this text
            // (sv_game.c:953), whatever the defect was.
            let image = ctx
                .vfs()
                .read(MODULE_PATH)
                .ok_or_else(|| GameFault::Fatal(String::from("VM_Create on game failed")))?;
            self.module.load(&image).map_err(GameFault::from)?;
        }
        let state = legacy::reach(ctx)?;
        state.store.clear();
        let code_length = self.module.code_length();
        if let Some(guest) = self.module.guest_mut() {
            let data = guest.data();
            state
                .core
                .engine
                .transcript_load(data, restart, code_length, data.len() as i32);
        }
        self.located = None;
        self.entity_parse = 0;
        Ok(())
    }

    fn done(&mut self, ctx: &mut ServerCtx<'_>, call: GameCall) -> Result<(), GameFault> {
        self.call(ctx, call).map(|_| ())
    }
}

impl ServerGame for Qagame {
    fn init(&mut self, ctx: &mut ServerCtx<'_>, info: InitInfo) -> Result<(), GameFault> {
        self.image(ctx, info.restart)?;
        self.done(
            ctx,
            GameCall::Init {
                level_time: info.level_time,
                random_seed: info.random_seed,
                restart: info.restart,
            },
        )
    }

    fn frame(&mut self, ctx: &mut ServerCtx<'_>, step: FrameStep) -> Result<(), GameFault> {
        let call = match step {
            FrameStep::Begin { time } => GameCall::BotAiStartFrame { time },
            FrameStep::Tick { time } => GameCall::RunFrame { time },
        };
        self.done(ctx, call)
    }

    fn client_connect(
        &mut self,
        ctx: &mut ServerCtx<'_>,
        seat: Seat,
        info: ConnectInfo,
    ) -> Result<Admission, GameFault> {
        let call = GameCall::ClientConnect {
            seat: seat.index(),
            first_time: info.first_time,
            is_bot: info.is_bot,
        };
        Ok(match self.call(ctx, call)? {
            GameAnswer::Refused(reason) => Admission::Refuse(reason),
            GameAnswer::Done | GameAnswer::Claimed(_) => Admission::Admit,
        })
    }

    fn client_begin(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        self.done(ctx, GameCall::ClientBegin { seat: seat.index() })
    }

    /// The contract's userinfo rule: argv `userinfo ...` is
    /// `GAME_CLIENT_USERINFO_CHANGED`, every other command
    /// `GAME_CLIENT_COMMAND`.
    fn client_command(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        let seat = seat.index();
        let call = if ctx.commands().argv(0) == b"userinfo" {
            GameCall::ClientUserinfoChanged { seat }
        } else {
            GameCall::ClientCommand { seat }
        };
        self.done(ctx, call)
    }

    fn client_think(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        self.done(ctx, GameCall::ClientThink { seat: seat.index() })
    }

    fn client_disconnect(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        self.done(ctx, GameCall::ClientDisconnect { seat: seat.index() })
    }

    fn console_command(&mut self, ctx: &mut ServerCtx<'_>) -> Result<bool, GameFault> {
        Ok(matches!(
            self.call(ctx, GameCall::ConsoleCommand)?,
            GameAnswer::Claimed(true)
        ))
    }

    /// A final shutdown frees the module (`VM_Free`) after the call
    /// returns; a fault inside it leaves the module loaded, as C's
    /// longjmp skipped the free.
    fn shutdown(&mut self, ctx: &mut ServerCtx<'_>, restart: bool) -> Result<(), GameFault> {
        self.done(ctx, GameCall::Shutdown { restart })?;
        if !restart {
            let state = legacy::reach(ctx)?;
            if let Some(guest) = self.module.guest_mut() {
                state.core.engine.transcript_free(guest.data());
            }
            self.module.unload();
            self.located = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructor_registers_with_the_typed_host() {
        // The non-capturing constructor is what composition takes.
        let composition = engine::Composition {
            name: "test",
            server: Some(new),
            client: None,
        };
        let host =
            engine::server::ServerHost::new(composition, Box::new(engine::server::NoServices));
        assert!(!host.game_loaded());
    }
}
