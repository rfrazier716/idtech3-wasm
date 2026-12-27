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
pub mod completion;
pub mod console;
pub mod console_ui;
pub mod cvars;
pub mod engine_step;
pub mod engine_wiring;
pub mod mumble;
pub mod number;
pub mod output;
pub mod sdk_adapter;
pub mod server_host;
pub mod shim;
pub mod tokens;
pub mod vm_lifecycle;

/// Datagram transport contract, re-exported so host crates depend only
/// on `runtime`.
pub use netcode;
pub use netcode::transport;

/// Subsystem crates re-exported for the composition root in the
/// host crate: host-web composes render, audio, client, server,
/// vfs, and bots through runtime, keeping the dependency
/// direction host -> runtime -> every system.
pub use audio;
pub use bots;
pub use client;
pub use collision;
pub use formats;
pub use math;
pub use render;
pub use script;
pub use server;
pub use vfs;

pub use buffer::Reading;
#[cfg(feature = "cbot")]
pub use cbot_host::CbotHost;
/// Client domain types host adapters compose with.
pub use client::{BrowserList, ClientCore, ClientSettings, PakFacts, SessionState, Step};
pub use client_host::ClientHost;
pub use commands::{Builtin, Handler};
pub use completion::{
    CompletionCandidates, CompletionKind, CompletionOutcome, CompletionRegistry, complete,
};
pub use console::{Console, Outcome};
pub use cvars::{Cvars, GuestCopy, Range, flag};
pub use engine_step::{
    EngineEvent, EngineFault, EnginePhase, EngineStep, FaultKind, StepInput, StepLeg, StepOutcome,
};
pub use engine_wiring::{ArenaTokens, EngineWiring, Subsystems, WiringOutcome, listing_candidates};
pub use output::{Fault, Output};
pub use server_host::ServerHost;
pub use shim::{AviHandle, AviLeg, AviSession, CinPlayRequest, CinQueue, ServiceOwner};
pub use vm_lifecycle::{VmCall, VmHandle, VmRegistry, VmTranscriptEvent};
