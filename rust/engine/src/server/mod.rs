//! The typed server host: owns the server state, builds the server game
//! from the composition at spawn, and drives it only through
//! [`ServerGame`] with a [`ServerCtx`] over [`ServerState`].
//!
//! Scaffold (S2): the entry points and the call protocol below are
//! real; the frame loop, the spawn/packet state machine, operator
//! commands and every capability body marked `S2 fill` move here from
//! `runtime::server_host::ServerHost`, which the fill deletes. Nothing
//! in the product constructs this host yet: `host-web` still drives
//! the legacy `runtime::ServerHost` leg.
//!
//! The call protocol: one entry point runs at a time. Work a capability
//! call schedules in another entry point (a drop's disconnect) waits
//! in [`ServerState`] and runs after the entry point returns, in the
//! order it was scheduled; queued console text waits for the frame to
//! hand it to the console. Nothing re-enters the game.
//!
//! Performance is measured here: [`ServerHost::frame`] is the server
//! frame, the unit the slice's within-noise acceptance compares.

mod legacy;
mod state;

use alloc::boxed::Box;
use alloc::string::String;

use contracts::{
    Admission, ConnectInfo, FrameStep, GameFault, InitInfo, Seat, ServerCtx, ServerGame,
};

use crate::Composition;

pub use legacy::{DropPlan, ExecWhen, HostWrite};
pub use state::ServerState;

/// The typed server host.
pub struct ServerHost {
    composition: Composition,
    state: ServerState,
    /// Built from `composition.server` at spawn, dropped at final
    /// shutdown. `None` before the first spawn and after shutdown.
    game: Option<Box<dyn ServerGame>>,
}

impl ServerHost {
    pub fn new(composition: Composition) -> Self {
        ServerHost {
            composition,
            state: ServerState::new(),
            game: None,
        }
    }

    pub fn state(&self) -> &ServerState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut ServerState {
        &mut self.state
    }

    /// Whether a server game is built (stock `gvm != NULL`).
    pub fn game_loaded(&self) -> bool {
        self.game.is_some()
    }

    /// Builds the game on a fresh spawn (keeps it on a restart in
    /// place) and initializes the level.
    pub fn spawn(&mut self, info: InitInfo) -> Result<(), GameFault> {
        if !info.restart || self.game.is_none() {
            self.game = Some((self.composition.server)());
        }
        self.call(|game, ctx| game.init(ctx, info))
    }

    /// Shuts the game down; a final shutdown also drops it.
    pub fn shutdown(&mut self, restart: bool) -> Result<(), GameFault> {
        if self.game.is_none() {
            return Ok(());
        }
        let result = self.call(|game, ctx| game.shutdown(ctx, restart));
        if !restart {
            self.game = None;
        }
        result
    }

    /// One step of the game's frame. The host frame (below) calls this
    /// at C's points; it is public for the contract tests.
    pub fn frame_step(&mut self, step: FrameStep) -> Result<(), GameFault> {
        self.call(|game, ctx| game.frame(ctx, step))
    }

    pub fn client_connect(
        &mut self,
        seat: Seat,
        info: ConnectInfo,
    ) -> Result<Admission, GameFault> {
        self.call(|game, ctx| game.client_connect(ctx, seat, info))
    }

    pub fn client_begin(&mut self, seat: Seat) -> Result<(), GameFault> {
        self.call(|game, ctx| game.client_begin(ctx, seat))
    }

    /// `argv` is the tokenized command the game reads through
    /// `Commands`.
    pub fn client_command(&mut self, seat: Seat, argv: &[&[u8]]) -> Result<(), GameFault> {
        self.state.set_argv(argv);
        self.call(|game, ctx| game.client_command(ctx, seat))
    }

    pub fn client_think(&mut self, seat: Seat) -> Result<(), GameFault> {
        self.call(|game, ctx| game.client_think(ctx, seat))
    }

    pub fn client_disconnect(&mut self, seat: Seat) -> Result<(), GameFault> {
        self.call(|game, ctx| game.client_disconnect(ctx, seat))
    }

    pub fn console_command(&mut self, argv: &[&[u8]]) -> Result<bool, GameFault> {
        self.state.set_argv(argv);
        self.call(|game, ctx| game.console_command(ctx))
    }

    /// The server frame (`SV_Frame`): frame plan, the per-frame
    /// [`FrameStep::Begin`], one [`FrameStep::Tick`] per due tick,
    /// timeouts, snapshots, heartbeat. The perf measurement point.
    pub fn frame(&mut self, _msec: i32) -> Result<FrameOutcome, GameFault> {
        todo!("S2 fill: the frame loop moves here from runtime::ServerHost::frame")
    }

    /// Enters the game with a context over the state, then runs the
    /// work the call scheduled for other entry points.
    fn call<R>(
        &mut self,
        entry: impl FnOnce(&mut dyn ServerGame, &mut ServerCtx<'_>) -> Result<R, GameFault>,
    ) -> Result<R, GameFault> {
        let Some(game) = self.game.as_deref_mut() else {
            return Err(GameFault::Drop(String::from(
                "server game entered before spawn",
            )));
        };
        let result = entry(game, &mut ServerCtx::new(&mut self.state));
        // A fault ends the game in progress: no scheduled work runs
        // after it, as C's longjmp skipped the rest of the frame.
        let answer = result?;
        while let Some(seat) = self.state.next_deferred_disconnect() {
            // S2 fill: the host-side drop settle (seat state, the
            // disconnect command, userinfo clear) brackets this call.
            game.client_disconnect(&mut ServerCtx::new(&mut self.state), seat)?;
        }
        Ok(answer)
    }
}

/// What one server frame settled: console text to print, console
/// commands to run, ticks run. S2 fill gives it the fields
/// `runtime::server_host::FrameOutcome` has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrameOutcome {
    pub ticks: i32,
}
