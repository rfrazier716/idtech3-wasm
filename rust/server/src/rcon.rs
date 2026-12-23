//! The remote console: whether an `rcon` packet is obeyed, and which
//! command it runs. (`SVC_RemoteCommand` in `sv_main.c` is the reference.)
//!
//! The rules, as the stock server keeps them:
//!
//! - the per-address flood limit (10 a second) is asked first, by the caller;
//! - a packet whose password (the second word, as the tokenizer reads it,
//!   quotes and all) is not exactly the server's, or any packet while the
//!   server has no password, is charged to one bucket shared by every
//!   address, 10 a second; past that it is dropped without a word;
//! - otherwise it is answered: no password set, a bad password, or obeyed;
//! - the command obeyed is not re-read from the words but walked out of the
//!   raw line: skip four bytes (whatever they are, so leading blanks or a
//!   comment before `rcon` shift the walk), then blanks, then everything up
//!   to the next blank (the password as far as blanks go), then blanks; the
//!   rest of the line is the command. Only the space counts as a blank.

use crate::flood::Bucket;

/// Requests the shared bad-password bucket holds.
const STRANGER_BURST: i32 = 10;
/// Milliseconds it takes to drain one.
const STRANGER_PERIOD: i32 = 1000;

/// What becomes of one `rcon` packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rcon<'a> {
    /// Too many bad attempts lately, from anyone: not even logged.
    Dropped,
    /// Logged as a bad attempt; the server has no password.
    Unset,
    /// Logged as a bad attempt; the password is wrong.
    Refused,
    /// Logged and obeyed: the command to run.
    Obey(&'a [u8]),
}

impl Rcon<'_> {
    /// Whether the server logs it as a bad attempt (the other answered
    /// kind is logged as obeyed).
    pub fn is_bad(&self) -> bool {
        matches!(self, Rcon::Unset | Rcon::Refused)
    }
}

/// The console's memory: the bucket every bad attempt is charged to.
#[derive(Clone, Copy, Debug, Default)]
pub struct RemoteConsole {
    strangers: Bucket,
}

impl RemoteConsole {
    pub const fn new() -> Self {
        RemoteConsole {
            strangers: Bucket {
                last_time: 0,
                held: 0,
            },
        }
    }

    /// A packet whose raw line is `line` and whose second word is
    /// `offered`, at `now`, on a server whose password is `password`.
    pub fn judge<'a>(
        &mut self,
        line: &'a [u8],
        offered: &[u8],
        password: &[u8],
        now: i32,
    ) -> Rcon<'a> {
        if !password.is_empty() && offered == password {
            return Rcon::Obey(command(line));
        }
        if self.strangers.refuses(now, STRANGER_BURST, STRANGER_PERIOD) {
            Rcon::Dropped
        } else if password.is_empty() {
            Rcon::Unset
        } else {
            Rcon::Refused
        }
    }
}

/// The command an obeyed line runs (see the module notes for the walk).
pub fn command(line: &[u8]) -> &[u8] {
    let blank = |b: &u8| *b == b' ';
    let rest = line.get(4..).unwrap_or_default();
    let rest = &rest[rest.iter().take_while(|b| blank(b)).count()..];
    let rest = &rest[rest.iter().take_while(|b| !blank(b)).count()..];
    &rest[rest.iter().take_while(|b| blank(b)).count()..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_skips_word_password_and_blanks() {
        assert_eq!(command(b"rcon secret  map  q3dm1"), b"map  q3dm1");
        assert_eq!(command(b"RCON   secret status"), b"status");
        assert_eq!(command(b"rcon secret"), b"");
        assert_eq!(command(b"rcon"), b"");
        assert_eq!(command(b"rc"), b"");
    }

    #[test]
    fn walk_counts_bytes_not_words() {
        // Leading blanks shift the four skipped bytes: "con" is taken for
        // the password and the real password runs as the command.
        assert_eq!(command(b" rcon secret status"), b"secret status");
        // A quoted password with a blank in it leaves its tail in front.
        assert_eq!(command(b"rcon \"a b\" status"), b"b\" status");
        // Tabs are not blanks.
        assert_eq!(command(b"rcon\tsecret status"), b"status");
    }

    #[test]
    fn right_password_is_obeyed_and_never_charged() {
        let mut console = RemoteConsole::new();
        for t in 0..100 {
            assert_eq!(
                console.judge(b"rcon pw kick all", b"pw", b"pw", t),
                Rcon::Obey(b"kick all")
            );
        }
        assert_eq!(console.strangers, Bucket::default());
    }

    #[test]
    fn bad_attempts_share_one_bucket() {
        let mut console = RemoteConsole::new();
        for _ in 0..10 {
            assert_eq!(console.judge(b"rcon x y", b"x", b"pw", 5000), Rcon::Refused);
        }
        assert_eq!(console.judge(b"rcon x y", b"x", b"pw", 5000), Rcon::Dropped);
        // A right password still gets through.
        assert_eq!(
            console.judge(b"rcon pw y", b"pw", b"pw", 5000),
            Rcon::Obey(b"y")
        );
        // One drains a second later.
        assert_eq!(console.judge(b"rcon x y", b"x", b"", 6000), Rcon::Unset);
        assert_eq!(console.judge(b"rcon x y", b"x", b"", 6000), Rcon::Dropped);
    }

    #[test]
    fn no_password_refuses_even_an_empty_offer() {
        let mut console = RemoteConsole::new();
        let verdict = console.judge(b"rcon", b"", b"", 0);
        assert_eq!(verdict, Rcon::Unset);
        assert!(verdict.is_bad());
    }
}
