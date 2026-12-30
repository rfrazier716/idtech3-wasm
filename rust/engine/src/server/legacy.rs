//! Core mechanism the legacy capability set is built on. The qagame
//! adapter (`runtime::qagame`, legacy tier) reaches it by downcasting
//! `ServerCtx::legacy` to [`ServerState`]; native games cannot name
//! [`ServerState`] and never see it. These are host mechanics the QVM
//! needs at C's points inside a trap (a drop whose disconnect runs
//! nested, a bot usercmd whose think runs nested, a world query over
//! the guest's own entity memory), not game capabilities.
//!
//! Scaffold: signatures only; each body is S2 fill, moved from
//! `runtime::server_host` (traps.rs PendingTrap settles, mod.rs
//! drop_client).

use alloc::vec::Vec;

use abi::UserCmd;
use contracts::{Seat, World};

use super::ServerState;

/// When the game asked queued console text to run (`cbufExec_t`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecWhen {
    /// `EXEC_NOW`. Today's host queues it like `Append`, one entry late
    /// (recorded quirk, traps.rs G_SEND_CONSOLE_COMMAND); the fill
    /// keeps that, and only the legacy set may change it.
    Now,
    /// `EXEC_INSERT`: ahead of text already queued.
    Insert,
    /// `EXEC_APPEND`: the adapter uses `Commands::queue` for this.
    Append,
}

/// The first half of a seat drop, settled before the game's nested
/// disconnect runs (`SV_DropClient` up to `GAME_CLIENT_DISCONNECT`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropPlan {
    pub seat: Seat,
    /// False when the seat was already a zombie or free: no disconnect
    /// runs and `finish_drop` is not called.
    pub disconnect: bool,
}

#[allow(unused_variables)] // S2 fill: scaffold signatures
impl ServerState {
    /// `SV_DropClient` up to the game call. The adapter runs its nested
    /// `GAME_CLIENT_DISCONNECT`, then [`ServerState::finish_drop`].
    pub fn begin_drop(&mut self, seat: Seat, reason: &[u8]) -> DropPlan {
        todo!("S2 fill: mod.rs drop_client, first half")
    }

    /// `SV_DropClient` after the game call: disconnect command, bot
    /// free, userinfo clear, zombie state.
    pub fn finish_drop(&mut self, seat: Seat) {
        todo!("S2 fill: mod.rs drop_client, second half")
    }

    /// Seats the last capability post overflowed, for the adapter to
    /// drop nested in C's order instead of deferred.
    pub fn take_overflow_drops(&mut self) -> Vec<Seat> {
        todo!("S2 fill: PostStep overflow seats (traps.rs PendingTrap::Drop)")
    }

    /// `SV_ClientThink` up to the game call for a bot seat
    /// (`BOTLIB_USER_COMMAND`); the adapter runs its nested think.
    pub fn record_bot_usercmd(&mut self, seat: Seat, cmd: UserCmd) -> bool {
        todo!("S2 fill: traps.rs PendingTrap::UserCommand")
    }

    /// `G_BOT_ALLOCATE_CLIENT`.
    pub fn allocate_bot_seat(&mut self) -> Option<Seat> {
        todo!("S2 fill: traps.rs G_BOT_ALLOCATE_CLIENT")
    }

    /// `G_BOT_FREE_CLIENT`.
    pub fn free_bot_seat(&mut self, seat: Seat) {
        todo!("S2 fill: traps.rs G_BOT_FREE_CLIENT")
    }

    /// Console text with its stock exec position (see [`ExecWhen`]).
    pub fn queue_console(&mut self, when: ExecWhen, text: &[u8]) {
        todo!("S2 fill: traps.rs G_SEND_CONSOLE_COMMAND")
    }

    /// Host writes into shared entity and player fields made between
    /// game calls (a bot seat's `SVF_BOT` clear, `ps.ping` from ping
    /// calculation), for the adapter to apply to guest memory before
    /// its next call, where C wrote guest memory directly.
    pub fn take_host_writes(&mut self) -> Vec<HostWrite> {
        todo!("S2 fill: mod.rs SVF_BOT clear, calc_pings ping writes")
    }

    /// Runs `query` against a [`World`] whose entities are read from,
    /// and linked into, the guest's own entity array (`layout` over
    /// `guest`) instead of the store, as C read `sv.gentities` at the
    /// moment of the trap. Zero-copy and exact; the adapter answers
    /// every world trap inside a QVM call through this.
    pub fn guest_world<R>(
        &mut self,
        guest: &mut [u8],
        layout: &server::GuestLayout,
        query: impl FnOnce(&mut dyn World) -> R,
    ) -> R {
        todo!("S2 fill: server::GuestEntities world view (traps.rs world traps)")
    }
}

/// One host write into guest-owned shared memory (see
/// [`ServerState::take_host_writes`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostWrite {
    /// Clear these `SVF_*` bits on the seat's entity.
    ClearSvFlags { seat: Seat, bits: i32 },
    /// Set the seat's `ps.ping`.
    Ping { seat: Seat, ping: i32 },
}
