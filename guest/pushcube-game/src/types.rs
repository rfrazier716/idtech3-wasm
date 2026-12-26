//! Shared types crossing the trap boundary, mirrored from the C headers.
//!
//! The M1 generated bindings (`game_traps.rs`) deliberately carry opaque
//! `c_void` aliases for struct types; the guest replaces them with
//! `repr(C)` types of the same layout. These definitions are that
//! replacement for the game family, hand-mirrored from
//! `engine/code/qcommon/q_shared.h` and `engine/code/game/g_public.h`
//! with size and offset assertions pinning the layout the engine reads.
//! Generating these from the same source as the C headers is M4 work;
//! until then every field order here is load-bearing and the assertions
//! below are the check.

pub type Vec3 = [f32; 3];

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

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Trajectory {
    pub tr_type: i32,
    pub tr_time: i32,
    pub tr_duration: i32,
    pub tr_base: Vec3,
    pub tr_delta: Vec3,
}

/// entityState_t, 208 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct EntityState {
    pub number: i32,
    pub e_type: i32,
    pub e_flags: i32,
    pub pos: Trajectory,
    pub apos: Trajectory,
    pub time: i32,
    pub time2: i32,
    pub origin: Vec3,
    pub origin2: Vec3,
    pub angles: Vec3,
    pub angles2: Vec3,
    pub other_entity_num: i32,
    pub other_entity_num2: i32,
    pub ground_entity_num: i32,
    pub constant_light: i32,
    pub loop_sound: i32,
    pub modelindex: i32,
    pub modelindex2: i32,
    pub client_num: i32,
    pub frame: i32,
    pub solid: i32,
    pub event: i32,
    pub event_parm: i32,
    pub powerups: i32,
    pub weapon: i32,
    pub legs_anim: i32,
    pub torso_anim: i32,
    pub generic1: i32,
}

/// entityShared_t, 308 bytes. The first field is a full entityState_t
/// kept for compatibility as a struct pad (see g_public.h); the engine
/// reads and writes the fields after it.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct EntityShared {
    pub unused: EntityState,
    pub linked: i32,
    pub linkcount: i32,
    pub sv_flags: i32,
    pub single_client: i32,
    pub bmodel: i32,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub contents: i32,
    pub absmin: Vec3,
    pub absmax: Vec3,
    pub current_origin: Vec3,
    pub current_angles: Vec3,
    pub owner_num: i32,
}

/// playerState_t, 468 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PlayerState {
    pub command_time: i32,
    pub pm_type: i32,
    pub bob_cycle: i32,
    pub pm_flags: i32,
    pub pm_time: i32,
    pub origin: Vec3,
    pub velocity: Vec3,
    pub weapon_time: i32,
    pub gravity: i32,
    pub speed: i32,
    pub delta_angles: [i32; 3],
    pub ground_entity_num: i32,
    pub legs_timer: i32,
    pub legs_anim: i32,
    pub torso_timer: i32,
    pub torso_anim: i32,
    pub movement_dir: i32,
    pub grapple_point: Vec3,
    pub e_flags: i32,
    pub event_sequence: i32,
    pub events: [i32; 2],
    pub event_parms: [i32; 2],
    pub external_event: i32,
    pub external_event_parm: i32,
    pub external_event_time: i32,
    pub client_num: i32,
    pub weapon: i32,
    pub weaponstate: i32,
    pub viewangles: Vec3,
    pub viewheight: i32,
    pub damage_event: i32,
    pub damage_yaw: i32,
    pub damage_pitch: i32,
    pub damage_count: i32,
    pub stats: [i32; 16],
    pub persistant: [i32; 16],
    pub powerups: [i32; 16],
    pub ammo: [i32; 16],
    pub generic1: i32,
    pub loop_sound: i32,
    pub jumppad_ent: i32,
    pub ping: i32,
    pub pmove_framecount: i32,
    pub jumppad_frame: i32,
    pub entity_event_sequence: i32,
}

/// usercmd_t, 24 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UserCmd {
    pub server_time: i32,
    pub angles: [i32; 3],
    pub buttons: i32,
    pub weapon: u8,
    pub forwardmove: i8,
    pub rightmove: i8,
    pub upmove: i8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CPlane {
    pub normal: Vec3,
    pub dist: f32,
    pub plane_type: u8,
    pub signbits: u8,
    pub pad: [u8; 2],
}

/// trace_t, 56 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Trace {
    pub allsolid: i32,
    pub startsolid: i32,
    pub fraction: f32,
    pub endpos: Vec3,
    pub plane: CPlane,
    pub surface_flags: i32,
    pub contents: i32,
    pub entity_num: i32,
}

const _: () = {
    assert!(core::mem::size_of::<Trajectory>() == 36);
    assert!(core::mem::size_of::<EntityState>() == 208);
    assert!(core::mem::size_of::<EntityShared>() == 308);
    assert!(core::mem::size_of::<PlayerState>() == 468);
    assert!(core::mem::size_of::<UserCmd>() == 24);
    assert!(core::mem::size_of::<Trace>() == 56);
    assert!(core::mem::offset_of!(EntityState, pos) == 12);
    assert!(core::mem::offset_of!(EntityState, origin) == 92);
    assert!(core::mem::offset_of!(EntityState, solid) == 176);
    assert!(core::mem::offset_of!(EntityShared, linked) == 208);
    assert!(core::mem::offset_of!(EntityShared, mins) == 228);
    assert!(core::mem::offset_of!(EntityShared, current_origin) == 280);
    assert!(core::mem::offset_of!(EntityShared, owner_num) == 304);
    assert!(core::mem::offset_of!(PlayerState, origin) == 20);
    assert!(core::mem::offset_of!(PlayerState, viewangles) == 152);
    assert!(core::mem::offset_of!(PlayerState, stats) == 184);
    assert!(core::mem::offset_of!(Trace, fraction) == 8);
    assert!(core::mem::offset_of!(Trace, entity_num) == 52);
};
