//! The composition root: console, server host frame order and trap
//! routing, and the transport contract re-export host adapters implement.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "cbot")]
pub mod cbot_host;
pub mod cinematics;
/// The console (cvars, commands, command buffer, completion), moved
/// to core (`engine`) with the typed server host that owns it; the
/// paths stay valid here for the client host and the app.
pub use engine::{buffer, commands, completion, console, cvars, number, output, tokens};
pub mod client_game;
pub mod client_host;
pub mod console_ui;
pub mod engine_step;
pub mod engine_wiring;
pub mod guest;
pub mod mumble;
pub mod observe;
pub mod qagame;
pub mod shim;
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
pub use engine;
pub use formats;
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
pub use shim::{AviHandle, AviLeg, AviSession, CinPlayRequest, CinQueue, ServiceOwner};
pub use vm_lifecycle::{VmCall, VmHandle, VmRegistry, VmTranscriptEvent};
