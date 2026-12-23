//! Pure clients: whether a client's `cp` report proves it runs what a pure
//! server (`sv_pure`) expects.
//!
//! The client names the pure checksums of the pk3s holding its cgame and ui,
//! then an `@`, then the pure checksum of every pk3 it has loaded, closed by
//! an encoded count. The server takes the report when:
//!
//! - the cgame and ui checksums are the ones of the pk3s the server itself
//!   finds `vm/cgame.qvm` and `vm/ui.qvm` in (no such pk3: never);
//! - no pk3 checksum is named twice;
//! - every named pk3 is one the server has loaded (only the first
//!   [`LOADED_LIMIT`] of the server's list count);
//! - the count is the server's checksum feed, folded by exclusive or with
//!   every named checksum and with how many were named.
//!
//! A report quoting a server id older than the one the current checksum
//! feed was made for answers an earlier map and is ignored outright.
//! Numbers are read like C's `atoi` ([`crate::settings`]).
use alloc::vec::Vec;

use crate::settings::number;

/// How many of the server's loaded pk3 checksums are compared at most.
pub const LOADED_LIMIT: usize = 1024;

/// What the server expects of a pure client.
#[derive(Clone, Copy, Debug)]
pub struct Expectation<'a> {
    /// Pure checksums of the pk3s holding `vm/cgame.qvm` and `vm/ui.qvm`;
    /// `None` when either is not in a pk3.
    pub game: Option<(i32, i32)>,
    /// The server's loaded pk3 pure checksums, as text separated by spaces.
    pub loaded: &'a [u8],
    /// The checksum feed of the current map.
    pub feed: i32,
    /// The server id the checksum feed was made for.
    pub feed_server_id: i32,
}

/// What a `cp` report means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purity {
    /// Answers an earlier map; nothing changes.
    Stale,
    /// The client runs what the server expects.
    Authentic,
    /// It does not; the client is dropped.
    Unpure,
}

/// Judges the words of a `cp` command (after the command name).
#[must_use]
pub fn judge(words: &[&[u8]], expected: &Expectation) -> Purity {
    let server_id = words.first().map_or(0, |w| number(w));
    if server_id < expected.feed_server_id {
        Purity::Stale
    } else if proves(words, expected) {
        Purity::Authentic
    } else {
        Purity::Unpure
    }
}

fn proves(words: &[&[u8]], expected: &Expectation) -> bool {
    let Some((cgame, ui)) = expected.game else {
        return false;
    };
    let [_, cgame_word, ui_word, at, sums @ ..] = words else {
        return false;
    };
    let names = |word: &[u8], sum| word.first() != Some(&b'@') && number(word) == sum;
    if !names(cgame_word, cgame) || !names(ui_word, ui) || at.first() != Some(&b'@') {
        return false;
    }
    let sums: Vec<i32> = sums.iter().map(|w| number(w)).collect();
    let Some((&count, paks)) = sums.split_last() else {
        return false;
    };

    let mut distinct = paks.to_vec();
    distinct.sort_unstable();
    if distinct.windows(2).any(|pair| pair[0] == pair[1]) {
        return false;
    }

    let loaded: Vec<i32> = expected
        .loaded
        .split(|&c| c <= b' ')
        .filter(|w| !w.is_empty())
        .take(LOADED_LIMIT)
        .map(number)
        .collect();
    if !paks.iter().all(|p| loaded.contains(p)) {
        return false;
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    let named = paks.len() as i32;
    paks.iter().fold(expected.feed, |folded, &p| folded ^ p) ^ named == count
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    use alloc::string::String;

    const FEED: i32 = 0x1234_5678;

    fn expectation(loaded: &[u8]) -> Expectation<'_> {
        Expectation {
            game: Some((111, -222)),
            loaded,
            feed: FEED,
            feed_server_id: 500,
        }
    }

    fn report(server_id: i32, cgame: i32, ui: i32, paks: &[i32]) -> String {
        let named = i32::try_from(paks.len()).unwrap();
        let count = paks.iter().fold(FEED, |a, &p| a ^ p) ^ named;
        let mut s = format!("{server_id} {cgame} {ui} @");
        for p in paks {
            s += &format!(" {p}");
        }
        s + &format!(" {count}")
    }

    fn judged(line: &str, expected: &Expectation) -> Purity {
        let words: Vec<&[u8]> = line.split(' ').map(str::as_bytes).collect();
        judge(&words, expected)
    }

    #[test]
    fn an_honest_client_is_authentic() {
        let e = expectation(b"111 -222 333 ");
        assert_eq!(
            judged(&report(500, 111, -222, &[111, -222, 333]), &e),
            Purity::Authentic
        );
        assert_eq!(
            judged(&report(900, 111, -222, &[333]), &e),
            Purity::Authentic
        );
    }

    #[test]
    fn no_paks_named_needs_only_the_feed() {
        let e = expectation(b"");
        assert_eq!(
            judged(&format!("500 111 -222 @ {FEED}"), &e),
            Purity::Authentic
        );
        assert_eq!(
            judged(&format!("500 111 -222 @ {}", FEED ^ 1), &e),
            Purity::Unpure
        );
    }

    #[test]
    fn an_older_server_id_is_stale_even_when_unpure() {
        let e = Expectation {
            game: None,
            ..expectation(b"")
        };
        assert_eq!(judged("499 0 0 @ 0", &e), Purity::Stale);
        // no server id at all reads as 0
        assert_eq!(judge(&[], &e), Purity::Stale);
        let e = Expectation {
            feed_server_id: 0,
            ..e
        };
        assert_eq!(judge(&[], &e), Purity::Unpure);
    }

    #[test]
    fn game_not_in_a_pak_is_never_pure() {
        let e = Expectation {
            game: None,
            ..expectation(b"333")
        };
        assert_eq!(judged(&report(500, 111, -222, &[333]), &e), Purity::Unpure);
    }

    #[test]
    fn wrong_game_checksums_or_missing_at_are_unpure() {
        let e = expectation(b"333");
        assert_eq!(judged(&report(500, 112, -222, &[333]), &e), Purity::Unpure);
        assert_eq!(judged(&report(500, 111, 222, &[333]), &e), Purity::Unpure);
        let line = report(500, 111, -222, &[333]).replace(" @", " x");
        assert_eq!(judged(&line, &e), Purity::Unpure);
        // only the first character of the delimiter counts
        let line = report(500, 111, -222, &[333]).replace(" @", " @junk");
        assert_eq!(judged(&line, &e), Purity::Authentic);
    }

    #[test]
    fn an_at_in_place_of_a_game_checksum_is_unpure_even_for_zero() {
        let e = Expectation {
            game: Some((0, 0)),
            ..expectation(b"")
        };
        assert_eq!(judged(&format!("500 0 0 @ {FEED}"), &e), Purity::Authentic);
        assert_eq!(judged(&format!("500 @ 0 @ {FEED}"), &e), Purity::Unpure);
        assert_eq!(judged(&format!("500 0 @ @ {FEED}"), &e), Purity::Unpure);
    }

    #[test]
    fn too_few_words_are_unpure() {
        let e = expectation(b"");
        assert_eq!(judged("500 111 -222 @", &e), Purity::Unpure);
        assert_eq!(judged("500 111", &e), Purity::Unpure);
    }

    #[test]
    fn a_repeated_pak_is_unpure() {
        let e = expectation(b"333 444");
        assert_eq!(
            judged(&report(500, 111, -222, &[333, 444, 333]), &e),
            Purity::Unpure
        );
    }

    #[test]
    fn the_count_may_repeat_a_pak_checksum() {
        // the closing count is not one of the named paks
        let count = FEED ^ 333 ^ 1;
        let loaded = format!("333 {count}");
        let e = expectation(loaded.as_bytes());
        assert_eq!(
            judged(&format!("500 111 -222 @ 333 {count}"), &e),
            Purity::Authentic
        );
    }

    #[test]
    fn a_pak_the_server_has_not_loaded_is_unpure() {
        let e = expectation(b"333 444");
        assert_eq!(judged(&report(500, 111, -222, &[555]), &e), Purity::Unpure);
    }

    #[test]
    fn only_the_first_loaded_paks_count() {
        let mut loaded = String::new();
        for i in 0..1100 {
            loaded += &format!("{} ", 10_000 + i);
        }
        let e = expectation(loaded.as_bytes());
        assert_eq!(
            judged(&report(500, 111, -222, &[11_023]), &e),
            Purity::Authentic
        );
        assert_eq!(
            judged(&report(500, 111, -222, &[11_024]), &e),
            Purity::Unpure
        );
    }

    #[test]
    fn numbers_read_like_atoi() {
        let e = expectation(b"333");
        let count = FEED ^ 333 ^ 1;
        assert_eq!(
            judged(&format!("500x 111abc -222 @ 333z {count}"), &e),
            Purity::Authentic
        );
    }
}
