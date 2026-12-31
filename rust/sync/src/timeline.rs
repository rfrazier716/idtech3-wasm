//! The two-snapshot interpolation timeline: which snapshots the client
//! renders between, how far between them it is, and which entities
//! entered, left, carried over or jumped since the last call.
//!
//! The host owns the snapshot ring (`contracts::Snapshots`); the
//! timeline only remembers snapshot numbers and times and, per entity
//! number, whether it was present and its discontinuity epoch. The
//! game owns its decoded entity structs and reads the snapshot words
//! itself through `Snapshots::get` with the numbers the window names.
//!
//! Identity without wire offsets: the timeline never reads a word. The
//! game answers two closures. `entity_key` turns one entity's borrowed
//! words into an [`EntityKey`]: its number and an opaque epoch that
//! changes whenever the entity must not be interpolated from its last
//! state (stock games toggle a teleport bit; the game returns that bit,
//! or a reset counter, or anything else that changes). `snapshot_key`
//! turns a whole snapshot into a [`SnapshotKey`]: an epoch for the
//! session (a map restart or server count change resets everything)
//! and the local player's discontinuity epoch.
//!
//! Event order within one [`SnapshotTimeline::advance`]: when the
//! first snapshot arrives or the session epoch changes, a
//! [`SnapEvent::Reset`] then one [`SnapEvent::EnterPvs`] per entity in
//! snapshot order. When a next snapshot is read,
//! [`SnapEvent::Teleport`] for each entity present in both whose epoch
//! changed, then [`SnapEvent::PlayerTeleport`] if the player's epoch
//! changed. When render time reaches the next snapshot and it becomes
//! the previous one: [`SnapEvent::LeavePvs`] for each entity that is
//! gone (ascending entity number), then for each entity of the new
//! snapshot in snapshot order, [`SnapEvent::EnterPvs`] if it was absent
//! or [`SnapEvent::Transition`] if it carried over. Several snapshots
//! may be consumed in one call (a slow frame); their events come in
//! snapshot order.
//!
//! Errors: an `Err` from any closure, or a [`TimelineError`] the
//! timeline raises, leaves the timeline exactly as it was before the
//! call. Events already delivered in that call will be delivered again
//! by the next successful call, so delivery is exactly once per
//! successful `advance` and at least once overall.

use contracts::{EntityWords, Word};

use crate::{EntityNum, SnapshotView, Snapshots, Trajectory, Vec3};

/// One entity's words as the snapshot lends them (stock
/// `entityState_t` layout, uninterpreted).
pub type EntityStateWords = [Word; EntityWords::LEN];

/// What the game says about one entity in a snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntityKey {
    pub num: EntityNum,
    /// Changes whenever the entity must not be interpolated from its
    /// previous state (teleport, respawn, reuse of the number).
    pub epoch: u32,
}

/// What the game says about a whole snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotKey {
    /// Changes when the session restarts under the client (map
    /// restart, server count): every entity's history is dropped.
    pub epoch: u32,
    /// The local player's discontinuity epoch (stock teleport bit).
    pub player_epoch: u32,
}

/// A snapshot the timeline holds by number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapRef {
    pub number: i32,
    pub server_time_ms: i32,
}

/// Where render time sits: between `prev` and `next` at `fraction`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapshotWindow {
    pub prev: SnapRef,
    /// `None` while the next snapshot has not arrived; the game then
    /// holds or extrapolates from `prev` (trajectories extrapolate on
    /// their own).
    pub next: Option<SnapRef>,
    /// `(render - prev) / (next - prev)` clamped to `0.0..=1.0`; `0.0`
    /// without a next snapshot or when both have the same time.
    pub fraction: f32,
}

impl SnapshotWindow {
    /// An interpolated entity's position (stock
    /// `CG_InterpolateEntityPosition`): `prev_tr` evaluated at the
    /// previous snapshot's time, `next_tr` at the next one's, and
    /// [`crate::math::lerp`] between them by `fraction`. Without a
    /// next snapshot it is `prev_tr` at the previous snapshot's time.
    pub fn interpolate(&self, prev_tr: &Trajectory, next_tr: &Trajectory) -> Vec3 {
        let _ = (prev_tr, next_tr);
        todo!("fill: evaluate both at their snapshot times, lerp by fraction")
    }
}

/// What changed since the last [`SnapshotTimeline::advance`]; order is
/// in the module docs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapEvent {
    /// The first snapshot, or a new session epoch: drop every entity's
    /// history. `EnterPvs` follows for each entity of `number`.
    Reset { number: i32 },
    /// The entity is now in the rendered snapshot and was not.
    EnterPvs(EntityNum),
    /// The entity was in the rendered snapshot and is not any more
    /// (stock clients clear its state; Tremulous-style games run leave
    /// hooks).
    LeavePvs(EntityNum),
    /// The entity carried over into the new rendered snapshot (stock
    /// `CG_TransitionEntity`: copy next state to current, fire its
    /// entity event).
    Transition(EntityNum),
    /// The entity's epoch differs between the previous and next
    /// snapshot: do not interpolate it across this window.
    Teleport(EntityNum),
    /// The local player's epoch differs between the previous and next
    /// snapshot.
    PlayerTeleport,
}

/// Why [`SnapshotTimeline::advance`] stopped, other than a closure's
/// own error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineError<E> {
    /// A game closure returned this error.
    Caller(E),
    /// The game keyed an entity at or past the timeline's capacity.
    EntityOutOfRange(EntityNum),
    /// The game keyed two entities of one snapshot with one number.
    DuplicateEntity(EntityNum),
    /// The host's newest snapshot number is below one already
    /// processed (stock: "went backwards").
    SnapshotsWentBackwards { processed: i32, latest: i32 },
    /// A next snapshot's server time is before the previous one's.
    TimeWentBackwards { prev_ms: i32, next_ms: i32 },
}

/// Per entity number: present in a snapshot, and its epoch there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Presence {
    present: bool,
    epoch: u32,
}

/// The client's snapshot timeline, for entity numbers below `CAP`
/// (default the stock 1024). Game-owned session state; holds no
/// borrowed data between calls.
#[derive(Clone, Debug)]
pub struct SnapshotTimeline<const CAP: usize = 1024> {
    /// Highest snapshot number looked at (read or found missing).
    processed_snap_num: i32,
    prev: Option<SnapRef>,
    next: Option<SnapRef>,
    key_prev: SnapshotKey,
    key_next: SnapshotKey,
    in_prev: [Presence; CAP],
    in_next: [Presence; CAP],
}

impl<const CAP: usize> SnapshotTimeline<CAP> {
    /// A timeline that has seen no snapshot.
    pub fn new() -> Self {
        SnapshotTimeline {
            processed_snap_num: 0,
            prev: None,
            next: None,
            key_prev: SnapshotKey::default(),
            key_next: SnapshotKey::default(),
            in_prev: [Presence::default(); CAP],
            in_next: [Presence::default(); CAP],
        }
    }

    /// Reads every snapshot the host has that this timeline has not
    /// processed (skipping numbers `Snapshots::get` no longer holds),
    /// moves the window forward while `render_time_ms` has reached the
    /// next snapshot, reports what changed through `on_event`, and
    /// returns the window, `None` before the first snapshot.
    ///
    /// `entity_key` answers for one entity's words; `Ok(None)` means
    /// the game ignores that entity (it gets no events).
    /// `snapshot_key` answers for one snapshot. The order of events
    /// and the error contract are in the module docs.
    pub fn advance<E, K, S, F>(
        &mut self,
        snaps: &mut dyn Snapshots,
        render_time_ms: i32,
        entity_key: K,
        snapshot_key: S,
        on_event: F,
    ) -> Result<Option<SnapshotWindow>, TimelineError<E>>
    where
        K: FnMut(&EntityStateWords) -> Result<Option<EntityKey>, E>,
        S: FnMut(&SnapshotView<'_>) -> Result<SnapshotKey, E>,
        F: FnMut(SnapEvent) -> Result<(), E>,
    {
        let _ = (snaps, render_time_ms, entity_key, snapshot_key, on_event);
        let _ = (&self.key_prev, &self.key_next, &self.in_next);
        todo!(
            "fill: stage a copy, read/skip snapshots up to cursor, set next, \
             transition while render >= next, emit events, commit on Ok"
        )
    }

    /// The window at `render_time_ms` without reading new snapshots.
    pub fn window(&self, render_time_ms: i32) -> Option<SnapshotWindow> {
        let _ = render_time_ms;
        todo!("fill: prev/next refs and interp_fraction")
    }

    /// `(render - prev) / (next - prev)` clamped to `0.0..=1.0`, as
    /// `((render - prev) as f32) / ((next - prev) as f32)` with
    /// wrapping integer differences; `0.0` without both snapshots or
    /// with equal times.
    pub fn interp_fraction(&self, render_time_ms: i32) -> f32 {
        let _ = render_time_ms;
        todo!("fill: clamp to 0..=1, zero-width window is 0")
    }

    /// Whether `num` is in the rendered (previous) snapshot.
    pub fn is_present(&self, num: EntityNum) -> bool {
        self.in_prev.get(num.index()).is_some_and(|p| p.present)
    }

    /// Whether `num` interpolates across the current window: present
    /// in both snapshots with the same epoch, and no session reset
    /// between them.
    pub fn interpolates(&self, num: EntityNum) -> bool {
        let _ = num;
        todo!("fill: present in prev and next, epochs equal, session epochs equal")
    }

    /// Whether the local player interpolates across the current window
    /// (same player epoch in both snapshots).
    pub fn player_interpolates(&self) -> bool {
        todo!("fill: next present and key_prev.player_epoch == key_next.player_epoch")
    }

    /// The previous (rendered) snapshot, `None` before the first.
    pub fn prev(&self) -> Option<SnapRef> {
        self.prev
    }

    /// The next snapshot, `None` until it arrives.
    pub fn next(&self) -> Option<SnapRef> {
        self.next
    }

    /// Highest snapshot number processed so far.
    pub fn processed_snap_num(&self) -> i32 {
        self.processed_snap_num
    }

    /// Forgets everything, as at session start; the next `advance`
    /// starts with a [`SnapEvent::Reset`].
    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

impl<const CAP: usize> Default for SnapshotTimeline<CAP> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    // Window arithmetic needs no snapshots; snapshot-driven cases are
    // in tests/game_consumer.rs over a fake `Snapshots`.

    #[test]
    #[ignore = "fill: interp_fraction"]
    fn interp_fraction_clamps_to_unit_interval() {
        // prev at 1000, next at 1050: render 1025 -> 0.5; render 900
        // -> 0.0; render 1100 -> 1.0 (if not yet transitioned);
        // equal times -> 0.0; no next -> 0.0.
        todo!()
    }

    #[test]
    #[ignore = "fill: SnapshotWindow::interpolate"]
    fn window_interpolates_trajectories_at_snapshot_times() {
        // Linear prev_tr and next_tr: fraction 0 gives prev_tr at
        // prev time exactly; fraction 0.5 the midpoint; no next gives
        // prev_tr at prev time.
        todo!()
    }
}
