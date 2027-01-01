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
//! pool is an age-ordered ring whose storage is reserved at
//! construction when the capacity is reservable (the game's own `T`,
//! no per-effect allocation), removal is the step closure answering
//! `false`, and a double free cannot be expressed. A capacity too
//! large to reserve does not panic; storage then grows on demand up
//! to that capacity, so the no-allocation-after-construction
//! guarantee covers reservable capacities only.
//!
//! Kept: capacity never grows; a spawn into a full pool evicts the
//! oldest live effect; iteration and stepping run oldest to newest.
//!
//! Spawn chains: in stock, the walk goes oldest to newest through
//! `prev`, and an entity allocated during the walk is linked at the
//! head, rewriting the then-newest entity's `prev` to point at the
//! child, so the walk reaches children of older entities in the same
//! frame ("will be present this frame"). The one exception is a
//! child of whichever entity is newest when it is walked: that
//! entity's next pointer was already grabbed as the sentinel, so
//! stock misses the child until next frame. Grandchildren follow the
//! same rule: stock steps any grandchild whose parent was not the
//! newest when walked, and with two self-replicating effects the
//! stock walk never ends, because eviction keeps feeding it.
//!
//! Deliberate differences, both bounding work per pass at twice the
//! capacity: the crate steps children of the newest entity in the
//! same pass, where stock does not, and defers every grandchild to
//! the next pass, where stock steps those whose parent was not the
//! newest. Children of older entities match stock order. Whether
//! both differences are acceptable is Ryan's open question on the
//! campaign issue; the reviewer's recommendation is to accept them.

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
/// is stepped later in the same pass (module docs give the stock
/// walk rule and the two deliberate differences). If the pool is
/// full when it joins, the
/// oldest live effect is evicted and dropped.
pub struct Spawner<'a, T> {
    pending: &'a mut VecDeque<T>,
    capacity: usize,
}

impl<T> Spawner<'_, T> {
    /// Queues `item` to join the pool this pass. Beyond `capacity`
    /// spawns in one pass, the earliest queued spawn is dropped, so
    /// the pass still ends with the newest effects.
    pub fn spawn(&mut self, item: T) {
        if self.capacity == 0 {
            return;
        }
        if self.pending.len() >= self.capacity {
            self.pending.pop_front();
        }
        self.pending.push_back(item);
    }
}

impl<T> EffectPool<T> {
    /// A pool that holds at most `capacity` effects, with its storage
    /// reserved now when reservable (module docs). A zero capacity
    /// holds nothing: every spawn is
    /// handed straight back.
    pub fn with_capacity(capacity: usize) -> Self {
        // `try_reserve` so a hostile huge capacity cannot panic here;
        // storage then grows on demand instead of up front.
        let mut live = VecDeque::new();
        let _ = live.try_reserve_exact(capacity);
        let mut pending = VecDeque::new();
        let _ = pending.try_reserve_exact(capacity);
        Self {
            live,
            pending,
            capacity,
        }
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
        if self.capacity == 0 {
            return Some(item);
        }
        let evicted = if self.live.len() >= self.capacity {
            self.live.pop_front()
        } else {
            None
        };
        self.live.push_back(item);
        evicted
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
    pub fn retain_step(&mut self, mut f: impl FnMut(&mut T) -> bool) {
        self.live.retain_mut(|item| f(item));
    }

    /// Steps every effect oldest to newest with a [`Spawner`] for
    /// children; an effect whose closure answers `false` is removed.
    /// Children spawned during the pass join after every older effect,
    /// evicting the oldest when full, and are stepped once in this
    /// same pass. Children they spawn join too but are first stepped
    /// next pass. No allocation once storage is reserved (module
    /// docs).
    pub fn step(&mut self, mut f: impl FnMut(&mut T, &mut Spawner<'_, T>) -> bool) {
        let Self {
            live,
            pending,
            capacity,
        } = self;
        let capacity = *capacity;
        pending.clear();
        // Pass 1: every effect live at entry, oldest to newest.
        live.retain_mut(|item| {
            let mut spawner = Spawner { pending, capacity };
            f(item, &mut spawner)
        });
        // Merge children, evicting the oldest (already stepped) when
        // full; they form the tail segment.
        let mut merged = 0usize;
        while let Some(item) = pending.pop_front() {
            if capacity == 0 {
                break;
            }
            if live.len() >= capacity {
                live.pop_front();
            }
            live.push_back(item);
            merged += 1;
        }
        // Pass 2: the merged children, once, in spawn order. What
        // they spawn queues in `pending` and is merged below without
        // being stepped this pass (module docs). Rotating the child
        // segment to the front lets each child pop, step, and push
        // back if it survives, restoring age order in linear work
        // instead of a shifting `remove` per dead child.
        let older = live.len() - merged;
        live.rotate_left(older);
        for _ in 0..merged {
            let mut item = live.pop_front().expect("merged child");
            let keep = {
                let mut spawner = Spawner { pending, capacity };
                f(&mut item, &mut spawner)
            };
            if keep {
                live.push_back(item);
            }
        }
        // Merge grandchildren for the next pass.
        while let Some(item) = pending.pop_front() {
            if capacity == 0 {
                break;
            }
            if live.len() >= capacity {
                live.pop_front();
            }
            live.push_back(item);
        }
    }
}
