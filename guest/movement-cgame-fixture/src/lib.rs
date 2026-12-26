//! Cgame-side adapter fixture for `qvm-movement`.
//!
//! This is not a cgame module. It is the smallest guest that wires
//! the shared movement crate to the cgame trap family the way a
//! predicting cgame would: generated cgame bindings, a clip-entity
//! list built the way snapshot code would build it (cube brush
//! model via `trap_CM_InlineModel`, authored origin, contents all
//! bits), and `pmove` over a scripted usercmd sequence. The guest
//! check drives it through a CM trap sink over the same AABB world
//! as the host parity test and asserts the final playerState
//! checksum matches the host game-adapter and cgame-adapter runs
//! bit for bit. That closes the loop the host test cannot: the
//! adapter compiles into a real cgame-family QVM, links against
//! the generated cgame syscall table, and predicts identically.
//!
//! Script: spawn at (-160, 0, 33) with no ground, 200 usercmds at
//! 50 msec, full forward, yaw zero. The player falls to the floor
//! and clips against the cube face at x = -47. No push hook:
//! prediction clips, the game shoves, snapshots correct. See the
//! qvm-movement ledger.

#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use core::ffi::c_char;
use qvm_movement::cgame_adapter::{CgameTraps, CgameWorld, ClipEntity};
use qvm_movement::{
    MoveConfig, PlayerState, Pmove, Trace, UserCmd, ENTITYNUM_NONE, MASK_PLAYERSOLID,
};

#[path = "../../../harness/checks/qvm-traps/generated/cgame_traps.rs"]
mod traps;

qvm_runtime::arena_allocator!(64 * 1024);
qvm_runtime::panic_handler!();
qvm_runtime::guest_state!(PlayerState);

/// Wire the generated cgame trap bindings into the movement
/// adapter. The casts replace the bindings' opaque struct aliases
/// with qvm-movement's repr(C) Trace, same layout. Note the CM
/// trace argument order (start, end, mins, maxs) differs from the
/// game family's; the adapter owns that difference.
fn cgame_traps() -> CgameTraps {
    use qvm_movement::cgame_adapter as ca;
    unsafe {
        CgameTraps {
            box_trace: core::mem::transmute::<
                unsafe extern "C" fn(
                    *mut traps::Trace,
                    *const f32,
                    *const f32,
                    *const f32,
                    *const f32,
                    i32,
                    i32,
                ),
                ca::BoxTraceFn,
            >(traps::trap_CM_BoxTrace),
            transformed_box_trace: core::mem::transmute::<
                unsafe extern "C" fn(
                    *mut traps::Trace,
                    *const f32,
                    *const f32,
                    *const f32,
                    *const f32,
                    i32,
                    i32,
                    *const f32,
                    *const f32,
                ),
                ca::TransformedBoxTraceFn,
            >(traps::trap_CM_TransformedBoxTrace),
            point_contents: traps::trap_CM_PointContents,
            transformed_point_contents: traps::trap_CM_TransformedPointContents,
            snap_vector: traps::trap_SnapVector,
        }
    }
}

fn run_prediction(ps: &mut PlayerState) -> i32 {
    *ps = PlayerState {
        command_time: 1000,
        origin: [-160.0, 0.0, 33.0],
        ground_entity_num: ENTITYNUM_NONE,
        gravity: 800,
        speed: 320,
        viewheight: 26,
        ..PlayerState::default()
    };

    // The solid-entity list a cgame builds from the snapshot: the
    // cube is entity 64, brush model *1, at its authored origin.
    let cube_model = unsafe { traps::trap_CM_InlineModel(1) };
    let entities: Vec<ClipEntity> = alloc::vec![ClipEntity {
        entity_num: 64,
        model: cube_model,
        origin: [0.0, 0.0, 32.0],
        angles: [0.0; 3],
        contents: -1,
    }];
    let mut world = CgameWorld {
        traps: cgame_traps(),
        entities: &entities,
    };

    for i in 1..=200 {
        let cmd = UserCmd {
            server_time: 1000 + 50 * i,
            forwardmove: 127,
            ..UserCmd::default()
        };
        qvm_movement::update_view_angles(ps, &cmd);
        let mut pm = Pmove {
            ps,
            cmd,
            tracemask: MASK_PLAYERSOLID,
            pass_entity_num: 0,
            config: MoveConfig::PUSHCUBE,
            trig: qvm_movement::PolynomialTrig,
            world: &mut world,
        };
        qvm_movement::pmove(&mut pm);
    }

    let message = b"movement-cgame-fixture: prediction done\n\0";
    unsafe { traps::trap_Print(message.as_ptr() as *const c_char) };
    ps_checksum(ps) as i32
}

/// FNV-1a over the movement-relevant playerState words. The host
/// parity test computes the same checksum over the same script;
/// the guest check asserts they match.
fn ps_checksum(ps: &PlayerState) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    let mut mix = |word: u32| {
        hash ^= word;
        hash = hash.wrapping_mul(0x0100_0193);
    };
    for i in 0..3 {
        mix(ps.origin[i].to_bits());
    }
    for i in 0..3 {
        mix(ps.velocity[i].to_bits());
    }
    mix(ps.ground_entity_num as u32);
    mix(ps.command_time as u32);
    hash
}

// Keep Trace referenced so the layout assertion in qvm-movement is
// part of this guest's build, not just the host test's.
const _: () = assert!(core::mem::size_of::<Trace>() == 56);

qvm_runtime::vm_main!(|args: &[i32; 13]| {
    qvm_runtime::dispatch(
        args,
        &STATE,
        |slot, _| { slot.write(PlayerState::default()); },
        |ps: &mut PlayerState, args| match args[0] {
            0 => run_prediction(ps),
            _ => -1,
        },
        |_| -1,
    )
});
