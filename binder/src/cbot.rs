//! The cbot crossing, called by `engine/code/client/cl_cbot.c`.
//!
//! Two entries: map navigation bytes in on map change, then
//! copied client facts in, one usercmd intent out per frame. The
//! host lives in the console `Engine`; the collision world is the
//! existing opaque handle `cm_rust.c` holds, lent for the call. No
//! decisions live here: marshaling only, per binder rules. M7.3
//! interlace re-rooted the intent onto the Rust client host
//! (`ClientCore::queue_injected_usercmd`, queued from
//! `cl_rust.c` CL_Frame); this crossing and the C shim remain
//! profiling-only until the instrument is removed (Phase 9).
use core::mem::offset_of;
use core::slice;

use collision::Rules;
use runtime::cbot_host::{
    CbotFault, CbotFrame, CbotSettings, ConfigFacts, EntityFacts, PlayerFacts,
};

use crate::collision::World;
use crate::console::Engine as ConsoleEngine;

unsafe extern "C" {
    safe fn sin(x: f64) -> f64;
    safe fn cos(x: f64) -> f64;
}

fn trig(x: f64) -> (f64, f64) {
    (sin(x), cos(x))
}

/// `idt3_cbot_facts_t` in `cl_cbot.h`. Pointers are valid only
/// during the call and owned by the C shim's frame.
#[repr(C)]
pub struct CFacts {
    enabled: i32,
    debug: i32,
    fault: i32,
    seed_setting: i32,
    harness_seed: i32,
    active: i32,
    server_time: i32,
    snapshot_time: i32,
    server_id: i32,
    no_curves: i32,
    point_curve_clip: i32,
    record_debug: i32,
    map_name: *const u8,
    map_name_len: i32,
    items_present: *const u8,
    items_present_len: i32,
    flag_status: *const u8,
    flag_status_len: i32,
    scores: [i32; 2],
    warmup_time: i32,
    intermission: i32,
    me: PlayerFacts,
    entities: *const EntityFacts,
    entity_count: i32,
}

/// `idt3_cbot_answer_t` in `cl_cbot.h`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CAnswer {
    has_intent: i32,
    reset: i32,
    fault_bypass: i32,
    seed_lo: u32,
    seed_hi: u32,
    decides: u32,
    intents: u32,
    view_angles: [f32; 3],
    buttons: i32,
    weapon: i32,
    forward: i32,
    right: i32,
    up: i32,
    nav_areas_visited: u32,
    nav_areas_total: u32,
    nav_travel_mask: u32,
    nav_goal_arrivals: u32,
    /// 0 no graph, 1 routing, 2 loaded but no-nav fault.
    nav_state: i32,
    nav_goal: [f32; 3],
    nav_waypoint: [f32; 3],
    nav_route_step: u32,
    nav_route_steps: u32,
    fire_cmds: u32,
    fire_los_cmds: u32,
    aim_le2: u32,
    aim_le5: u32,
    aim_gt5: u32,
    blocked_aim: u32,
    switches_completed: u32,
    frame_target: i32,
    frame_range: f32,
    frame_aim_err: f32,
    frame_los: i32,
    frame_fire: i32,
    frame_blocked: i32,
    frame_desired: i32,
    st_goal_kind: i32,
    st_goal_entity: i32,
    st_goal_origin: [f32; 3],
    st_goal_until: i32,
    st_route_goal: [f32; 3],
    st_route_until: i32,
    st_repath_at: i32,
    st_target: i32,
    st_last_seen: i32,
    st_aim: [f32; 2],
    st_aim_error: [f32; 2],
    st_desired_until: i32,
    st_next_switch: i32,
    st_anchor: [f32; 3],
    st_anchor_at: i32,
    st_stuck_count: u32,
    st_recovery_until: i32,
    st_recovery_yaw: f32,
    st_recovery_back: i32,
    st_blacklist: u32,
    st_roam_yaw: f32,
    st_roam_pitch: f32,
    st_roam_until: i32,
    st_area: i32,
    st_visited: u32,
    st_rng_lo: u32,
}

/// `idt3_cbot_nav_answer_t` in `cl_cbot.h`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CNavAnswer {
    loaded: i32,
    areas: u32,
    goals: u32,
    /// -1 unknown, 0 mismatch (warning), 1 match.
    checksum_match: i32,
}

// Asserted in engine/code/client/cl_cbot.h as well. PlayerFacts and
// EntityFacts are runtime's plain-data definitions; the C structs
// mirror them field for field.
const _: () = assert!(size_of::<PlayerFacts>() == 212);
const _: () = assert!(offset_of!(PlayerFacts, view_angles) == 32);
const _: () = assert!(offset_of!(PlayerFacts, ammo) == 68);
const _: () = assert!(offset_of!(PlayerFacts, powerups) == 132);
const _: () = assert!(offset_of!(PlayerFacts, pm_type) == 196);
const _: () = assert!(size_of::<EntityFacts>() == 140);
const _: () = assert!(offset_of!(EntityFacts, pos) == 12);
const _: () = assert!(offset_of!(EntityFacts, apos) == 48);
const _: () = assert!(offset_of!(EntityFacts, origin) == 84);
const _: () = assert!(offset_of!(EntityFacts, model_index) == 108);
const _: () = assert!(offset_of!(EntityFacts, solid) == 116);
const _: () = assert!(offset_of!(CFacts, me) == 88);
const _: () = assert!(offset_of!(CFacts, entities) == 300);
const _: () = assert!(size_of::<CFacts>() == 308);
const _: () = assert!(offset_of!(CAnswer, view_angles) == 28);
const _: () = assert!(offset_of!(CAnswer, nav_areas_visited) == 60);
const _: () = assert!(size_of::<CAnswer>() == 304);
const _: () = assert!(size_of::<CNavAnswer>() == 16);

/// # Safety
/// `ptr` is null or points to `len` readable bytes for the call.
unsafe fn bytes<'a>(ptr: *const u8, len: i32) -> &'a [u8] {
    if ptr.is_null() || len <= 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(ptr, len as usize) }
    }
}

/// One cbot decision for the client's current frame. Returns 1 when
/// `answer` carries an intent the shim should stamp, else 0.
///
/// # Safety
/// `console` came from `idt3_rs_console_new`; `world` is the
/// collision handle `CM_RustWorld` returns; `facts` and `answer`
/// are valid for the call, and the pointers inside `facts` follow
/// the same rule.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cbot_decide(
    console: *mut ConsoleEngine,
    world: *mut World,
    facts: *const CFacts,
    answer: *mut CAnswer,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CBOT_DECIDE);
    if console.is_null() || world.is_null() || facts.is_null() || answer.is_null() {
        return 0;
    }
    let console = unsafe { &mut *console };
    let facts = unsafe { &*facts };
    let entities: &[EntityFacts] = if facts.entities.is_null() || facts.entity_count <= 0 {
        &[]
    } else {
        // A snapshot carries at most 256 entities; clamp rather
        // than trust the count across the boundary.
        let count = (facts.entity_count as usize).min(256);
        unsafe { slice::from_raw_parts(facts.entities, count) }
    };
    let settings = CbotSettings {
        enabled: facts.enabled != 0,
        seed_setting: facts.seed_setting,
        harness_seed: facts.harness_seed,
        debug: facts.debug != 0,
        fault: match facts.fault {
            1 => CbotFault::Inject,
            2 => CbotFault::Still,
            3 => CbotFault::Blind,
            4 => CbotFault::NoNav,
            _ => CbotFault::None,
        },
    };
    let frame = CbotFrame {
        active: facts.active != 0,
        server_time: facts.server_time,
        snapshot_time: facts.snapshot_time,
        map_name: unsafe { bytes(facts.map_name, facts.map_name_len) },
        server_id: facts.server_id,
        me: &facts.me,
        entities,
        config: ConfigFacts {
            items_present: unsafe { bytes(facts.items_present, facts.items_present_len) },
            flag_status: unsafe { bytes(facts.flag_status, facts.flag_status_len) },
            scores: facts.scores,
            warmup_time: facts.warmup_time,
            intermission: facts.intermission != 0,
        },
        rules: Rules {
            no_curves: facts.no_curves != 0,
            point_curve_clip: facts.point_curve_clip != 0,
            record_debug: facts.record_debug != 0,
        },
        trig,
    };
    let world = unsafe { &mut *world };
    let host = console.cbot_host_mut();
    let result = host.decide(&settings, &frame, &world.space, &mut world.scratch);
    let diagnostics = result.diagnostics;
    let mut out = CAnswer {
        has_intent: i32::from(result.intent.is_some()),
        reset: i32::from(result.reset),
        fault_bypass: i32::from(settings.fault != CbotFault::None && settings.enabled),
        seed_lo: diagnostics.seed as u32,
        seed_hi: (diagnostics.seed >> 32) as u32,
        decides: diagnostics.decides as u32,
        intents: diagnostics.intents as u32,
        nav_areas_visited: diagnostics.nav.areas_visited,
        nav_areas_total: diagnostics.nav.areas_total,
        nav_travel_mask: diagnostics.nav.travel_mask,
        nav_goal_arrivals: diagnostics.nav.goal_arrivals,
        nav_goal: diagnostics.nav.goal_origin,
        nav_waypoint: diagnostics.nav.waypoint,
        nav_route_step: diagnostics.nav.route_step,
        nav_route_steps: diagnostics.nav.route_steps,
        fire_cmds: diagnostics.combat.fire_cmds,
        fire_los_cmds: diagnostics.combat.fire_los_cmds,
        aim_le2: diagnostics.combat.aim_le2,
        aim_le5: diagnostics.combat.aim_le5,
        aim_gt5: diagnostics.combat.aim_gt5,
        blocked_aim: diagnostics.combat.blocked_aim,
        switches_completed: diagnostics.combat.switches_completed,
        frame_target: diagnostics.frame.target_client,
        frame_range: diagnostics.frame.target_range,
        frame_aim_err: diagnostics.frame.aim_error_deg,
        frame_los: i32::from(diagnostics.frame.los),
        frame_fire: i32::from(diagnostics.frame.fire),
        frame_blocked: diagnostics.frame.blocked,
        frame_desired: diagnostics.frame.desired_weapon,
        st_goal_kind: diagnostics.state.goal_kind,
        st_goal_entity: diagnostics.state.goal_entity,
        st_goal_origin: diagnostics.state.goal_origin,
        st_goal_until: diagnostics.state.goal_until,
        st_route_goal: diagnostics.state.route_goal_origin,
        st_route_until: diagnostics.state.route_until,
        st_repath_at: diagnostics.state.route_repath_at,
        st_target: diagnostics.state.target_client,
        st_last_seen: diagnostics.state.target_last_seen,
        st_aim: diagnostics.state.aim,
        st_aim_error: diagnostics.state.aim_error,
        st_desired_until: diagnostics.state.desired_until,
        st_next_switch: diagnostics.state.next_switch_at,
        st_anchor: diagnostics.state.anchor_origin,
        st_anchor_at: diagnostics.state.anchor_at,
        st_stuck_count: diagnostics.state.stuck_count,
        st_recovery_until: diagnostics.state.recovery_until,
        st_recovery_yaw: diagnostics.state.recovery_yaw,
        st_recovery_back: i32::from(diagnostics.state.recovery_back),
        st_blacklist: diagnostics.state.blacklist_count,
        st_roam_yaw: diagnostics.state.roam_yaw,
        st_roam_pitch: diagnostics.state.roam_pitch,
        st_roam_until: diagnostics.state.roam_until,
        st_area: diagnostics.state.current_area,
        st_visited: diagnostics.state.visited_count,
        st_rng_lo: diagnostics.state.rng_lo,
        nav_state: if !diagnostics.nav.loaded {
            0
        } else if diagnostics.nav.routing {
            1
        } else {
            2
        },
        ..CAnswer::default()
    };
    if let Some(intent) = result.intent {
        out.view_angles = intent.view_angles;
        out.buttons = intent.buttons;
        out.weapon = intent.weapon;
        out.forward = i32::from(intent.forward);
        out.right = i32::from(intent.right);
        out.up = i32::from(intent.up);
    }
    unsafe { *answer = out };
    out.has_intent
}

/// Offers one map's AAS bytes to the host. `aas` is null or empty
/// when the file is missing or withheld; the bot then steers as
/// slice 1. Returns 1 when a graph loaded.
///
/// # Safety
/// `console` came from `idt3_rs_console_new`; `world` is the
/// collision handle `CM_RustWorld` returns; `aas` points to
/// `aas_len` readable bytes for the call, or is null; `answer` is
/// valid for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cbot_load_map(
    console: *mut ConsoleEngine,
    world: *mut World,
    aas: *const u8,
    aas_len: i32,
    expected_checksum: i32,
    answer: *mut CNavAnswer,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CBOT_LOAD_MAP);
    if console.is_null() || world.is_null() || answer.is_null() {
        return 0;
    }
    let console = unsafe { &mut *console };
    let world = unsafe { &mut *world };
    let bytes = unsafe { bytes(aas, aas_len) };
    let load = console.cbot_host_mut().load_map(
        if bytes.is_empty() { None } else { Some(bytes) },
        &world.space,
        expected_checksum,
    );
    let out = CNavAnswer {
        loaded: i32::from(load.loaded),
        areas: load.areas,
        goals: load.goals,
        checksum_match: match load.checksum_match {
            None => -1,
            Some(true) => 1,
            Some(false) => 0,
        },
    };
    unsafe { *answer = out };
    out.loaded
}
