//! What the server makes of a client's userinfo: the name it prints, how
//! fast it may send to the client, how often it sends snapshots, whether
//! the client takes voice, and the corrections it writes back for the game
//! to read.
//!
//! The rules, as the stock server keeps them (`SV_UserinfoChanged` in
//! `sv_client.c` is the reference), in the order they are applied:
//!
//! - the name is the `name` value, cut to 31 bytes;
//! - a client on the LAN of a server that is not public, with
//!   `sv_lanForceRate 1`, is never throttled (99999 bytes/s). Otherwise
//!   `rate` is clamped to 1000..=90000, and a missing one means 3000;
//! - a `handicap` that is present but not 1 to 100, or longer than four
//!   characters, is rewritten as `100` (a missing one stays missing);
//! - `snaps` is clamped to 1..=`sv_fps` and becomes 1000 / snaps
//!   milliseconds between snapshots, 50 when missing. A changed interval
//!   restarts the client's snapshot pacing;
//! - a client takes voice when its `cl_voipProtocol` is `opus` (any case),
//!   never on the legacy protocol;
//! - the client's address is stamped as `ip` (`localhost` for loopback) so
//!   the game's bans can read it; when the stamp would make the userinfo
//!   too long the client is dropped instead.
//!
//! Numbers are read like C's `atoi`: leading white space, a sign, digits,
//! anything after ignored, no digits meaning 0.

use alloc::vec::Vec;

use netcode::info::{self, LIMIT, Refused};

/// The longest name kept, in bytes (`MAX_NAME_LENGTH` less its terminator).
pub const NAME_LIMIT: usize = 31;

/// Bytes per second for a client that is never throttled.
pub const UNTHROTTLED: i32 = 99999;

/// What the server knows of the client's connection.
#[derive(Clone, Copy, Debug)]
pub struct Line<'a> {
    /// On the LAN of a non-public server that forces no rate there.
    pub unthrottled: bool,
    /// Speaking the legacy protocol (no voice).
    pub legacy: bool,
    /// How the address is written into the userinfo (`localhost` for a
    /// loopback client).
    pub address: &'a [u8],
    /// `sv_fps`.
    pub fps: i32,
    /// Milliseconds between the client's snapshots until now.
    pub interval: i32,
}

/// The settings read from a userinfo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub name: Vec<u8>,
    /// Bytes per second the client may be sent.
    pub rate: i32,
    /// Milliseconds between its snapshots.
    pub interval: i32,
    /// The interval changed: snapshot pacing starts over.
    pub repace: bool,
    pub voice: bool,
    /// The address stamp would not fit: drop the client
    /// ("userinfo string length exceeded").
    pub overlong: bool,
    /// How many corrections did not fit and were lost (each is reported as
    /// "Info string length exceeded").
    pub lost: u8,
}

/// Reads `userinfo` (shorter than [`LIMIT`]), writing back the handicap
/// correction and the address stamp.
pub fn read(userinfo: &mut Vec<u8>, line: &Line) -> Settings {
    let name = info::value(userinfo, b"name");
    let name = name[..name.len().min(NAME_LIMIT)].to_vec();

    let rate = if line.unthrottled {
        UNTHROTTLED
    } else {
        match info::value(userinfo, b"rate") {
            b"" => 3000,
            text => number(text).clamp(1000, 90000),
        }
    };

    let mut lost = 0;
    let mut correct =
        |userinfo: &mut Vec<u8>, key: &[u8], value: &[u8]| match info::set(userinfo, key, value) {
            Err(Refused::TooLong) => lost += 1,
            // Neither "100" nor an address can hold a forbidden character.
            Err(Refused::Forbidden(_)) | Ok(()) => {}
        };

    let handicap = info::value(userinfo, b"handicap");
    if !handicap.is_empty() && (!(1..=100).contains(&number(handicap)) || handicap.len() > 4) {
        correct(userinfo, b"handicap", b"100");
    }

    let interval = match info::value(userinfo, b"snaps") {
        b"" => 50,
        // A zero sv_fps would divide by zero in C; it never reaches here
        // (the frame resets it to 10 first), so take it as 1.
        text => 1000 / number(text).max(1).min(line.fps).max(1),
    };

    let voice =
        !line.legacy && info::value(userinfo, b"cl_voipProtocol").eq_ignore_ascii_case(b"opus");

    let stamped = match info::value(userinfo, b"ip") {
        b"" => line.address.len() + 4 + userinfo.len(),
        old => (line.address.len() + userinfo.len()).wrapping_sub(old.len()),
    };
    let overlong = stamped >= LIMIT;
    if !overlong {
        correct(userinfo, b"ip", line.address);
    }

    Settings {
        name,
        rate,
        interval,
        repace: interval != line.interval,
        voice,
        overlong,
        lost,
    }
}

/// C's `atoi` as the reference build's libc has it (overflow wraps).
pub(crate) fn number(text: &[u8]) -> i32 {
    let mut rest = text
        .iter()
        .skip_while(|c| matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'))
        .peekable();
    let negative = match rest.peek() {
        Some(b'-') => {
            rest.next();
            true
        }
        Some(b'+') => {
            rest.next();
            false
        }
        _ => false,
    };
    let magnitude = rest.take_while(|c| c.is_ascii_digit()).fold(0i32, |n, c| {
        n.wrapping_mul(10).wrapping_sub(i32::from(c - b'0'))
    });
    if negative {
        magnitude
    } else {
        magnitude.wrapping_neg()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    const LINE: Line = Line {
        unthrottled: false,
        legacy: false,
        address: b"10.0.0.2:27960",
        fps: 20,
        interval: 50,
    };

    fn run(text: &[u8], line: &Line) -> (Vec<u8>, Settings) {
        let mut userinfo = text.to_vec();
        let settings = read(&mut userinfo, line);
        (userinfo, settings)
    }

    #[test]
    fn numbers_read_like_atoi() {
        assert_eq!(number(b"  42x"), 42);
        assert_eq!(number(b"-7"), -7);
        assert_eq!(number(b"+8"), 8);
        assert_eq!(number(b"x1"), 0);
        assert_eq!(number(b""), 0);
        assert_eq!(number(b"- 1"), 0);
        assert_eq!(number(b"4294967297"), 1);
        assert_eq!(number(b"-2147483648"), i32::MIN);
    }

    #[test]
    fn name_is_cut_to_31_bytes() {
        let (_, s) = run(b"\\name\\0123456789012345678901234567890123", &LINE);
        assert_eq!(s.name, b"0123456789012345678901234567890");
        let (_, s) = run(b"\\Name\\Grunt", &LINE);
        assert_eq!(s.name, b"Grunt");
    }

    #[test]
    fn rate_is_clamped_or_defaulted() {
        assert_eq!(run(b"\\rate\\25000", &LINE).1.rate, 25000);
        assert_eq!(run(b"\\rate\\10", &LINE).1.rate, 1000);
        assert_eq!(run(b"\\rate\\abc", &LINE).1.rate, 1000);
        assert_eq!(run(b"\\rate\\100000", &LINE).1.rate, 90000);
        assert_eq!(run(b"\\name\\x", &LINE).1.rate, 3000);
        let lan = Line {
            unthrottled: true,
            ..LINE
        };
        assert_eq!(run(b"\\rate\\1500", &lan).1.rate, UNTHROTTLED);
    }

    #[test]
    fn handicap_is_repaired_in_front() {
        let fixed = |text: &[u8]| run(text, &LINE).0;
        let ip = b"\\ip\\10.0.0.2:27960";
        let after_ip = |text: &[u8]| fixed(text).strip_prefix(ip).unwrap().to_vec();
        assert_eq!(
            after_ip(b"\\name\\x\\handicap\\0"),
            b"\\handicap\\100\\name\\x"
        );
        assert_eq!(after_ip(b"\\handicap\\101"), b"\\handicap\\100");
        assert_eq!(after_ip(b"\\handicap\\abc"), b"\\handicap\\100");
        // Five characters, though 50: rewritten.
        assert_eq!(after_ip(b"\\handicap\\00050"), b"\\handicap\\100");
        // Within the rules: left where it is.
        assert_eq!(
            fixed(b"\\name\\x\\handicap\\0050"),
            b"\\ip\\10.0.0.2:27960\\name\\x\\handicap\\0050"
        );
        assert_eq!(fixed(b"\\name\\x"), b"\\ip\\10.0.0.2:27960\\name\\x");
    }

    #[test]
    fn snaps_set_the_interval() {
        assert_eq!(run(b"\\snaps\\20", &LINE).1.interval, 50);
        assert_eq!(run(b"\\snaps\\40", &LINE).1.interval, 50);
        assert_eq!(run(b"\\snaps\\0", &LINE).1.interval, 1000);
        assert_eq!(run(b"\\snaps\\3", &LINE).1.interval, 333);
        assert_eq!(run(b"\\name\\x", &LINE).1.interval, 50);
        let fast = Line { fps: 125, ..LINE };
        assert_eq!(run(b"\\snaps\\125", &fast).1.interval, 8);
        assert!(!run(b"\\snaps\\20", &LINE).1.repace);
        assert!(run(b"\\snaps\\10", &LINE).1.repace);
    }

    #[test]
    fn voice_needs_opus_and_the_current_protocol() {
        assert!(run(b"\\cl_voipProtocol\\OPUS", &LINE).1.voice);
        assert!(!run(b"\\cl_voipProtocol\\speex", &LINE).1.voice);
        assert!(!run(b"\\name\\x", &LINE).1.voice);
        let legacy = Line {
            legacy: true,
            ..LINE
        };
        assert!(!run(b"\\cl_voipProtocol\\opus", &legacy).1.voice);
    }

    #[test]
    fn address_replaces_the_old_stamp() {
        let local = Line {
            address: b"localhost",
            ..LINE
        };
        let (u, s) = run(b"\\name\\x\\IP\\1.2.3.4", &local);
        assert_eq!(u, b"\\ip\\localhost\\name\\x");
        assert!(!s.overlong);
    }

    #[test]
    fn overlong_stamp_drops_and_keeps_userinfo() {
        let mut text = b"\\name\\".to_vec();
        text.resize(LIMIT - 4 - LINE.address.len(), b'x');
        let (u, s) = run(&text, &LINE);
        assert!(s.overlong);
        assert_eq!(u, text);
        // One byte shorter fits.
        text.pop();
        let (u, s) = run(&text, &LINE);
        assert!(!s.overlong);
        assert_eq!(u.len(), LIMIT - 1);
    }

    #[test]
    fn lost_correction_is_counted() {
        // The repair of handicap "0" is two bytes longer and does not fit:
        // the entry is lost. The stamp does not fit either: drop.
        let mut text = b"\\handicap\\0\\name\\".to_vec();
        text.resize(LIMIT - 2, b'x');
        let (u, s) = run(&text, &LINE);
        assert_eq!(s.lost, 1);
        assert_eq!(info::value(&u, b"handicap"), b"");
        assert!(s.overlong);
    }
}
