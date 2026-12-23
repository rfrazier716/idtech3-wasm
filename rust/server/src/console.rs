//! The operator's console chat: what `say`, `tell` and `sayto` put in front
//! of the players, and which seat `sayto` means.
//!
//! A line is a prefix naming the sender (`console: `, `console_tell: `,
//! `console_sayto: `) and the words the operator typed. The words come with
//! one quirk: when they open with a double quote, that quote is dropped
//! *and so is the last byte*, whatever it is (typing `say "hi` says `h`;
//! typing `say "` says nothing). A line is cut to fit 1023 bytes.
//!
//! `sayto` finds its player by name only, never by number: the first
//! occupied seat whose name, once color codes and unprintable bytes are
//! taken out, equals the typed name ignoring ASCII case. The typed name is
//! compared as it is, color codes and all.
use alloc::vec::Vec;

/// Room for a line, the closing zero left out.
pub const LINE: usize = 1023;

/// Who the console speaks to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Address {
    Everyone,
    Seat,
    Named,
}

impl Address {
    fn prefix(self) -> &'static [u8] {
        match self {
            Address::Everyone => b"console: ",
            Address::Seat => b"console_tell: ",
            Address::Named => b"console_sayto: ",
        }
    }
}

/// The line the console speaks: the prefix and the typed words.
pub fn console_line(to: Address, words: &[u8], out: &mut Vec<u8>) {
    let words = match words {
        [b'"', rest @ ..] => &rest[..rest.len().saturating_sub(1)],
        all => all,
    };
    out.extend_from_slice(to.prefix());
    out.extend_from_slice(words);
    out.truncate(LINE);
}

/// The seat `sayto` means by `name`; `seats[i]` is the name of seat `i`, or
/// `None` when nobody sits there.
pub fn sayto_seat(name: &[u8], seats: &[Option<&[u8]>]) -> Option<usize> {
    seats.iter().position(|seat| {
        seat.is_some_and(|seated| crate::plain_name(seated).eq_ignore_ascii_case(name))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(to: Address, words: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        console_line(to, words, &mut out);
        out
    }

    #[test]
    fn quote_takes_the_last_byte_too() {
        assert_eq!(line(Address::Everyone, b"hello"), b"console: hello");
        assert_eq!(line(Address::Everyone, b"\"hello\""), b"console: hello");
        assert_eq!(line(Address::Seat, b"\"hi"), b"console_tell: h");
        assert_eq!(line(Address::Named, b"\""), b"console_sayto: ");
        assert_eq!(line(Address::Everyone, b"say \"x\""), b"console: say \"x\"");
    }

    #[test]
    fn cut_to_fit() {
        let long = [b'a'; 2000];
        assert_eq!(line(Address::Everyone, &long).len(), LINE);
    }

    #[test]
    fn by_plain_name_only() {
        let seats: [Option<&[u8]>; 3] = [Some(b"^1Ang^7elyss"), None, Some(b"2")];
        assert_eq!(sayto_seat(b"ANGELYSS", &seats), Some(0));
        assert_eq!(sayto_seat(b"2", &seats), Some(2));
        assert_eq!(sayto_seat(b"^1Angelyss", &seats), None);
        assert_eq!(sayto_seat(b"1", &seats), None);
    }
}
