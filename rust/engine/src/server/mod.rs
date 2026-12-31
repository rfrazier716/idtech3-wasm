//! The typed server host and its state, in core.
//!
//! - [`ServerHost`] (`host`): frame order, the spawn/packet state
//!   machine, operator commands, and the typed entry points that
//!   drive the game only through [`contracts::ServerGame`].
//! - [`ServerState`] (`state`): everything the host owns, and the
//!   capability contexts ([`Scope`]) implemented over it once.
//! - `lifecycle`: the spawn, restart and shutdown stage machines.
//! - `services`: the platform services the app composes in
//!   ([`Engine`]): network, files, clock, harness hooks.
//! - `legacy`: the mechanism only the legacy capability set
//!   (`ServerCtx::legacy`, the qagame adapter) reaches.
//! - `world`: the botlib's view of the collision world.
//!
//! Performance is measured at [`ServerHost::frame`], the server frame.

mod host;
mod legacy;
mod lifecycle;
pub mod services;
mod state;
mod world;

pub use host::{
    AuthorizeAddress, AuthorizeExternal, DownloadOutcome, EngineRequest, FrameExternal,
    FrameOutcome, OPERATOR_COMMANDS, OperatorExternal, OperatorHostFacts, OperatorHostOutcome,
    PacketExternal, PacketFacts, PacketOutcome, QueuedFacts, QueuedOutcome, Redirect, ResumeResult,
    SeatOutcome, ServerHost, SnapshotContext, Step,
};
pub use legacy::ExecWhen;
pub use lifecycle::{
    LifecycleFacts, LifecycleOutcome, PendingSequence, RestartStage, ShutdownStage, SpawnKind,
    SpawnStage, resume_matches, spawn_request,
};
pub use services::{
    Address, AddressKind, BotTrapAnswer, BotWorld, BspTrace, Engine, FileHandle, FsSeek,
    FsWriteMode, HarnessEntity, HarnessNet, HarnessPlayer, HarnessTick, NoServices, PakChecksums,
    TRAP_ARG_WORDS, Trap, VmExport,
};
pub use state::{
    DropPlan, LocatedData, MAX_FILE_HANDLES, PLAYER_STATE_BYTES, SHARED_ENTITY_BYTES, Scope,
    ServerState, Store, TrapFacts,
};
pub use world::WorldView;
