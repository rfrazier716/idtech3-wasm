//! The course timer. The server owns it: the script says when a
//! run begins and ends (`timer_start`, `timer_stop`), this type
//! keeps the clock, and the server publishes its four numbers in
//! the player's `stats` words. Times are server levels times in
//! milliseconds, so they advance in server frames (50 ms at the
//! default 20 frames a second), not finer.
//!
//! The best time lives here and nowhere else: it is kept while the
//! server keeps the player, and it is not written anywhere. A new
//! session starts a new server and a new `Timer`.

use sandbox_shared::timer as words;

// ANCHOR: timer
/// One player's timer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timer {
    state: i32,
    start: i32,
    elapsed: i32,
    best: i32,
}

/// What ending a run produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finish {
    pub elapsed: i32,
    /// This run is the fastest of the session.
    pub best: bool,
}

impl Timer {
    /// Begin a run at `now`. Ignored while one is running: crossing
    /// the start line again does not reset the clock.
    pub fn start(&mut self, now: i32) -> bool {
        if self.state == words::RUNNING {
            return false;
        }
        self.state = words::RUNNING;
        self.start = now;
        true
    }

    /// End the run at `now`. `None` when none is running.
    pub fn stop(&mut self, now: i32) -> Option<Finish> {
        if self.state != words::RUNNING {
            return None;
        }
        self.state = words::FINISHED;
        self.elapsed = now.wrapping_sub(self.start).max(0);
        let best = self.best == 0 || self.elapsed < self.best;
        if best {
            self.best = self.elapsed;
        }
        Some(Finish {
            elapsed: self.elapsed,
            best,
        })
    }

    /// The four numbers the client reads, in the order of
    /// `sandbox_shared::timer`: state, start, elapsed, best.
    pub fn words(&self) -> [i32; 4] {
        [self.state, self.start, self.elapsed, self.best]
    }
}
// ANCHOR_END: timer

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_timer_is_idle_with_no_best() {
        assert_eq!(Timer::default().words(), [words::IDLE, 0, 0, 0]);
    }

    #[test]
    fn a_run_is_timed_from_start_to_stop() {
        let mut t = Timer::default();
        assert!(t.start(1000));
        assert_eq!(t.words(), [words::RUNNING, 1000, 0, 0]);
        let done = t.stop(13_450).unwrap();
        assert_eq!(
            done,
            Finish {
                elapsed: 12_450,
                best: true
            }
        );
        assert_eq!(t.words(), [words::FINISHED, 1000, 12_450, 12_450]);
    }

    #[test]
    fn stopping_without_a_run_does_nothing() {
        let mut t = Timer::default();
        assert_eq!(t.stop(500), None);
        t.start(0);
        t.stop(100);
        assert_eq!(t.stop(900), None, "a finished run cannot finish twice");
        assert_eq!(t.words()[2], 100);
    }

    #[test]
    fn starting_again_while_running_keeps_the_first_start() {
        let mut t = Timer::default();
        assert!(t.start(1000));
        assert!(!t.start(5000));
        assert_eq!(t.stop(6000).unwrap().elapsed, 5000);
    }

    #[test]
    fn a_slower_run_keeps_the_best_and_a_faster_one_replaces_it() {
        let mut t = Timer::default();
        t.start(0);
        t.stop(20_000);
        t.start(30_000);
        let slower = t.stop(55_000).unwrap();
        assert_eq!(
            slower,
            Finish {
                elapsed: 25_000,
                best: false
            }
        );
        assert_eq!(t.words()[2..], [25_000, 20_000]);
        t.start(60_000);
        let faster = t.stop(75_000).unwrap();
        assert_eq!(
            faster,
            Finish {
                elapsed: 15_000,
                best: true
            }
        );
        assert_eq!(t.words()[2..], [15_000, 15_000]);
    }

    #[test]
    fn a_run_in_progress_after_a_finish_leaves_the_best_showing() {
        let mut t = Timer::default();
        t.start(0);
        t.stop(9000);
        t.start(10_000);
        assert_eq!(t.words(), [words::RUNNING, 10_000, 9000, 9000]);
    }
}
