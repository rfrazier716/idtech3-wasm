//! Plays the game consumer: a server game that keeps a fake entity
//! store (standing in for `contracts::World` entities and links),
//! records a hull sample per player at the end of every tick, resets on
//! respawn and teleport, and fires hitscan, spread and piercing shots
//! through `with_rewound` with apply and restore closures that write
//! the store and a query that traces the store.
//!
//! The sample shape, the store and the trace are this test game's own
//! decisions, exactly as a real game's are: antilag never sees them.

// Scaffold only: every case is still a fill point, so the fakes are
// unused until the fill. The fill deletes this allow.
#![allow(dead_code)]

use core::num::NonZeroUsize;

use antilag::{
    Bounded, CorridorFilter, Cull, HistoryTable, Interpolate, RangeFilter, RewindError,
    RewindRequest, Rewound, Vec3, WithRewoundError, lerp_vec3,
};

// ---- The test game's history record (game policy, not antilag's) ----

/// What this game traces shots against: a hull at an origin. `crouched`
/// is a discrete field: interpolation takes it from the older sample.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Hull {
    origin: Vec3,
    mins: Vec3,
    maxs: Vec3,
    crouched: bool,
}

impl Interpolate for Hull {
    fn interpolate(&self, later: &Self, frac: f32) -> Self {
        Hull {
            origin: lerp_vec3(self.origin, later.origin, frac),
            mins: lerp_vec3(self.mins, later.mins, frac),
            maxs: lerp_vec3(self.maxs, later.maxs, frac),
            crouched: self.crouched,
        }
    }
}

impl Bounded for Hull {
    fn bounds(&self) -> (Vec3, Vec3) {
        let o = self.origin;
        (
            [
                o[0] + self.mins[0],
                o[1] + self.mins[1],
                o[2] + self.mins[2],
            ],
            [
                o[0] + self.maxs[0],
                o[1] + self.maxs[1],
                o[2] + self.maxs[2],
            ],
        )
    }
}

// ---- Fake entity store (stands in for World::set_entity / link) ----

#[derive(Clone, Copy, Debug, PartialEq)]
struct Ent {
    hull: Hull,
    linked: bool,
}

/// The world as the game's closures reach it. `fail_apply` and
/// `fail_restore` inject the faults a real `World` returns as
/// `GameFault`; the logs record every closure call in order.
#[derive(Clone, Debug, Default)]
struct Store {
    ents: Vec<Ent>,
    fail_present: Option<usize>,
    fail_apply: Option<usize>,
    fail_restore: Vec<usize>,
    present_calls: Vec<usize>,
    apply_calls: Vec<(usize, Hull)>,
    restore_calls: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fault(usize);

impl Store {
    fn present(&mut self, slot: usize) -> Result<Hull, Fault> {
        self.present_calls.push(slot);
        if self.fail_present == Some(slot) {
            return Err(Fault(slot));
        }
        Ok(self.ents[slot].hull)
    }

    /// Writes the rewound hull and relinks; a failure lands after the
    /// write, so the entity is left half-applied (unlinked).
    fn apply(&mut self, slot: usize, hull: &Hull) -> Result<(), Fault> {
        self.apply_calls.push((slot, *hull));
        self.ents[slot].hull = *hull;
        self.ents[slot].linked = false;
        if self.fail_apply == Some(slot) {
            return Err(Fault(slot));
        }
        self.ents[slot].linked = true;
        Ok(())
    }

    fn restore(&mut self, slot: usize, hull: &Hull) -> Result<(), Fault> {
        self.restore_calls.push(slot);
        if self.fail_restore.contains(&slot) {
            return Err(Fault(slot));
        }
        self.ents[slot] = Ent {
            hull: *hull,
            linked: true,
        };
        Ok(())
    }

    /// Nearest linked entity whose bounds the segment enters, skipping
    /// `pass` (the shooter): the game's trace, slab test per entity.
    fn trace(&self, start: Vec3, end: Vec3, pass: usize) -> Option<usize> {
        let _ = (start, end, pass);
        todo!("fill: slab test each linked entity, nearest entry fraction wins")
    }
}

/// One hitscan shot as the game fires it: rewind the candidates to
/// `target_time_ms`, trace, restore. Also the compile-time proof that a
/// game can drive the closure-with-context shape.
#[allow(clippy::too_many_arguments)]
fn fire_hitscan(
    table: &mut HistoryTable<Hull>,
    store: &mut Store,
    shooter: usize,
    start: Vec3,
    end: Vec3,
    target_time_ms: i32,
    candidates: &[usize],
    exclude: &[usize],
) -> Result<Option<usize>, WithRewoundError<Fault>> {
    let request = RewindRequest {
        target_time_ms,
        candidates,
        exclude,
        cull: Cull::Corridor(CorridorFilter {
            start,
            end,
            radius: 0.0,
        }),
    };
    table.with_rewound(
        store,
        &request,
        |s: &mut Store, slot| s.present(slot),
        |s: &mut Store, slot, hull: &Hull| s.apply(slot, hull),
        |s: &mut Store, slot, hull: &Hull| s.restore(slot, hull),
        |scope| Ok(scope.ctx().trace(start, end, shooter)),
    )
}

/// A spread shot: one rewind per pellet inside one scope (the nested,
/// idempotent path), each pellet traced against the rewound store.
fn fire_spread(
    table: &mut HistoryTable<Hull>,
    store: &mut Store,
    shooter: usize,
    start: Vec3,
    pellet_ends: &[Vec3],
    target_time_ms: i32,
    candidates: &[usize],
) -> Result<Vec<Option<usize>>, WithRewoundError<Fault>> {
    let first = RewindRequest {
        target_time_ms,
        candidates: &[],
        exclude: &[],
        cull: Cull::None,
    };
    table.with_rewound(
        store,
        &first,
        |s: &mut Store, slot| s.present(slot),
        |s: &mut Store, slot, hull: &Hull| s.apply(slot, hull),
        |s: &mut Store, slot, hull: &Hull| s.restore(slot, hull),
        |scope| {
            let mut hits = Vec::new();
            for &end in pellet_ends {
                scope.rewind(&RewindRequest {
                    target_time_ms,
                    candidates,
                    exclude: &[],
                    cull: Cull::Range(RangeFilter {
                        origin: start,
                        radius: 8192.0,
                    }),
                })?;
                hits.push(scope.ctx().trace(start, end, shooter));
            }
            Ok(hits)
        },
    )
}

/// Names the scope type a game helper would take, so its generic shape
/// stays nameable from outside the crate.
fn touched_slots<P, A>(scope: &Rewound<'_, Hull, Store, P, A>) -> Vec<usize> {
    scope.touched().collect()
}

fn table(slots: usize, len: usize) -> HistoryTable<Hull> {
    HistoryTable::new(slots, NonZeroUsize::new(len).unwrap())
}

fn _uses(_: RewindError<Fault>) {}

// ---- Acceptance cases ----

#[test]
#[ignore = "fill: history"]
fn record_and_sample_round_trip_through_the_game_record() {
    todo!()
}

#[test]
#[ignore = "fill: history"]
fn interpolation_takes_discrete_fields_from_the_older_sample() {
    todo!()
}

#[test]
#[ignore = "fill: history"]
fn respawn_reset_means_the_shot_never_hits_the_old_place() {
    // Player dies at A, respawns at B (reset): a shot rewound to before
    // the respawn traces at B (clamped oldest), never at A.
    todo!()
}

#[test]
#[ignore = "fill: history"]
fn teleport_epoch_change_refuses_to_interpolate_across_it() {
    // Record without calling reset, epoch bumped at the teleport: a
    // target time between the two places never answers a blend.
    todo!()
}

#[test]
#[ignore = "fill: with_rewound + trace"]
fn hitscan_hits_where_the_target_was_and_misses_where_it_is() {
    // Target strafes +x each tick; the shot aimed at its position
    // 100 ms ago hits with the rewind and misses without it, and the
    // store equals its present state afterwards.
    todo!()
}

#[test]
#[ignore = "fill: with_rewound + trace"]
fn corridor_culling_leaves_far_targets_untouched() {
    // Targets far from the ray get no present, apply or restore call.
    todo!()
}

#[test]
#[ignore = "fill: with_rewound + trace"]
fn contact_exclusion_keeps_the_touched_target_at_present() {
    // A target the shooter's movement touched this frame is excluded:
    // it is traced at its present place, never applied or restored.
    todo!()
}

#[test]
#[ignore = "fill: with_rewound + trace"]
fn spread_shot_backs_up_and_applies_each_target_once() {
    // fire_spread with several pellets: present and apply once per
    // target, every pellet traces the rewound store, all restored.
    todo!()
}

#[test]
#[ignore = "fill: with_rewound + trace"]
fn piercing_shot_unlinks_hits_and_every_target_is_restored_linked() {
    // The query traces, unlinks the hit, traces again until clear;
    // after the scope every touched target is linked at present.
    todo!()
}

#[test]
#[ignore = "fill: with_rewound + trace"]
fn nested_secondary_check_at_another_time_restores_true_present() {
    // A headshot-style second rewind to a different time inside the
    // query; restore writes the pre-rewind state, not the first rewind.
    todo!()
}

#[test]
#[ignore = "fill: with_rewound"]
fn apply_fault_mid_rewind_restores_everyone_and_returns_the_fault() {
    todo!()
}

#[test]
#[ignore = "fill: with_rewound"]
fn restore_fault_is_reported_with_its_cause_and_the_rest_restored() {
    todo!()
}

#[test]
#[ignore = "fill: determinism"]
fn same_ticks_and_shots_give_identical_bits_and_call_logs() {
    // Two independent tables and stores fed the same ticks, resets and
    // shots compare equal: hits, store bits, and closure call logs.
    todo!()
}
