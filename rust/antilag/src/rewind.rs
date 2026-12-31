//! Scoped rewind: back up, apply, query, restore.
//!
//! [`HistoryTable::with_rewound`] is the only way in. It rewinds the
//! request's candidates, hands the game's query a [`Rewound`] scope,
//! and when the query returns, however it returns, hands every slot it
//! touched to the game's `restore` closure with that slot's present
//! state. The restore is not in a `Drop`: a `Drop` cannot report the
//! restore closure's error, so it would hide exactly the failure that
//! leaves the world wrong. The query is a closure whose return always
//! comes back to `with_rewound`, which is what guarantees the restore
//! in safe Rust; `?` and early `return` inside the query are ordinary
//! exits. A panic in a closure is not an exit this crate handles (the
//! table discards a stale backup on its next rewind and never restores
//! from it; the game's world is the game's to recover).
//!
//! The game's closures all take a context `&mut C` first, which the
//! scope lends back to the query through [`Rewound::ctx`]. That is how
//! `apply`, `restore` and the query's own traces all reach one
//! `&mut World` without the closures each capturing it.
//!
//! - `present(ctx, slot) -> Result<S, E>`: the slot's present state.
//!   Called once per slot per scope, the first time a request touches
//!   it, before anything is applied to it.
//! - `apply(ctx, slot, &S) -> Result<(), E>`: put the slot at a
//!   rewound state (stock: write origin and bounds, relink).
//! - `restore(ctx, slot, &S) -> Result<(), E>`: put the slot back at
//!   the present state `present` answered. It must be correct for a
//!   slot whose `apply` failed partway and for a slot the query changed
//!   (a piercing trace that unlinked it): it writes the whole present
//!   state, it does not undo a diff.
//!
//! What a request does, per candidate in its order, after every slot
//! in it is bounds-checked (an out-of-range slot refuses the whole
//! request before any closure runs): a slot in `exclude` is skipped; a
//! slot with no history is skipped; otherwise the table's
//! [`HistoryTable::sample_at`] answers for `target_time_ms`, and a
//! sample [`Cull`] rejects is skipped. A slot not skipped is touched:
//! if this scope has not touched it, `present` saves its backup; if it
//! is already at this target time, nothing more happens (idempotent);
//! otherwise `apply` puts it there. A slot named in `exclude` that an
//! earlier request of the scope already rewound is put back at its
//! present state through `apply`, so exclusion holds for the whole
//! scope and a rewound target cannot be clipped through the shooter;
//! it stays touched, so scope exit still restores it, and a later
//! request may rewind it again. Other skipped slots are untouched by
//! that request.
//!
//! Nesting: the query calls [`Rewound::rewind`] for further requests in
//! the same scope: a second target time, extra candidates for a
//! secondary check, each pellet of a spread. The backup is taken once
//! per slot per scope, so a later request never mistakes a rewound
//! state for the present one (Unlagged's `saved.leveltime` guard), and
//! one restore at scope exit puts every slot back. There is no inner
//! scope that restores to the outer scope's rewound states: the scope
//! is flat by design, and stacking would need a backup per level.
//!
//! Errors: an `Err` from `present`, `apply`, a refused request, or the
//! query's own `Err` ends the scope early; every touched slot is still
//! restored, in the order it was first touched, and the error comes
//! back as [`WithRewoundError::Rewind`]. If `restore` fails, the
//! remaining slots are still restored and the first restore failure
//! comes back as [`WithRewoundError::Restore`], counting the failures
//! and carrying the error that ended the scope, if one did, so neither
//! is hidden. The query's value is dropped then: the world is not
//! known to be at present, and the game should treat that as a fault.
//! The table's history never changes in a rewind, and its backup is
//! empty after every exit.

use crate::history::{AntilagError, HistoryTable, Interpolate};
use crate::{Bounded, Cull};

/// One rewind: which slots, to when, culled how.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RewindRequest<'a> {
    /// The game's target time (its ping, nudge and clamp arithmetic).
    pub target_time_ms: i32,
    /// Slots the game wants rewound, already filtered by its policy.
    pub candidates: &'a [usize],
    /// Slots this request must not rewind: the ones the shooter's
    /// current-frame movement touched (Tremulous
    /// `G_UnlaggedDetectCollisions`), so a rewound target cannot be
    /// clipped through the shooter.
    pub exclude: &'a [usize],
    pub cull: Cull,
}

/// A touched slot's backup in the scope in progress.
#[derive(Clone, Debug)]
pub(crate) struct Saved<S> {
    pub(crate) slot: usize,
    pub(crate) present: S,
    /// The target time `apply` last succeeded for; `None` until it
    /// does (its `apply` failed partway).
    pub(crate) applied_ms: Option<i32>,
}

/// Why a request or a query stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RewindError<E> {
    /// The table refused the request (a slot out of range).
    Table(AntilagError),
    /// A game closure, or the query, returned this error.
    Caller(E),
}

/// Why [`HistoryTable::with_rewound`] did not return the query's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WithRewoundError<E> {
    /// The scope ended early; every touched slot was restored.
    Rewind(RewindError<E>),
    /// Restoring `slot` failed (the first to fail, in touch order);
    /// `failed` slots failed in all, and every other touched slot was
    /// restored. `during` is the error that ended the scope early, if
    /// one did.
    Restore {
        slot: usize,
        error: E,
        failed: usize,
        during: Option<RewindError<E>>,
    },
}

/// The query's view of a rewind in progress.
pub struct Rewound<'a, S, C, P, A> {
    table: &'a mut HistoryTable<S>,
    ctx: &'a mut C,
    present: &'a mut P,
    apply: &'a mut A,
}

impl<S: Interpolate + Bounded, C, P, A> Rewound<'_, S, C, P, A> {
    /// The game's context, for its own traces and world changes.
    pub fn ctx(&mut self) -> &mut C {
        self.ctx
    }

    /// The history the rewind samples (read only inside a rewind).
    pub fn history(&self) -> &HistoryTable<S> {
        self.table
    }

    /// Slots touched so far, in the order they were first touched.
    pub fn touched(&self) -> impl Iterator<Item = usize> + '_ {
        self.table.saved.iter().map(|saved| saved.slot)
    }

    /// A touched slot's present-state backup.
    pub fn present_of(&self, slot: usize) -> Option<&S> {
        self.table
            .saved
            .iter()
            .find(|saved| saved.slot == slot)
            .map(|saved| &saved.present)
    }

    /// The target time a touched slot is applied at; `None` for an
    /// untouched slot or one whose `apply` failed.
    pub fn rewound_to(&self, slot: usize) -> Option<i32> {
        self.table
            .saved
            .iter()
            .find(|saved| saved.slot == slot)
            .and_then(|saved| saved.applied_ms)
    }

    /// Runs one more request in this scope (module docs). An `Err`
    /// leaves slots touched so far touched; return it from the query and
    /// `with_rewound` restores them.
    pub fn rewind<E>(&mut self, request: &RewindRequest<'_>) -> Result<(), RewindError<E>>
    where
        P: FnMut(&mut C, usize) -> Result<S, E>,
        A: FnMut(&mut C, usize, &S) -> Result<(), E>,
    {
        for &slot in request.candidates.iter().chain(request.exclude.iter()) {
            self.table.check_slot(slot).map_err(RewindError::Table)?;
        }
        // Exclusion holds for the whole scope: a slot an earlier
        // request rewound goes back to present now (through `apply`,
        // which writes a whole state), rather than staying rewound
        // where it could clip through the shooter.
        for &slot in request.exclude {
            if let Some(index) = self
                .table
                .saved
                .iter()
                .position(|saved| saved.slot == slot && saved.applied_ms.is_some())
            {
                let present = self.table.saved[index].present.clone();
                (self.apply)(self.ctx, slot, &present).map_err(RewindError::Caller)?;
                self.table.saved[index].applied_ms = None;
            }
        }
        for &slot in request.candidates {
            if request.exclude.contains(&slot) {
                continue;
            }
            let Some(sampled) = self
                .table
                .sample_at(slot, request.target_time_ms)
                .map_err(RewindError::Table)?
            else {
                continue;
            };
            let (mins, maxs) = sampled.state.bounds();
            if !request.cull.admits(mins, maxs) {
                continue;
            }
            let index = match self.table.saved.iter().position(|saved| saved.slot == slot) {
                Some(index) => index,
                None => {
                    let present = (self.present)(self.ctx, slot).map_err(RewindError::Caller)?;
                    self.table.saved.push(Saved {
                        slot,
                        present,
                        applied_ms: None,
                    });
                    self.table.saved.len() - 1
                }
            };
            if self.table.saved[index].applied_ms == Some(request.target_time_ms) {
                continue;
            }
            (self.apply)(self.ctx, slot, &sampled.state).map_err(RewindError::Caller)?;
            self.table.saved[index].applied_ms = Some(request.target_time_ms);
        }
        Ok(())
    }
}

impl<S: Interpolate + Bounded> HistoryTable<S> {
    /// Rewinds `request`'s candidates, runs `query` with the scope, and
    /// restores every touched slot however the query ends (module
    /// docs). Returns the query's value only when the scope and every
    /// restore succeeded.
    #[allow(clippy::too_many_arguments)]
    pub fn with_rewound<C, E, R, P, A, Rs, Q>(
        &mut self,
        ctx: &mut C,
        request: &RewindRequest<'_>,
        mut present: P,
        mut apply: A,
        mut restore: Rs,
        query: Q,
    ) -> Result<R, WithRewoundError<E>>
    where
        P: FnMut(&mut C, usize) -> Result<S, E>,
        A: FnMut(&mut C, usize, &S) -> Result<(), E>,
        Rs: FnMut(&mut C, usize, &S) -> Result<(), E>,
        Q: FnOnce(&mut Rewound<'_, S, C, P, A>) -> Result<R, RewindError<E>>,
    {
        // A leftover backup can only come from a panic in an earlier
        // scope; it is discarded, never restored from (module docs).
        self.saved.clear();
        let outcome = {
            let mut scope = Rewound {
                table: self,
                ctx,
                present: &mut present,
                apply: &mut apply,
            };
            match scope.rewind(request) {
                Ok(()) => query(&mut scope),
                Err(error) => Err(error),
            }
        };
        let mut first_failure: Option<(usize, E)> = None;
        let mut failed = 0usize;
        for saved in &self.saved {
            let slot = saved.slot;
            if let Err(error) = restore(ctx, slot, &saved.present) {
                failed += 1;
                if first_failure.is_none() {
                    first_failure = Some((slot, error));
                }
            }
        }
        self.saved.clear();
        match (outcome, first_failure) {
            (Ok(value), None) => Ok(value),
            (Err(error), None) => Err(WithRewoundError::Rewind(error)),
            (outcome, Some((slot, error))) => Err(WithRewoundError::Restore {
                slot,
                error,
                failed,
                during: outcome.err(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::lerp;
    use crate::{Bounded, Vec3};
    use alloc::vec::Vec;
    use core::num::NonZeroUsize;

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct P(f32);

    impl Interpolate for P {
        fn interpolate(&self, later: &Self, frac: f32) -> Self {
            P(lerp(self.0, later.0, frac))
        }
    }

    impl Bounded for P {
        fn bounds(&self) -> (Vec3, Vec3) {
            ([self.0, -1.0, -1.0], [self.0 + 1.0, 1.0, 1.0])
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Fault(usize);

    #[derive(Clone, Debug, Default)]
    struct Ctx {
        ents: Vec<f32>,
        present_calls: Vec<usize>,
        apply_calls: Vec<(usize, f32)>,
        restore_calls: Vec<usize>,
        fail_present: Option<usize>,
        fail_apply: Option<usize>,
        fail_restore: Vec<usize>,
    }

    impl Ctx {
        fn present(&mut self, slot: usize) -> Result<P, Fault> {
            self.present_calls.push(slot);
            if self.fail_present == Some(slot) {
                return Err(Fault(slot));
            }
            Ok(P(self.ents[slot]))
        }
        fn apply(&mut self, slot: usize, state: &P) -> Result<(), Fault> {
            self.apply_calls.push((slot, state.0));
            self.ents[slot] = state.0;
            if self.fail_apply == Some(slot) {
                return Err(Fault(slot));
            }
            Ok(())
        }
        fn restore(&mut self, slot: usize, state: &P) -> Result<(), Fault> {
            self.restore_calls.push(slot);
            if self.fail_restore.contains(&slot) {
                return Err(Fault(slot));
            }
            self.ents[slot] = state.0;
            Ok(())
        }
    }

    /// Slot i: history 0 -> i*100, 100 -> i*100+50; present i*100+1000.
    /// A rewind to t=50 applies i*100+25.
    fn setup(slots: usize) -> (HistoryTable<P>, Ctx) {
        let mut table = HistoryTable::new(slots, NonZeroUsize::new(4).unwrap());
        let mut ctx = Ctx::default();
        for slot in 0..slots {
            table.record(slot, 0, 0, P(slot as f32 * 100.0)).unwrap();
            table
                .record(slot, 100, 0, P(slot as f32 * 100.0 + 50.0))
                .unwrap();
            ctx.ents.push(slot as f32 * 100.0 + 1000.0);
        }
        (table, ctx)
    }

    fn request<'a>(candidates: &'a [usize]) -> RewindRequest<'a> {
        RewindRequest {
            target_time_ms: 50,
            candidates,
            exclude: &[],
            cull: Cull::None,
        }
    }

    type PresentFn = fn(&mut Ctx, usize) -> Result<P, Fault>;
    type ApplyFn = fn(&mut Ctx, usize, &P) -> Result<(), Fault>;

    fn run<R>(
        table: &mut HistoryTable<P>,
        ctx: &mut Ctx,
        req: &RewindRequest<'_>,
        query: impl FnOnce(
            &mut Rewound<'_, P, Ctx, PresentFn, ApplyFn>,
        ) -> Result<R, RewindError<Fault>>,
    ) -> Result<R, WithRewoundError<Fault>> {
        let present: PresentFn = |c, slot| c.present(slot);
        let apply: ApplyFn = |c, slot, state| c.apply(slot, state);
        table.with_rewound(
            ctx,
            req,
            present,
            apply,
            |c: &mut Ctx, slot, state: &P| c.restore(slot, state),
            query,
        )
    }

    #[test]
    fn normal_query_sees_rewound_state_and_present_is_restored() {
        let (mut table, mut ctx) = setup(3);
        let seen = run(&mut table, &mut ctx, &request(&[0, 2]), |scope| {
            assert_eq!(scope.touched().collect::<Vec<_>>(), alloc::vec![0, 2]);
            assert_eq!(scope.present_of(0), Some(&P(1000.0)));
            assert_eq!(scope.rewound_to(2), Some(50));
            assert_eq!(scope.rewound_to(1), None);
            assert_eq!(scope.history().slot_count(), 3);
            Ok(scope.ctx().ents.clone())
        })
        .unwrap();
        assert_eq!(seen, alloc::vec![25.0, 1100.0, 225.0]);
        assert_eq!(ctx.ents, alloc::vec![1000.0, 1100.0, 1200.0]);
        assert_eq!(ctx.present_calls, alloc::vec![0, 2]);
        assert_eq!(ctx.restore_calls, alloc::vec![0, 2]);
    }

    #[test]
    fn query_error_still_restores_every_touched_slot() {
        // Query returns Err after the rewind; Rewind(Caller) comes back.
        let (mut table, mut ctx) = setup(3);
        let err = run::<()>(&mut table, &mut ctx, &request(&[0, 1, 2]), |_scope| {
            Err(RewindError::Caller(Fault(99)))
        })
        .unwrap_err();
        assert_eq!(
            err,
            WithRewoundError::Rewind(RewindError::Caller(Fault(99)))
        );
        assert_eq!(ctx.ents, alloc::vec![1000.0, 1100.0, 1200.0]);
        assert_eq!(ctx.restore_calls, alloc::vec![0, 1, 2]);
    }

    #[test]
    fn early_return_from_query_restores() {
        // `?` on a failing inner step and a plain early `return Ok(..)`.
        let (mut table, mut ctx) = setup(2);
        let value = run(&mut table, &mut ctx, &request(&[0, 1]), |scope| {
            if scope.ctx().ents[0] == 25.0 {
                return Ok(7);
            }
            Ok(0)
        })
        .unwrap();
        assert_eq!(value, 7);
        assert_eq!(ctx.ents, alloc::vec![1000.0, 1100.0]);

        let (mut table, mut ctx) = setup(2);
        let err = run::<()>(&mut table, &mut ctx, &request(&[0, 1]), |scope| {
            scope.rewind(&RewindRequest {
                target_time_ms: 50,
                candidates: &[9],
                exclude: &[],
                cull: Cull::None,
            })?;
            Ok(())
        })
        .unwrap_err();
        assert!(matches!(
            err,
            WithRewoundError::Rewind(RewindError::Table(AntilagError::SlotOutOfRange {
                slot: 9,
                ..
            }))
        ));
        assert_eq!(ctx.ents, alloc::vec![1000.0, 1100.0]);
        assert_eq!(ctx.restore_calls, alloc::vec![0, 1]);
    }

    #[test]
    fn apply_error_mid_rewind_restores_applied_and_partial_slots() {
        // apply fails on the third of four candidates: slots one to
        // three are restored (three partially applied), four never
        // touched; Rewind(Caller) comes back.
        let (mut table, mut ctx) = setup(4);
        ctx.fail_apply = Some(2);
        let mut queried = false;
        let err = run::<()>(&mut table, &mut ctx, &request(&[0, 1, 2, 3]), |_scope| {
            queried = true;
            Ok(())
        })
        .unwrap_err();
        assert!(!queried);
        assert_eq!(err, WithRewoundError::Rewind(RewindError::Caller(Fault(2))));
        assert_eq!(ctx.present_calls, alloc::vec![0, 1, 2]);
        assert_eq!(ctx.restore_calls, alloc::vec![0, 1, 2]);
        assert_eq!(ctx.ents, alloc::vec![1000.0, 1100.0, 1200.0, 1300.0]);
    }

    #[test]
    fn present_error_touches_nothing_for_that_slot() {
        let (mut table, mut ctx) = setup(3);
        ctx.fail_present = Some(1);
        let err =
            run::<()>(&mut table, &mut ctx, &request(&[0, 1, 2]), |_scope| Ok(())).unwrap_err();
        assert_eq!(err, WithRewoundError::Rewind(RewindError::Caller(Fault(1))));
        // Slot 0 was applied and restored; slot 1 never applied or
        // restored; slot 2 never reached.
        assert_eq!(ctx.apply_calls, alloc::vec![(0, 25.0)]);
        assert_eq!(ctx.restore_calls, alloc::vec![0]);
        assert_eq!(ctx.ents, alloc::vec![1000.0, 1100.0, 1200.0]);
    }

    #[test]
    fn restore_error_keeps_restoring_and_reports_first_failure_and_cause() {
        // Two restores fail: the first is reported, failed == 2, every
        // other slot restored, `during` carries the query's error.
        let (mut table, mut ctx) = setup(4);
        ctx.fail_restore = alloc::vec![1, 3];
        let err = run::<()>(&mut table, &mut ctx, &request(&[0, 1, 2, 3]), |_scope| {
            Err(RewindError::Caller(Fault(99)))
        })
        .unwrap_err();
        assert_eq!(
            err,
            WithRewoundError::Restore {
                slot: 1,
                error: Fault(1),
                failed: 2,
                during: Some(RewindError::Caller(Fault(99))),
            }
        );
        assert_eq!(ctx.restore_calls, alloc::vec![0, 1, 2, 3]);
        assert_eq!(ctx.ents[0], 1000.0);
        assert_eq!(ctx.ents[2], 1200.0);
        // Failed restores leave those slots rewound: reported, not hidden.
        assert_eq!(ctx.ents[1], 125.0);
        assert_eq!(ctx.ents[3], 325.0);
    }

    #[test]
    fn nested_rewind_to_another_time_keeps_the_true_present_backup() {
        // Rewind to t1, then inside the query to t2: present called
        // once per slot, restore writes the pre-t1 present state.
        let (mut table, mut ctx) = setup(2);
        run(&mut table, &mut ctx, &request(&[0, 1]), |scope| {
            assert_eq!(scope.ctx().ents, alloc::vec![25.0, 125.0]);
            scope.rewind(&RewindRequest {
                target_time_ms: 0,
                candidates: &[0, 1],
                exclude: &[],
                cull: Cull::None,
            })?;
            assert_eq!(scope.ctx().ents, alloc::vec![0.0, 100.0]);
            assert_eq!(scope.present_of(1), Some(&P(1100.0)));
            Ok(())
        })
        .unwrap();
        assert_eq!(ctx.present_calls, alloc::vec![0, 1]);
        assert_eq!(ctx.ents, alloc::vec![1000.0, 1100.0]);
    }

    #[test]
    fn repeated_rewind_to_same_time_is_idempotent() {
        // Multi-pellet: one rewind per pellet at one time applies each
        // slot once and backs it up once.
        let (mut table, mut ctx) = setup(2);
        run(&mut table, &mut ctx, &request(&[0, 1, 0, 1]), |scope| {
            for _ in 0..7 {
                scope.rewind(&request(&[0, 1]))?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(ctx.present_calls, alloc::vec![0, 1]);
        assert_eq!(ctx.apply_calls, alloc::vec![(0, 25.0), (1, 125.0)]);
        assert_eq!(ctx.restore_calls, alloc::vec![0, 1]);
        assert_eq!(ctx.ents, alloc::vec![1000.0, 1100.0]);
    }

    #[test]
    fn piercing_query_that_changes_rewound_entities_is_restored_whole() {
        let (mut table, mut ctx) = setup(2);
        run(&mut table, &mut ctx, &request(&[0, 1]), |scope| {
            // The query unlinks/kills what it hit: arbitrary world edits.
            scope.ctx().ents[0] = -1.0;
            scope.ctx().ents[1] = -2.0;
            Ok(())
        })
        .unwrap();
        assert_eq!(ctx.ents, alloc::vec![1000.0, 1100.0]);
    }

    #[test]
    fn excluded_slots_are_never_touched() {
        let (mut table, mut ctx) = setup(3);
        let req = RewindRequest {
            target_time_ms: 50,
            candidates: &[0, 1, 2],
            exclude: &[1],
            cull: Cull::None,
        };
        run(&mut table, &mut ctx, &req, |scope| {
            assert_eq!(scope.ctx().ents, alloc::vec![25.0, 1100.0, 225.0]);
            Ok(())
        })
        .unwrap();
        assert_eq!(ctx.present_calls, alloc::vec![0, 2]);
        assert_eq!(ctx.restore_calls, alloc::vec![0, 2]);
    }

    #[test]
    fn later_exclude_restores_an_already_rewound_slot_to_present() {
        // First request rewinds slot 1; a later request in the same
        // scope excludes it, so it goes back to present immediately
        // instead of staying rewound where it could clip through
        // the shooter. It stays touched: scope exit restores it
        // again, and present was still taken only once.
        let (mut table, mut ctx) = setup(3);
        run(&mut table, &mut ctx, &request(&[0, 1, 2]), |scope| {
            assert_eq!(scope.ctx().ents, alloc::vec![25.0, 125.0, 225.0]);
            scope.rewind(&RewindRequest {
                target_time_ms: 50,
                candidates: &[0, 1, 2],
                exclude: &[1],
                cull: Cull::None,
            })?;
            assert_eq!(scope.ctx().ents, alloc::vec![25.0, 1100.0, 225.0]);
            assert_eq!(scope.rewound_to(1), None);
            // A still later request may rewind it again.
            scope.rewind(&request(&[1]))?;
            assert_eq!(scope.ctx().ents[1], 125.0);
            assert_eq!(scope.rewound_to(1), Some(50));
            Ok(())
        })
        .unwrap();
        assert_eq!(ctx.ents, alloc::vec![1000.0, 1100.0, 1200.0]);
        assert_eq!(ctx.present_calls, alloc::vec![0, 1, 2]);
        assert_eq!(ctx.restore_calls, alloc::vec![0, 1, 2]);
    }

    #[test]
    fn culled_and_empty_slots_are_never_touched() {
        let (mut table, mut ctx) = setup(3);
        table.clear(2).unwrap();
        let req = RewindRequest {
            target_time_ms: 50,
            candidates: &[0, 1, 2],
            exclude: &[],
            cull: Cull::Range(crate::RangeFilter {
                origin: [25.0, 0.0, 0.0],
                radius: 10.0,
            }),
        };
        run(&mut table, &mut ctx, &req, |scope| {
            assert_eq!(scope.touched().collect::<Vec<_>>(), alloc::vec![0]);
            Ok(())
        })
        .unwrap();
        assert_eq!(ctx.present_calls, alloc::vec![0]);
        assert_eq!(ctx.restore_calls, alloc::vec![0]);
        assert_eq!(ctx.ents, alloc::vec![1000.0, 1100.0, 1200.0]);
    }

    #[test]
    fn out_of_range_slot_refuses_the_request_before_any_closure() {
        let (mut table, mut ctx) = setup(2);
        for req in [
            request(&[0, 5]),
            RewindRequest {
                target_time_ms: 50,
                candidates: &[0],
                exclude: &[5],
                cull: Cull::None,
            },
        ] {
            let err = run::<()>(&mut table, &mut ctx, &req, |_scope| Ok(())).unwrap_err();
            assert!(matches!(
                err,
                WithRewoundError::Rewind(RewindError::Table(AntilagError::SlotOutOfRange {
                    slot: 5,
                    slot_count: 2
                }))
            ));
        }
        assert!(ctx.present_calls.is_empty());
        assert!(ctx.apply_calls.is_empty());
        assert!(ctx.restore_calls.is_empty());
        assert_eq!(ctx.ents, alloc::vec![1000.0, 1100.0]);
    }

    #[test]
    fn backup_is_empty_and_history_unchanged_after_every_exit() {
        // Normal, query-error, apply-error and restore-error exits all
        // leave the backup empty and the history exactly as recorded,
        // and a fresh scope afterwards behaves normally.
        for mode in 0..4 {
            let (mut table, mut ctx) = setup(2);
            match mode {
                2 => ctx.fail_apply = Some(1),
                3 => ctx.fail_restore = alloc::vec![0],
                _ => {}
            }
            let _ = run::<()>(&mut table, &mut ctx, &request(&[0, 1]), |_scope| {
                if mode == 1 {
                    Err(RewindError::Caller(Fault(99)))
                } else {
                    Ok(())
                }
            });
            assert!(table.saved.is_empty(), "mode {mode}");
            for slot in 0..2 {
                let samples: Vec<(i32, f32)> = table
                    .samples(slot)
                    .unwrap()
                    .map(|s| (s.time_ms, s.state.0))
                    .collect();
                assert_eq!(
                    samples,
                    alloc::vec![(0, slot as f32 * 100.0), (100, slot as f32 * 100.0 + 50.0)],
                    "mode {mode}"
                );
            }
            ctx.fail_apply = None;
            ctx.fail_restore.clear();
            run(&mut table, &mut ctx, &request(&[0]), |scope| {
                assert_eq!(scope.ctx().ents[0], 25.0);
                Ok(())
            })
            .unwrap();
        }
    }

    #[test]
    fn rewind_never_grows_the_backup_allocation() {
        // Capacity before == capacity after, with every slot touched
        // and duplicate candidates.
        let (mut table, mut ctx) = setup(8);
        let capacity = table.saved.capacity();
        assert_eq!(capacity, 8);
        run(
            &mut table,
            &mut ctx,
            &request(&[0, 1, 2, 3, 4, 5, 6, 7, 0, 7, 3]),
            |scope| {
                for _ in 0..3 {
                    scope.rewind(&request(&[7, 6, 5, 4, 3, 2, 1, 0]))?;
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(table.saved.capacity(), capacity);
        assert_eq!(ctx.present_calls.len(), 8);
    }
}
