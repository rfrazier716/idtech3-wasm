//! Shared types and constants for the stress-rail game guest.
//!
//! Struct layouts are the generated shared types, included by path
//! the same way `guest/pushcube-game` includes them; spec numbers
//! are the generated spec constants from
//! `examples/stress-rail/spec.json`, also included by path so there
//! is no copied file to drift. Hand-defined constants below name
//! their source header.

#[path = "../../../harness/checks/qvm-traps/generated/shared_types.rs"]
mod generated;

pub use generated::{EntityShared, EntityState, PlayerState, Trace, Usercmd, Vec3, VmCvar};

#[path = "../../../examples/stress-rail/generated/spec_constants.rs"]
pub mod spec;

pub const MAX_GENTITIES: usize = 1024;
pub const ENTITYNUM_NONE: i32 = (MAX_GENTITIES - 1) as i32;
pub const ENTITYNUM_MAX_NORMAL: usize = MAX_GENTITIES - 2;

// bg_public.h
pub const ET_GENERAL: i32 = 0;
pub const ET_PLAYER: i32 = 1;
pub const ET_EVENTS: i32 = 13;
pub const CS_GAME_VERSION: i32 = 20;
pub const CS_LEVEL_START_TIME: i32 = 21;
pub const CS_MODELS: i32 = 32;
pub const PM_NORMAL: i32 = 0;
pub const DEFAULT_VIEWHEIGHT: i32 = 26;
pub const STAT_HEALTH: usize = 0;
pub const STAT_MAX_HEALTH: usize = 7;
// spec.md S1a pin: playerState stats[8] carries the game tick
pub const STAT_TICK: usize = 8;
// spec.md S5 pin: playerState stats[9] carries the active zone
pub const STAT_ZONE: usize = 9;
// g_public.h
pub const SVF_NOCLIENT: i32 = 0x00000001;
// surfaceflags.h / bg_public.h: MASK_SOLID is CONTENTS_SOLID alone
pub const MASK_SOLID: i32 = 1;
// q_shared.h
pub const TR_STATIONARY: i32 = 0;
pub const TR_INTERPOLATE: i32 = 1;

// gameExport_t (g_public.h)
pub const GAME_INIT: i32 = 0;
pub const GAME_SHUTDOWN: i32 = 1;
pub const GAME_CLIENT_CONNECT: i32 = 2;
pub const GAME_CLIENT_BEGIN: i32 = 3;
pub const GAME_CLIENT_USERINFO_CHANGED: i32 = 4;
pub const GAME_CLIENT_DISCONNECT: i32 = 5;
pub const GAME_CLIENT_COMMAND: i32 = 6;
pub const GAME_CLIENT_THINK: i32 = 7;
pub const GAME_RUN_FRAME: i32 = 8;
pub const GAME_CONSOLE_COMMAND: i32 = 9;
pub const BOTAI_START_FRAME: i32 = 10;
