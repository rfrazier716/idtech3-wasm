//! Naming a player: which seat an operator means by what they typed after
//! `kick`, `clientkick`, `banClient`, `tell` and the like.
//!
//! Two ways of asking:
//!
//! - by handle (`kick 3`, `kick Angelyss`): a string of digits (the empty
//!   string counts, as zero) names that seat if it is occupied; otherwise,
//!   or if it is not all digits, the first occupied seat whose name equals
//!   it, or equals it once color codes and unprintable bytes are taken out,
//!   ignoring ASCII case. Digits that miss a seat are tried as a name too;
//!   a number too long for 32 bits wraps before it is compared;
//! - by number (`clientkick 3`): digits only, in range, occupied; each
//!   failure is told apart.

use alloc::vec::Vec;

/// What asking for a seat by number found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Named {
    /// Something other than digits.
    NotANumber,
    /// A number outside the seats the server has.
    OutOfRange(i32),
    /// A seat nobody sits in.
    Empty(i32),
    Taken(usize),
}

/// What `atoi` makes of a string of digits: the value wraps at 32 bits.
fn number(digits: &[u8]) -> i32 {
    digits.iter().fold(0i32, |n, d| {
        n.wrapping_mul(10).wrapping_add(i32::from(d - b'0'))
    })
}

/// The name as an operator sees it: color codes (`^` and a letter or
/// digit) and anything outside the printable ASCII range taken out.
pub fn plain_name(name: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(name.len());
    let mut rest = name;
    while let [first, tail @ ..] = rest {
        match (first, tail.first()) {
            (b'^', Some(c)) if c.is_ascii_alphanumeric() => rest = &tail[1..],
            (0x20..=0x7e, _) => {
                plain.push(*first);
                rest = tail;
            }
            _ => rest = tail,
        }
    }
    plain
}

/// The seat a handle names, if any. `seats[i]` is the name of seat `i`, or
/// `None` when nobody sits there.
pub fn by_handle(handle: &[u8], seats: &[Option<&[u8]>]) -> Option<usize> {
    if handle.iter().all(u8::is_ascii_digit) {
        let wanted = number(handle);
        if let Some(seat) = usize::try_from(wanted).ok().filter(|&s| s < seats.len())
            && seats[seat].is_some()
        {
            return Some(seat);
        }
    }
    seats.iter().position(|seat| {
        seat.is_some_and(|name| {
            name.eq_ignore_ascii_case(handle) || plain_name(name).eq_ignore_ascii_case(handle)
        })
    })
}

/// The seat a number names.
pub fn by_number(text: &[u8], occupied: &[bool]) -> Named {
    if !text.iter().all(u8::is_ascii_digit) {
        return Named::NotANumber;
    }
    let wanted = number(text);
    match usize::try_from(wanted).ok().filter(|&s| s < occupied.len()) {
        None => Named::OutOfRange(wanted),
        Some(seat) if occupied[seat] => Named::Taken(seat),
        Some(_) => Named::Empty(wanted),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles() {
        let seats: [Option<&[u8]>; 4] = [Some(b"^1Ang^7elyss"), None, Some(b"Beret"), Some(b"3")];
        assert_eq!(by_handle(b"angelyss", &seats), Some(0));
        assert_eq!(by_handle(b"BERET", &seats), Some(2));
        assert_eq!(by_handle(b"2", &seats), Some(2));
        assert_eq!(by_handle(b"1", &seats), None);
        assert_eq!(by_handle(b"", &seats), Some(0));
        assert_eq!(by_handle(b"3", &seats), Some(3));
        assert_eq!(by_handle(b"9", &seats), None);
        assert_eq!(by_handle(b"4294967296", &seats), Some(0));
    }

    #[test]
    fn numbers() {
        let seats = [true, false, true];
        assert_eq!(by_number(b"2", &seats), Named::Taken(2));
        assert_eq!(by_number(b"1", &seats), Named::Empty(1));
        assert_eq!(by_number(b"3", &seats), Named::OutOfRange(3));
        assert_eq!(by_number(b"-1", &seats), Named::NotANumber);
        assert_eq!(
            by_number(b"2147483648", &seats),
            Named::OutOfRange(i32::MIN)
        );
        assert_eq!(by_number(b"", &seats), Named::Taken(0));
    }
}
