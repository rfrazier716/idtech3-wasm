//! Bounded, oldest-evicting pools.
//!
//! Oracle: `OracleLocalEnts` transcribes `CG_InitLocalEntities`,
//! `CG_AllocLocalEntity`, `CG_FreeLocalEntity` and the backwards walk
//! in `CG_AddLocalEntities` (`engine/code/cgame/cg_localents.c`) over
//! an index array (the linked lists as `prev`/`next` indices),
//! recording the visit order and which entity each alloc evicts.
//!
//! One deliberate difference from stock is pinned by
//! `children_spawned_in_step_are_stepped_same_pass` and
//! `grandchildren_wait_for_next_pass`: in stock, an entity allocated
//! during the walk is linked at the head and the walk, which grabbed
//! its `next` before stepping, never reaches it that frame. The
//! crate steps children spawned during a pass in that pass (the
//! scaffold's design), but grandchildren wait, bounding the work.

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
