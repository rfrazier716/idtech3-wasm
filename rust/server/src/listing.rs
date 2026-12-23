//! What a server tells a browser that asks about it: the short `getinfo`
//! answer a server list shows in one row, and the longer `getstatus` answer
//! with every setting the server publishes and one line per player.
//!
//! The rules, as peers and master servers expect them (`SVC_Info` and
//! `SVC_Status` in `sv_main.c` are the reference):
//!
//! - the question's argument is echoed back as `challenge`, so a master can
//!   tell a real answer from a spoofed one; an argument longer than
//!   [`CHALLENGE_LIMIT`] gets no answer at all;
//! - the short answer counts only the public seats (from the first seat
//!   after the private ones), and among them the ones a person sits in, not
//!   a bot; it offers the public seat count, the ping limits only when set,
//!   the voice protocol only when there is one and the game directory only
//!   when it is not the base game;
//! - the long answer lists players in seat order as `score ping "name"`, and
//!   stops at the first that would not fit the message;
//! - a value that cannot go into an info string (a forbidden character, or
//!   no room left) is left out of the answer, and the console says why, as
//!   it does for any info string.
//!
//! Who may ask, and how often, is decided before this (see
//! [`crate::Bucket`]); sending the answer is the caller's.

use alloc::vec::Vec;
use netcode::info::{self, Refused};

/// Longest argument a question may carry and still be answered.
pub const CHALLENGE_LIMIT: usize = 128;

/// Room the stock server keeps for the player lines of a status answer
/// (`MAX_MSGLEN`), terminator included.
pub const ROSTER_ROOM: usize = 16384;

/// One seat as a browser may see it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sitter<'a> {
    /// Someone holds the seat (connected or further along).
    pub present: bool,
    /// The one holding it is a bot.
    pub bot: bool,
    /// Their score.
    pub score: i32,
    /// Their ping, as the scoreboard shows it.
    pub ping: i32,
    /// Their name.
    pub name: &'a [u8],
}

/// What the short answer describes the server with, as plain values.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts<'a> {
    pub gamename: &'a [u8],
    pub protocol: i32,
    pub hostname: &'a [u8],
    pub mapname: &'a [u8],
    /// Seats kept for password holders; they are not offered.
    pub private_seats: i32,
    pub gametype: i32,
    pub pure: i32,
    pub needpass: i32,
    /// Voice protocol offered; empty for none.
    pub voice: &'a [u8],
    /// Ping limits; zero means none.
    pub min_ping: i32,
    pub max_ping: i32,
    /// Game directory over the base game; empty for the base game.
    pub game: &'a [u8],
}

/// An answer to send, and what the console is to say about it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    /// The whole answer text, its kind on the first line.
    pub text: Vec<u8>,
    /// Console lines, each ending in a newline.
    pub notes: Vec<u8>,
}

/// An info string being built for an answer, noting what it had to leave out.
struct Card {
    info: Vec<u8>,
    notes: Vec<u8>,
}

impl Card {
    fn new(info: &[u8]) -> Self {
        Card {
            info: info.to_vec(),
            notes: Vec::new(),
        }
    }

    fn put(&mut self, key: &[u8], value: &[u8]) {
        match info::set(&mut self.info, key, value) {
            Ok(()) => {}
            Err(Refused::Forbidden(c)) => {
                self.notes
                    .extend_from_slice(b"^3Can't use keys or values with a '");
                self.notes.push(c);
                self.notes.extend_from_slice(b"': ");
                self.notes.extend_from_slice(key);
                self.notes.extend_from_slice(b" = ");
                self.notes.extend_from_slice(value);
                self.notes.push(b'\n');
            }
            Err(Refused::TooLong) => self
                .notes
                .extend_from_slice(b"Info string length exceeded\n"),
        }
    }

    fn put_number(&mut self, key: &[u8], n: i32) {
        self.put(key, &decimal(n));
    }
}

/// `n` in decimal, as `%i` writes it.
fn decimal(n: i32) -> Vec<u8> {
    let mut magnitude = n.unsigned_abs();
    let mut digits = Vec::new();
    loop {
        digits.push(b'0' + (magnitude % 10) as u8);
        magnitude /= 10;
        if magnitude == 0 {
            break;
        }
    }
    if n < 0 {
        digits.push(b'-');
    }
    digits.reverse();
    digits
}

/// The short answer to `getinfo <challenge>`, or `None` when the challenge
/// is too long to answer. `seats` is every seat the server has.
pub fn answer_getinfo(challenge: &[u8], facts: &Facts<'_>, seats: &[Sitter<'_>]) -> Option<Answer> {
    if challenge.len() > CHALLENGE_LIMIT {
        return None;
    }
    let public = usize::try_from(facts.private_seats).unwrap_or(0);
    let (clients, humans) = seats
        .get(public..)
        .unwrap_or(&[])
        .iter()
        .filter(|s| s.present)
        .fold((0, 0), |(all, people), s| {
            (all + 1, people + i32::from(!s.bot))
        });
    let offered = i32::try_from(seats.len())
        .unwrap_or(i32::MAX)
        .wrapping_sub(facts.private_seats);

    let mut card = Card::new(b"");
    card.put(b"challenge", challenge);
    card.put(b"gamename", facts.gamename);
    card.put_number(b"protocol", facts.protocol);
    card.put(b"hostname", facts.hostname);
    card.put(b"mapname", facts.mapname);
    card.put_number(b"clients", clients);
    card.put_number(b"g_humanplayers", humans);
    card.put_number(b"sv_maxclients", offered);
    card.put_number(b"gametype", facts.gametype);
    card.put_number(b"pure", facts.pure);
    card.put_number(b"g_needpass", facts.needpass);
    if !facts.voice.is_empty() {
        card.put(b"voip", facts.voice);
    }
    if facts.min_ping != 0 {
        card.put_number(b"minPing", facts.min_ping);
    }
    if facts.max_ping != 0 {
        card.put_number(b"maxPing", facts.max_ping);
    }
    if !facts.game.is_empty() {
        card.put(b"game", facts.game);
    }

    let mut text = b"infoResponse\n".to_vec();
    text.extend_from_slice(&card.info);
    Some(Answer {
        text,
        notes: card.notes,
    })
}

/// The long answer to `getstatus <challenge>`, or `None` when the challenge
/// is too long to answer. `serverinfo` is the server's published settings;
/// `seats` is every seat the server has.
pub fn answer_getstatus(
    challenge: &[u8],
    serverinfo: &[u8],
    seats: &[Sitter<'_>],
) -> Option<Answer> {
    if challenge.len() > CHALLENGE_LIMIT {
        return None;
    }
    let mut card = Card::new(serverinfo);
    card.put(b"challenge", challenge);

    let mut roster = Vec::new();
    let mut line = Vec::new();
    for s in seats.iter().filter(|s| s.present) {
        line.clear();
        line.extend_from_slice(&decimal(s.score));
        line.push(b' ');
        line.extend_from_slice(&decimal(s.ping));
        line.extend_from_slice(b" \"");
        line.extend_from_slice(s.name);
        line.extend_from_slice(b"\"\n");
        if roster.len() + line.len() >= ROSTER_ROOM {
            break;
        }
        roster.extend_from_slice(&line);
    }

    let mut text = b"statusResponse\n".to_vec();
    text.extend_from_slice(&card.info);
    text.push(b'\n');
    text.extend_from_slice(&roster);
    Some(Answer {
        text,
        notes: card.notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn sitter(name: &'static [u8], bot: bool, score: i32, ping: i32) -> Sitter<'static> {
        Sitter {
            present: true,
            bot,
            score,
            ping,
            name,
        }
    }

    fn facts() -> Facts<'static> {
        Facts {
            gamename: b"Quake3Arena",
            protocol: 71,
            hostname: b"noname",
            mapname: b"aggressor",
            private_seats: 0,
            gametype: 0,
            pure: 1,
            needpass: 0,
            voice: b"",
            min_ping: 0,
            max_ping: 0,
            game: b"",
        }
    }

    #[test]
    fn info_answer_reads_in_reverse_order_of_setting() {
        let seats = [sitter(b"me", false, 0, 0), Sitter::default()];
        let a = answer_getinfo(b"xyz", &facts(), &seats).unwrap();
        assert_eq!(
            a.text,
            b"infoResponse\n\\g_needpass\\0\\pure\\1\\gametype\\0\\sv_maxclients\\2\
\\g_humanplayers\\1\\clients\\1\\mapname\\aggressor\\hostname\\noname\
\\protocol\\71\\gamename\\Quake3Arena\\challenge\\xyz"
                .to_vec()
        );
        assert!(a.notes.is_empty());
    }

    #[test]
    fn info_counts_public_seats_and_people() {
        let seats = [
            sitter(b"a", false, 0, 0),
            sitter(b"b", false, 0, 0),
            sitter(b"c", true, 0, 0),
            Sitter::default(),
            sitter(b"d", false, 0, 0),
        ];
        let mut f = facts();
        f.private_seats = 1;
        let a = answer_getinfo(b"", &f, &seats).unwrap();
        let body = &a.text[13..];
        assert_eq!(info::value(body, b"clients"), b"3");
        assert_eq!(info::value(body, b"g_humanplayers"), b"2");
        assert_eq!(info::value(body, b"sv_maxclients"), b"4");
        // An empty challenge is not set at all.
        assert_eq!(info::value(body, b"challenge"), b"");
        assert!(!body.windows(9).any(|w| w == b"challenge"));
    }

    #[test]
    fn more_private_seats_than_seats_counts_nobody() {
        let seats = [sitter(b"a", false, 0, 0)];
        let mut f = facts();
        f.private_seats = 4;
        let a = answer_getinfo(b"", &f, &seats).unwrap();
        let body = &a.text[13..];
        assert_eq!(info::value(body, b"clients"), b"0");
        assert_eq!(info::value(body, b"sv_maxclients"), b"-3");
    }

    #[test]
    fn optional_keys_only_when_set() {
        let a = answer_getinfo(b"", &facts(), &[]).unwrap();
        for key in [&b"voip"[..], b"minPing", b"maxPing", b"game"] {
            assert_eq!(info::value(&a.text[13..], key), b"");
        }
        let mut f = facts();
        f.voice = b"opus";
        f.min_ping = 50;
        f.max_ping = -1;
        f.game = b"missionpack";
        let a = answer_getinfo(b"", &f, &[]).unwrap();
        let body = &a.text[13..];
        assert_eq!(info::value(body, b"voip"), b"opus");
        assert_eq!(info::value(body, b"minPing"), b"50");
        assert_eq!(info::value(body, b"maxPing"), b"-1");
        assert_eq!(info::value(body, b"game"), b"missionpack");
    }

    #[test]
    fn a_long_challenge_is_not_answered() {
        let long = vec![b'a'; CHALLENGE_LIMIT + 1];
        assert!(answer_getinfo(&long, &facts(), &[]).is_none());
        assert!(answer_getstatus(&long, b"", &[]).is_none());
        let just = vec![b'a'; CHALLENGE_LIMIT];
        assert!(answer_getinfo(&just, &facts(), &[]).is_some());
        assert!(answer_getstatus(&just, b"", &[]).is_some());
    }

    #[test]
    fn a_forbidden_value_is_left_out_and_noted() {
        let mut f = facts();
        f.hostname = b"bad;host";
        let a = answer_getinfo(b"a\"b", &f, &[]).unwrap();
        let body = &a.text[13..];
        assert_eq!(info::value(body, b"hostname"), b"");
        assert_eq!(info::value(body, b"challenge"), b"");
        assert_eq!(
            a.notes,
            b"^3Can't use keys or values with a '\"': challenge = a\"b\n\
^3Can't use keys or values with a ';': hostname = bad;host\n"
                .to_vec()
        );
    }

    #[test]
    fn status_echoes_challenge_and_lists_players() {
        let seats = [
            sitter(b"Grunt", false, 12, 48),
            Sitter::default(),
            sitter(b"Sarge", true, -3, 0),
        ];
        let a = answer_getstatus(b"42", b"\\sv_hostname\\noname", &seats).unwrap();
        assert_eq!(
            a.text,
            b"statusResponse\n\\challenge\\42\\sv_hostname\\noname\n12 48 \"Grunt\"\n-3 0 \"Sarge\"\n"
                .to_vec()
        );
    }

    #[test]
    fn status_replaces_an_old_challenge_key() {
        let a = answer_getstatus(b"new", b"\\Challenge\\old\\x\\1", &[]).unwrap();
        assert_eq!(a.text, b"statusResponse\n\\challenge\\new\\x\\1\n".to_vec());
    }

    #[test]
    fn status_with_full_serverinfo_drops_the_challenge() {
        let mut serverinfo = b"\\k\\".to_vec();
        serverinfo.resize(1020, b'v');
        let a = answer_getstatus(b"abc", &serverinfo, &[]).unwrap();
        assert_eq!(a.notes, b"Info string length exceeded\n".to_vec());
        assert_eq!(&a.text[15..15 + serverinfo.len()], &serverinfo[..]);
    }

    #[test]
    fn status_roster_stops_at_the_first_line_that_does_not_fit() {
        // Each line "0 0 \"<26 x's>\"\n" is 33 bytes; 496 fit in 16368,
        // the 497th would pass 16384 and so does not.
        let name = [b'x'; 26];
        let seats: Vec<Sitter<'_>> = (0..600)
            .map(|i| Sitter {
                present: true,
                bot: false,
                score: 0,
                ping: 0,
                name: if i == 497 { b"" } else { &name },
            })
            .collect();
        let a = answer_getstatus(b"", b"", &seats).unwrap();
        let roster = &a.text[16..];
        assert_eq!(roster.len(), 496 * 33);
        // The short line after the break is not squeezed in.
        assert!(!roster.windows(5).any(|w| w == b"0 0 \"\""));
    }

    #[test]
    fn decimals() {
        for (n, s) in [
            (0, &b"0"[..]),
            (7, b"7"),
            (-12, b"-12"),
            (i32::MIN, b"-2147483648"),
        ] {
            assert_eq!(decimal(n), s);
        }
    }
}
