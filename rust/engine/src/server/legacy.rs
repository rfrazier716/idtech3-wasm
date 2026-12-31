//! Core mechanism the legacy capability set is built on. The qagame
//! adapter (`runtime::qagame`, legacy tier) reaches it by downcasting
//! `ServerCtx::legacy` to [`ServerState`](super::ServerState) and
//! working inside [`ServerState::guest_scope`](super::ServerState::guest_scope);
//! native games cannot name either and never see it. These are host
//! mechanics the QVM needs at C's points inside a trap, not game
//! capabilities:
//!
//! - the two halves of a drop, so the adapter runs the disconnect
//!   nested between them (`Scope::begin_drop`, `Scope::finish_drop`),
//!   and the drops a post overflowed, for the adapter to run nested
//!   in C's order (`Scope::take_overflow_drops`);
//! - a bot seat's usercmd, so the adapter runs its think nested
//!   (`Scope::record_bot_usercmd`), bot seat allocation and release;
//! - console text with its stock exec position (`Scope::queue_console`);
//! - botlib, whole (`Scope::botlib`), the two host-answered botlib
//!   reads (`Scope::snapshot_entity`, `Scope::console_message`), and
//!   the platform services behind file and debug-polygon traps
//!   (`Scope::services`);
//! - the entity store's copy-out after an outermost call and copy-in
//!   before the next one when a host write made it dirty
//!   (`Store::mirror_from`, `Store::copy_into`). This replaces the
//!   scaffold's per-writer `HostWrite` list: the host's between-call
//!   writers (`ps.ping`, the `SVF_BOT` clear, entity numbers at begin
//!   and at baselines, snapshot builds) are spread across the server
//!   domain's entity view, and one copy of the dirty store covers
//!   them all exactly.
//!
//! The bodies live on [`Scope`](super::Scope) in state.rs, next to
//! the capability bodies they share `perform` and `post` with.

/// When the game asked queued console text to run (`cbufExec_t`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecWhen {
    /// `EXEC_NOW`. Queued like `Append`, one entry late (the recorded
    /// quirk the corpus pins: C runs it inside the trap).
    Now,
    /// `EXEC_INSERT`: C puts it ahead of queued text; queued at the
    /// end like the others today, the same recorded quirk.
    Insert,
    /// `EXEC_APPEND`: the adapter uses `Commands::queue` for this.
    Append,
}
