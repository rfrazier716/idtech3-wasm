//! The game's line of sight, called by `engine/code/server/sv_game.c`
//! (`SV_inPVS`, `SV_inPVSIgnorePortals`). Rust answers from the loaded map;
//! C raises the stock `Com_Error` for a refusal and adds the tree lookups
//! to its collision counters.
use server::{Blind, Doors, glance};

use crate::collision::{World, read_vec3};

/// No map: C raises `CM_LeafCluster: bad number`.
const NO_MAP: i32 = -1;
/// A leaf names an area the map lacks: C raises `area >= cm.numAreas`.
const AREA_OUT_OF_RANGE: i32 = -2;

/// 1 when `target` may be seen from `eye`, 0 when not, or a negative
/// refusal. `doors` non-zero: closed area portals block (`SV_inPVS`).
/// `lookups` receives the tree lookups made.
///
/// # Safety
/// `world` came from `idt3_rs_cm_new`; `eye` and `target` are three
/// readable floats each; `lookups` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_sees(
    world: *const World,
    eye: *const f32,
    target: *const f32,
    doors: i32,
    no_areas: i32,
    lookups: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_SEES);
    let world = unsafe { &*world };
    let (eye, target) = unsafe { (read_vec3(eye), read_vec3(target)) };
    let doors = if doors != 0 {
        Doors::Block
    } else {
        Doors::Ignored
    };
    match glance(&world.space, eye, target, doors, no_areas != 0) {
        Ok(g) => {
            unsafe { lookups.write(g.lookups as i32) };
            i32::from(g.seen)
        }
        Err(Blind::NoMap) => NO_MAP,
        Err(Blind::AreaOutOfRange) => AREA_OUT_OF_RANGE,
    }
}
