//! The composition root: console, server host frame order and trap
//! routing, and the transport contract re-export host adapters implement.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "cbot")]
pub mod cbot_host;
/// The console (cvars, commands, command buffer, completion), moved
/// to core (`engine`) with the typed server host that owns it; the
/// paths stay valid here for the client host and the app.
pub use engine::{buffer, commands, completion, console, cvars, number, output, tokens};
/// The cgame+ui QVM adapter and its legacy capability set.
/// Legacy tier: compiled only with `legacy-qvm` (S5, #213).
#[cfg(feature = "legacy-qvm")]
pub mod client_game;
pub mod engine_step;
pub mod engine_wiring;
pub use engine::guest;
pub mod mumble;
pub use engine::observe;
/// The qagame QVM adapter and its legacy capability set.
/// Legacy tier: compiled only with `legacy-qvm` (S5, #213).
#[cfg(feature = "legacy-qvm")]
pub mod qagame;
pub mod shim;
/// QVM guest lifecycle registry. Legacy tier: compiled only
/// with `legacy-qvm` (S5, #213).
#[cfg(feature = "legacy-qvm")]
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
pub use commands::{Builtin, Handler};
pub use completion::{
    CompletionCandidates, CompletionKind, CompletionOutcome, CompletionRegistry, complete,
};
pub use console::{Console, Outcome};
pub use cvars::{Cvars, GuestCopy, Range, flag};
/// Client mechanism types host adapters compose with: the typed
/// client host and its services live in core (engine::client);
/// the cgame+ui adapter is client_game.
pub use engine::client::cinematics;
pub use engine::client::console_ui;
pub use engine_step::{
    EngineEvent, EngineFault, EnginePhase, EngineStep, FaultKind, StepInput, StepLeg, StepOutcome,
};
pub use engine_wiring::{ArenaTokens, EngineWiring, Subsystems, WiringOutcome, listing_candidates};
pub use output::{Fault, Output};
pub use shim::{AviHandle, AviLeg, AviSession, CinPlayRequest, CinQueue, ServiceOwner};
#[cfg(feature = "legacy-qvm")]
pub use vm_lifecycle::{VmCall, VmHandle, VmRegistry, VmTranscriptEvent};

#[cfg(feature = "legacy-qvm")]
/// The QVM guest memory as trap dispatch touches it. The trait
/// lives in core (`engine::guest`); the wrapper lives here
/// because core may not depend on the QVM (legacy tier) and the
/// orphan rule bars a direct impl.
pub struct GuestMemoryAccess<'a>(qvm::GuestMemory<'a>);

#[cfg(feature = "legacy-qvm")]
impl<'a> GuestMemoryAccess<'a> {
    pub fn new(data: &'a mut [u8]) -> Option<Self> {
        qvm::GuestMemory::new(data).map(Self)
    }
}

#[cfg(feature = "legacy-qvm")]
impl<'a> core::ops::Deref for GuestMemoryAccess<'a> {
    type Target = qvm::GuestMemory<'a>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[cfg(feature = "legacy-qvm")]
impl core::ops::DerefMut for GuestMemoryAccess<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[cfg(feature = "legacy-qvm")]
impl engine::guest::GuestAccess for GuestMemoryAccess<'_> {
    fn size(&self) -> u32 {
        self.0.host_size()
    }
    fn byte(&self, address: u32) -> u8 {
        self.0.host_byte(address)
    }
    fn set_byte(&mut self, address: u32, value: u8) {
        self.0.set_host_byte(address, value);
    }
    fn data_mut(&mut self) -> &mut [u8] {
        self.0.host_data_mut()
    }
    fn data(&self) -> &[u8] {
        self.0.host_data()
    }
}
