//! Bounded, oldest-evicting effect pools.
//!
//! C is the spec: `CG_InitLocalEntities`, `CG_AllocLocalEntity`,
//! `CG_FreeLocalEntity` and the walk in `CG_AddLocalEntities`
//! (`engine/code/cgame/cg_localents.c`). Stock keeps a doubly linked
//! active list and a singly linked free list over a static array;
//! allocation always succeeds by freeing the oldest active entity, and
//! the per-frame walk goes oldest to newest so entities spawned while
//! stepping (trails, puffs) are stepped in the same frame.
//!
//! Not carried over: the intrusive linked lists, the static array, the
//! `memset` on allocation and the `CG_Error` on a double free. Here the
//! pool is an age-ordered ring reserved once at construction (the
//! game's own `T`, no per-effect allocation), removal is the step
//! closure answering `false`, and a double free cannot be expressed.
//!
//! Kept: capacity never grows; a spawn into a full pool evicts the
//! oldest live effect; iteration and stepping run oldest to newest;
//! effects spawned during a step are stepped in the same pass, after
//! every older effect, in spawn order.
//!
//! Deliberate difference: an effect spawned during a step is stepped
//! once in that pass, but effects *it* spawns wait for the next pass,
//! so a self-replicating effect cannot loop forever within one frame
//! (stock would). Work per pass is therefore at most twice the
//! capacity.

use alloc::collections::VecDeque;

/// A fixed-capacity pool of the game's effects, oldest first.
///
/// Game-owned; sized at session begin and dropped at session end.
#[derive(Clone, Debug)]
pub struct EffectPool<T> {
    /// Live effects, oldest at the front.
    live: VecDeque<T>,
    /// Effects spawned during the current [`Self::step`], not yet live.
    pending: VecDeque<T>,
    capacity: usize,
}

/// Spawns children from inside [`EffectPool::step`].
///
/// A spawned effect joins the pool after every effect already live and
/// is stepped later in the same pass. If the pool is full when it
/// joins, the oldest live effect is evicted and dropped.
pub struct Spawner<'a, T> {
    pending: &'a mut VecDeque<T>,
    capacity: usize,
}

impl<T> Spawner<'_, T> {
    /// Queues `item` to join the pool this pass. Beyond `capacity`
    /// spawns in one pass, the earliest queued spawn is dropped, so
    /// the pass still ends with the newest effects.
    pub fn spawn(&mut self, item: T) {
        let _ = (&mut self.pending, self.capacity, item);
        todo!("fill: queue into pending, oldest-evicting at capacity")
    }
}

impl<T> EffectPool<T> {
    /// A pool that holds at most `capacity` effects, with its storage
    /// reserved now. A zero capacity holds nothing: every spawn is
    /// handed straight back.
    pub fn with_capacity(capacity: usize) -> Self {
        let _ = capacity;
        todo!("fill: reserve live and pending to capacity")
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.live.len()
    }

    pub fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    /// Adds `item` as the newest effect. When the pool is full the
    /// oldest effect is evicted and returned (stock
    /// `CG_AllocLocalEntity` freeing `cg_activeLocalEntities.prev`);
    /// with zero capacity `item` itself comes back.
    pub fn spawn(&mut self, item: T) -> Option<T> {
        let _ = item;
        todo!("fill: evict front when full, push back")
    }

    /// The newest effect, for setting it up right after a spawn.
    pub fn newest_mut(&mut self) -> Option<&mut T> {
        self.live.back_mut()
    }

    /// The effect at age position `index` (0 is the oldest), as
    /// [`crate::DepthOrder`] indices name them.
    pub fn get(&self, index: usize) -> Option<&T> {
        self.live.get(index)
    }

    /// Drops every effect; capacity and storage are kept.
    pub fn clear(&mut self) {
        self.live.clear();
        self.pending.clear();
    }

    /// Oldest to newest.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &T> + DoubleEndedIterator {
        self.live.iter()
    }

    /// Oldest to newest.
    pub fn iter_mut(&mut self) -> impl ExactSizeIterator<Item = &mut T> + DoubleEndedIterator {
        self.live.iter_mut()
    }

    /// Steps every effect oldest to newest; an effect whose closure
    /// answers `false` is removed. Relative order of survivors is
    /// kept. No spawning; see [`Self::step`] for that.
    pub fn retain_step(&mut self, f: impl FnMut(&mut T) -> bool) {
        let _ = f;
        todo!("fill: retain_mut over live")
    }

    /// Steps every effect oldest to newest with a [`Spawner`] for
    /// children; an effect whose closure answers `false` is removed.
    /// Children spawned during the pass join after every older effect,
    /// evicting the oldest when full, and are stepped once in this
    /// same pass (stock walk order). Children they spawn join too but
    /// are first stepped next pass. No allocation.
    pub fn step(&mut self, f: impl FnMut(&mut T, &mut Spawner<'_, T>) -> bool) {
        let _ = f;
        todo!("fill: step live, merge pending with eviction, step merged once")
    }
}
