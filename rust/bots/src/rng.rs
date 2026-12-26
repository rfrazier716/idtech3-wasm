//! Per-instance seedable RNG for the statistical bot layer (M3).
//!
//! C botlib drew through `BotLib_Rand` (`be_interface.h:58-62`),
//! which is plain `rand()` in the product and a separately seeded
//! stream in harness matches, with `random()` defined as
//! `(BotLib_Rand() & 0x7fff) / 0x7fff` and `crandom()` as
//! `2.0 * (random() - 0.5)` (`q_shared.h:677-678`). The Rust
//! replacement is an instantiable value instead of a process-global
//! stream: each botlib instance (and, via [`BotRng::child`], each
//! bot) owns its stream, so mixed C/Rust matches and repeat runs
//! are reproducible under a seed. The draw sequence deliberately
//! does not match C `rand()`; the architecture doc
//! (`docs/botlib-architecture.md`, "State and randomness") only
//! requires a seedable stream of botlib's own.
//!
//! One endpoint differs: C `random()` can return exactly 1.0
//! (when `rand() & 0x7fff == 0x7fff`, probability 1/32768), which
//! several C call sites mishandle (index one past the end in
//! `RandomString`, `BotChooseInitialChatMessage`, and
//! `GeneticSelection`). [`BotRng::random`] returns `[0, 1)`, so
//! those fallouts do not occur; the call sites still handle the
//! boundary defensively where C's loop shape is preserved.

/// Seed used by [`BotRng::default`]. Any fixed value would do;
/// this one is the splitmix64 golden-gamma constant, so a default
/// stream is not the degenerate all-zero state.
pub const DEFAULT_SEED: u64 = 0x9e37_79b9_7f4a_7c15;

/// A seedable random stream: splitmix64 (`state += golden gamma`,
/// then the Stafford variant-13 mix). Period 2^64, no zero-state
/// trap (seed 0 is a valid, distinct stream), and cheap enough
/// that chat/goal draws never matter next to routing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BotRng {
    state: u64,
}

impl Default for BotRng {
    fn default() -> BotRng {
        BotRng::new(DEFAULT_SEED)
    }
}

impl BotRng {
    pub fn new(seed: u64) -> BotRng {
        BotRng { state: seed }
    }

    /// Restart the stream from `seed`, discarding its history.
    pub fn reseed(&mut self, seed: u64) {
        self.state = seed;
    }

    /// The current raw state. Saving it and later passing it to
    /// [`BotRng::new`] resumes the stream exactly, which is how a
    /// match snapshot carries RNG state.
    pub fn state(&self) -> u64 {
        self.state
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    /// C `random()`: uniform in `[0, 1)`. Uses the top 24 bits,
    /// exactly representable in `f32`, so every value is a
    /// multiple of 2^-24 and 1.0 never occurs.
    pub fn random(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 * (1.0 / 16_777_216.0)
    }

    /// C `crandom()`: uniform in `[-1, 1)`.
    pub fn crandom(&mut self) -> f32 {
        2.0 * (self.random() - 0.5)
    }

    /// Uniform index in `[0, n)`, the `random() * n` truncation
    /// idiom the C chat/genetic code uses. `n == 0` returns 0
    /// (C would compute index 0 and then read out of bounds or
    /// fall through its scan loop; callers here check emptiness).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        let index = (self.random() * n as f32) as usize;
        if index >= n { n - 1 } else { index }
    }

    /// Derive an independent child stream, e.g. one per bot from
    /// the instance stream. Consumes one draw from `self`, so
    /// children derived in sequence differ, and the whole tree is
    /// reproducible from the root seed.
    pub fn child(&mut self) -> BotRng {
        BotRng::new(self.next_u64())
    }

    /// Adapt to the `&mut dyn FnMut() -> f32` draw source the M2
    /// weight evaluator takes (`weight::WeightConfig::evolve` and
    /// friends), so one stream feeds both layers.
    pub fn random_fn(&mut self) -> impl FnMut() -> f32 + '_ {
        move || self.random()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_stream() {
        let mut a = BotRng::new(42);
        let mut b = BotRng::new(42);
        for _ in 0..1000 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        // Resuming from a saved state continues the stream.
        let saved = a.state();
        let next = a.next_u64();
        assert_eq!(BotRng::new(saved).next_u64(), next);
        // Reseeding restarts it.
        a.reseed(42);
        assert_eq!(a.next_u64(), BotRng::new(42).next_u64());
    }

    #[test]
    fn different_seeds_differ_and_zero_is_valid() {
        assert_ne!(BotRng::new(0).next_u64(), BotRng::new(1).next_u64());
        let mut rng = BotRng::new(0);
        let first = rng.next_u64();
        assert_ne!(first, rng.next_u64());
    }

    #[test]
    fn random_and_crandom_ranges() {
        let mut rng = BotRng::new(7);
        let mut sum = 0.0f64;
        let n = 100_000;
        for _ in 0..n {
            let r = rng.random();
            assert!((0.0..1.0).contains(&r), "random() = {r}");
            sum += r as f64;
            let c = rng.crandom();
            assert!((-1.0..1.0).contains(&c), "crandom() = {c}");
        }
        // Mean of uniform[0,1) over 100k draws: sd of the mean is
        // ~0.0009, so 0.01 is a very loose sanity bound.
        let mean = sum / n as f64;
        assert!((mean - 0.5).abs() < 0.01, "mean = {mean}");
    }

    #[test]
    fn below_covers_range_and_handles_zero() {
        let mut rng = BotRng::new(99);
        assert_eq!(rng.below(0), 0);
        let mut seen = [false; 6];
        for _ in 0..10_000 {
            let i = rng.below(6);
            assert!(i < 6);
            seen[i] = true;
        }
        assert!(seen.iter().all(|&s| s));
        assert_eq!(BotRng::new(1).below(1), 0);
    }

    #[test]
    fn children_are_independent_and_reproducible() {
        let mut root_a = BotRng::new(1234);
        let mut root_b = BotRng::new(1234);
        let mut child_a1 = root_a.child();
        let mut child_a2 = root_a.child();
        let mut child_b1 = root_b.child();
        assert_eq!(child_a1.next_u64(), child_b1.next_u64());
        assert_ne!(child_a1.next_u64(), child_a2.next_u64());
    }

    #[test]
    fn random_fn_feeds_weight_style_consumers() {
        let mut rng = BotRng::new(5);
        let mut expected = BotRng::new(5);
        let mut draw = rng.random_fn();
        for _ in 0..10 {
            assert_eq!(draw(), expected.random());
        }
    }
}
