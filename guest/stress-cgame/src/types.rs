//! Shared types and constants for the stress-rail cgame guest.
//! Generated shared types and generated spec constants are included
//! by path, as in `guest/stress-game`; hand-defined constants name
//! their source header.

#[path = "../../../harness/checks/qvm-traps/generated/shared_types.rs"]
mod generated;

pub use generated::{
    EntityState, GameState, Glconfig, PlayerState, RefEntity, Refdef, Snapshot, Vec3, VmCvar,
};

#[path = "../../../examples/stress-rail/generated/spec_constants.rs"]
pub mod spec;

pub const MAX_CONFIGSTRINGS: usize = 1024;
pub const MAX_GAMESTATE_CHARS: usize = 16000;
pub const MAX_ENTITIES_IN_SNAPSHOT: usize = 256;

// bg_public.h
pub const ET_GENERAL: i32 = 0;
pub const ET_EVENTS: i32 = 13;
pub const CS_SERVERINFO: usize = 0;
pub const CS_LEVEL_START_TIME: usize = 21;
pub const DEFAULT_VIEWHEIGHT: i32 = 26;
// spec.md S1a pin: playerState stats[8] carries the game tick
pub const STAT_TICK: usize = 8;
// spec.md S5 pin: playerState stats[9] carries the active zone
pub const STAT_ZONE: usize = 9;
// tr_types.h
pub const RT_MODEL: i32 = 0;

// cgameExport_t (cg_public.h)
pub const CG_INIT: i32 = 0;
pub const CG_SHUTDOWN: i32 = 1;
pub const CG_CONSOLE_COMMAND: i32 = 2;
pub const CG_DRAW_ACTIVE_FRAME: i32 = 3;
pub const CG_CROSSHAIR_PLAYER: i32 = 4;
pub const CG_LAST_ATTACKER: i32 = 5;
pub const CG_KEY_EVENT: i32 = 6;
pub const CG_MOUSE_EVENT: i32 = 7;
pub const CG_EVENT_HANDLING: i32 = 8;
