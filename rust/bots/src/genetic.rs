//! Genetic parent/child selection (`be_ai_gen.c`), used by the
//! guest's interbreeding step (`ai_main.c:560-589`): ranks are
//! `kills * 2 - deaths` per client slot, `-1` for empty slots, and
//! the two parents' goal fuzzy logic is interbred into the child,
//! which is then mutated.
//!
//! Exact quirk preserved, and it is the whole behavior: the
//! roulette draw in `GeneticSelection` is commented out in C
//! (`//sum *= random();`, `be_ai_gen.c:67`), so when any rank is
//! positive the subtraction walk always lands on the *last*
//! positive-rank slot, regardless of rank magnitudes. Parents are
//! therefore the two highest-indexed slots with positive rank
//! (highest first), and the child is the highest-indexed remaining
//! slot whose rank is below the remaining maximum (the reversed
//! ranking `max - rank` is positive exactly there), or a uniform
//! random remaining slot when all remaining ranks are equal (the
//! reversed sum is then 0 and the fallback scan runs). Rank
//! magnitude only matters through its sign and, for the child,
//! whether it equals the maximum. This is preserved because it is
//! observable in interbreeding outcomes and M2 precedent is to
//! keep C quirks; fixing the roulette is a behavior change for
//! the arbiter to call, flagged in the M3 report.
//!
//! The fallback scan (all ranks zero or negative) starts at a
//! uniform random index and walks forward, wrapping, to the first
//! non-negative rank. C computes the start as
//! `random() * numranks`, which can equal `numranks` when
//! `random()` returns exactly 1.0 and reads one past the array;
//! [`BotRng::below`] never does.

extern crate alloc;

use alloc::vec::Vec;

use crate::rng::BotRng;

/// Largest rank table C accepts: the fixed `float rankings[256]`
/// stack buffer in `GeneticParentsAndChildSelection`
/// (`be_ai_gen.c:93-101`).
pub const MAX_RANKS: usize = 256;

/// `GeneticSelection` (`be_ai_gen.c:50-82`): pick one slot from
/// `rankings`, skipping negative entries. See the module docs for
/// why this is deterministic whenever a positive rank exists.
/// Returns 0 for an empty or all-negative table, as C does (its
/// scan finds nothing and falls through to `return 0`).
pub fn selection(rng: &mut BotRng, rankings: &[f32]) -> usize {
    let mut sum = 0.0f32;
    for &rank in rankings {
        if rank < 0.0 {
            continue;
        }
        sum += rank;
    }
    if sum > 0.0 {
        // C has `//sum *= random();` commented out here; without
        // it the walk returns the last positive-rank slot.
        for (i, &rank) in rankings.iter().enumerate() {
            if rank < 0.0 {
                continue;
            }
            sum -= rank;
            if sum <= 0.0 {
                return i;
            }
        }
    }
    // Select randomly: start at a uniform index, walk forward
    // (wrapping) to the first non-negative rank.
    if rankings.is_empty() {
        return 0;
    }
    let mut index = rng.below(rankings.len());
    for _ in 0..rankings.len() {
        if rankings[index] >= 0.0 {
            return index;
        }
        index = (index + 1) % rankings.len();
    }
    0
}

/// `GeneticParentsAndChildSelection` (`be_ai_gen.c:90-134`):
/// choose two distinct parents and a distinct child from the rank
/// table. `None` is C's `qfalse` (with all three outputs zeroed):
/// more than [`MAX_RANKS`] entries, or fewer than three
/// non-negative ranks. The child is selected from the reversed
/// rankings (`max - rank` over the slots the parents did not
/// take), so the worst remaining bot is the one replaced, subject
/// to the module-level quirk.
pub fn parents_and_child(rng: &mut BotRng, ranks: &[f32]) -> Option<(usize, usize, usize)> {
    if ranks.len() > MAX_RANKS {
        return None;
    }
    // C counts a rank valid unless it is < 0, so NaN counts.
    let valid = ranks
        .iter()
        .filter(|&&rank| rank.partial_cmp(&0.0) != Some(core::cmp::Ordering::Less))
        .count();
    if valid < 3 {
        return None;
    }
    let mut rankings: Vec<f32> = ranks.to_vec();
    let parent1 = selection(rng, &rankings);
    rankings[parent1] = -1.0;
    let parent2 = selection(rng, &rankings);
    rankings[parent2] = -1.0;
    // Reverse the remaining rankings around their maximum.
    let mut max = 0.0f32;
    for &rank in &rankings {
        if rank < 0.0 {
            continue;
        }
        if rank > max {
            max = rank;
        }
    }
    for rank in &mut rankings {
        if *rank < 0.0 {
            continue;
        }
        *rank = max - *rank;
    }
    let child = selection(rng, &rankings);
    Some((parent1, parent2, child))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_returns_last_positive_rank() {
        // be_ai_gen.c:67: the roulette draw is commented out, so
        // magnitudes do not matter, only the last positive slot.
        let mut rng = BotRng::new(1);
        assert_eq!(selection(&mut rng, &[100.0, 1.0, 1.0]), 2);
        assert_eq!(selection(&mut rng, &[1.0, 100.0, 0.0]), 1);
        assert_eq!(selection(&mut rng, &[0.0, 0.0, 5.0, -1.0]), 2);
        // No RNG draw is consumed on this path: the stream is
        // untouched, as in C.
        assert_eq!(rng.state(), BotRng::new(1).state());
    }

    #[test]
    fn selection_fallback_scans_from_random_start() {
        // All-zero ranks: sum is 0, fallback picks the random
        // start itself (every rank is >= 0). Reproducible by seed.
        let mut rng = BotRng::new(42);
        let mut probe = BotRng::new(42);
        let expected = probe.below(4);
        assert_eq!(selection(&mut rng, &[0.0, 0.0, 0.0, 0.0]), expected);
        // Negative entries are skipped by the forward walk.
        let mut rng = BotRng::new(42);
        let picked = selection(&mut rng, &[-1.0, 0.0, -1.0, -1.0]);
        assert_eq!(picked, 1);
        // All negative or empty: C falls through to 0.
        assert_eq!(selection(&mut BotRng::new(3), &[-1.0, -2.0]), 0);
        assert_eq!(selection(&mut BotRng::new(3), &[]), 0);
    }

    #[test]
    fn parents_are_last_two_positive_slots() {
        // Ranks as ai_main.c builds them: kills*2-deaths, -1 for
        // empty slots. Best bot is slot 0 by rank, but C picks
        // parents by slot order, not merit.
        let ranks = [20.0, -1.0, 3.0, 7.0, -1.0, 1.0];
        let (p1, p2, child) = parents_and_child(&mut BotRng::new(9), &ranks).unwrap();
        assert_eq!((p1, p2), (5, 3));
        // Remaining: slot 0 (20) and slot 2 (3); max is 20, so
        // reversed ranks are 0 and 17; child is slot 2, the last
        // (only) positive reversed rank.
        assert_eq!(child, 2);
    }

    #[test]
    fn child_is_last_below_max_remaining() {
        // Parents take slots 4 and 3. Remaining ranks 5, 5, 1:
        // max 5, reversed 0, 0, 4, so the child is slot 2 even
        // though slots 0 and 1 tie for best remaining.
        let ranks = [5.0, 5.0, 1.0, 9.0, 9.0];
        let (p1, p2, child) = parents_and_child(&mut BotRng::new(9), &ranks).unwrap();
        assert_eq!((p1, p2, child), (4, 3, 2));
    }

    #[test]
    fn equal_remaining_ranks_pick_random_child() {
        // Parents take slots 3 and 2 (positive), remaining slots
        // 0 and 1 both rank 4: reversed ranks are 0, 0, sum 0, so
        // the child comes from the random fallback scan.
        let ranks = [4.0, 4.0, 4.0, 4.0];
        let mut rng = BotRng::new(123);
        let (p1, p2, child) = parents_and_child(&mut rng, &ranks).unwrap();
        assert_eq!((p1, p2), (3, 2));
        assert!(child < 2, "child = {child}");
        // Same seed, same child.
        let again = parents_and_child(&mut BotRng::new(123), &ranks).unwrap();
        assert_eq!(again, (p1, p2, child));
    }

    #[test]
    fn zero_ranks_still_select_three_distinct() {
        // Three valid (non-negative) zero ranks: parents come
        // from the fallback scan and are distinct because each
        // pick is marked -1 before the next.
        let ranks = [0.0, 0.0, 0.0, -1.0];
        let (p1, p2, child) = parents_and_child(&mut BotRng::new(77), &ranks).unwrap();
        assert_ne!(p1, p2);
        assert_ne!(p1, child);
        assert_ne!(p2, child);
        assert!(p1 < 3 && p2 < 3 && child < 3);
    }

    #[test]
    fn rejects_too_many_and_too_few() {
        let mut rng = BotRng::new(1);
        // be_ai_gen.c:97-101: more than 256 ranks.
        assert_eq!(parents_and_child(&mut rng, &[1.0; MAX_RANKS + 1]), None);
        assert!(parents_and_child(&mut rng, &[1.0; MAX_RANKS]).is_some());
        // be_ai_gen.c:104-112: fewer than three valid bots.
        assert_eq!(parents_and_child(&mut rng, &[1.0, 2.0, -1.0]), None);
        assert_eq!(parents_and_child(&mut rng, &[]), None);
        assert_eq!(parents_and_child(&mut rng, &[-1.0; 64]), None);
        // NaN ranks count as valid in C (the test is rank < 0),
        // so this table passes the three-valid check.
        let picked = parents_and_child(&mut rng, &[f32::NAN, 1.0, 1.0]).unwrap();
        assert_ne!(picked.0, picked.1);
        assert_ne!(picked.0, picked.2);
        assert_ne!(picked.1, picked.2);
    }
}
