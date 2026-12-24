//! The `call_game` boundary: what the host asks the game module, and
//! how the game calls back. The scripted fake game sits behind this
//! in the dry run; the real QVM sits behind it from M3.7.
//!
//! Reentrancy: the QVM runtime suspends on every trap, so a trap that
//! drops a client re-enters the game with `ClientDisconnect` before
//! the outer call resumes, as C did. The host keeps the game and the
//! rest of its state in separate fields so borrows split across the
//! call, and seats and entities are named by index, never by a
//! reference held across a game call. The nested call itself lands
//! with the QVM activation machinery in M3.7; until then trap
//! dispatch records and answers, and drop-inside-a-trap is an ignored
//! dry-run test naming M3.7.

use alloc::vec::Vec;

use crate::output::Fault;

/// One entry into the game module (`vmMain` commands the host makes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameCall {
    /// `GAME_INIT`.
    Init {
        level_time: i32,
        random_seed: i32,
        restart: bool,
    },
    /// `GAME_CLIENT_CONNECT`; a refusal comes back as
    /// [`GameAnswer::Refused`] with the denial text.
    ClientConnect {
        seat: usize,
        first_time: bool,
        is_bot: bool,
    },
    /// `GAME_CLIENT_BEGIN`.
    ClientBegin { seat: usize },
    /// `GAME_CLIENT_USERINFO_CHANGED` (added M3.2: the M3.1 table
    /// missed it; `SV_UpdateUserinfo_f` calls it after every
    /// userinfo replacement, drop or not).
    ClientUserinfoChanged { seat: usize },
    /// `GAME_CLIENT_DISCONNECT`.
    ClientDisconnect { seat: usize },
    /// `GAME_CLIENT_THINK` (M3.4): the move is already recorded
    /// as the seat's last usercmd, where the usercmd trap
    /// reads it (M3.7).
    ClientThink { seat: usize },
    /// `GAME_CLIENT_COMMAND` (M3.4): an unknown reliable
    /// client command the game heeds. The tokenized argv is
    /// host state set before the call
    /// (`ServerHost::command_argv`), where the argv traps read
    /// it (M3.7), as C tokenizes into `Cmd_Argv` first.
    ClientCommand { seat: usize },
    /// `GAME_RUN_FRAME`.
    RunFrame { time: i32 },
    /// `GAME_SHUTDOWN`.
    Shutdown { restart: bool },
}

/// What a game call answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameAnswer {
    Done,
    /// `GAME_CLIENT_CONNECT` refused the seat, with the reason text
    /// the client is shown.
    Refused(Vec<u8>),
}

/// One trap the game dispatched into the host, recorded so trap order
/// and arguments are assertable in the dry run before the real VM
/// exists. M3.7/M3.8 design the full trap surface; the skeleton
/// carries the trap number and the seat it names, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trap {
    pub number: i32,
    pub seat: Option<usize>,
}

/// What trap dispatch answered the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrapAnswer {
    pub value: i32,
}

/// The host side of a game call: traps arrive here while the game is
/// suspended inside [`Game::call`].
pub trait TrapSink {
    fn dispatch(&mut self, trap: Trap) -> Result<TrapAnswer, Fault>;
}

/// The game module, fake or real. `G_ERROR` comes back as
/// [`Fault::Drop`]; the host turns it into `RaiseDrop` only after
/// unwinding to the host entry.
pub trait Game {
    fn call(&mut self, sink: &mut dyn TrapSink, call: GameCall) -> Result<GameAnswer, Fault>;
}
