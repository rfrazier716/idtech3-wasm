//! The typed client host and its state, in core. S3 fill (#199,
//! campaign #127): the client loop drives only
//! `Box<dyn ClientGame>`; the legacy `runtime::ClientHost` leg is
//! deleted and its mechanism lives here.
//!
//! - [`ClientHost`] (`host`): the application-lifetime game, the
//!   shell/loading/session phase machine, fault handling, the
//!   host console fallback, and the client mechanism (transport
//!   intake, frame/screen order) in the order the legacy leg ran.
//! - [`ClientState`] (`state`): everything the host owns, and the
//!   capability contexts implemented over it once.
//! - `services`: platform services the app composes in
//!   ([`RetainedServices`]: renderer, audio, packs, console) and
//!   the ordered step/request values mechanism returns.
//! - `loading`: the host-stepped loading state machine that calls
//!   the client side between steps.
//! - `legacy` (`legacy-qvm` feature only): the mechanism only the
//!   legacy capability set (`ClientCtx::legacy`, the cgame+ui
//!   adapter) reaches: `EXEC_NOW`, nested screen refresh, and the
//!   trap families no native capability names.
//! - `console_ui` / `cinematics`: host mechanism moved from
//!   runtime with the leg.

pub mod cinematics;
mod clip;
pub mod console_ui;
mod host;
#[cfg(feature = "legacy-qvm")]
mod legacy;
mod loading;
pub mod services;
mod state;

pub use clip::ClipWorld;
pub use host::{ClientHost, ClientPhase, ConsoleOutcome, ConsoleRoute};
#[cfg(feature = "legacy-qvm")]
pub use legacy::{ExecWhen, NestedScreen};
pub use loading::{LoadingState, LoadingStep};
pub use services::{
    EXPECTED_FLIP_CROSSINGS, FrameArgs, HostAction, HostStep, InputService, NoInput, NoServices,
    NoTransport, Request, Resume, RetainedServices,
};
pub use state::{ClientState, SnapshotRecord};
