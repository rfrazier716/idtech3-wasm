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
//! otherwise `apply` puts it there. Skipped slots are untouched by that
//! request, so a slot an earlier request of the scope rewound stays
//! where that request put it.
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
        let _ = request;
        let _ = (&mut self.present, &mut self.apply);
        todo!(
            "fill: bounds-check every candidate and exclude slot first; per candidate skip \
             excluded, empty and culled; first touch saves present (push, capacity never grows); \
             skip when applied_ms == target; else apply, recording applied_ms only on Ok"
        )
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
        let _ = (request, &mut present, &mut apply, &mut restore, query);
        let _ = Rewound {
            table: self,
            ctx,
            present: &mut present,
            apply: &mut apply,
        };
        todo!(
            "fill: discard a stale backup; build the scope; run the first request and, if it \
             succeeded, the query; then restore every saved slot in touch order through \
             restore, continuing past failures; clear the backup; fold the outcome into \
             Ok / Rewind / Restore"
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: with_rewound"]
    fn normal_query_sees_rewound_state_and_present_is_restored() {
        todo!()
    }

    #[test]
    #[ignore = "fill: with_rewound"]
    fn query_error_still_restores_every_touched_slot() {
        // Query returns Err after the rewind; Rewind(Caller) comes back.
        todo!()
    }

    #[test]
    #[ignore = "fill: with_rewound"]
    fn early_return_from_query_restores() {
        // `?` on a failing inner step and a plain early `return Ok(..)`.
        todo!()
    }

    #[test]
    #[ignore = "fill: rewind"]
    fn apply_error_mid_rewind_restores_applied_and_partial_slots() {
        // apply fails on the third of four candidates: slots one to
        // three are restored (three partially applied), four never
        // touched; Rewind(Caller) comes back.
        todo!()
    }

    #[test]
    #[ignore = "fill: rewind"]
    fn present_error_touches_nothing_for_that_slot() {
        todo!()
    }

    #[test]
    #[ignore = "fill: with_rewound"]
    fn restore_error_keeps_restoring_and_reports_first_failure_and_cause() {
        // Two restores fail: the first is reported, failed == 2, every
        // other slot restored, `during` carries the query's error.
        todo!()
    }

    #[test]
    #[ignore = "fill: rewind"]
    fn nested_rewind_to_another_time_keeps_the_true_present_backup() {
        // Rewind to t1, then inside the query to t2: present called
        // once per slot, restore writes the pre-t1 present state.
        todo!()
    }

    #[test]
    #[ignore = "fill: rewind"]
    fn repeated_rewind_to_same_time_is_idempotent() {
        // Multi-pellet: one rewind per pellet at one time applies each
        // slot once and backs it up once.
        todo!()
    }

    #[test]
    #[ignore = "fill: rewind"]
    fn piercing_query_that_changes_rewound_entities_is_restored_whole() {
        todo!()
    }

    #[test]
    #[ignore = "fill: rewind"]
    fn excluded_slots_are_never_touched() {
        todo!()
    }

    #[test]
    #[ignore = "fill: rewind"]
    fn culled_and_empty_slots_are_never_touched() {
        todo!()
    }

    #[test]
    #[ignore = "fill: rewind"]
    fn out_of_range_slot_refuses_the_request_before_any_closure() {
        todo!()
    }

    #[test]
    #[ignore = "fill: with_rewound"]
    fn backup_is_empty_and_history_unchanged_after_every_exit() {
        todo!()
    }

    #[test]
    #[ignore = "fill: with_rewound"]
    fn rewind_never_grows_the_backup_allocation() {
        // Capacity before == capacity after, with every slot touched
        // and duplicate candidates.
        todo!()
    }
}
