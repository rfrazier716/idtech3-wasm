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
        let prev_pos = prev_tr.position_at(self.prev.server_time_ms);
        match self.next {
            Some(next) => crate::math::lerp(
                prev_pos,
                next_tr.position_at(next.server_time_ms),
                self.fraction,
            ),
            None => prev_pos,
        }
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
    /// Entity numbers of the next snapshot in snapshot order, so a
    /// transition in a later call still reports in that order.
    next_order: [EntityNum; CAP],
    next_len: usize,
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
            next_order: [EntityNum::NONE; CAP],
            next_len: 0,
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
        mut entity_key: K,
        mut snapshot_key: S,
        mut on_event: F,
    ) -> Result<Option<SnapshotWindow>, TimelineError<E>>
    where
        K: FnMut(&EntityStateWords) -> Result<Option<EntityKey>, E>,
        S: FnMut(&SnapshotView<'_>) -> Result<SnapshotKey, E>,
        F: FnMut(SnapEvent) -> Result<(), E>,
    {
        let latest = snaps.cursor().number;
        if latest < self.processed_snap_num {
            return Err(TimelineError::SnapshotsWentBackwards {
                processed: self.processed_snap_num,
                latest,
            });
        }
        // Stage every change on a copy and commit only on success, so
        // any error leaves the timeline exactly as it was and the
        // next successful call redelivers this call's events.
        let mut staged = self.clone();
        loop {
            if let Some(next) = staged.next {
                if render_time_ms.wrapping_sub(next.server_time_ms) >= 0 {
                    staged.transition(&mut on_event)?;
                    continue;
                }
                break;
            }
            if staged.processed_snap_num >= latest {
                break;
            }
            let number = staged.processed_snap_num + 1;
            staged.processed_snap_num = number;
            let Some(view) = snaps.get(number) else {
                continue;
            };
            staged.arrive(&view, &mut entity_key, &mut snapshot_key, &mut on_event)?;
        }
        let window = staged.window(render_time_ms);
        *self = staged;
        Ok(window)
    }

    /// Takes in one newly read snapshot while `next` is empty: a
    /// reset (first snapshot or session epoch change) makes it the
    /// previous snapshot at once; otherwise it becomes the next
    /// snapshot and discontinuities against `prev` are reported.
    fn arrive<E, K, S, F>(
        &mut self,
        view: &SnapshotView<'_>,
        entity_key: &mut K,
        snapshot_key: &mut S,
        on_event: &mut F,
    ) -> Result<(), TimelineError<E>>
    where
        K: FnMut(&EntityStateWords) -> Result<Option<EntityKey>, E>,
        S: FnMut(&SnapshotView<'_>) -> Result<SnapshotKey, E>,
        F: FnMut(SnapEvent) -> Result<(), E>,
    {
        let key = snapshot_key(view).map_err(TimelineError::Caller)?;
        let mut presence = [Presence::default(); CAP];
        let mut order = [EntityNum::NONE; CAP];
        let mut len = 0usize;
        for words in view.entities {
            let Some(entity) = entity_key(words).map_err(TimelineError::Caller)? else {
                continue;
            };
            let index = entity.num.index();
            if index >= CAP {
                return Err(TimelineError::EntityOutOfRange(entity.num));
            }
            if presence[index].present {
                return Err(TimelineError::DuplicateEntity(entity.num));
            }
            presence[index] = Presence {
                present: true,
                epoch: entity.epoch,
            };
            order[len] = entity.num;
            len += 1;
        }
        let snap = SnapRef {
            number: view.number,
            server_time_ms: view.server_time_ms,
        };
        if self.prev.is_none() || key.epoch != self.key_prev.epoch {
            self.prev = Some(snap);
            self.next = None;
            self.key_prev = key;
            self.key_next = SnapshotKey::default();
            self.in_prev = presence;
            self.in_next = [Presence::default(); CAP];
            self.next_len = 0;
            on_event(SnapEvent::Reset {
                number: view.number,
            })
            .map_err(TimelineError::Caller)?;
            for num in &order[..len] {
                on_event(SnapEvent::EnterPvs(*num)).map_err(TimelineError::Caller)?;
            }
            return Ok(());
        }
        let prev = self.prev.expect("reset handled above");
        if view.server_time_ms.wrapping_sub(prev.server_time_ms) < 0 {
            return Err(TimelineError::TimeWentBackwards {
                prev_ms: prev.server_time_ms,
                next_ms: view.server_time_ms,
            });
        }
        self.next = Some(snap);
        self.key_next = key;
        self.in_next = presence;
        self.next_order = order;
        self.next_len = len;
        for num in &order[..len] {
            let before = self.in_prev[num.index()];
            if before.present && before.epoch != presence[num.index()].epoch {
                on_event(SnapEvent::Teleport(*num)).map_err(TimelineError::Caller)?;
            }
        }
        if key.player_epoch != self.key_prev.player_epoch {
            on_event(SnapEvent::PlayerTeleport).map_err(TimelineError::Caller)?;
        }
        Ok(())
    }

    /// Makes the next snapshot the previous one, reporting leaves in
    /// ascending entity number, then enters and carry-overs in the
    /// new snapshot's order.
    fn transition<E, F>(&mut self, on_event: &mut F) -> Result<(), TimelineError<E>>
    where
        F: FnMut(SnapEvent) -> Result<(), E>,
    {
        let next = self.next.take().expect("transition needs a next snapshot");
        for index in 0..CAP {
            if self.in_prev[index].present && !self.in_next[index].present {
                let num = EntityNum::new(index as i32, CAP as u32).expect("index is below CAP");
                on_event(SnapEvent::LeavePvs(num)).map_err(TimelineError::Caller)?;
            }
        }
        for i in 0..self.next_len {
            let num = self.next_order[i];
            let event = if self.in_prev[num.index()].present {
                SnapEvent::Transition(num)
            } else {
                SnapEvent::EnterPvs(num)
            };
            on_event(event).map_err(TimelineError::Caller)?;
        }
        self.prev = Some(next);
        self.key_prev = self.key_next;
        self.key_next = SnapshotKey::default();
        self.in_prev = self.in_next;
        self.in_next = [Presence::default(); CAP];
        self.next_len = 0;
        Ok(())
    }

    /// The window at `render_time_ms` without reading new snapshots.
    pub fn window(&self, render_time_ms: i32) -> Option<SnapshotWindow> {
        self.prev.map(|prev| SnapshotWindow {
            prev,
            next: self.next,
            fraction: self.interp_fraction(render_time_ms),
        })
    }

    /// `(render - prev) / (next - prev)` clamped to `0.0..=1.0`, as
    /// `((render - prev) as f32) / ((next - prev) as f32)` with
    /// wrapping integer differences; `0.0` without both snapshots or
    /// with equal times.
    pub fn interp_fraction(&self, render_time_ms: i32) -> f32 {
        let (Some(prev), Some(next)) = (self.prev, self.next) else {
            return 0.0;
        };
        let span = next.server_time_ms.wrapping_sub(prev.server_time_ms);
        if span <= 0 {
            return 0.0;
        }
        let into = render_time_ms.wrapping_sub(prev.server_time_ms);
        ((into as f32) / (span as f32)).clamp(0.0, 1.0)
    }

    /// Whether `num` is in the rendered (previous) snapshot.
    pub fn is_present(&self, num: EntityNum) -> bool {
        self.in_prev.get(num.index()).is_some_and(|p| p.present)
    }

    /// Whether `num` interpolates across the current window: present
    /// in both snapshots with the same epoch, and no session reset
    /// between them.
    pub fn interpolates(&self, num: EntityNum) -> bool {
        if self.prev.is_none() || self.next.is_none() || self.key_prev.epoch != self.key_next.epoch
        {
            return false;
        }
        let (Some(before), Some(after)) =
            (self.in_prev.get(num.index()), self.in_next.get(num.index()))
        else {
            return false;
        };
        before.present && after.present && before.epoch == after.epoch
    }

    /// Whether the local player interpolates across the current window
    /// (same player epoch in both snapshots).
    pub fn player_interpolates(&self) -> bool {
        self.prev.is_some()
            && self.next.is_some()
            && self.key_prev.epoch == self.key_next.epoch
            && self.key_prev.player_epoch == self.key_next.player_epoch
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
    use super::{SnapRef, SnapshotTimeline, SnapshotWindow};
    use crate::{Trajectory, TrajectoryKind};

    fn timeline(prev_ms: i32, next_ms: Option<i32>) -> SnapshotTimeline<8> {
        let mut tl = SnapshotTimeline::new();
        tl.prev = Some(SnapRef {
            number: 1,
            server_time_ms: prev_ms,
        });
        tl.next = next_ms.map(|server_time_ms| SnapRef {
            number: 2,
            server_time_ms,
        });
        tl
    }

    #[test]
    fn interp_fraction_clamps_to_unit_interval() {
        let tl = timeline(1000, Some(1050));
        assert_eq!(tl.interp_fraction(1025), 0.5);
        assert_eq!(tl.interp_fraction(1000), 0.0);
        assert_eq!(tl.interp_fraction(900), 0.0);
        assert_eq!(tl.interp_fraction(1050), 1.0);
        assert_eq!(tl.interp_fraction(1100), 1.0);
        assert_eq!(timeline(1000, Some(1000)).interp_fraction(1000), 0.0);
        assert_eq!(timeline(1000, None).interp_fraction(1025), 0.0);
        assert_eq!(SnapshotTimeline::<8>::new().interp_fraction(1025), 0.0);
        assert_eq!(SnapshotTimeline::<8>::new().window(1025), None);
        let window = tl.window(1025).unwrap();
        assert_eq!(window.prev.number, 1);
        assert_eq!(window.next.unwrap().number, 2);
        assert_eq!(window.fraction, 0.5);
    }

    #[test]
    fn window_interpolates_trajectories_at_snapshot_times() {
        let prev_tr = Trajectory {
            kind: TrajectoryKind::Linear,
            time_ms: 1000,
            duration_ms: 0,
            base: [0.0, 0.0, 0.0],
            delta: [100.0, 0.0, 0.0],
        };
        let next_tr = Trajectory {
            base: [10.0, 0.0, 0.0],
            ..prev_tr
        };
        let window = SnapshotWindow {
            prev: SnapRef {
                number: 1,
                server_time_ms: 1000,
            },
            next: Some(SnapRef {
                number: 2,
                server_time_ms: 1100,
            }),
            fraction: 0.0,
        };
        assert_eq!(window.interpolate(&prev_tr, &next_tr), [0.0, 0.0, 0.0]);
        let window = SnapshotWindow {
            fraction: 0.5,
            ..window
        };
        // prev_tr at 1000 is 0; next_tr at 1100 is 10 + 10 = 20.
        assert_eq!(window.interpolate(&prev_tr, &next_tr), [10.0, 0.0, 0.0]);
        let window = SnapshotWindow {
            next: None,
            fraction: 0.5,
            ..window
        };
        assert_eq!(window.interpolate(&prev_tr, &next_tr), [0.0, 0.0, 0.0]);
    }
}
