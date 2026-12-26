//! Shared types crossing the cgame trap boundary: the M4 generated
//! shared types, harvested from the C headers with size and offset
//! assertions proven against them, included by path the same way
//! `lib.rs` includes the generated cgame trap bindings. Constants
//! below stay hand-defined (limits, indices, export numbers, each
//! naming its source header); `Orientation` stays hand-defined
//! because orientation_t is not yet in the shared-type registry.

#[path = "../../../harness/checks/qvm-traps/generated/shared_types.rs"]
mod generated;

pub use generated::{
    EntityState, GameState, Glconfig, PlayerState, RefEntity, Refdef, Snapshot, Trajectory, Vec3,
};

/// This crate's spelling of the generated `usercmd_t` type.
pub type UserCmd = generated::Usercmd;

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
