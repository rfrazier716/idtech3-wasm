//! Core mechanism the client legacy capability set is built on.
//! The cgame+ui adapter (`runtime::client_game`, legacy tier)
//! reaches it by downcasting `ClientCtx::legacy` to
//! [`ClientState`](super::ClientState); native games cannot name
//! either and never see it. These are host mechanics the QVM needs
//! at C's points inside a trap, not game capabilities:
//!
//! - immediate console execution (`EXEC_NOW` / `EXEC_INSERT` from
//!   `CG_SENDCONSOLECOMMAND` / `UI_CMD_EXECUTETEXT`): queued like
//!   append, in stock order, run after the entry point returns —
//!   the recorded quirk shape the server side already pins
//!   (`engine::server::ExecWhen`, reused here rather than forked);
//! - nested screen refresh (`CG_UPDATESCREEN` /
//!   `UI_UPDATESCREEN`): the adapter runs the nested draw/refresh
//!   activation below the suspended trap, as `VM_Call` recursion
//!   lays it out in C ([`NestedScreen`]);
//! - the trap families no native capability names (the legacy
//!   set): `CG_CM_LOADMAP` and mark fragments, file handles, the PC
//!   parser, cinematics, entity tokens, memory and math,
//!   clipboard, client state, LAN cache. Their bodies stay
//!   trap-shaped on the platform services
//!   (`RetainedServices::cgame_trap` / `ui_trap`); the LAN browser,
//!   the console catcher copy and the glconfig and gamestate images
//!   are answered by the adapter from `ClientState` directly.
//!
//! Every other cgame and ui trap is decoded by the adapter onto the
//! capability contexts, the same bodies a native game calls. This
//! module, the trap-shaped service methods and the guest hooks are
//! compiled only with the `legacy-qvm` feature. Mirrors
//! `engine::server::legacy` deliberately: one opaque legacy slot per
//! side, same downcast discipline (the S2 one-way door, kept
//! visible).

pub use crate::server::ExecWhen;

/// Which nested screen activation a legacy refresh trap runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NestedScreen {
    /// `CG_UPDATESCREEN`: nested `CG_DRAW_ACTIVE_FRAME` under the
    /// suspended cgame trap.
    CgameDraw,
    /// `UI_UPDATESCREEN`: nested `UI_REFRESH` under the suspended
    /// ui trap.
    UiRefresh,
}
