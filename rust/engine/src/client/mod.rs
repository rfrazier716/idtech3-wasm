//! The typed client host and its state, in core. S3 scaffold
//! (#199, campaign #127); nothing in the product constructs it yet
//! and host-web still runs the old client path, whose legacy
//! `runtime::ClientHost` leg the fill deletes.
//!
//! - [`ClientHost`] (`host`): the application-lifetime game, the
//!   shell/loading/session phase machine, fault handling and the
//!   host console fallback. Drives the game only through
//!   `contracts::ClientGame`.
//! - [`ClientState`] (`state`): everything the host owns, and the
//!   capability contexts implemented over it once.
//! - `loading`: the host-stepped loading state machine that calls
//!   the client side between steps.
//! - `legacy`: the mechanism only the legacy capability set
//!   (`ClientCtx::legacy`, the cgame+ui adapter) reaches:
//!   `EXEC_NOW`, nested screen refresh, and the trap families no
//!   native capability names.

mod host;
mod legacy;
mod loading;
mod state;

pub use host::{ClientHost, ClientPhase, ConsoleOutcome};
pub use legacy::{ExecWhen, NestedScreen};
pub use loading::{LoadingState, LoadingStep};
pub use state::{ClientState, SnapshotRecord};
