//! Map orders: what the operator's `map`, `devmap`, `spmap` and `spdevmap`
//! commands ask for besides the level itself.
//!
//! - A command word starting with `sp` (any case) is a single-player
//!   order: the game becomes single player, warmup is switched off, the
//!   seat count is latched to 8, and bots are kicked. What follows `sp`
//!   decides cheats: exactly `devmap` (any case) allows them.
//! - Any other word allows cheats and kicks bots only when it is exactly
//!   `devmap` (any case). If the running game is single player, it goes
//!   back to free-for-all.
//!
//! The comparisons fold only ASCII letters, so `spDEVMAP` allows cheats and
//! `sp` alone is a single-player order without them.

/// Gametype numbers the order may force (game ABI, `bg_public.h`).
pub const FREE_FOR_ALL: i32 = 0;
pub const SINGLE_PLAYER: i32 = 2;

/// What one map command asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapOrder {
    /// Single player: warmup off, eight seats latched.
    pub single_player: bool,
    /// `sv_cheats` once the level is up.
    pub cheats: bool,
    /// Bots are dropped when the level spawns.
    pub kick_bots: bool,
    /// The gametype set before the level spawns, if any.
    pub gametype: Option<i32>,
}

/// Reads the command word the operator typed, given the gametype the
/// running game has now.
pub fn map_order(command: &[u8], gametype: i32) -> MapOrder {
    let is_devmap = |word: &[u8]| word.eq_ignore_ascii_case(b"devmap");
    match command {
        [s, p, rest @ ..] if [*s, *p].eq_ignore_ascii_case(b"sp") => MapOrder {
            single_player: true,
            cheats: is_devmap(rest),
            kick_bots: true,
            gametype: Some(SINGLE_PLAYER),
        },
        _ => {
            let dev = is_devmap(command);
            MapOrder {
                single_player: false,
                cheats: dev,
                kick_bots: dev,
                gametype: (gametype == SINGLE_PLAYER).then_some(FREE_FOR_ALL),
            }
        }
    }
}

/// What the operator's `map_restart` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restart {
    /// Nothing: a restart already ran this frame, or one is already counting down.
    Ignored,
    /// "Server is not running."
    NotRunning,
    /// The restart is put off until this server time (and announced as the warmup).
    After(i32),
    /// Maxclients or the gametype changed: the level is spawned again from scratch.
    Respawn,
    /// The game is restarted in place and every seat enters the world again.
    InPlace,
}

/// The `atoi` of the C library the engine is built with: blanks, an optional
/// sign and digits; a value past the 32-bit range wraps.
pub(crate) fn atoi(text: &[u8]) -> i32 {
    let mut rest = text;
    while let [b' ' | b'\t'..=b'\r', tail @ ..] = rest {
        rest = tail;
    }
    let negative = matches!(rest, [b'-', ..]);
    if let [b'-' | b'+', tail @ ..] = rest {
        rest = tail;
    }
    // musl's atoi: the digits accumulate in an int and wrap past its range.
    let value = rest
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .fold(0i32, |n, digit| {
            n.wrapping_mul(10).wrapping_sub(i32::from(digit - b'0'))
        });
    if negative {
        value
    } else {
        value.wrapping_neg()
    }
}

/// What the game looks like when `map_restart` is typed.
#[derive(Clone, Copy, Debug)]
pub struct RestartAsk<'a> {
    /// A restart already happened in this frame (the server id is the frame time).
    pub same_frame: bool,
    pub running: bool,
    /// A delayed restart is already counting down.
    pub pending: bool,
    /// The first argument, if the operator gave one.
    pub delay: Option<&'a [u8]>,
    /// `g_doWarmup` is not zero.
    pub warmup: bool,
    /// Maxclients or the gametype were changed since the level spawned.
    pub changed: bool,
    /// Server time, in milliseconds.
    pub time: i32,
}

/// The seconds a `map_restart` asks for: five unless given.
pub fn restart_delay(arg: Option<&[u8]>) -> i32 {
    arg.map_or(5, atoi)
}

/// Decides what `map_restart` does. The delay is five seconds unless given
/// (an unreadable one is zero); a delay with warmup off only schedules.
pub fn map_restart(ask: RestartAsk) -> Restart {
    if ask.same_frame {
        return Restart::Ignored;
    }
    if !ask.running {
        return Restart::NotRunning;
    }
    if ask.pending {
        return Restart::Ignored;
    }
    let delay = restart_delay(ask.delay);
    if delay != 0 && !ask.warmup {
        return Restart::After(ask.time.wrapping_add(delay.wrapping_mul(1000)));
    }
    if ask.changed {
        Restart::Respawn
    } else {
        Restart::InPlace
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_map_keeps_the_game() {
        let order = map_order(b"map", 4);
        assert_eq!(
            order,
            MapOrder {
                single_player: false,
                cheats: false,
                kick_bots: false,
                gametype: None
            }
        );
    }

    #[test]
    fn devmap_allows_cheats_and_kicks_bots_in_any_case() {
        for word in [&b"devmap"[..], b"DevMap", b"DEVMAP"] {
            let order = map_order(word, 0);
            assert!(order.cheats && order.kick_bots && !order.single_player);
        }
        assert!(!map_order(b"devmapx", 0).cheats);
        assert!(!map_order(b"devma", 0).kick_bots);
    }

    #[test]
    fn leaving_single_player_goes_back_to_free_for_all() {
        assert_eq!(
            map_order(b"map", SINGLE_PLAYER).gametype,
            Some(FREE_FOR_ALL)
        );
        assert_eq!(
            map_order(b"devmap", SINGLE_PLAYER).gametype,
            Some(FREE_FOR_ALL)
        );
        assert_eq!(map_order(b"map", 1).gametype, None);
    }

    #[test]
    fn sp_prefix_is_single_player_and_kicks_bots() {
        for word in [&b"spmap"[..], b"SPMAP", b"sp", b"Spanything"] {
            let order = map_order(word, 3);
            assert!(
                order.single_player && order.kick_bots && !order.cheats,
                "{word:?}"
            );
            assert_eq!(order.gametype, Some(SINGLE_PLAYER));
        }
        assert!(map_order(b"spdevmap", 0).cheats);
        assert!(map_order(b"sPDevMap", 0).cheats);
        assert!(!map_order(b"spdevmap2", 0).cheats);
        assert!(!map_order(b"s", 0).single_player);
        assert!(!map_order(b"", 0).single_player);
    }

    #[test]
    fn only_ascii_letters_fold() {
        assert!(!map_order(b"s\xd0map", 0).single_player);
    }

    fn ask() -> RestartAsk<'static> {
        RestartAsk {
            same_frame: false,
            running: true,
            pending: false,
            delay: None,
            warmup: true,
            changed: false,
            time: 1000,
        }
    }

    #[test]
    fn restart_waits_for_nothing_when_it_cannot_run() {
        assert_eq!(
            map_restart(RestartAsk {
                same_frame: true,
                running: false,
                ..ask()
            }),
            Restart::Ignored
        );
        assert_eq!(
            map_restart(RestartAsk {
                running: false,
                ..ask()
            }),
            Restart::NotRunning
        );
        assert_eq!(
            map_restart(RestartAsk {
                pending: true,
                ..ask()
            }),
            Restart::Ignored
        );
    }

    #[test]
    fn restart_delay_defaults_to_five_seconds_and_only_counts_without_warmup() {
        let cold = RestartAsk {
            warmup: false,
            ..ask()
        };
        assert_eq!(map_restart(cold), Restart::After(6000));
        assert_eq!(
            map_restart(RestartAsk {
                delay: Some(b" 2x"),
                ..cold
            }),
            Restart::After(3000)
        );
        assert_eq!(
            map_restart(RestartAsk {
                delay: Some(b"0"),
                ..cold
            }),
            Restart::InPlace
        );
        assert_eq!(
            map_restart(RestartAsk {
                delay: Some(b"soon"),
                ..cold
            }),
            Restart::InPlace
        );
        assert_eq!(map_restart(ask()), Restart::InPlace);
        assert_eq!(
            map_restart(RestartAsk {
                changed: true,
                ..ask()
            }),
            Restart::Respawn
        );
    }

    #[test]
    fn restart_delay_reads_like_atoi() {
        assert_eq!(atoi(b"-3"), -3);
        assert_eq!(atoi(b"+7z"), 7);
        assert_eq!(atoi(b"2147483648"), i32::MIN);
        assert_eq!(atoi(b"4294967297"), 1);
        assert_eq!(atoi(b"-"), 0);
    }
}
