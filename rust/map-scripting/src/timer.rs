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
    /// One draw, uniform over the full `u32` range: every bit must
    /// vary. [`draw_range`] (and so every `WaitRange` step) reads the
    /// high bits, so a stream that only fills the low bits, like
    /// stock `rand()`'s 15-bit result returned as-is, pins every
    /// range draw at its minimum. A game driving its stream from the
    /// stock generator returns the generator's full 32-bit state;
    /// [`ScriptRng::crandom_stock`] masks the low 15 bits itself, so
    /// stock `crandom()` values still come out exact.
    fn next_u32(&mut self) -> u32;

    /// The stock `crandom()` from the same stream: `2.0 * (r - 0.5)`
    /// with `r = (x & 0x7fff) / 32767.0f` in `f32` (the QVM's doubles
    /// are 4 bytes), `x` the next draw. Only the low 15 bits are
    /// read, so this stays stock-exact for a full-width stream whose
    /// low bits are the stock `rand()` sequence.
    fn crandom_stock(&mut self) -> f32 {
        // q_shared.h: random() ((rand() & 0x7fff) / ((float)0x7fff)),
        // crandom() (2.0 * (random() - 0.5)); QVM doubles are 4 bytes,
        // so every operation is f32.
        let r = (self.next_u32() & 0x7fff) as f32 / 32767.0f32;
        2.0f32 * (r - 0.5f32)
    }
}

/// `min..=max` from one draw, unbiased enough for timing and exactly
/// reproducible: `min + ((x as u64 * span) >> 32)` with
/// `span = max - min + 1` as `u64`. `min > max` is refused at load.
/// The draw must be uniform over the full `u32` range (see
/// [`ScriptRng::next_u32`]); a low-bits-only stream returns `min`
/// every time, by construction of the multiply-shift.
pub fn draw_range(rng: &mut impl ScriptRng, min: i32, max: i32) -> i32 {
    let x = rng.next_u32();
    if min >= max {
        // Load refuses min > max; a direct caller still gets a defined
        // answer and the draw is consumed either way.
        return min;
    }
    let span = (max as i64 - min as i64 + 1) as u64;
    (min as i64 + ((x as u64 * span) >> 32) as i64) as i32
}

/// The stock think time `level.time + (wait + random * crandom) * 1000`
/// exactly as the QVM computes it: every operand `f32` (`level.time`
/// converted first, so past 2^24 ms the sum loses milliseconds), then
/// truncated toward zero into `int` (`g_target.c` `Use_Target_Delay`,
/// `g_trigger.c` `multi_trigger` and `func_timer_think`).
pub fn stock_next_think(level_time: i32, wait_s: f32, random_s: f32, crandom: f32) -> i32 {
    // level.time + (wait + random * crandom()) * 1000, all f32, then
    // truncation toward zero. Rust's float-to-int conversion saturates
    // (and maps NaN to 0) where C is undefined out of range; in range
    // the two agree bit for bit.
    (level_time as f32 + (wait_s + random_s * crandom) * 1000.0f32) as i32
}

/// The stock spawn-time clamp `if (random >= wait) random = wait -
/// FRAMETIME;` kept with its quirk: `FRAMETIME` is 100 (milliseconds)
/// and `wait` is seconds, so a clamped `random` goes far negative
/// (`func_timer` applies it always, `trigger_multiple` only when
/// `wait >= 0`). Offered for games reproducing stock spawn; the crate
/// never applies it by itself.
pub fn stock_clamp_random(wait_s: f32, random_s: f32) -> f32 {
    if random_s >= wait_s {
        wait_s - 100.0f32
    } else {
        random_s
    }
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
        if self.slots.len() >= self.capacity {
            return Err(item);
        }
        // After every equal due: first-scheduled fires first.
        let at = self.slots.partition_point(|(d, _, _)| *d <= due);
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.slots.insert(at, (due, seq, item));
        Ok(())
    }

    /// The earliest item with `due <= now`, if any.
    pub fn pop_due(&mut self, now: i32) -> Option<(i32, T)> {
        if self.slots.first().is_some_and(|(due, _, _)| *due <= now) {
            let (due, _, item) = self.slots.remove(0);
            Some((due, item))
        } else {
            None
        }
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
