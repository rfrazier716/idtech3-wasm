//! Generated shared struct types. Do not edit by hand.
//! Field definitions: the C header named on each type, harvested
//! by harness/checks/qvm-traps/gen_trap_table.py. Registry and
//! pinned sizes: trap_signatures.json (shared_types section).
//! Regenerate: python3 harness/checks/qvm-traps/gen_trap_table.py
//!
//! Field lists are harvested from the C header named on each
//! type; that header is the one definition and the registry in
//! trap_signatures.json pins the size and key offsets. Field
//! names are the snake_case of the C names (the C field `type`
//! is `type_` here). Enum, handle, and qboolean fields are i32
//! with the C type kept as a comment; char buffers are c_char.
//! Every field is plain numeric data, so Default is all zero
//! bytes. Sizes and every field offset are asserted below and
//! proven against the real C headers by shared_types_assert.c.

#![allow(dead_code)]

pub type Vec3 = [f32; 3];

/// trajectory_t (engine/code/qcommon/q_shared.h), 36 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Trajectory {
    pub tr_type: i32, // trType_t
    pub tr_time: i32,
    pub tr_duration: i32,
    pub tr_base: Vec3, // vec3_t
    pub tr_delta: Vec3, // vec3_t
}

impl Default for Trajectory {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<Trajectory>() == 36);
    assert!(core::mem::align_of::<Trajectory>() == 4);
    assert!(core::mem::offset_of!(Trajectory, tr_type) == 0);
    assert!(core::mem::offset_of!(Trajectory, tr_time) == 4);
    assert!(core::mem::offset_of!(Trajectory, tr_duration) == 8);
    assert!(core::mem::offset_of!(Trajectory, tr_base) == 12);
    assert!(core::mem::offset_of!(Trajectory, tr_delta) == 24);
};

/// cplane_t (engine/code/qcommon/q_shared.h), 20 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Cplane {
    pub normal: Vec3, // vec3_t
    pub dist: f32,
    pub type_: u8,
    pub signbits: u8,
    pub pad: [u8; 2],
}

impl Default for Cplane {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<Cplane>() == 20);
    assert!(core::mem::align_of::<Cplane>() == 4);
    assert!(core::mem::offset_of!(Cplane, normal) == 0);
    assert!(core::mem::offset_of!(Cplane, dist) == 12);
    assert!(core::mem::offset_of!(Cplane, type_) == 16);
    assert!(core::mem::offset_of!(Cplane, signbits) == 17);
    assert!(core::mem::offset_of!(Cplane, pad) == 18);
};

/// entityState_t (engine/code/qcommon/q_shared.h), 208 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct EntityState {
    pub number: i32,
    pub e_type: i32,
    pub e_flags: i32,
    pub pos: Trajectory, // trajectory_t
    pub apos: Trajectory, // trajectory_t
    pub time: i32,
    pub time2: i32,
    pub origin: Vec3, // vec3_t
    pub origin2: Vec3, // vec3_t
    pub angles: Vec3, // vec3_t
    pub angles2: Vec3, // vec3_t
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

impl Default for EntityState {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<EntityState>() == 208);
    assert!(core::mem::align_of::<EntityState>() == 4);
    assert!(core::mem::offset_of!(EntityState, number) == 0);
    assert!(core::mem::offset_of!(EntityState, e_type) == 4);
    assert!(core::mem::offset_of!(EntityState, e_flags) == 8);
    assert!(core::mem::offset_of!(EntityState, pos) == 12);
    assert!(core::mem::offset_of!(EntityState, apos) == 48);
    assert!(core::mem::offset_of!(EntityState, time) == 84);
    assert!(core::mem::offset_of!(EntityState, time2) == 88);
    assert!(core::mem::offset_of!(EntityState, origin) == 92);
    assert!(core::mem::offset_of!(EntityState, origin2) == 104);
    assert!(core::mem::offset_of!(EntityState, angles) == 116);
    assert!(core::mem::offset_of!(EntityState, angles2) == 128);
    assert!(core::mem::offset_of!(EntityState, other_entity_num) == 140);
    assert!(core::mem::offset_of!(EntityState, other_entity_num2) == 144);
    assert!(core::mem::offset_of!(EntityState, ground_entity_num) == 148);
    assert!(core::mem::offset_of!(EntityState, constant_light) == 152);
    assert!(core::mem::offset_of!(EntityState, loop_sound) == 156);
    assert!(core::mem::offset_of!(EntityState, modelindex) == 160);
    assert!(core::mem::offset_of!(EntityState, modelindex2) == 164);
    assert!(core::mem::offset_of!(EntityState, client_num) == 168);
    assert!(core::mem::offset_of!(EntityState, frame) == 172);
    assert!(core::mem::offset_of!(EntityState, solid) == 176);
    assert!(core::mem::offset_of!(EntityState, event) == 180);
    assert!(core::mem::offset_of!(EntityState, event_parm) == 184);
    assert!(core::mem::offset_of!(EntityState, powerups) == 188);
    assert!(core::mem::offset_of!(EntityState, weapon) == 192);
    assert!(core::mem::offset_of!(EntityState, legs_anim) == 196);
    assert!(core::mem::offset_of!(EntityState, torso_anim) == 200);
    assert!(core::mem::offset_of!(EntityState, generic1) == 204);
};

/// playerState_t (engine/code/qcommon/q_shared.h), 468 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlayerState {
    pub command_time: i32,
    pub pm_type: i32,
    pub bob_cycle: i32,
    pub pm_flags: i32,
    pub pm_time: i32,
    pub origin: Vec3, // vec3_t
    pub velocity: Vec3, // vec3_t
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
    pub grapple_point: Vec3, // vec3_t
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
    pub viewangles: Vec3, // vec3_t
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

impl Default for PlayerState {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<PlayerState>() == 468);
    assert!(core::mem::align_of::<PlayerState>() == 4);
    assert!(core::mem::offset_of!(PlayerState, command_time) == 0);
    assert!(core::mem::offset_of!(PlayerState, pm_type) == 4);
    assert!(core::mem::offset_of!(PlayerState, bob_cycle) == 8);
    assert!(core::mem::offset_of!(PlayerState, pm_flags) == 12);
    assert!(core::mem::offset_of!(PlayerState, pm_time) == 16);
    assert!(core::mem::offset_of!(PlayerState, origin) == 20);
    assert!(core::mem::offset_of!(PlayerState, velocity) == 32);
    assert!(core::mem::offset_of!(PlayerState, weapon_time) == 44);
    assert!(core::mem::offset_of!(PlayerState, gravity) == 48);
    assert!(core::mem::offset_of!(PlayerState, speed) == 52);
    assert!(core::mem::offset_of!(PlayerState, delta_angles) == 56);
    assert!(core::mem::offset_of!(PlayerState, ground_entity_num) == 68);
    assert!(core::mem::offset_of!(PlayerState, legs_timer) == 72);
    assert!(core::mem::offset_of!(PlayerState, legs_anim) == 76);
    assert!(core::mem::offset_of!(PlayerState, torso_timer) == 80);
    assert!(core::mem::offset_of!(PlayerState, torso_anim) == 84);
    assert!(core::mem::offset_of!(PlayerState, movement_dir) == 88);
    assert!(core::mem::offset_of!(PlayerState, grapple_point) == 92);
    assert!(core::mem::offset_of!(PlayerState, e_flags) == 104);
    assert!(core::mem::offset_of!(PlayerState, event_sequence) == 108);
    assert!(core::mem::offset_of!(PlayerState, events) == 112);
    assert!(core::mem::offset_of!(PlayerState, event_parms) == 120);
    assert!(core::mem::offset_of!(PlayerState, external_event) == 128);
    assert!(core::mem::offset_of!(PlayerState, external_event_parm) == 132);
    assert!(core::mem::offset_of!(PlayerState, external_event_time) == 136);
    assert!(core::mem::offset_of!(PlayerState, client_num) == 140);
    assert!(core::mem::offset_of!(PlayerState, weapon) == 144);
    assert!(core::mem::offset_of!(PlayerState, weaponstate) == 148);
    assert!(core::mem::offset_of!(PlayerState, viewangles) == 152);
    assert!(core::mem::offset_of!(PlayerState, viewheight) == 164);
    assert!(core::mem::offset_of!(PlayerState, damage_event) == 168);
    assert!(core::mem::offset_of!(PlayerState, damage_yaw) == 172);
    assert!(core::mem::offset_of!(PlayerState, damage_pitch) == 176);
    assert!(core::mem::offset_of!(PlayerState, damage_count) == 180);
    assert!(core::mem::offset_of!(PlayerState, stats) == 184);
    assert!(core::mem::offset_of!(PlayerState, persistant) == 248);
    assert!(core::mem::offset_of!(PlayerState, powerups) == 312);
    assert!(core::mem::offset_of!(PlayerState, ammo) == 376);
    assert!(core::mem::offset_of!(PlayerState, generic1) == 440);
    assert!(core::mem::offset_of!(PlayerState, loop_sound) == 444);
    assert!(core::mem::offset_of!(PlayerState, jumppad_ent) == 448);
    assert!(core::mem::offset_of!(PlayerState, ping) == 452);
    assert!(core::mem::offset_of!(PlayerState, pmove_framecount) == 456);
    assert!(core::mem::offset_of!(PlayerState, jumppad_frame) == 460);
    assert!(core::mem::offset_of!(PlayerState, entity_event_sequence) == 464);
};

/// usercmd_t (engine/code/qcommon/q_shared.h), 24 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Usercmd {
    pub server_time: i32,
    pub angles: [i32; 3],
    pub buttons: i32,
    pub weapon: u8,
    pub forwardmove: i8,
    pub rightmove: i8,
    pub upmove: i8,
}

impl Default for Usercmd {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<Usercmd>() == 24);
    assert!(core::mem::align_of::<Usercmd>() == 4);
    assert!(core::mem::offset_of!(Usercmd, server_time) == 0);
    assert!(core::mem::offset_of!(Usercmd, angles) == 4);
    assert!(core::mem::offset_of!(Usercmd, buttons) == 16);
    assert!(core::mem::offset_of!(Usercmd, weapon) == 20);
    assert!(core::mem::offset_of!(Usercmd, forwardmove) == 21);
    assert!(core::mem::offset_of!(Usercmd, rightmove) == 22);
    assert!(core::mem::offset_of!(Usercmd, upmove) == 23);
};

/// trace_t (engine/code/qcommon/q_shared.h), 56 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Trace {
    pub allsolid: i32, // qboolean
    pub startsolid: i32, // qboolean
    pub fraction: f32,
    pub endpos: Vec3, // vec3_t
    pub plane: Cplane, // cplane_t
    pub surface_flags: i32,
    pub contents: i32,
    pub entity_num: i32,
}

impl Default for Trace {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<Trace>() == 56);
    assert!(core::mem::align_of::<Trace>() == 4);
    assert!(core::mem::offset_of!(Trace, allsolid) == 0);
    assert!(core::mem::offset_of!(Trace, startsolid) == 4);
    assert!(core::mem::offset_of!(Trace, fraction) == 8);
    assert!(core::mem::offset_of!(Trace, endpos) == 12);
    assert!(core::mem::offset_of!(Trace, plane) == 24);
    assert!(core::mem::offset_of!(Trace, surface_flags) == 44);
    assert!(core::mem::offset_of!(Trace, contents) == 48);
    assert!(core::mem::offset_of!(Trace, entity_num) == 52);
};

/// vmCvar_t (engine/code/qcommon/q_shared.h), 272 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct VmCvar {
    pub handle: i32, // cvarHandle_t
    pub modification_count: i32,
    pub value: f32,
    pub integer: i32,
    pub string: [core::ffi::c_char; 256],
}

impl Default for VmCvar {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<VmCvar>() == 272);
    assert!(core::mem::align_of::<VmCvar>() == 4);
    assert!(core::mem::offset_of!(VmCvar, handle) == 0);
    assert!(core::mem::offset_of!(VmCvar, modification_count) == 4);
    assert!(core::mem::offset_of!(VmCvar, value) == 8);
    assert!(core::mem::offset_of!(VmCvar, integer) == 12);
    assert!(core::mem::offset_of!(VmCvar, string) == 16);
};

/// gameState_t (engine/code/qcommon/q_shared.h), 20100 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GameState {
    pub string_offsets: [i32; 1024],
    pub string_data: [core::ffi::c_char; 16000],
    pub data_count: i32,
}

impl Default for GameState {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<GameState>() == 20100);
    assert!(core::mem::align_of::<GameState>() == 4);
    assert!(core::mem::offset_of!(GameState, string_offsets) == 0);
    assert!(core::mem::offset_of!(GameState, string_data) == 4096);
    assert!(core::mem::offset_of!(GameState, data_count) == 20096);
};

/// pc_token_t (engine/code/qcommon/q_shared.h), 1040 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PcToken {
    pub type_: i32,
    pub subtype: i32,
    pub intvalue: i32,
    pub floatvalue: f32,
    pub string: [core::ffi::c_char; 1024],
}

impl Default for PcToken {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<PcToken>() == 1040);
    assert!(core::mem::align_of::<PcToken>() == 4);
    assert!(core::mem::offset_of!(PcToken, type_) == 0);
    assert!(core::mem::offset_of!(PcToken, subtype) == 4);
    assert!(core::mem::offset_of!(PcToken, intvalue) == 8);
    assert!(core::mem::offset_of!(PcToken, floatvalue) == 12);
    assert!(core::mem::offset_of!(PcToken, string) == 16);
};

/// entityShared_t (engine/code/game/g_public.h), 308 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct EntityShared {
    pub unused: EntityState, // entityState_t
    pub linked: i32, // qboolean
    pub linkcount: i32,
    pub sv_flags: i32,
    pub single_client: i32,
    pub bmodel: i32, // qboolean
    pub mins: Vec3, // vec3_t
    pub maxs: Vec3, // vec3_t
    pub contents: i32,
    pub absmin: Vec3, // vec3_t
    pub absmax: Vec3, // vec3_t
    pub current_origin: Vec3, // vec3_t
    pub current_angles: Vec3, // vec3_t
    pub owner_num: i32,
}

impl Default for EntityShared {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<EntityShared>() == 308);
    assert!(core::mem::align_of::<EntityShared>() == 4);
    assert!(core::mem::offset_of!(EntityShared, unused) == 0);
    assert!(core::mem::offset_of!(EntityShared, linked) == 208);
    assert!(core::mem::offset_of!(EntityShared, linkcount) == 212);
    assert!(core::mem::offset_of!(EntityShared, sv_flags) == 216);
    assert!(core::mem::offset_of!(EntityShared, single_client) == 220);
    assert!(core::mem::offset_of!(EntityShared, bmodel) == 224);
    assert!(core::mem::offset_of!(EntityShared, mins) == 228);
    assert!(core::mem::offset_of!(EntityShared, maxs) == 240);
    assert!(core::mem::offset_of!(EntityShared, contents) == 252);
    assert!(core::mem::offset_of!(EntityShared, absmin) == 256);
    assert!(core::mem::offset_of!(EntityShared, absmax) == 268);
    assert!(core::mem::offset_of!(EntityShared, current_origin) == 280);
    assert!(core::mem::offset_of!(EntityShared, current_angles) == 292);
    assert!(core::mem::offset_of!(EntityShared, owner_num) == 304);
};

/// sharedEntity_t (engine/code/game/g_public.h), 516 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SharedEntity {
    pub s: EntityState, // entityState_t
    pub r: EntityShared, // entityShared_t
}

impl Default for SharedEntity {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<SharedEntity>() == 516);
    assert!(core::mem::align_of::<SharedEntity>() == 4);
    assert!(core::mem::offset_of!(SharedEntity, s) == 0);
    assert!(core::mem::offset_of!(SharedEntity, r) == 208);
};

/// snapshot_t (engine/code/cgame/cg_public.h), 53772 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Snapshot {
    pub snap_flags: i32,
    pub ping: i32,
    pub server_time: i32,
    pub areamask: [u8; 32],
    pub ps: PlayerState, // playerState_t
    pub num_entities: i32,
    pub entities: [EntityState; 256], // entityState_t
    pub num_server_commands: i32,
    pub server_command_sequence: i32,
}

impl Default for Snapshot {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<Snapshot>() == 53772);
    assert!(core::mem::align_of::<Snapshot>() == 4);
    assert!(core::mem::offset_of!(Snapshot, snap_flags) == 0);
    assert!(core::mem::offset_of!(Snapshot, ping) == 4);
    assert!(core::mem::offset_of!(Snapshot, server_time) == 8);
    assert!(core::mem::offset_of!(Snapshot, areamask) == 12);
    assert!(core::mem::offset_of!(Snapshot, ps) == 44);
    assert!(core::mem::offset_of!(Snapshot, num_entities) == 512);
    assert!(core::mem::offset_of!(Snapshot, entities) == 516);
    assert!(core::mem::offset_of!(Snapshot, num_server_commands) == 53764);
    assert!(core::mem::offset_of!(Snapshot, server_command_sequence) == 53768);
};

/// glconfig_t (engine/code/renderercommon/tr_types.h), 11332 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Glconfig {
    pub renderer_string: [core::ffi::c_char; 1024],
    pub vendor_string: [core::ffi::c_char; 1024],
    pub version_string: [core::ffi::c_char; 1024],
    pub extensions_string: [core::ffi::c_char; 8192],
    pub max_texture_size: i32,
    pub num_texture_units: i32,
    pub color_bits: i32,
    pub depth_bits: i32,
    pub stencil_bits: i32,
    pub driver_type: i32, // glDriverType_t
    pub hardware_type: i32, // glHardwareType_t
    pub device_supports_gamma: i32, // qboolean
    pub texture_compression: i32, // textureCompression_t
    pub texture_env_add_available: i32, // qboolean
    pub vid_width: i32,
    pub vid_height: i32,
    pub window_aspect: f32,
    pub display_frequency: i32,
    pub is_fullscreen: i32, // qboolean
    pub stereo_enabled: i32, // qboolean
    pub smp_active: i32, // qboolean
}

impl Default for Glconfig {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<Glconfig>() == 11332);
    assert!(core::mem::align_of::<Glconfig>() == 4);
    assert!(core::mem::offset_of!(Glconfig, renderer_string) == 0);
    assert!(core::mem::offset_of!(Glconfig, vendor_string) == 1024);
    assert!(core::mem::offset_of!(Glconfig, version_string) == 2048);
    assert!(core::mem::offset_of!(Glconfig, extensions_string) == 3072);
    assert!(core::mem::offset_of!(Glconfig, max_texture_size) == 11264);
    assert!(core::mem::offset_of!(Glconfig, num_texture_units) == 11268);
    assert!(core::mem::offset_of!(Glconfig, color_bits) == 11272);
    assert!(core::mem::offset_of!(Glconfig, depth_bits) == 11276);
    assert!(core::mem::offset_of!(Glconfig, stencil_bits) == 11280);
    assert!(core::mem::offset_of!(Glconfig, driver_type) == 11284);
    assert!(core::mem::offset_of!(Glconfig, hardware_type) == 11288);
    assert!(core::mem::offset_of!(Glconfig, device_supports_gamma) == 11292);
    assert!(core::mem::offset_of!(Glconfig, texture_compression) == 11296);
    assert!(core::mem::offset_of!(Glconfig, texture_env_add_available) == 11300);
    assert!(core::mem::offset_of!(Glconfig, vid_width) == 11304);
    assert!(core::mem::offset_of!(Glconfig, vid_height) == 11308);
    assert!(core::mem::offset_of!(Glconfig, window_aspect) == 11312);
    assert!(core::mem::offset_of!(Glconfig, display_frequency) == 11316);
    assert!(core::mem::offset_of!(Glconfig, is_fullscreen) == 11320);
    assert!(core::mem::offset_of!(Glconfig, stereo_enabled) == 11324);
    assert!(core::mem::offset_of!(Glconfig, smp_active) == 11328);
};

/// refEntity_t (engine/code/renderercommon/tr_types.h), 140 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RefEntity {
    pub re_type: i32, // refEntityType_t
    pub renderfx: i32,
    pub h_model: i32, // qhandle_t
    pub lighting_origin: Vec3, // vec3_t
    pub shadow_plane: f32,
    pub axis: [Vec3; 3], // vec3_t
    pub non_normalized_axes: i32, // qboolean
    pub origin: [f32; 3],
    pub frame: i32,
    pub oldorigin: [f32; 3],
    pub oldframe: i32,
    pub backlerp: f32,
    pub skin_num: i32,
    pub custom_skin: i32, // qhandle_t
    pub custom_shader: i32, // qhandle_t
    pub shader_rgba: [u8; 4],
    pub shader_tex_coord: [f32; 2],
    pub shader_time: f32,
    pub radius: f32,
    pub rotation: f32,
}

impl Default for RefEntity {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<RefEntity>() == 140);
    assert!(core::mem::align_of::<RefEntity>() == 4);
    assert!(core::mem::offset_of!(RefEntity, re_type) == 0);
    assert!(core::mem::offset_of!(RefEntity, renderfx) == 4);
    assert!(core::mem::offset_of!(RefEntity, h_model) == 8);
    assert!(core::mem::offset_of!(RefEntity, lighting_origin) == 12);
    assert!(core::mem::offset_of!(RefEntity, shadow_plane) == 24);
    assert!(core::mem::offset_of!(RefEntity, axis) == 28);
    assert!(core::mem::offset_of!(RefEntity, non_normalized_axes) == 64);
    assert!(core::mem::offset_of!(RefEntity, origin) == 68);
    assert!(core::mem::offset_of!(RefEntity, frame) == 80);
    assert!(core::mem::offset_of!(RefEntity, oldorigin) == 84);
    assert!(core::mem::offset_of!(RefEntity, oldframe) == 96);
    assert!(core::mem::offset_of!(RefEntity, backlerp) == 100);
    assert!(core::mem::offset_of!(RefEntity, skin_num) == 104);
    assert!(core::mem::offset_of!(RefEntity, custom_skin) == 108);
    assert!(core::mem::offset_of!(RefEntity, custom_shader) == 112);
    assert!(core::mem::offset_of!(RefEntity, shader_rgba) == 116);
    assert!(core::mem::offset_of!(RefEntity, shader_tex_coord) == 120);
    assert!(core::mem::offset_of!(RefEntity, shader_time) == 128);
    assert!(core::mem::offset_of!(RefEntity, radius) == 132);
    assert!(core::mem::offset_of!(RefEntity, rotation) == 136);
};

/// refdef_t (engine/code/renderercommon/tr_types.h), 368 bytes, full field coverage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Refdef {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub fov_x: f32,
    pub fov_y: f32,
    pub vieworg: Vec3, // vec3_t
    pub viewaxis: [Vec3; 3], // vec3_t
    pub time: i32,
    pub rdflags: i32,
    pub areamask: [u8; 32],
    pub text: [[core::ffi::c_char; 32]; 8],
}

impl Default for Refdef {
    fn default() -> Self {
        // SAFETY: every field is plain numeric data
        // (integers, floats, arrays, nested shared
        // types), so all zero bytes is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = {
    assert!(core::mem::size_of::<Refdef>() == 368);
    assert!(core::mem::align_of::<Refdef>() == 4);
    assert!(core::mem::offset_of!(Refdef, x) == 0);
    assert!(core::mem::offset_of!(Refdef, y) == 4);
    assert!(core::mem::offset_of!(Refdef, width) == 8);
    assert!(core::mem::offset_of!(Refdef, height) == 12);
    assert!(core::mem::offset_of!(Refdef, fov_x) == 16);
    assert!(core::mem::offset_of!(Refdef, fov_y) == 20);
    assert!(core::mem::offset_of!(Refdef, vieworg) == 24);
    assert!(core::mem::offset_of!(Refdef, viewaxis) == 36);
    assert!(core::mem::offset_of!(Refdef, time) == 72);
    assert!(core::mem::offset_of!(Refdef, rdflags) == 76);
    assert!(core::mem::offset_of!(Refdef, areamask) == 80);
    assert!(core::mem::offset_of!(Refdef, text) == 112);
};
