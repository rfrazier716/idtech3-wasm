//! Plays the game consumer: a server game that keeps a fake entity
//! store (standing in for `contracts::World` entities and links),
//! records a hull sample per player at the end of every tick, resets on
//! respawn and teleport, and fires hitscan, spread and piercing shots
//! through `with_rewound` with apply and restore closures that write
//! the store and a query that traces the store.
//!
//! The sample shape, the store and the trace are this test game's own
//! decisions, exactly as a real game's are: antilag never sees them.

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
        let mut best: Option<(f32, usize)> = None;
        for (slot, ent) in self.ents.iter().enumerate() {
            if slot == pass || !ent.linked {
                continue;
            }
            let (mins, maxs) = ent.hull.bounds();
            let mut t_min = 0.0f32;
            let mut t_max = 1.0f32;
            let mut hit = true;
            for axis in 0..3 {
                let dir = end[axis] - start[axis];
                if dir == 0.0 {
                    if start[axis] < mins[axis] || start[axis] > maxs[axis] {
                        hit = false;
                        break;
                    }
                    continue;
                }
                let inv = 1.0 / dir;
                let mut t0 = (mins[axis] - start[axis]) * inv;
                let mut t1 = (maxs[axis] - start[axis]) * inv;
                if t0 > t1 {
                    core::mem::swap(&mut t0, &mut t1);
                }
                t_min = t_min.max(t0);
                t_max = t_max.min(t1);
                if t_min > t_max {
                    hit = false;
                    break;
                }
            }
            if hit && best.is_none_or(|(best_t, _)| t_min < best_t) {
                best = Some((t_min, slot));
            }
        }
        best.map(|(_, slot)| slot)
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

fn hull(x: f32, y: f32) -> Hull {
    Hull {
        origin: [x, y, 0.0],
        mins: [-16.0, -16.0, 0.0],
        maxs: [16.0, 16.0, 72.0],
        crouched: false,
    }
}

fn store(present: &[Hull]) -> Store {
    Store {
        ents: present
            .iter()
            .map(|&hull| Ent { hull, linked: true })
            .collect(),
        ..Store::default()
    }
}

/// Shooter in slot 0; target in slot 1 strafes +x at 1 unit/ms,
/// recorded every 50 ms from t=0 (x=0) to t=200 (x=200, present).
fn strafing() -> (HistoryTable<Hull>, Store) {
    let mut table = table(4, 8);
    for tick in 0..=4 {
        table
            .record(1, tick * 50, 0, hull(tick as f32 * 50.0, 0.0))
            .unwrap();
    }
    let store = store(&[hull(-500.0, 0.0), hull(200.0, 0.0)]);
    (table, store)
}

/// A shot along +y at the given x, at hull height.
fn shot_at(x: f32) -> (Vec3, Vec3) {
    ([x, -500.0, 36.0], [x, 500.0, 36.0])
}

#[test]
fn record_and_sample_round_trip_through_the_game_record() {
    let (table, _store) = strafing();
    let sampled = table.sample_at(1, 100).unwrap().unwrap();
    assert_eq!(sampled.state, hull(100.0, 0.0));
    let sampled = table.sample_at(1, 125).unwrap().unwrap();
    assert_eq!(sampled.state.origin, [125.0, 0.0, 0.0]);
    assert_eq!(table.newest(1).unwrap().unwrap().time_ms, 200);
}

#[test]
fn interpolation_takes_discrete_fields_from_the_older_sample() {
    let mut table = table(2, 4);
    let mut older = hull(0.0, 0.0);
    older.crouched = true;
    table.record(1, 0, 0, older).unwrap();
    table.record(1, 100, 0, hull(100.0, 0.0)).unwrap();
    let sampled = table.sample_at(1, 50).unwrap().unwrap();
    assert_eq!(sampled.state.origin[0], 50.0);
    assert!(sampled.state.crouched);
}

#[test]
fn respawn_reset_means_the_shot_never_hits_the_old_place() {
    // Player dies at A, respawns at B (reset): a shot rewound to before
    // the respawn traces at B (clamped oldest), never at A.
    let mut table = table(4, 8);
    table.record(1, 0, 0, hull(0.0, 0.0)).unwrap();
    table.record(1, 50, 0, hull(0.0, 0.0)).unwrap();
    table.reset(1, 100, 1, hull(500.0, 0.0)).unwrap();
    table.record(1, 150, 1, hull(500.0, 0.0)).unwrap();
    let mut store = store(&[hull(-500.0, 0.0), hull(500.0, 0.0)]);
    // The clamped sample is at B, and the corridor cull therefore
    // leaves the target untouched for a shot at A: no ghost, no apply.
    assert_eq!(
        table.sample_at(1, 0).unwrap().unwrap().state.origin[0],
        500.0
    );
    let (start, end) = shot_at(0.0);
    let hit = fire_hitscan(&mut table, &mut store, 0, start, end, 0, &[1], &[]).unwrap();
    assert_eq!(hit, None);
    assert!(store.apply_calls.is_empty());
    let (start, end) = shot_at(500.0);
    let hit = fire_hitscan(&mut table, &mut store, 0, start, end, 0, &[1], &[]).unwrap();
    assert_eq!(hit, Some(1));
    assert_eq!(store.ents[1].hull, hull(500.0, 0.0));
    assert!(store.ents[1].linked);
}

#[test]
fn teleport_epoch_change_refuses_to_interpolate_across_it() {
    // Record without calling reset, epoch bumped at the teleport: a
    // target time between the two places never answers a blend.
    let mut table = table(4, 8);
    table.record(1, 0, 0, hull(0.0, 0.0)).unwrap();
    table.record(1, 50, 0, hull(0.0, 0.0)).unwrap();
    table.record(1, 100, 1, hull(500.0, 0.0)).unwrap();
    let sampled = table.sample_at(1, 75).unwrap().unwrap();
    assert_eq!(sampled.state.origin[0], 500.0);
    let mut store = store(&[hull(-500.0, 0.0), hull(500.0, 0.0)]);
    let (start, end) = shot_at(250.0);
    let hit = fire_hitscan(&mut table, &mut store, 0, start, end, 75, &[1], &[]).unwrap();
    assert_eq!(hit, None);
}

#[test]
fn hitscan_hits_where_the_target_was_and_misses_where_it_is() {
    // Target strafes +x each tick; the shot aimed at its position
    // 100 ms ago hits with the rewind and misses without it, and the
    // store equals its present state afterwards.
    let (mut table, mut store) = strafing();
    let present = store.ents.clone();
    let (start, end) = shot_at(100.0);
    // Without the rewind the present hull at x=200 is not on this ray.
    assert_eq!(store.trace(start, end, 0), None);
    let hit = fire_hitscan(&mut table, &mut store, 0, start, end, 100, &[1], &[]).unwrap();
    assert_eq!(hit, Some(1));
    assert_eq!(store.ents, present);
    // Aimed at the present place but rewound without culling, it
    // misses: the hull the query traces is at x=100, not x=200.
    let request = RewindRequest {
        target_time_ms: 100,
        candidates: &[1],
        exclude: &[],
        cull: Cull::None,
    };
    let hit = table
        .with_rewound(
            &mut store,
            &request,
            |s: &mut Store, slot| s.present(slot),
            |s: &mut Store, slot, hull: &Hull| s.apply(slot, hull),
            |s: &mut Store, slot, hull: &Hull| s.restore(slot, hull),
            |scope| {
                let (start, end) = shot_at(200.0);
                Ok(scope.ctx().trace(start, end, 0))
            },
        )
        .unwrap();
    assert_eq!(hit, None);
    assert_eq!(store.ents, present);
}

#[test]
fn corridor_culling_leaves_far_targets_untouched() {
    // Targets far from the ray get no present, apply or restore call.
    let (mut table, mut store) = strafing();
    table.record(2, 0, 0, hull(100.0, 5000.0)).unwrap();
    table.record(2, 200, 0, hull(100.0, 5000.0)).unwrap();
    table.record(3, 0, 0, hull(5000.0, 0.0)).unwrap();
    table.record(3, 200, 0, hull(5000.0, 0.0)).unwrap();
    store.ents.push(Ent {
        hull: hull(100.0, 5000.0),
        linked: true,
    });
    store.ents.push(Ent {
        hull: hull(5000.0, 0.0),
        linked: true,
    });
    let (start, end) = shot_at(100.0);
    let hit = fire_hitscan(&mut table, &mut store, 0, start, end, 100, &[1, 2, 3], &[]).unwrap();
    assert_eq!(hit, Some(1));
    assert_eq!(store.present_calls, vec![1]);
    assert_eq!(store.apply_calls.len(), 1);
    assert_eq!(store.restore_calls, vec![1]);
}

#[test]
fn contact_exclusion_keeps_the_touched_target_at_present() {
    // A target the shooter's movement touched this frame is excluded:
    // it is traced at its present place, never applied or restored.
    let (mut table, mut store) = strafing();
    let (start, end) = shot_at(200.0);
    let hit = fire_hitscan(&mut table, &mut store, 0, start, end, 100, &[1], &[1]).unwrap();
    assert_eq!(hit, Some(1));
    assert!(store.present_calls.is_empty());
    assert!(store.apply_calls.is_empty());
    assert!(store.restore_calls.is_empty());
}

#[test]
fn spread_shot_backs_up_and_applies_each_target_once() {
    // fire_spread with several pellets: present and apply once per
    // target, every pellet traces the rewound store, all restored.
    let (mut table, mut store) = strafing();
    let pellets: Vec<Vec3> = (0..8)
        .map(|i| [90.0 + i as f32 * 3.0, 500.0, 36.0])
        .collect();
    let hits = fire_spread(
        &mut table,
        &mut store,
        0,
        [100.0, -500.0, 36.0],
        &pellets,
        100,
        &[1],
    )
    .unwrap();
    assert_eq!(hits, vec![Some(1); 8]);
    assert_eq!(store.present_calls, vec![1]);
    assert_eq!(store.apply_calls.len(), 1);
    assert_eq!(store.restore_calls, vec![1]);
    assert_eq!(store.ents[1].hull, hull(200.0, 0.0));
    assert!(store.ents[1].linked);
}

#[test]
fn piercing_shot_unlinks_hits_and_every_target_is_restored_linked() {
    // The query traces, unlinks the hit, traces again until clear;
    // after the scope every touched target is linked at present.
    let mut table = table(4, 8);
    for slot in 1..=2 {
        table
            .record(slot, 0, 0, hull(100.0, slot as f32 * 200.0))
            .unwrap();
        table
            .record(slot, 100, 0, hull(100.0, slot as f32 * 200.0))
            .unwrap();
    }
    let mut store = store(&[hull(-500.0, 0.0), hull(900.0, 200.0), hull(900.0, 400.0)]);
    let request = RewindRequest {
        target_time_ms: 50,
        candidates: &[1, 2],
        exclude: &[],
        cull: Cull::None,
    };
    let hits = table
        .with_rewound(
            &mut store,
            &request,
            |s: &mut Store, slot| s.present(slot),
            |s: &mut Store, slot, hull: &Hull| s.apply(slot, hull),
            |s: &mut Store, slot, hull: &Hull| s.restore(slot, hull),
            |scope| {
                let mut hits = Vec::new();
                let (start, end) = shot_at(100.0);
                while let Some(slot) = scope.ctx().trace(start, end, 0) {
                    hits.push(slot);
                    scope.ctx().ents[slot].linked = false;
                }
                assert_eq!(touched_slots(scope), vec![1, 2]);
                Ok(hits)
            },
        )
        .unwrap();
    assert_eq!(hits, vec![1, 2]);
    for ent in &store.ents[1..=2] {
        assert!(ent.linked);
        assert_eq!(ent.hull.origin[0], 900.0);
    }
}

#[test]
fn nested_secondary_check_at_another_time_restores_true_present() {
    // A headshot-style second rewind to a different time inside the
    // query; restore writes the pre-rewind state, not the first rewind.
    let (mut table, mut store) = strafing();
    let request = RewindRequest {
        target_time_ms: 100,
        candidates: &[1],
        exclude: &[],
        cull: Cull::None,
    };
    let (first, second) = table
        .with_rewound(
            &mut store,
            &request,
            |s: &mut Store, slot| s.present(slot),
            |s: &mut Store, slot, hull: &Hull| s.apply(slot, hull),
            |s: &mut Store, slot, hull: &Hull| s.restore(slot, hull),
            |scope| {
                let (start, end) = shot_at(100.0);
                let first = scope.ctx().trace(start, end, 0);
                scope.rewind(&RewindRequest {
                    target_time_ms: 0,
                    candidates: &[1],
                    exclude: &[],
                    cull: Cull::None,
                })?;
                let (start, end) = shot_at(0.0);
                let second = scope.ctx().trace(start, end, 0);
                Ok((first, second))
            },
        )
        .unwrap();
    assert_eq!((first, second), (Some(1), Some(1)));
    assert_eq!(store.present_calls, vec![1]);
    assert_eq!(store.apply_calls.len(), 2);
    assert_eq!(store.ents[1].hull, hull(200.0, 0.0));
    assert!(store.ents[1].linked);
}

#[test]
fn apply_fault_mid_rewind_restores_everyone_and_returns_the_fault() {
    let (mut table, mut store) = strafing();
    table.record(2, 0, 0, hull(100.0, 100.0)).unwrap();
    table.record(2, 200, 0, hull(100.0, 100.0)).unwrap();
    store.ents.push(Ent {
        hull: hull(900.0, 100.0),
        linked: true,
    });
    store.fail_apply = Some(2);
    let (start, end) = shot_at(100.0);
    let err = fire_hitscan(&mut table, &mut store, 0, start, end, 100, &[1, 2], &[]).unwrap_err();
    assert_eq!(err, WithRewoundError::Rewind(RewindError::Caller(Fault(2))));
    assert_eq!(store.restore_calls, vec![1, 2]);
    assert_eq!(store.ents[1].hull, hull(200.0, 0.0));
    assert_eq!(store.ents[2].hull, hull(900.0, 100.0));
    assert!(store.ents[1].linked && store.ents[2].linked);
}

#[test]
fn restore_fault_is_reported_with_its_cause_and_the_rest_restored() {
    let (mut table, mut store) = strafing();
    table.record(2, 0, 0, hull(100.0, 100.0)).unwrap();
    table.record(2, 200, 0, hull(100.0, 100.0)).unwrap();
    store.ents.push(Ent {
        hull: hull(900.0, 100.0),
        linked: true,
    });
    store.fail_restore = vec![1];
    let request = RewindRequest {
        target_time_ms: 100,
        candidates: &[1, 2],
        exclude: &[],
        cull: Cull::None,
    };
    let err = table
        .with_rewound(
            &mut store,
            &request,
            |s: &mut Store, slot| s.present(slot),
            |s: &mut Store, slot, hull: &Hull| s.apply(slot, hull),
            |s: &mut Store, slot, hull: &Hull| s.restore(slot, hull),
            |_scope| Err::<(), _>(RewindError::Caller(Fault(99))),
        )
        .unwrap_err();
    assert_eq!(
        err,
        WithRewoundError::Restore {
            slot: 1,
            error: Fault(1),
            failed: 1,
            during: Some(RewindError::Caller(Fault(99))),
        }
    );
    assert_eq!(store.restore_calls, vec![1, 2]);
    assert_eq!(store.ents[2].hull, hull(900.0, 100.0));
    assert!(store.ents[2].linked);
}

#[test]
fn same_ticks_and_shots_give_identical_bits_and_call_logs() {
    // Two independent tables and stores fed the same ticks, resets and
    // shots compare equal: hits, store bits, and closure call logs.
    fn run() -> (Vec<Option<usize>>, Store) {
        let (mut table, mut store) = strafing();
        table.reset(2, 0, 0, hull(100.0, 300.0)).unwrap();
        table.record(2, 200, 0, hull(100.0, 300.0)).unwrap();
        store.ents.push(Ent {
            hull: hull(900.0, 300.0),
            linked: true,
        });
        let mut hits = Vec::new();
        for (x, target) in [(100.0, 100), (125.0, 125), (0.0, 0), (200.0, 100)] {
            let (start, end) = shot_at(x);
            hits.push(
                fire_hitscan(&mut table, &mut store, 0, start, end, target, &[1, 2], &[]).unwrap(),
            );
        }
        let pellets: Vec<Vec3> = (0..4).map(|i| [95.0 + i as f32, 500.0, 36.0]).collect();
        hits.extend(
            fire_spread(
                &mut table,
                &mut store,
                0,
                [100.0, -500.0, 36.0],
                &pellets,
                100,
                &[1],
            )
            .unwrap(),
        );
        (hits, store)
    }
    let (hits_a, store_a) = run();
    let (hits_b, store_b) = run();
    assert_eq!(hits_a, hits_b);
    assert_eq!(store_a.ents, store_b.ents);
    assert_eq!(store_a.present_calls, store_b.present_calls);
    assert_eq!(store_a.apply_calls, store_b.apply_calls);
    assert_eq!(store_a.restore_calls, store_b.restore_calls);
    let bits = |store: &Store| {
        store
            .ents
            .iter()
            .flat_map(|ent| ent.hull.origin.map(f32::to_bits))
            .collect::<Vec<_>>()
    };
    assert_eq!(bits(&store_a), bits(&store_b));
}
