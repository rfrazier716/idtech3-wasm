//! The composition root: console, server host frame order and trap
//! routing, and the transport contract re-export host adapters implement.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod buffer;
#[cfg(feature = "cbot")]
pub mod cbot_host;
pub mod cinematics;
pub mod client_host;
pub mod commands;
pub mod console;
pub mod console_ui;
pub mod cvars;
pub mod mumble;
pub mod number;
pub mod output;
pub mod server_host;
pub mod tokens;

/// Datagram transport contract, re-exported so host crates depend only
/// on `runtime`.
pub use netcode::transport;

pub use buffer::Reading;
#[cfg(feature = "cbot")]
pub use cbot_host::CbotHost;
/// Client domain types host adapters compose with.
pub use client::{BrowserList, ClientCore, ClientSettings, PakFacts, SessionState, Step};
pub use client_host::ClientHost;
pub use commands::{Builtin, Handler};
pub use console::{Console, Outcome};
pub use cvars::{Cvars, GuestCopy, Range, flag};
pub use output::{Fault, Output};
pub use server_host::ServerHost;
