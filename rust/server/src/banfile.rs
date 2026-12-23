//! The ban file: how the ban list is saved between runs (`sv_banFile`,
//! read back by the operator's `rehashbans` and at startup, written after
//! every change).
//!
//! Each saved ban is one line: a kind digit, a space, the address, a space,
//! the subnet and a newline (`0 10.0.0.0 8`, an exception starts with `1`).
//! Reading is forgiving in the ways the original was:
//!
//! - The kind is any byte but `0` for an exception; the byte after it is
//!   skipped whatever it is.
//! - The address runs from there to the next space, even across a newline;
//!   the subnet is the leading number (C `atoi`) of the text from that space
//!   to the next newline.
//! - Reading stops at a line with no space left after its address, at a line
//!   with no newline (so an unended last line is lost), when fewer than three
//!   bytes remain, and after [`SAVED_BANS`] lines.
//! - A subnet outside 1..=32 (IPv4) or 1..=128 (IPv6) is read as the whole
//!   address; other kinds keep what was written (see [`saved_subnet`]).
//!
//! Turning the address text into an address stays with the caller's network
//! layer (it may resolve names), as does what a line whose address does not
//! read means for the list.
use alloc::vec::Vec;
use core::fmt::Write;
use core::ops::Range;

use crate::bans::Family;

/// The most lines read back, the size of the ban list.
pub const SAVED_BANS: usize = 1024;

/// One line of the file as written, before the address is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedBan {
    pub exception: bool,
    /// Where the address text sits in the file.
    pub address: Range<usize>,
    /// The subnet as written, not yet repaired for the address's kind.
    pub subnet: i32,
}

/// The lines of a ban file, in order.
pub fn read_saved_bans(text: &[u8]) -> Vec<SavedBan> {
    let mut lines = Vec::new();
    let mut at = 0;
    while lines.len() < SAVED_BANS && at + 2 < text.len() {
        let start = at + 2;
        let Some(space) = text[start..]
            .iter()
            .position(|&b| b == b' ')
            .map(|i| start + i)
        else {
            break;
        };
        if space + 1 >= text.len() {
            break;
        }
        let Some(end) = text[space + 1..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|i| space + 1 + i)
        else {
            break;
        };
        lines.push(SavedBan {
            exception: text[at] != b'0',
            address: start..space,
            subnet: leading_number(&text[space + 1..end]),
        });
        at = end + 1;
    }
    lines
}

/// The subnet a saved line means once its address is known: an IPv4 or IPv6
/// subnet that is not a usable prefix length becomes the whole address.
/// Unlike a typed `banaddr`, a written 0 is not kept.
pub fn saved_subnet(family: Family, subnet: i32) -> i32 {
    match family {
        Family::V4 if !(1..=32).contains(&subnet) => 32,
        Family::V6 if !(1..=128).contains(&subnet) => 128,
        _ => subnet,
    }
}

/// The line that saves one entry. `kind` is written as given (the list
/// stores 0 for a ban, 1 for an exception).
pub fn write_saved_ban(kind: i32, address: &[u8], subnet: i32) -> Vec<u8> {
    let mut line = Vec::new();
    let _ = write!(Bytes(&mut line), "{kind} ");
    line.extend_from_slice(address);
    let _ = writeln!(Bytes(&mut line), " {subnet}");
    line
}

/// What the operator's `listbans` prints: every ban numbered from 1 as
/// `Ban #n: address/subnet`, then every exception numbered from 1 as
/// `Except #n: address/subnet`. Each kind counts on its own, whatever order
/// the list holds them in. `entries` pairs the kind (`true` for an
/// exception) with the address text; one line each, newline ended.
pub fn listing(entries: &[(bool, &[u8], i32)]) -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    for (exception, label) in [(false, "Ban"), (true, "Except")] {
        let kind = entries.iter().filter(|e| e.0 == exception);
        for (n, &(_, address, subnet)) in kind.enumerate() {
            let mut line = Vec::new();
            let _ = write!(Bytes(&mut line), "{label} #{}: ", n + 1);
            line.extend_from_slice(address);
            let _ = writeln!(Bytes(&mut line), "/{subnet}");
            lines.push(line);
        }
    }
    lines
}

/// C `atoi`: blanks skipped, one sign, digits up to the first other byte,
/// wrapping on overflow the way the product's libc does.
fn leading_number(text: &[u8]) -> i32 {
    let mut rest = text
        .iter()
        .skip_while(|&&b| matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'))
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
    let magnitude = rest.take_while(|b| b.is_ascii_digit()).fold(0i32, |n, &d| {
        n.wrapping_mul(10).wrapping_add(i32::from(d - b'0'))
    });
    if negative {
        magnitude.wrapping_neg()
    } else {
        magnitude
    }
}

struct Bytes<'a>(&'a mut Vec<u8>);

impl Write for Bytes<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<(bool, &str, i32)> {
        read_saved_bans(text.as_bytes())
            .into_iter()
            .map(|b| (b.exception, &text[b.address], b.subnet))
            .collect()
    }

    #[test]
    fn lines_give_kind_address_and_subnet() {
        assert_eq!(
            read("0 10.0.0.0 8\n1 10.1.0.0 16\n"),
            [(false, "10.0.0.0", 8), (true, "10.1.0.0", 16)]
        );
    }

    #[test]
    fn an_unended_last_line_is_lost() {
        assert_eq!(read("0 1.2.3.4 32\n0 5.6.7.8 32"), [(false, "1.2.3.4", 32)]);
        assert_eq!(read("0 1.2.3.4"), []);
        assert_eq!(read("0 1.2.3.4 "), []);
        assert_eq!(read("0 1.2.3.4 \n"), [(false, "1.2.3.4", 0)]);
    }

    #[test]
    fn the_address_runs_to_the_next_space_across_lines() {
        assert_eq!(
            read("0 1.2.3.4\n1 5.6.7.8 24\n"),
            [(false, "1.2.3.4\n1", 5)]
        );
    }

    #[test]
    fn any_kind_byte_but_zero_is_an_exception_and_the_next_byte_is_skipped() {
        assert_eq!(read("xy1.2.3.4 8\n"), [(true, "1.2.3.4", 8)]);
        assert_eq!(read("0  -7\n"), [(false, "", -7)]);
    }

    #[test]
    fn subnets_read_like_atoi() {
        assert_eq!(
            read("0 a  \t+12x\n0 b 99999999999\n0 c junk\n"),
            [(false, "a", 12), (false, "b", 1215752191), (false, "c", 0)]
        );
        assert_eq!(read("0 a 24\r\n"), [(false, "a", 24)]);
    }

    #[test]
    fn short_files_and_the_cap() {
        assert_eq!(read("0 "), []);
        assert_eq!(read(""), []);
        let many = "0 a 1\n".repeat(SAVED_BANS + 5);
        assert_eq!(read_saved_bans(many.as_bytes()).len(), SAVED_BANS);
    }

    #[test]
    fn subnets_are_repaired_by_kind() {
        assert_eq!(saved_subnet(Family::V4, 0), 32);
        assert_eq!(saved_subnet(Family::V4, 33), 32);
        assert_eq!(saved_subnet(Family::V4, 1), 1);
        assert_eq!(saved_subnet(Family::V6, 0), 128);
        assert_eq!(saved_subnet(Family::V6, 64), 64);
        assert_eq!(saved_subnet(Family::Loopback, -3), -3);
    }

    #[test]
    fn written_lines_read_back() {
        let mut out = write_saved_ban(0, b"10.0.0.0", 8);
        out.extend(write_saved_ban(1, b"::1", 128));
        assert_eq!(out, b"0 10.0.0.0 8\n1 ::1 128\n");
        let text = core::str::from_utf8(&out).unwrap();
        assert_eq!(read(text), [(false, "10.0.0.0", 8), (true, "::1", 128)]);
    }
}
