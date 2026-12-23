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
}
