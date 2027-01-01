//! Deterministic time: the wait queue and the caller's randomness.
//!
//! Time is integer server milliseconds (`time_ms: i32`) passed in by
//! the game on every call; the crate has no clock. A wait schedules an
//! exact `due` time, so when it fires does not depend on the tick rate
//! beyond "the first tick at or after `due`" (stock `G_RunThink`:
//! `nextthink > level.time` waits). Comparisons are plain `i32`, as in
//! stock; a server up 24.8 days wraps, as stock does.
//!
//! Randomness comes only from the caller's [`ScriptRng`] (the game
//! seeds it from `InitInfo::random_seed`), drawn in a fixed order: one
//! draw per `WaitRange` or `WaitStock` step and per `pick_one` emit, in
//! step order. The same seed, inputs and times give the same run.

/// The caller's deterministic random source.
pub trait ScriptRng {
    fn next_u32(&mut self) -> u32;

    /// The stock `crandom()` from the same stream: `2.0 * (r - 0.5)`
    /// with `r = (x & 0x7fff) / 32767.0f` in `f32` (the QVM's doubles
    /// are 4 bytes), `x` the next draw. A game that drives its stream
    /// from stock `rand()` gets the stock values.
    fn crandom_stock(&mut self) -> f32 {
        let x = self.next_u32();
        let _ = x;
        todo!("fill 8b: q_shared.h random()/crandom() in f32")
    }
}

/// `min..=max` from one draw, unbiased enough for timing and exactly
/// reproducible: `min + ((x as u64 * span) >> 32)` with
/// `span = max - min + 1` as `u64`. `min > max` is refused at load.
pub fn draw_range(rng: &mut impl ScriptRng, min: i32, max: i32) -> i32 {
    let _ = (rng, min, max);
    todo!("fill 8b: multiply-shift, i64 span so i32::MIN..=i32::MAX works")
}

/// The stock think time `level.time + (wait + random * crandom) * 1000`
/// exactly as the QVM computes it: every operand `f32` (`level.time`
/// converted first, so past 2^24 ms the sum loses milliseconds), then
/// truncated toward zero into `int` (`g_target.c` `Use_Target_Delay`,
/// `g_trigger.c` `multi_trigger` and `func_timer_think`).
pub fn stock_next_think(level_time: i32, wait_s: f32, random_s: f32, crandom: f32) -> i32 {
    let _ = (level_time, wait_s, random_s, crandom);
    todo!("fill 8b: f32 arithmetic, C float->int conversion semantics")
}

/// The stock spawn-time clamp `if (random >= wait) random = wait -
/// FRAMETIME;` kept with its quirk: `FRAMETIME` is 100 (milliseconds)
/// and `wait` is seconds, so a clamped `random` goes far negative
/// (`func_timer` applies it always, `trigger_multiple` only when
/// `wait >= 0`). Offered for games reproducing stock spawn; the crate
/// never applies it by itself.
pub fn stock_clamp_random(wait_s: f32, random_s: f32) -> f32 {
    let _ = (wait_s, random_s);
    todo!("fill 8b: g_trigger.c SP_func_timer")
}

/// A fixed-capacity queue of items due at times, popped in `(due,
/// insertion order)` order: equal due times fire first-scheduled
/// first, never by hash or address.
#[derive(Clone, Debug)]
pub struct TimerQueue<T> {
    /// `(due, seq, item)`, kept sorted.
    slots: alloc::vec::Vec<(i32, u32, T)>,
    capacity: usize,
    next_seq: u32,
}

impl<T> TimerQueue<T> {
    /// Storage reserved now; never grows past `capacity`.
    pub fn with_capacity(capacity: usize) -> Self {
        // Reserved once here so load can build the queue; the
        // scheduling behavior is slice 8b. A capacity that cannot be
        // reserved grows on demand instead of panicking.
        let mut slots = alloc::vec::Vec::new();
        let _ = slots.try_reserve(capacity);
        TimerQueue {
            slots,
            capacity,
            next_seq: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Schedules `item`; hands it back when the queue is full (nothing
    /// is evicted: a dropped wait is reported, a silently lost older
    /// one would not be).
    pub fn schedule(&mut self, due: i32, item: T) -> Result<(), T> {
        let _ = (due, item, self.next_seq);
        todo!("fill 8b: stable insert after equal dues")
    }

    /// The earliest item with `due <= now`, if any.
    pub fn pop_due(&mut self, now: i32) -> Option<(i32, T)> {
        let _ = now;
        todo!("fill 8b")
    }

    /// Drops every item `keep` refuses, order kept.
    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        self.slots.retain(|(_, _, t)| keep(t));
    }

    /// Empties the queue; insertion order restarts at zero.
    pub fn clear(&mut self) {
        self.slots.clear();
        self.next_seq = 0;
    }
}
