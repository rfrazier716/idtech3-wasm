//! The status table: what the server console prints when an operator types
//! `status`.
//!
//! The table opens with the map name and two lines of column heads, then
//! one line per occupied seat: the seat number, the score, the ping (or
//! `CON` while connecting, `ZMB` for a seat that is being let go), the name,
//! the address and the rate. Columns are lined up for the eye:
//!
//! - the name is followed by blanks up to 16 *visible* letters; color codes
//!   (`^` and a letter or digit) take no room. At least one blank follows,
//!   however long the name;
//! - the address follows `^7`, so a colored name does not tint it, and is
//!   padded the same way to 39 bytes;
//! - numbers are right-aligned in their column but never cut: a score of
//!   six digits pushes the rest of the line right. Pings over 9999 show as
//!   9999.
use alloc::vec::Vec;
use core::fmt::Write;

/// Room for the name, in visible letters, before the address column.
pub const NAME_COLUMN: usize = 16;
/// Room for the address before the rate column.
pub const ADDRESS_COLUMN: usize = 39;
/// The highest ping shown.
pub const PING_SHOWN: i32 = 9999;

/// Where an occupied seat stands, as far as the table tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    /// Connecting: no ping yet.
    Connecting,
    /// Dropped, the seat not yet free.
    Leaving,
    /// In the game (primed or active), with its ping.
    Playing { ping: i32 },
}

/// One occupied seat, as the table shows it.
#[derive(Clone, Copy, Debug)]
pub struct Sitting<'a> {
    pub seat: i32,
    pub score: i32,
    pub presence: Presence,
    pub name: &'a [u8],
    pub address: &'a [u8],
    pub rate: i32,
}

/// The map line and the column heads.
pub fn status_head(map: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(b"map: ");
    out.extend_from_slice(map);
    out.extend_from_slice(
        b"\ncl score ping name            address                                 rate \n\
          -- ----- ---- --------------- --------------------------------------- -----\n",
    );
}

/// The line of one occupied seat, ending in a newline.
pub fn status_line(s: &Sitting, out: &mut Vec<u8>) {
    let mut text = Text(out);
    // Writing into a Vec does not fail.
    let _ = write!(text, "{:2} {:5} ", s.seat, s.score);
    let _ = match s.presence {
        Presence::Connecting => text.write_str("CON "),
        Presence::Leaving => text.write_str("ZMB "),
        Presence::Playing { ping } => write!(text, "{:4} ", ping.min(PING_SHOWN)),
    };
    padded(out, s.name, visible_letters(s.name), NAME_COLUMN);
    out.extend_from_slice(b"^7");
    padded(out, s.address, s.address.len(), ADDRESS_COLUMN);
    let _ = writeln!(Text(out), " {:5}", s.rate);
}

/// Letters a name shows: color codes (`^` and an ASCII letter or digit)
/// count for nothing, everything else for one.
pub fn visible_letters(name: &[u8]) -> usize {
    let mut rest = name;
    let mut count = 0;
    while let [first, tail @ ..] = rest {
        match (first, tail.first()) {
            (b'^', Some(c)) if c.is_ascii_alphanumeric() => rest = &tail[1..],
            _ => {
                count += 1;
                rest = tail;
            }
        }
    }
    count
}

/// `text`, then blanks up to `column` (its `width` counted as given), and
/// always at least one.
fn padded(out: &mut Vec<u8>, text: &[u8], width: usize, column: usize) {
    out.extend_from_slice(text);
    let blanks = column.saturating_sub(width).max(1);
    out.resize(out.len() + blanks, b' ');
}

/// `core::fmt` into bytes.
struct Text<'a>(&'a mut Vec<u8>);

impl Write for Text<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(s: &Sitting) -> Vec<u8> {
        let mut out = Vec::new();
        status_line(s, &mut out);
        out
    }

    fn seat<'a>(name: &'a [u8], presence: Presence) -> Sitting<'a> {
        Sitting {
            seat: 3,
            score: 12,
            presence,
            name,
            address: b"10.0.0.1:27960",
            rate: 25000,
        }
    }

    #[test]
    fn a_playing_seat_lines_up_under_the_heads() {
        let got = line(&seat(b"Grunt", Presence::Playing { ping: 48 }));
        assert_eq!(
            got,
            b" 3    12   48 Grunt           ^710.0.0.1:27960                          25000\n"
        );
    }

    #[test]
    fn color_codes_take_no_room_but_a_lone_caret_does() {
        assert_eq!(visible_letters(b"^1Red^7"), 3);
        assert_eq!(visible_letters(b"a^"), 2);
        assert_eq!(visible_letters(b"^^1"), 1);
        assert_eq!(visible_letters(b"^-x"), 3);
        assert_eq!(visible_letters(b"^\xe9"), 2);
    }

    #[test]
    fn long_names_and_addresses_keep_one_blank() {
        let mut s = seat(b"abcdefghijklmnopqrstu", Presence::Connecting);
        s.address = b"[1234:5678:9abc:def0:1234:5678:9abc:def0]:27960";
        let got = line(&s);
        assert!(got.starts_with(b" 3    12 CON abcdefghijklmnopqrstu ^7["));
        // one blank of padding, then the rate column's own
        assert!(got.ends_with(b":27960  25000\n"));
    }

    #[test]
    fn pings_are_capped_and_numbers_never_cut() {
        let mut s = seat(b"x", Presence::Playing { ping: 123_456 });
        s.score = -1_234_567;
        s.seat = 100;
        let got = line(&s);
        assert!(got.starts_with(b"100 -1234567 9999 x"));
        assert!(line(&seat(b"x", Presence::Leaving)).starts_with(b" 3    12 ZMB x"));
    }

    #[test]
    fn the_head_names_the_map() {
        let mut out = Vec::new();
        status_head(b"oa_dm1", &mut out);
        assert!(out.starts_with(b"map: oa_dm1\ncl score ping name "));
        assert_eq!(out.iter().filter(|&&b| b == b'\n').count(), 3);
    }
}
