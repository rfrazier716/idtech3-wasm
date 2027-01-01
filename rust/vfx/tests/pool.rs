//! Bounded, oldest-evicting pools.
//!
//! Oracle: `OracleLocalEnts` transcribes `CG_InitLocalEntities`,
//! `CG_AllocLocalEntity`, `CG_FreeLocalEntity` and the backwards walk
//! in `CG_AddLocalEntities` (`engine/code/cgame/cg_localents.c`) over
//! an index array (the linked lists as `prev`/`next` indices),
//! recording the visit order and which entity each alloc evicts.
//!
//! Spawn chains: stock's walk goes oldest to newest through `prev`,
//! and an entity allocated during the walk is linked at the head,
//! rewriting the then-newest entity's `prev`, so children of older
//! entities are reached the same frame. A child of the entity that
//! is newest when walked is missed (its next pointer was already
//! the sentinel), and grandchildren are stepped whenever their
//! parent was not the newest. The crate's two deliberate
//! differences, pinned against the oracle walk below: it steps
//! children of the newest entity in the same pass, and defers every
//! grandchild to the next pass, bounding work per pass where two
//! self-replicating stock effects walk forever.

mod common;

use common::lcg;
use vfx::EffectPool;

/// Transcription of the stock local-entity lists. Slot `capacity` is
/// the sentinel. `prev` points at the newer neighbour, `next` at the
/// older, as in the C.
struct OracleLocalEnts {
    capacity: usize,
    next: Vec<Option<usize>>,
    prev: Vec<Option<usize>>,
    free_head: Option<usize>,
    values: Vec<Option<i32>>,
}

#[allow(clippy::needless_range_loop)]
impl OracleLocalEnts {
    fn new(capacity: usize) -> Self {
        // CG_InitLocalEntities.
        let mut next = vec![None; capacity + 1];
        for i in 0..capacity.saturating_sub(1) {
            next[i] = Some(i + 1);
        }
        next[capacity] = Some(capacity);
        let mut prev = vec![None; capacity + 1];
        prev[capacity] = Some(capacity);
        Self {
            capacity,
            next,
            prev,
            free_head: if capacity > 0 { Some(0) } else { None },
            values: vec![None; capacity + 1],
        }
    }

    fn free(&mut self, le: usize) {
        // CG_FreeLocalEntity.
        let prev = self.prev[le].expect("active");
        let next = self.next[le].expect("active");
        self.next[prev] = Some(next);
        self.prev[next] = Some(prev);
        self.next[le] = self.free_head;
        self.prev[le] = None;
        self.values[le] = None;
        self.free_head = Some(le);
    }

    /// CG_AllocLocalEntity; answers the evicted value, if any.
    fn alloc(&mut self, value: i32) -> Option<i32> {
        let mut evicted = None;
        if self.free_head.is_none() {
            let oldest = self.prev[self.capacity].expect("sentinel prev");
            evicted = self.values[oldest];
            self.free(oldest);
        }
        let le = self.free_head.expect("a slot");
        self.free_head = self.next[le];
        self.values[le] = Some(value);
        // Link into the active list at the head.
        let head = self.next[self.capacity].expect("sentinel next");
        self.next[le] = Some(head);
        self.prev[le] = Some(self.capacity);
        self.prev[head] = Some(le);
        self.next[self.capacity] = Some(le);
        evicted
    }

    /// The CG_AddLocalEntities walk order, oldest to newest.
    fn walk(&self) -> Vec<i32> {
        let mut out = Vec::new();
        let mut le = self.prev[self.capacity].expect("sentinel prev");
        while le != self.capacity {
            out.push(self.values[le].expect("active value"));
            le = self.prev[le].expect("prev");
        }
        out
    }

    /// The CG_AddLocalEntities walk with a spawn callback: `next`
    /// (the newer neighbour, `prev` in the C) is grabbed before the
    /// callback runs, exactly as the C grabs it before stepping, so
    /// an alloc during the callback rewrites the then-newest
    /// entity's `prev` and the walk reaches that child, unless the
    /// spawning entity was itself the newest. Stops after `cap`
    /// visits so a self-replicating stream can be pinned without
    /// hanging; answers the visit order and whether the cap cut it.
    fn walk_spawn(
        &mut self,
        cap: usize,
        mut spawn: impl FnMut(&mut Self, i32),
    ) -> (Vec<i32>, bool) {
        let mut out = Vec::new();
        let mut le = self.prev[self.capacity].expect("sentinel prev");
        while le != self.capacity {
            if out.len() >= cap {
                return (out, true);
            }
            let next = self.prev[le].expect("prev");
            let value = self.values[le].expect("active value");
            out.push(value);
            spawn(self, value);
            le = next;
        }
        (out, false)
    }

    fn free_value(&mut self, value: i32) {
        let slot = (0..self.capacity)
            .find(|&i| self.values[i] == Some(value))
            .expect("live value");
        self.free(slot);
    }
}

#[test]
fn seeded_spawn_free_streams_match_stock_lists() {
    for capacity in [1usize, 2, 7, 512] {
        let mut pool: EffectPool<i32> = EffectPool::with_capacity(capacity);
        let mut oracle = OracleLocalEnts::new(capacity);
        let mut state = 0x5eed_u64 ^ capacity as u64;
        let mut next_value = 0i32;
        for _ in 0..2000 {
            let roll = lcg(&mut state) % 3;
            if roll == 0 && !pool.is_empty() {
                let live: Vec<i32> = pool.iter().copied().collect();
                let victim = live[(lcg(&mut state) as usize) % live.len()];
                pool.retain_step(|item| *item != victim);
                oracle.free_value(victim);
            } else {
                let evicted = pool.spawn(next_value);
                assert_eq!(evicted, oracle.alloc(next_value), "capacity {capacity}");
                next_value += 1;
            }
            let live: Vec<i32> = pool.iter().copied().collect();
            assert_eq!(live, oracle.walk(), "capacity {capacity}");
            assert!(pool.len() <= capacity);
        }
    }
}

#[test]
fn full_pool_evicts_oldest_and_returns_it() {
    let mut pool = EffectPool::with_capacity(3);
    assert_eq!(pool.spawn(10), None);
    assert_eq!(pool.spawn(20), None);
    assert_eq!(pool.spawn(30), None);
    assert_eq!(pool.spawn(40), Some(10));
    assert_eq!(pool.len(), 3);
    assert_eq!(pool.iter().copied().collect::<Vec<_>>(), [20, 30, 40]);
}

#[test]
fn zero_capacity_hands_back_every_spawn() {
    let mut pool: EffectPool<i32> = EffectPool::with_capacity(0);
    assert_eq!(pool.spawn(1), Some(1));
    assert!(pool.is_empty());
    let mut visits = 0;
    pool.step(|_, spawner| {
        visits += 1;
        spawner.spawn(2);
        true
    });
    assert_eq!(visits, 0);
    assert!(pool.is_empty());
}

#[test]
fn step_visits_oldest_to_newest() {
    let mut pool = EffectPool::with_capacity(8);
    for value in 0..6 {
        pool.spawn(value);
    }
    let mut visited = Vec::new();
    pool.retain_step(|item| {
        visited.push(*item);
        *item % 2 == 0
    });
    assert_eq!(visited, [0, 1, 2, 3, 4, 5]);
    assert_eq!(pool.iter().copied().collect::<Vec<_>>(), [0, 2, 4]);
    visited.clear();
    pool.step(|item, _| {
        visited.push(*item);
        true
    });
    assert_eq!(visited, [0, 2, 4]);
}

#[test]
fn children_spawned_in_step_are_stepped_same_pass() {
    let mut pool = EffectPool::with_capacity(8);
    pool.spawn(1);
    pool.spawn(2);
    let mut visited = Vec::new();
    pool.step(|item, spawner| {
        visited.push(*item);
        if *item < 10 {
            spawner.spawn(*item + 10);
        }
        true
    });
    assert_eq!(visited, [1, 2, 11, 12]);
    assert_eq!(pool.iter().copied().collect::<Vec<_>>(), [1, 2, 11, 12]);
}

#[test]
fn grandchildren_wait_for_next_pass() {
    let mut pool = EffectPool::with_capacity(64);
    pool.spawn(0i32);
    let mut visits = 0;
    pool.step(|item, spawner| {
        visits += 1;
        spawner.spawn(*item + 1);
        true
    });
    assert_eq!(visits, 2);
    assert_eq!(pool.iter().copied().collect::<Vec<_>>(), [0, 1, 2]);
    visits = 0;
    pool.step(|item, spawner| {
        visits += 1;
        spawner.spawn(*item + 1);
        true
    });
    assert_eq!(visits, 6);
    assert_eq!(pool.len(), 9);
}

#[test]
fn children_of_older_entities_match_stock_walk() {
    // Entities 1 and 2 each spawn a child: stock reaches both
    // children this frame (alloc rewrites the then-newest `prev`),
    // in the same order the crate steps them.
    let mut oracle = OracleLocalEnts::new(8);
    oracle.alloc(1);
    oracle.alloc(2);
    let (stock, cut) = oracle.walk_spawn(100, |oracle, value| {
        if value < 10 {
            oracle.alloc(value + 10);
        }
    });
    assert!(!cut);
    assert_eq!(stock, [1, 2, 11, 12]);

    let mut pool = EffectPool::with_capacity(8);
    pool.spawn(1);
    pool.spawn(2);
    let mut visited = Vec::new();
    pool.step(|item, spawner| {
        visited.push(*item);
        if *item < 10 {
            spawner.spawn(*item + 10);
        }
        true
    });
    assert_eq!(visited, stock);
}

#[test]
fn child_of_newest_is_stepped_by_crate_but_missed_by_stock() {
    // A lone entity is the newest when walked: stock grabbed the
    // sentinel as its next pointer before stepping, so its child
    // first steps next frame. The crate steps it this pass.
    let mut oracle = OracleLocalEnts::new(8);
    oracle.alloc(0);
    let (stock, cut) = oracle.walk_spawn(100, |oracle, value| {
        if value == 0 {
            oracle.alloc(1);
        }
    });
    assert!(!cut);
    assert_eq!(stock, [0]);

    let mut pool = EffectPool::with_capacity(8);
    pool.spawn(0);
    let mut visited = Vec::new();
    pool.step(|item, spawner| {
        visited.push(*item);
        if *item == 0 {
            spawner.spawn(1);
        }
        true
    });
    assert_eq!(visited, [0, 1]);
    assert_eq!(pool.iter().copied().collect::<Vec<_>>(), [0, 1]);
}

#[test]
fn grandchild_stock_steps_is_deferred_by_crate() {
    // 1 and 2 spawn 10 and 20; 10 (not the newest when walked)
    // spawns 100. Stock steps 100 this frame; the crate defers
    // every grandchild to the next pass.
    let spawn_rule = |value: i32| match value {
        1 => Some(10),
        2 => Some(20),
        10 => Some(100),
        _ => None,
    };
    let mut oracle = OracleLocalEnts::new(8);
    for value in [1, 2, 3] {
        oracle.alloc(value);
    }
    let (stock, cut) = oracle.walk_spawn(100, |oracle, value| {
        if let Some(child) = spawn_rule(value) {
            oracle.alloc(child);
        }
    });
    assert!(!cut);
    assert_eq!(stock, [1, 2, 3, 10, 20, 100]);

    let mut pool = EffectPool::with_capacity(8);
    for value in [1, 2, 3] {
        pool.spawn(value);
    }
    let mut visited = Vec::new();
    pool.step(|item, spawner| {
        visited.push(*item);
        if let Some(child) = spawn_rule(*item) {
            spawner.spawn(child);
        }
        true
    });
    assert_eq!(visited, [1, 2, 3, 10, 20]);
    // The grandchild joined and steps next pass.
    assert_eq!(
        pool.iter().copied().collect::<Vec<_>>(),
        [1, 2, 3, 10, 20, 100]
    );
}

#[test]
fn stock_self_replicating_walk_never_ends() {
    // Two self-replicating effects: every visit spawns, eviction
    // keeps feeding the walk, and it never reaches the sentinel.
    // This is why the crate bounds a pass at twice the capacity.
    let mut oracle = OracleLocalEnts::new(64);
    oracle.alloc(0);
    oracle.alloc(1);
    let (stock, cut) = oracle.walk_spawn(10_000, |oracle, value| {
        oracle.alloc(value + 2);
    });
    assert!(cut);
    assert_eq!(stock.len(), 10_000);
}

#[test]
fn children_dying_in_second_pass_keep_survivor_order() {
    let mut pool = EffectPool::with_capacity(8);
    pool.spawn(1);
    pool.spawn(2);
    let mut visited = Vec::new();
    pool.step(|item, spawner| {
        visited.push(*item);
        match *item {
            1 => spawner.spawn(11),
            2 => {
                spawner.spawn(12);
                spawner.spawn(13);
            }
            _ => {}
        }
        *item != 12
    });
    assert_eq!(visited, [1, 2, 11, 12, 13]);
    assert_eq!(pool.iter().copied().collect::<Vec<_>>(), [1, 2, 11, 13]);
}

#[test]
fn spawns_in_a_full_pool_evict_oldest_at_merge() {
    let mut pool = EffectPool::with_capacity(4);
    for value in 0..4 {
        pool.spawn(value);
    }
    pool.step(|item, spawner| {
        if *item == 3 {
            spawner.spawn(100);
            spawner.spawn(101);
        }
        true
    });
    assert_eq!(pool.len(), 4);
    assert_eq!(pool.iter().copied().collect::<Vec<_>>(), [2, 3, 100, 101]);
}

#[test]
fn more_spawns_than_capacity_keep_newest() {
    let mut pool = EffectPool::with_capacity(4);
    pool.spawn(0);
    pool.spawn(1);
    pool.step(|item, spawner| {
        if *item == 1 {
            for child in 100..110 {
                spawner.spawn(child);
            }
        }
        true
    });
    assert_eq!(
        pool.iter().copied().collect::<Vec<_>>(),
        [106, 107, 108, 109]
    );
}

#[test]
fn storage_never_grows() {
    let mut pool = EffectPool::with_capacity(7);
    let mut state = 42u64;
    for value in 0..5000 {
        if lcg(&mut state).is_multiple_of(4) {
            pool.step(|item, spawner| {
                if *item % 3 == 0 {
                    spawner.spawn(*item + 100_000);
                }
                *item % 5 != 0
            });
        } else {
            pool.spawn(value);
        }
        assert_eq!(pool.capacity(), 7);
        assert!(pool.len() <= 7);
    }
}

#[test]
fn clear_keeps_capacity() {
    let mut pool = EffectPool::with_capacity(4);
    pool.spawn(1);
    pool.spawn(2);
    pool.clear();
    assert!(pool.is_empty());
    assert_eq!(pool.capacity(), 4);
    assert_eq!(pool.spawn(3), None);
    assert_eq!(pool.iter().copied().collect::<Vec<_>>(), [3]);
}

#[test]
fn get_and_newest_mut_follow_age_order() {
    let mut pool = EffectPool::with_capacity(4);
    assert_eq!(pool.get(0), None);
    assert_eq!(pool.newest_mut(), None);
    pool.spawn(10);
    pool.spawn(20);
    pool.spawn(30);
    assert_eq!(pool.get(0), Some(&10));
    assert_eq!(pool.get(2), Some(&30));
    assert_eq!(pool.get(3), None);
    *pool.newest_mut().unwrap() = 31;
    assert_eq!(pool.get(2), Some(&31));
}
