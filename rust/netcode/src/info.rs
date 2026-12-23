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
/// `value` is `None` for a last key with no `\` after it.
struct Pair<'a> {
    start: usize,
    key: &'a [u8],
    value: Option<&'a [u8]>,
    end: usize,
}

/// Every entry front to back, a dangling last key included.
fn entries(info: &[u8]) -> impl Iterator<Item = Pair<'_>> {
    let mut at = Some(0);
    core::iter::from_fn(move || {
        let start = at?;
        let mut key_from = start;
        if info.get(key_from) == Some(&b'\\') {
            key_from += 1;
        }
        let Some(key_len) = info[key_from..].iter().position(|&c| c == b'\\') else {
            at = None;
            return (key_from < info.len()).then(|| Pair {
                start,
                key: &info[key_from..],
                value: None,
                end: info.len(),
            });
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
            value: Some(&info[value_from..end]),
            end,
        })
    })
}

/// The complete pairs; a dangling last key is not one.
fn pairs(info: &[u8]) -> impl Iterator<Item = Pair<'_>> {
    entries(info).filter(|p| p.value.is_some())
}

/// Width of the key column when an info string is listed for an operator
/// (`serverinfo`, `systeminfo`, `dumpuser`, `clientinfo`): shorter keys are
/// padded with spaces to it, longer ones are shown whole.
pub const KEY_COLUMN: usize = 20;

/// One line of an info string's listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listed<'a> {
    pub key: &'a [u8],
    /// Spaces after the key to fill [`KEY_COLUMN`].
    pub pad: usize,
    /// `None` for a last key with no `\` after it: shown as missing, and
    /// the listing ends there.
    pub value: Option<&'a [u8]>,
    /// Where the rest of the string starts, for a caller listing one
    /// line at a time.
    pub rest: usize,
}

/// The listing of `info`, one line per entry in order. Unlike reading, an
/// empty key between doubled separators is listed like any other, and a
/// dangling last key is listed too.
pub fn listing(info: &[u8]) -> impl Iterator<Item = Listed<'_>> {
    entries(info).map(|p| Listed {
        key: p.key,
        pad: KEY_COLUMN.saturating_sub(p.key.len()),
        value: p.value,
        rest: p.end,
    })
}

/// The value of `key`, or empty when there is none.
pub fn value<'a>(info: &'a [u8], key: &[u8]) -> &'a [u8] {
    pairs(info)
        .find(|p| p.key.eq_ignore_ascii_case(key))
        .and_then(|p| p.value)
        .unwrap_or(&[])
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

    #[test]
    fn listing_pads_keys_and_shows_the_dangling_one() {
        let info = b"\\a\\1\\\\x\\twentytwocharacterskeys\\\\tail";
        let lines: Vec<_> = listing(info).collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(
            (lines[0].key, lines[0].pad, lines[0].value),
            (&b"a"[..], 19, Some(&b"1"[..]))
        );
        assert_eq!(
            (lines[1].key, lines[1].pad, lines[1].value),
            (&b""[..], 20, Some(&b"x"[..]))
        );
        assert_eq!((lines[2].pad, lines[2].value), (0, Some(&b""[..])));
        assert_eq!((lines[3].key, lines[3].value), (&b"tail"[..], None));
        assert_eq!(lines[3].rest, info.len());
    }

    #[test]
    fn listing_resumes_from_rest() {
        let info = b"k\\v\\k2\\v2\\";
        let first = listing(info).next().unwrap();
        let second = listing(&info[first.rest..]).next().unwrap();
        assert_eq!((second.key, second.value), (&b"k2"[..], Some(&b"v2"[..])));
        assert_eq!(listing(&info[first.rest + second.rest..]).next(), None);
        assert_eq!(listing(b"").next(), None);
        assert_eq!(listing(b"\\").next(), None);
    }
}
