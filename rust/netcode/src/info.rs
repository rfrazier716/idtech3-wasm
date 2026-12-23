//! Info strings: the `\key\value\key\value` text a client describes itself
//! with (userinfo) and a server describes itself with (serverinfo).
//!
//! The format, as peers and game modules expect it (`Info_ValueForKey`,
//! `Info_RemoveKey` and `Info_SetValueForKey` in `q_shared.c` are the
//! reference):
//!
//! - one leading `\` is optional; a key runs to the next `\`, its value to
//!   the next `\` or the end. A key with no `\` after it ends the string;
//! - keys match without regard to ASCII case, and the first match wins,
//!   both for reading and for removal;
//! - setting a key removes its first entry and puts the new pair in front
//!   of the rest; an empty value only removes;
//! - `\`, `;` and `"` may not appear in a key or value being set;
//! - the whole must stay shorter than [`LIMIT`]: a pair that would not fit
//!   is not added, but the old entry is gone all the same.

use alloc::vec::Vec;

/// Room for an info string with its terminator (`MAX_INFO_STRING`).
pub const LIMIT: usize = 1024;

/// Characters a key or value may not hold, in the order they are tested.
pub const FORBIDDEN: &[u8; 3] = b"\\;\"";

/// Why a pair was not set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The key or value holds this forbidden character; nothing changed.
    Forbidden(u8),
    /// The pair would not fit; its old entry has been removed.
    TooLong,
}

/// One pair, with where its text starts (its leading `\`, if any) and ends.
struct Pair<'a> {
    start: usize,
    key: &'a [u8],
    value: &'a [u8],
    end: usize,
}

fn pairs(info: &[u8]) -> impl Iterator<Item = Pair<'_>> {
    let mut at = Some(0);
    core::iter::from_fn(move || {
        let start = at?;
        let mut key_from = start;
        if info.get(key_from) == Some(&b'\\') {
            key_from += 1;
        }
        let Some(key_len) = info[key_from..].iter().position(|&c| c == b'\\') else {
            at = None;
            return None;
        };
        let value_from = key_from + key_len + 1;
        let end = info[value_from..]
            .iter()
            .position(|&c| c == b'\\')
            .map_or(info.len(), |n| value_from + n);
        at = (end < info.len()).then_some(end);
        Some(Pair {
            start,
            key: &info[key_from..value_from - 1],
            value: &info[value_from..end],
            end,
        })
    })
}

/// The value of `key`, or empty when there is none.
pub fn value<'a>(info: &'a [u8], key: &[u8]) -> &'a [u8] {
    pairs(info)
        .find(|p| p.key.eq_ignore_ascii_case(key))
        .map_or(&[], |p| p.value)
}

/// Removes the first entry for `key`. A key holding `\` removes nothing.
pub fn remove(info: &mut Vec<u8>, key: &[u8]) {
    if key.contains(&b'\\') {
        return;
    }
    let span = pairs(info)
        .find(|p| p.key.eq_ignore_ascii_case(key))
        .map(|p| (p.start, p.end));
    if let Some((start, end)) = span {
        info.drain(start..end);
    }
}

/// Sets `key` to `value` (see the module notes for what that means).
pub fn set(info: &mut Vec<u8>, key: &[u8], value: &[u8]) -> Result<(), Refused> {
    if let Some(&c) = FORBIDDEN
        .iter()
        .find(|c| key.contains(c) || value.contains(c))
    {
        return Err(Refused::Forbidden(c));
    }
    remove(info, key);
    if value.is_empty() {
        return Ok(());
    }
    let pair_len = 2 + key.len() + value.len();
    if pair_len + info.len() >= LIMIT {
        return Err(Refused::TooLong);
    }
    let mut pair = Vec::with_capacity(pair_len + info.len());
    pair.push(b'\\');
    pair.extend_from_slice(key);
    pair.push(b'\\');
    pair.extend_from_slice(value);
    pair.extend_from_slice(info);
    *info = pair;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn owned(s: &[u8]) -> Vec<u8> {
        s.to_vec()
    }

    #[test]
    fn reads_first_match_any_case() {
        let info = b"\\name\\Grunt\\Rate\\25000\\rate\\1";
        assert_eq!(value(info, b"NAME"), b"Grunt");
        assert_eq!(value(info, b"rate"), b"25000");
        assert_eq!(value(info, b"snaps"), b"");
    }

    #[test]
    fn leading_backslash_is_optional() {
        assert_eq!(value(b"name\\a\\b\\c", b"b"), b"c");
        assert_eq!(value(b"name\\a", b"name"), b"a");
    }

    #[test]
    fn key_without_separator_ends_the_string() {
        assert_eq!(value(b"\\a\\1\\b", b"b"), b"");
        assert_eq!(value(b"", b"a"), b"");
        assert_eq!(value(b"\\", b""), b"");
        // An empty key between doubled separators is a key all the same.
        assert_eq!(value(b"\\a\\\\\\x", b""), b"x");
        assert_eq!(value(b"\\a\\", b"a"), b"");
    }

    #[test]
    fn removes_only_the_first_entry() {
        let mut info = owned(b"\\a\\1\\B\\2\\b\\3");
        remove(&mut info, b"b");
        assert_eq!(info, b"\\a\\1\\b\\3");
        remove(&mut info, b"a");
        assert_eq!(info, b"\\b\\3");
        remove(&mut info, b"zz");
        assert_eq!(info, b"\\b\\3");
        remove(&mut info, b"b\\3");
        assert_eq!(info, b"\\b\\3");
    }

    #[test]
    fn set_puts_the_pair_in_front() {
        let mut info = owned(b"\\name\\x\\handicap\\0\\rate\\9");
        set(&mut info, b"handicap", b"100").unwrap();
        assert_eq!(info, b"\\handicap\\100\\name\\x\\rate\\9");
        set(&mut info, b"name", b"").unwrap();
        assert_eq!(info, b"\\handicap\\100\\rate\\9");
    }

    #[test]
    fn set_refuses_forbidden_characters_untouched() {
        let mut info = owned(b"\\a\\1");
        assert_eq!(set(&mut info, b"a", b"x;y"), Err(Refused::Forbidden(b';')));
        assert_eq!(
            set(&mut info, b"a\"", b"x\\"),
            Err(Refused::Forbidden(b'\\'))
        );
        assert_eq!(info, b"\\a\\1");
    }

    #[test]
    fn set_too_long_still_removes() {
        let mut info = Vec::new();
        info.extend_from_slice(b"\\k\\1\\pad\\");
        info.resize(LIMIT - 5, b'p');
        // "\k\12345" is 8 bytes: with the old pair gone 1015 + 8 < 1024 fits.
        set(&mut info, b"k", b"12345").unwrap();
        assert_eq!(info.len(), LIMIT - 1);
        // One more byte would reach the limit: refused, and the key is gone.
        assert_eq!(set(&mut info, b"k", b"123456"), Err(Refused::TooLong));
        assert_eq!(value(&info, b"k"), b"");
        assert_eq!(info.len(), LIMIT - 9);
    }
}
