//! The game contracts: what the typed host calls on a game, and the
//! capability contexts a game calls back through. Permanent product
//! surface, not seams (rust/README.md, "Tiers"): every method here
//! carries a one-line justification naming its caller, the qagame
//! adapter (a `gameImport_t` trap it serves) or the native proof game.
//! Removing one is a breaking change.
//!
//! Rules every entry point keeps:
//!
//! - It takes its side's context (`&mut ServerCtx`, `&mut ShellCtx` / `&mut SessionCtx`).
//! - It returns `Result<_, GameFault>`. Faults are values: a game that
//!   cannot continue returns one, and the host decides what it ends.
//!   Nothing unwinds across the boundary.
//! - **A panic is not a fault.** Game code is trusted: a panic in it
//!   aborts the engine instance (the product's wasm target aborts on
//!   panic, and the host never catches an unwind). Return a
//!   [`GameFault`] for anything a player can cause.
//! - Constructors are non-capturing function pointers
//!   (`fn() -> Box<dyn ServerGame>`,
//!   `fn() -> Box<dyn ClientGame>`), registered with the host's
//!   composition.
//! - No capability call re-enters the game. Work a call causes in
//!   another entry point (a drop's disconnect, a queued console
//!   command) runs after the calling entry point returns.
//!
//! Wire layout (`entityState_t`, `playerState_t`, `usercmd_t`) is the
//! stock one from `abi`; [`EntityWords`] and [`PlayerWords`] give typed
//! word access and do not interpret the words.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod client;
mod server;
mod words;

pub use abi::{EntityNum, UserCmd, Word};
pub use client::{
    Assets, ClientCapabilities, ClientCollision, ClientCommands, ClientConstructor, ClientCtx,
    ClientGame, ClientQuery, ClipTrace, Collider, CursorMode, DisplayConfig, Draw2d, EntitySolid,
    Font, Glyph, Input, KeyCatcher, KeyEvent, LoadingProgress, LoadingStage, Menu, ModelHandle,
    PointLight, PointerEvent, Scene, SceneEntity, SceneVertex, SceneView, SessionBeginInfo,
    SessionCtx, SessionEndInfo, SessionEndReason, SessionFrame, ShaderHandle, ShellCtx, ShellFrame,
    ShellOutcome, ShellRequest, SkinHandle, SnapshotCursor, SnapshotView, Snapshots, Sound,
    SoundHandle, StereoEye,
};
pub use server::{
    Admission, Audience, Clock, Commands, ConnectInfo, CvarFlags, CvarHandle, CvarRead, Cvars,
    Entity, EntityShared, FrameStep, HitEntity, InitInfo, Log, Net, Plane, RealTime,
    ServerCapabilities, ServerConstructor, ServerCtx, ServerGame, TraceRequest, TraceResult, Vfs,
    World,
};
pub use words::{EntityWords, PlayerWords};

use alloc::string::String;

/// A point or direction in world units.
pub type Vec3 = [f32; 3];

/// Why a game entry point could not finish. The host decides what a
/// fault ends; the game only says which kind it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameFault {
    /// The game in progress cannot continue (stock `ERR_DROP`, the
    /// QVM's `G_ERROR`): the host shuts the server down and keeps
    /// running.
    Drop(String),
    /// The engine instance cannot continue (stock `ERR_FATAL`, e.g. a
    /// game module that fails to load).
    Fatal(String),
}

/// A client slot on the server, checked against the host's seat count
/// when the host made it. The protocol numbers seats, and reuse of a
/// number is observable, so there is no generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Seat(u32);

impl Seat {
    /// `None` if `raw` is negative or not below `seats`. Hosts and the
    /// qagame adapter (which receives seat numbers as guest words) make
    /// seats; games receive them.
    pub const fn new(raw: i32, seats: u32) -> Option<Self> {
        if raw >= 0 && (raw as u32) < seats {
            Some(Self(raw as u32))
        } else {
            None
        }
    }

    /// Position in a dense per-seat array.
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seat_rejects_numbers_outside_the_seat_count() {
        assert_eq!(Seat::new(-1, 8), None);
        assert_eq!(Seat::new(8, 8), None);
        assert_eq!(Seat::new(7, 8).map(Seat::index), Some(7));
    }
}
