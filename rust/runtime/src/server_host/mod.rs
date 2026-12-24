//! The server host composition root (M3 cutover): owns the domain
//! state ([`server::Server`]), the game module, and the engine
//! services, and will own frame order, trap routing, the spawn/packet
//! state machine, and operator commands as console commands.
//!
//! This is the M3.1 skeleton: the shapes are binding, the bodies are
//! `todo!()` naming their owning slices (M3.2-M3.10), and nothing is
//! wired to the product. Design: `docs/architecture.md`, Server host.

mod engine;
mod game;

use alloc::string::String;
use alloc::vec::Vec;

use server::Server;

use crate::output::Fault;

pub use engine::{Address, AddressKind, Engine, FileHandle, PakChecksums};
pub use game::{Game, GameAnswer, GameCall, Trap, TrapAnswer, TrapSink};

/// Where a command's output is redirected (`redirect_t`): nowhere, to
/// a seat's console, or back to the packet's sender (rcon).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redirect {
    None,
    Client(usize),
    Packet(Address),
}

/// A C operation that may raise, or that re-enters the server at the
/// top level. The state machine returns it as a request and no Rust
/// frame is live while the shim performs it; the shim then calls
/// [`ServerHost::resume`] with the result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineRequest {
    /// `CL_MapLoading`: may drop to menu.
    ClientMapLoading,
    /// `FS_Restart` / `FS_ConditionalRestart`.
    FsRestart,
    /// `CM_LoadMap`: raises on a bad map.
    CmLoadMap,
    /// `Hunk_Clear`: frees under live pointers.
    HunkClear,
    /// Rcon / operator command execution under a redirect.
    RunCommand { redirect: Redirect },
    /// `Com_Error(ERR_DROP)` after Rust has unwound.
    RaiseDrop(String),
    /// `Com_Error(ERR_FATAL)` after Rust has unwound.
    RaiseFatal(String),
}

/// How far a host entry got: finished, or stopped at a request for
/// the shim to perform. The shim loops on `Request` until `Done`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Done,
    Request(EngineRequest),
}

/// What the shim reports back after performing an [`EngineRequest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResumeResult {
    Completed,
    /// The request failed in a way the state machine must hear about
    /// as a value rather than a raise, with the reason text.
    Failed(Vec<u8>),
}

/// Trap dispatch while a game call is suspended: records every trap
/// so order and arguments are assertable, and answers zero until
/// M3.7/M3.8 implement the trap surface. Holds split borrows of the
/// host's fields, never the game itself.
struct Dispatch<'a, E: Engine> {
    #[allow(dead_code)]
    server: &'a mut Server,
    #[allow(dead_code)]
    engine: &'a mut E,
    traps: &'a mut Vec<Trap>,
}

impl<E: Engine> TrapSink for Dispatch<'_, E> {
    fn dispatch(&mut self, trap: Trap) -> Result<TrapAnswer, Fault> {
        self.traps.push(trap);
        Ok(TrapAnswer { value: 0 })
    }
}

/// The composition root. Fields are separate so borrows split across
/// a game call: the game is borrowed while [`Dispatch`] holds the
/// server, the engine, and the trap log.
pub struct ServerHost<E: Engine, G: Game> {
    server: Server,
    engine: E,
    game: G,
    /// Every trap dispatched since construction, in order. The dry
    /// run asserts on this; the harness observer (M3.7) is the
    /// product's version of the same record.
    traps: Vec<Trap>,
}

impl<E: Engine, G: Game> ServerHost<E, G> {
    pub fn new(engine: E, game: G) -> Self {
        ServerHost {
            server: Server::new(),
            engine,
            game,
            traps: Vec::new(),
        }
    }

    pub fn server(&self) -> &Server {
        &self.server
    }

    pub fn server_mut(&mut self) -> &mut Server {
        &mut self.server
    }

    pub fn engine(&self) -> &E {
        &self.engine
    }

    pub fn engine_mut(&mut self) -> &mut E {
        &mut self.engine
    }

    pub fn game(&self) -> &G {
        &self.game
    }

    pub fn game_mut(&mut self) -> &mut G {
        &mut self.game
    }

    /// Traps dispatched so far, in order.
    pub fn traps(&self) -> &[Trap] {
        &self.traps
    }

    /// Enters the game module. Nested calls from trap dispatch (a
    /// trap dropping a client) land with the QVM activation machinery
    /// in M3.7; the split-field borrow shape they need is this one.
    pub fn call_game(&mut self, call: GameCall) -> Result<GameAnswer, Fault> {
        let ServerHost {
            server,
            engine,
            game,
            traps,
        } = self;
        let mut dispatch = Dispatch {
            server,
            engine,
            traps,
        };
        game.call(&mut dispatch, call)
    }

    // Host entries: the shapes `binder/src/server_host.rs` will call
    // from M3.11. Bodies name their owning slices.

    /// `SV_Init` (M3.10).
    pub fn init(&mut self) -> Step {
        todo!("M3.10: spawn and lifecycle state machine")
    }

    /// `SV_Shutdown` (M3.10).
    pub fn shutdown(&mut self) -> Step {
        todo!("M3.10: spawn and lifecycle state machine")
    }

    /// `SV_Frame` (M3.6 frame body, M3.10 sequencing).
    pub fn frame(&mut self, _msec: i32) -> Step {
        todo!("M3.6: snapshots, rate, schedule, liveness, the frame body")
    }

    /// `SV_FrameMsec` (M3.6).
    pub fn frame_msec(&self) -> i32 {
        todo!("M3.6: schedule owns the frame interval")
    }

    /// `SV_PacketEvent` (M3.4 intake; connectionless routing already
    /// lives in the lobby).
    pub fn packet_event(&mut self, _from: &Address, _packet: &[u8]) -> Step {
        todo!("M3.4: client intake")
    }

    /// `SV_SendQueuedPackets`: drains the packet-delay queue. The
    /// queue lives on the C side of `NET_SendPacket` today, so what
    /// this entry asks the engine for is an M3.4/M3.11 decision; the
    /// shape is fixed here, the body is not improvised.
    pub fn send_queued(&mut self) {
        todo!("M3.4/M3.11: packet-delay queue ownership")
    }

    /// `SV_GameCommand`: a console command forwarded to the game
    /// (M3.7 trap/command surface, M3.9 operator commands).
    pub fn game_command(&mut self, _command: &[u8]) -> Step {
        todo!("M3.7: game VM ownership and trap dispatch core")
    }

    /// `SV_ShutdownGameProgs` (M3.10).
    pub fn shutdown_game_progs(&mut self) -> Step {
        todo!("M3.10: spawn and lifecycle state machine")
    }

    /// Continues the state machine after the shim performed an
    /// [`EngineRequest`] (M3.10 owns the sequences).
    pub fn resume(&mut self, _result: ResumeResult) -> Step {
        todo!("M3.10: spawn and lifecycle state machine")
    }
}
