//! The tick schedule: how long one game tick is, how many ticks the time a
//! frame brings runs, when the server must restart instead of ticking, and
//! how long until the next tick is due.
//!
//! The rules, as the stock server keeps them (`SV_Frame` and
//! `SV_FrameMsec` in `sv_main.c` are the reference):
//!
//! - a tick lasts `1000 / sv_fps` whole milliseconds, then stretched by the
//!   time scale and truncated; an `sv_fps` below 1 is corrected to 10;
//! - a tick never lasts less than a millisecond: a time scale that would
//!   make it so is lowered to `sv_fps / 1000` and the tick is 1 ms;
//! - the time a frame brings is banked; every whole tick in the bank runs,
//!   oldest first, and the rest stays banked for the next frame;
//! - before ticking, the server restarts the map when its clock nears the
//!   32nd bit or the snapshot entity ring's counter nears it, and runs a
//!   pending `map_restart` once the map clock reaches it. Those take the
//!   frame: no tick runs;
//! - the wait until the next tick is reckoned from the setting's float
//!   value (`1000.0 / sv_fps`, truncated), not from the tick length, so it
//!   ignores the time scale and does not round the same way. Quirk, kept.

/// What `sv_fps` is corrected to when it is below 1.
pub const FALLBACK_FPS: i32 = 10;

/// Past this server clock the server restarts its map rather than let the
/// clock reach the sign bit (about 21 days).
pub const CLOCK_LIMIT: i32 = 0x7000_0000;

/// The snapshot entity ring's counter may not come within one ring of this.
pub const RING_LIMIT: i32 = 0x7FFF_FFFE;

/// How the game's time is cut into ticks.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// `sv_fps`, as an integer.
    pub fps: i32,
    /// The time scale.
    pub timescale: f32,
}

/// How long a tick lasts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tick {
    /// This many milliseconds, at least one.
    Lasts(i32),
    /// The time scale would make a tick shorter than a millisecond: it is
    /// lowered to the carried value and a tick lasts 1 ms.
    Floored(f32),
}

impl Tick {
    /// Milliseconds per tick.
    pub fn millis(self) -> i32 {
        match self {
            Tick::Lasts(ms) => ms,
            Tick::Floored(_) => 1,
        }
    }
}

impl Pace {
    /// The rate actually ticked at.
    pub fn fps(&self) -> i32 {
        if self.fps < 1 { FALLBACK_FPS } else { self.fps }
    }

    /// How long a tick lasts.
    pub fn tick(&self) -> Tick {
        let fps = self.fps();
        // whole milliseconds first, then the scale, then truncation
        let ms = ((1000 / fps) as f32 * self.timescale) as i32;
        if ms < 1 {
            Tick::Floored(fps as f32 / 1000.0)
        } else {
            Tick::Lasts(ms)
        }
    }
}

/// What the banked time runs this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    /// Ticks to run.
    pub ticks: i32,
    /// Milliseconds left banked.
    pub banked: i32,
}

/// Spend whole ticks of `tick_ms` from `banked` milliseconds.
pub fn spend(banked: i32, tick_ms: i32) -> Run {
    let tick_ms = tick_ms.max(1);
    if banked < tick_ms {
        return Run { ticks: 0, banked };
    }
    Run {
        ticks: banked / tick_ms,
        banked: banked % tick_ms,
    }
}

/// Milliseconds until the next tick is due, from the `sv_fps` setting's
/// float value and the banked time.
pub fn wait(fps: f32, banked: i32) -> i32 {
    let ms = (1000.0f32 / fps) as i32;
    if ms < banked {
        0
    } else {
        ms.wrapping_sub(banked)
    }
}

/// The clocks the server checks before ticking.
#[derive(Clone, Copy, Debug)]
pub struct Clocks {
    /// The server's clock, which runs across maps.
    pub server: i32,
    /// The map's clock.
    pub map: i32,
    /// When a pending `map_restart` is due on the map clock; 0 is none.
    pub restart_at: i32,
    /// The snapshot entity ring's running counter.
    pub ring_next: i32,
    /// The ring's size.
    pub ring_size: i32,
}

/// What the frame does instead of, or before, ticking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// Nothing holds the ticks back.
    Go,
    /// Restart the map: the server clock is about to wrap.
    ClockWraps,
    /// Restart the map: the snapshot entity counter is about to wrap.
    RingWraps,
    /// Run the pending `map_restart` (and clear it).
    Restart,
}

impl Clocks {
    /// Whether the frame may tick.
    pub fn hold(&self) -> Hold {
        if self.server > CLOCK_LIMIT {
            Hold::ClockWraps
        } else if self.ring_next >= RING_LIMIT.wrapping_sub(self.ring_size) {
            Hold::RingWraps
        } else if self.restart_at != 0 && self.map >= self.restart_at {
            Hold::Restart
        } else {
            Hold::Go
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pace(fps: i32, timescale: f32) -> Pace {
        Pace { fps, timescale }
    }

    #[test]
    fn a_tick_is_whole_milliseconds_before_scaling() {
        assert_eq!(pace(20, 1.0).tick(), Tick::Lasts(50));
        // 1000 / 30 = 33, not 33.33
        assert_eq!(pace(30, 1.0).tick(), Tick::Lasts(33));
        // 33 * 1.5 = 49.5, truncated
        assert_eq!(pace(30, 1.5).tick(), Tick::Lasts(49));
        assert_eq!(pace(20, 0.5).tick(), Tick::Lasts(25));
        // 1000 / 3000 = 0 before scaling: floored even at scale 1
        assert_eq!(pace(3000, 1.0).tick(), Tick::Floored(3.0));
    }

    #[test]
    fn a_scale_below_a_millisecond_is_floored() {
        assert_eq!(pace(20, 0.01).tick(), Tick::Floored(0.02));
        assert_eq!(pace(20, 0.01).tick().millis(), 1);
        assert_eq!(pace(20, 0.02).tick(), Tick::Lasts(1));
        assert_eq!(pace(20, 0.0).tick(), Tick::Floored(0.02));
    }

    #[test]
    fn fps_below_one_ticks_at_ten() {
        assert_eq!(pace(0, 1.0).tick(), Tick::Lasts(100));
        assert_eq!(pace(-5, 1.0).fps(), 10);
    }

    #[test]
    fn whole_ticks_are_spent_and_the_rest_banked() {
        assert_eq!(
            spend(49, 50),
            Run {
                ticks: 0,
                banked: 49
            }
        );
        assert_eq!(
            spend(50, 50),
            Run {
                ticks: 1,
                banked: 0
            }
        );
        assert_eq!(
            spend(120, 33),
            Run {
                ticks: 3,
                banked: 21
            }
        );
        assert_eq!(
            spend(0, 1),
            Run {
                ticks: 0,
                banked: 0
            }
        );
        // a debt is never spent, and is kept as it is
        assert_eq!(
            spend(-7, 50),
            Run {
                ticks: 0,
                banked: -7
            }
        );
    }

    #[test]
    fn the_wait_ignores_the_scale_and_rounds_from_the_float() {
        assert_eq!(wait(20.0, 0), 50);
        assert_eq!(wait(20.0, 30), 20);
        assert_eq!(wait(20.0, 50), 0);
        assert_eq!(wait(20.0, 70), 0);
        // 1000.0 / 30.0 = 33.33, truncated
        assert_eq!(wait(30.0, 0), 33);
        // a fractional setting counts in the wait, not in the tick
        assert_eq!(wait(7.5, 0), 133);
        // a zero setting saturates instead of trapping
        assert_eq!(wait(0.0, 10), i32::MAX - 10);
    }

    fn clocks() -> Clocks {
        Clocks {
            server: 1000,
            map: 1000,
            restart_at: 0,
            ring_next: 0,
            ring_size: 8192,
        }
    }

    #[test]
    fn holds_in_order() {
        assert_eq!(clocks().hold(), Hold::Go);
        let c = Clocks {
            server: CLOCK_LIMIT,
            ..clocks()
        };
        assert_eq!(c.hold(), Hold::Go);
        let c = Clocks {
            server: CLOCK_LIMIT + 1,
            ring_next: RING_LIMIT,
            restart_at: 5,
            ..clocks()
        };
        assert_eq!(c.hold(), Hold::ClockWraps);
        let c = Clocks {
            ring_next: RING_LIMIT - 8192,
            restart_at: 5,
            ..clocks()
        };
        assert_eq!(c.hold(), Hold::RingWraps);
        let c = Clocks {
            ring_next: RING_LIMIT - 8193,
            ..clocks()
        };
        assert_eq!(c.hold(), Hold::Go);
    }

    #[test]
    fn a_pending_restart_runs_once_its_time_comes() {
        let c = Clocks {
            restart_at: 1001,
            ..clocks()
        };
        assert_eq!(c.hold(), Hold::Go);
        let c = Clocks {
            restart_at: 1000,
            ..clocks()
        };
        assert_eq!(c.hold(), Hold::Restart);
        let c = Clocks {
            restart_at: 0,
            map: 0,
            ..clocks()
        };
        assert_eq!(c.hold(), Hold::Go);
    }
}
