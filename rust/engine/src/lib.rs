//! The typed hosts and the composition API, in core: a host owns the
//! engine state, implements the capability contexts over core
//! mechanism, and drives games only through the contracts
//! (`contracts::ServerGame`,
//! `contracts::ClientGame`). It never names a game or the QVM: the
//! qagame adapter (legacy tier) and native games (game tier) plug in
//! through [`Composition`] alike.
//!
//! This crate is the composition root core lacked while `runtime`
//! (legacy, because it routes QVM traps) held both the console and
//! the trap routing. Core mechanism moves here from `runtime` as each
//! typed host needs it; `runtime` keeps the QVM adapters and the
//! legacy capability set they reach through `ServerCtx::legacy` / `ClientCtx::legacy`.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod buffer;
pub mod client;
pub mod commands;
pub mod completion;
mod composition;
pub mod console;
pub mod cvars;
/// QVM guest memory views and trap words. Not gated: the server's
/// bot raw dispatch (botlib's trap ABI, core while `BotDispatch`
/// is core) reads guest memory through it. The client trap surface
/// that used it is gated behind `legacy-qvm`.
pub mod guest;
pub mod number;
pub mod observe;
pub mod output;
pub mod server;
pub mod tokens;

pub use composition::Composition;
pub use contracts;
pub use cvars::flag;
