//! Shared types crossing the cgame trap boundary, mirrored from the C
//! headers.
//!
//! The M1 generated bindings (`cgame_traps.rs`) deliberately carry
//! opaque `c_void` aliases for struct types; the guest replaces them
//! with `repr(C)` types of the same layout. These definitions are that
//! replacement for the cgame family, hand-mirrored from
//! `engine/code/qcommon/q_shared.h`, `engine/code/cgame/cg_public.h`,
//! and `engine/code/renderercommon/tr_types.h` with size and offset
//! assertions pinning the layout the engine reads and writes.
//! Generating these from the same source as the C headers is lane A
//! work in M4; until it lands every field order here is load-bearing
//! and the assertions below are the check. `EntityState`,
//! `PlayerState`, and `UserCmd` duplicate the pushcube-game copies on
//! purpose: the generated shared-types module replaces both.

pub type Vec3 = [f32; 3];

pub const MAX_QPATH: usize = 64;
pub const MAX_CONFIGSTRINGS: usize = 1024;
pub const MAX_GAMESTATE_CHARS: usize = 16000;
pub const MAX_STRING_CHARS: usize = 1024;
pub const BIG_INFO_STRING: usize = 8192;
pub const MAX_MAP_AREA_BYTES: usize = 32;
pub const MAX_ENTITIES_IN_SNAPSHOT: usize = 256;
pub const MAX_RENDER_STRINGS: usize = 8;
pub const MAX_RENDER_STRING_LENGTH: usize = 32;

pub const PITCH: usize = 0;
pub const YAW: usize = 1;
pub const ROLL: usize = 2;

// q_shared.h
pub const CS_SERVERINFO: usize = 0;
// bg_public.h
pub const DEFAULT_VIEWHEIGHT: i32 = 26;
pub const ET_PLAYER: i32 = 1;
pub const ET_MOVER: i32 = 4;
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

/// snapshot_t (cg_public.h), 53772 bytes. The engine writes the whole
/// struct through trap_GetSnapshot; two of these live in guest state,
/// which is why the state is boxed (see lib.rs).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Snapshot {
    pub snap_flags: i32,
    pub ping: i32,
    pub server_time: i32,
    pub areamask: [u8; MAX_MAP_AREA_BYTES],
    pub ps: PlayerState,
    pub num_entities: i32,
    pub entities: [EntityState; MAX_ENTITIES_IN_SNAPSHOT],
    pub num_server_commands: i32,
    pub server_command_sequence: i32,
}

impl Default for Snapshot {
    fn default() -> Self {
        // SAFETY: every field is an integer, float, or array of them;
        // all-zero is the C static-initialization value.
        unsafe { core::mem::zeroed() }
    }
}

/// gameState_t (q_shared.h), 20100 bytes: configstring offsets into
/// the string pool that follows them.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GameState {
    pub string_offsets: [i32; MAX_CONFIGSTRINGS],
    pub string_data: [u8; MAX_GAMESTATE_CHARS],
    pub data_count: i32,
}

impl Default for GameState {
    fn default() -> Self {
        // SAFETY: plain integer/byte fields; all-zero is valid.
        unsafe { core::mem::zeroed() }
    }
}

/// glconfig_t (tr_types.h), 11332 bytes. Only vid_width/vid_height
/// are read by this module; the rest is layout ballast the engine
/// writes through trap_GetGlconfig.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Glconfig {
    pub renderer_string: [u8; MAX_STRING_CHARS],
    pub vendor_string: [u8; MAX_STRING_CHARS],
    pub version_string: [u8; MAX_STRING_CHARS],
    pub extensions_string: [u8; BIG_INFO_STRING],
    pub max_texture_size: i32,
    pub num_texture_units: i32,
    pub color_bits: i32,
    pub depth_bits: i32,
    pub stencil_bits: i32,
    pub driver_type: i32,
    pub hardware_type: i32,
    pub device_supports_gamma: i32,
    pub texture_compression: i32,
    pub texture_env_add_available: i32,
    pub vid_width: i32,
    pub vid_height: i32,
    pub window_aspect: f32,
    pub display_frequency: i32,
    pub is_fullscreen: i32,
    pub stereo_enabled: i32,
    pub smp_active: i32,
}

impl Default for Glconfig {
    fn default() -> Self {
        // SAFETY: plain integer/float/byte fields; all-zero is valid.
        unsafe { core::mem::zeroed() }
    }
}

/// refEntity_t (tr_types.h), 140 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RefEntity {
    pub re_type: i32,
    pub renderfx: i32,
    pub h_model: i32,
    pub lighting_origin: Vec3,
    pub shadow_plane: f32,
    pub axis: [Vec3; 3],
    pub non_normalized_axes: i32,
    pub origin: Vec3,
    pub frame: i32,
    pub oldorigin: Vec3,
    pub oldframe: i32,
    pub backlerp: f32,
    pub skin_num: i32,
    pub custom_skin: i32,
    pub custom_shader: i32,
    pub shader_rgba: [u8; 4],
    pub shader_tex_coord: [f32; 2],
    pub shader_time: f32,
    pub radius: f32,
    pub rotation: f32,
}

/// refdef_t (tr_types.h), 368 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Refdef {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub fov_x: f32,
    pub fov_y: f32,
    pub vieworg: Vec3,
    pub viewaxis: [Vec3; 3],
    pub time: i32,
    pub rdflags: i32,
    pub areamask: [u8; MAX_MAP_AREA_BYTES],
    pub text: [[u8; MAX_RENDER_STRING_LENGTH]; MAX_RENDER_STRINGS],
}

/// orientation_t (q_shared.h), 48 bytes: a model tag's origin/axis.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Orientation {
    pub origin: Vec3,
    pub axis: [Vec3; 3],
}

const _: () = {
    assert!(core::mem::size_of::<Trajectory>() == 36);
    assert!(core::mem::size_of::<EntityState>() == 208);
    assert!(core::mem::size_of::<PlayerState>() == 468);
    assert!(core::mem::size_of::<UserCmd>() == 24);
    assert!(core::mem::size_of::<Snapshot>() == 53772);
    assert!(core::mem::size_of::<GameState>() == 20100);
    assert!(core::mem::size_of::<Glconfig>() == 11332);
    assert!(core::mem::size_of::<RefEntity>() == 140);
    assert!(core::mem::size_of::<Refdef>() == 368);
    assert!(core::mem::size_of::<Orientation>() == 48);
    assert!(core::mem::offset_of!(EntityState, origin) == 92);
    assert!(core::mem::offset_of!(EntityState, modelindex) == 160);
    assert!(core::mem::offset_of!(PlayerState, origin) == 20);
    assert!(core::mem::offset_of!(PlayerState, viewangles) == 152);
    assert!(core::mem::offset_of!(Snapshot, areamask) == 12);
    assert!(core::mem::offset_of!(Snapshot, ps) == 44);
    assert!(core::mem::offset_of!(Snapshot, num_entities) == 512);
    assert!(core::mem::offset_of!(Snapshot, entities) == 516);
    assert!(core::mem::offset_of!(Snapshot, server_command_sequence) == 53768);
    assert!(core::mem::offset_of!(GameState, string_data) == 4096);
    assert!(core::mem::offset_of!(GameState, data_count) == 20096);
    assert!(core::mem::offset_of!(Glconfig, vid_width) == 11304);
    assert!(core::mem::offset_of!(Glconfig, vid_height) == 11308);
    assert!(core::mem::offset_of!(RefEntity, axis) == 28);
    assert!(core::mem::offset_of!(RefEntity, origin) == 68);
    assert!(core::mem::offset_of!(RefEntity, frame) == 80);
    assert!(core::mem::offset_of!(RefEntity, shader_rgba) == 116);
    assert!(core::mem::offset_of!(Refdef, fov_x) == 16);
    assert!(core::mem::offset_of!(Refdef, vieworg) == 24);
    assert!(core::mem::offset_of!(Refdef, viewaxis) == 36);
    assert!(core::mem::offset_of!(Refdef, time) == 72);
    assert!(core::mem::offset_of!(Refdef, areamask) == 80);
    assert!(core::mem::offset_of!(Orientation, axis) == 12);
};
