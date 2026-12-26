//! Shared types crossing the trap boundary, generated from the C
//! headers, plus the hand-defined constants the game logic uses.
//!
//! The struct layouts are the M4 generated shared types
//! (`harness/checks/qvm-traps/generated/shared_types.rs`), harvested
//! from `q_shared.h` / `g_public.h` with size and offset assertions
//! proven against the real headers by `shared_types_assert.c`. They
//! replace the hand-mirrored definitions this file used to carry.
//!
//! Inclusion mechanism: the same `#[path]` module include `lib.rs`
//! already uses for the generated `game_traps.rs` bindings. There is
//! no copied file to drift and no build script to keep in sync; cargo
//! tracks the included file as crate source, so editing the registry
//! and regenerating rebuilds this guest. Both build paths
//! (`examples/push-cube/build-rust.py` and `guest/check/check.py`)
//! build this crate in place through `tools/wasm2qvm/build_guest.py`,
//! so the relative path resolves in the repository tree. The tradeoff
//! is that this crate is not standalone-packagable as-is: publishing
//! it outside the tree would need the generated file vendored, which
//! is a packaging decision for when a guest SDK is cut, not now.
//!
//! What remains hand-defined here, and why: the constants below.
//! They are configstring indices, flag values, limits, and export
//! numbers, not struct layouts, so the shared-type generator does not
//! own them. Generating them from the headers is separate work; until
//! then each group names its source header. The `UserCmd` alias keeps
//! this crate's spelling of the generated `Usercmd` (the trap binding
//! alias name). The module-private tails of `Gentity` and `Gclient`
//! stay hand-defined in `lib.rs`; only their published prefixes
//! (`EntityState`, `EntityShared`, `PlayerState`) are generated.

#[path = "../../../harness/checks/qvm-traps/generated/shared_types.rs"]
mod generated;

pub use generated::{
    Cplane, EntityShared, EntityState, GameState, Glconfig, PcToken, RefEntity, Refdef,
    SharedEntity, Snapshot, Trajectory, VmCvar,
};

/// Movement types come from `qvm-movement` so the game guest and the
/// movement crate share one Rust type identity; qvm-movement itself
/// includes the same generated shared types, so layouts are the
/// generated ones, not hand-mirrored copies.
pub use qvm_movement::{PlayerState, Trace, UserCmd, Vec3};

pub const MAX_CLIENTS: usize = 64;
pub const MAX_GENTITIES: usize = 1024;
pub const ENTITYNUM_NONE: i32 = (MAX_GENTITIES - 1) as i32;
pub const ENTITYNUM_MAX_NORMAL: usize = MAX_GENTITIES - 2;
pub const MAX_STRING_CHARS: usize = 1024;
pub const MAX_TOKEN_CHARS: usize = 1024;

pub const PITCH: usize = 0;
pub const YAW: usize = 1;
pub const ROLL: usize = 2;

// bg_public.h
pub const CS_MESSAGE: i32 = 3;
pub const CS_GAME_VERSION: i32 = 20;
pub const CS_LEVEL_START_TIME: i32 = 21;
pub const CS_MODELS: i32 = 32;
pub const PM_NORMAL: i32 = 0;
pub const STAT_HEALTH: usize = 0;
pub const STAT_MAX_HEALTH: usize = 7;
pub const WP_NONE: i32 = 0;
pub const DEFAULT_VIEWHEIGHT: i32 = 26;
pub const ET_PLAYER: i32 = 1;
pub const ET_MOVER: i32 = 4;
pub const ET_INVISIBLE: i32 = 10;
// surfaceflags.h
pub const CONTENTS_SOLID: i32 = 1;
pub const CONTENTS_PLAYERCLIP: i32 = 0x10000;
pub const CONTENTS_BODY: i32 = 0x2000000;
pub const MASK_PLAYERSOLID: i32 = CONTENTS_SOLID | CONTENTS_PLAYERCLIP | CONTENTS_BODY;
// q_shared.h
pub const SOLID_BMODEL: i32 = 0xffffff;
pub const TR_STATIONARY: i32 = 0;
pub const TR_INTERPOLATE: i32 = 1;
// g_public.h
pub const SVF_USE_CURRENT_ORIGIN: i32 = 0x80;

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
