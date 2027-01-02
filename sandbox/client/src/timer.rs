//! The course timer as the player sees it. The server keeps the
//! clock (`sandbox-server`'s timer) and publishes four numbers in
//! the player state; this module only turns them into the two
//! lines the HUD draws. Nothing here measures time itself: a
//! running clock is the snapshot's server time less the start the
//! server published.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use sandbox_shared::timer;

// ANCHOR: format_time
/// `m:ss.mmm`, the way a speedrun reads.
pub fn format_time(ms: i32) -> String {
    let ms = ms.max(0);
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}
// ANCHOR_END: format_time

// ANCHOR: timer_lines
/// The lines to draw, from the timer words and the server time of
/// the snapshot being drawn. Nothing before the first run begins.
pub fn lines(state: i32, start: i32, elapsed: i32, best: i32, now: i32) -> Vec<String> {
    let mut lines = Vec::new();
    match state {
        timer::RUNNING => lines.push(format!("TIME {}", format_time(now - start))),
        timer::FINISHED => lines.push(format!("DONE {}", format_time(elapsed))),
        _ => return lines,
    }
    lines.push(if best > 0 {
        format!("BEST {}", format_time(best))
    } else {
        String::from("BEST --")
    });
    lines
}
// ANCHOR_END: timer_lines

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_minutes_seconds_milliseconds() {
        assert_eq!(format_time(0), "0:00.000");
        assert_eq!(format_time(12_450), "0:12.450");
        assert_eq!(format_time(61_005), "1:01.005");
        assert_eq!(format_time(-5), "0:00.000");
    }

    #[test]
    fn nothing_is_drawn_before_the_first_run() {
        assert!(lines(timer::IDLE, 0, 0, 0, 5000).is_empty());
    }

    #[test]
    fn a_running_clock_counts_from_the_start_the_server_published() {
        assert_eq!(
            lines(timer::RUNNING, 4000, 0, 0, 16_500),
            ["TIME 0:12.500", "BEST --"]
        );
    }

    #[test]
    fn a_running_clock_shows_the_best_so_far() {
        assert_eq!(
            lines(timer::RUNNING, 0, 9000, 9000, 1000),
            ["TIME 0:01.000", "BEST 0:09.000"]
        );
    }

    #[test]
    fn a_finished_run_shows_its_time_and_the_best() {
        assert_eq!(
            lines(timer::FINISHED, 0, 12_000, 9000, 99_999),
            ["DONE 0:12.000", "BEST 0:09.000"]
        );
    }
}
