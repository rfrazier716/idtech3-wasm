//! Push-cube constants the three modules agree on.
//!
//! This is the shared Tier 1 crate in miniature: values
//! game, cgame, and UI must spell identically (configstring
//! indices, entity types, model names, limits), and nothing
//! else. It depends on nothing, so no module can reach
//! another module through it. Movement tuning is not
//! here; it lives in the movement crate both sides run.
#![no_std]
#![forbid(unsafe_code)]

pub const MAX_CLIENTS: usize = 64;
pub const MAX_GENTITIES: usize = 1024;
pub const ENTITYNUM_NONE: i32 = (MAX_GENTITIES - 1) as i32;
pub const ENTITYNUM_MAX_NORMAL: usize = MAX_GENTITIES - 2;
pub const MAX_STRING_CHARS: usize = 1024;

// bg_public.h configstring indices.
pub const CS_SERVERINFO: usize = 0;
pub const CS_MESSAGE: usize = 3;
pub const CS_GAME_VERSION: usize = 20;
pub const CS_LEVEL_START_TIME: usize = 21;
pub const CS_MODELS: usize = 32;

// bg_public.h entity types and player constants.
pub const ET_PLAYER: i32 = 1;
pub const ET_MOVER: i32 = 4;
pub const ET_INVISIBLE: i32 = 10;
pub const PM_NORMAL: i32 = 0;
pub const STAT_HEALTH: usize = 0;
pub const STAT_MAX_HEALTH: usize = 7;
pub const WP_NONE: i32 = 0;
pub const DEFAULT_VIEWHEIGHT: i32 = 26;

// Trajectory types (q_shared.h).
pub const TR_STATIONARY: i32 = 0;
pub const TR_INTERPOLATE: i32 = 1;

// g_public.h shared-entity flags.
pub const SVF_USE_CURRENT_ORIGIN: i32 = 0x80;

/// The version string the game publishes in
/// `CS_GAME_VERSION` at init.
pub const GAME_VERSION: &str = "pushcube-1";

/// Player model parts the cgame registers at init, in
/// registration order. The frames are the sarge idle pose;
/// derivation is in the C cgame source the guest ported.
pub const PLAYER_LOWER_MODEL: &str = "models/players/sarge/lower.md3";
pub const PLAYER_UPPER_MODEL: &str = "models/players/sarge/upper.md3";
pub const PLAYER_HEAD_MODEL: &str = "models/players/sarge/head.md3";
pub const PLAYER_TORSO_FRAME: i32 = 151;
pub const PLAYER_LEGS_FRAME: i32 = 171;

pub const CROSSHAIR_SHADER: &str = "gfx/2d/crosshaira";
pub const CHARSET_SHADER: &str = "gfx/2d/bigchars";
pub const HUD_TEXT: &str = "PUSH THE CUBE";
