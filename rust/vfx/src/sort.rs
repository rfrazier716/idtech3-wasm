//! Back-to-front ordering of blended effects.
//!
//! Precedent, not a transcription: Tremulous's
//! `CG_CompactAndSortParticles` sorts live particles by view distance
//! before drawing blended ones. Stock Quake III draws local entities in
//! list order and lets the renderer sort by shader; a game that needs
//! per-effect order within one shader asks for it here.
//!
//! The key is depth along the view direction, `(p - eye) . forward`,
//! not Euclidean distance, so effects at the same depth beside each
//! other keep a stable order. Sorting is `sort_unstable_by` over
//! `(depth descending by total order, age index ascending)`: a total
//! order, so the result is fully determined (equal depths keep pool
//! age order, NaN depths sort deterministically) and no allocation
//! happens once the scratch list has reached the pool's capacity
//! (an unreservable capacity grows on demand instead of panicking).
//! Cost is O(n log n) per call; a game calls it only for the pools
//! that need it.

use alloc::vec::Vec;

use contracts::Vec3;

/// Reusable scratch for a back-to-front order. Game-owned; reserve it
/// to the pool capacity at session begin.
#[derive(Clone, Debug, Default)]
pub struct DepthOrder {
    keys: Vec<(f32, u32)>,
}

impl DepthOrder {
    pub fn with_capacity(capacity: usize) -> Self {
        let mut keys = Vec::new();
        let _ = keys.try_reserve_exact(capacity);
        Self { keys }
    }

    /// Orders `positions` (in pool age order, oldest first, as
    /// [`crate::EffectPool::iter`] yields them) back to front as seen
    /// from `eye` looking along `forward`. Replaces the previous order.
    pub fn sort_back_to_front(
        &mut self,
        positions: impl IntoIterator<Item = Vec3>,
        eye: Vec3,
        forward: Vec3,
    ) {
        self.keys.clear();
        for (index, position) in positions.into_iter().enumerate() {
            let delta = deterministic_math::sub(position, eye);
            // `+ 0.0` folds -0.0 to 0.0 so equal zero depths keep
            // age order instead of total order splitting them.
            let depth = deterministic_math::dot(delta, forward) + 0.0;
            self.keys.push((depth, index as u32));
        }
        self.keys
            .sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    }

    /// Age indices, farthest first ([`crate::EffectPool::get`]).
    pub fn indices(&self) -> impl ExactSizeIterator<Item = usize> + '_ {
        self.keys.iter().map(|&(_, i)| i as usize)
    }
}
