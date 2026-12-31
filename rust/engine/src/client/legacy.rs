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
//! - the trap families no native capability names: client
//!   collision (`CG_CM_*`), LAN server browsing (`UI_LAN_*`),
//!   cinematics, the botlib PC parser, clipboard, CD key, and the
//!   file-handle traps served from `Vfs` bytes.
//!
//! S3 scaffold (#199): signatures and the inventory only; bodies
//! land with the fill, next to the capability bodies they share
//! state with in `state.rs`. Mirrors `engine::server::legacy`
//! deliberately: one opaque legacy slot per side, same downcast
//! discipline (the S2 one-way door, kept visible).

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
