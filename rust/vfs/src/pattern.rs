//! The wildcards of the `fdir` command, of file name completion, of
//! `cvarlist` and `cmdlist`, and of directory listings.

/// Only this much of the pattern and of a path is compared.
const COMPARED: usize = 63;

/// How a byte is read before it is compared. Letters never differ in case.
#[derive(Clone, Copy)]
enum Reading {
    /// Names of cvars and commands: as they are.
    Name,
    /// Paths: `\` and `:` are `/`, and only the first [`COMPARED`] bytes count.
    Path,
}

impl Reading {
    fn byte(self, byte: u8) -> u8 {
        match (self, byte) {
            (Self::Path, b'\\' | b':') => b'/',
            _ => byte.to_ascii_uppercase(),
        }
    }

    fn cut(self, text: &[u8]) -> &[u8] {
        match self {
            Self::Name => text,
            Self::Path => &text[..text.len().min(COMPARED)],
        }
    }
}

/// Whether `pattern` matches the start of the cvar or command name.
pub fn matches_name(pattern: &[u8], name: &[u8]) -> bool {
    matches_with(Reading::Name, pattern, name)
}

/// Whether `pattern` matches the start of the file path.
pub fn matches(pattern: &[u8], path: &[u8]) -> bool {
    matches_with(Reading::Path, pattern, path)
}

/// `*` is any text, `?` any character, `[a-c]` one of a set, `[[` a `[` that
/// starts a set. A pattern has to match the start of the text, not all of it,
/// and what follows a `*` is looked for only once, at its first occurrence.
fn matches_with(reading: Reading, pattern: &[u8], text: &[u8]) -> bool {
    let mut pattern = reading.cut(pattern);
    let mut text = reading.cut(text).iter().map(|&byte| reading.byte(byte));

    while let Some((&first, rest)) = pattern.split_first() {
        pattern = rest;
        match first {
            b'*' => {
                let wildcard = |byte| matches!(byte, &b'*' | &b'?' | &b'[');
                let literal = rest.iter().position(wildcard).unwrap_or(rest.len());
                let (literal, rest) = rest.split_at(literal);
                pattern = rest;
                let Some(behind) = find_end(reading, text, literal) else {
                    return false;
                };
                text = behind;
            }
            b'?' => _ = text.next(),
            b'[' if rest.first() == Some(&b'[') => {}
            b'[' => {
                // The end of the text is a character like any other, 0.
                let (found, rest) = match_set(reading, rest, text.next().unwrap_or(0));
                if !found {
                    return false;
                }
                pattern = rest;
            }
            _ if text.next() != Some(reading.byte(first)) => return false,
            _ => {}
        }
    }
    true
}

/// What follows the first occurrence of `literal`.
fn find_end<I: Iterator<Item = u8> + Clone>(
    reading: Reading,
    mut text: I,
    literal: &[u8],
) -> Option<I> {
    loop {
        let mut attempt = text.clone();
        if literal
            .iter()
            .all(|&byte| attempt.next() == Some(reading.byte(byte)))
        {
            return Some(attempt);
        }
        text.next()?;
    }
}

/// Whether `byte` (already read) is in the set, and the pattern after the set.
fn match_set(reading: Reading, mut set: &[u8], byte: u8) -> (bool, &[u8]) {
    let ends = |set: &[u8]| set[0] == b']' && set.get(1) != Some(&b']');
    let signed = |byte: u8| reading.byte(byte) as i8;
    let mut found = false;
    while !set.is_empty() && !ends(set) && !found {
        set = match *set {
            [low, b'-', high, ref rest @ ..] if high != b']' || rest.first() == Some(&b']') => {
                found = (signed(low)..=signed(high)).contains(&(byte as i8));
                rest
            }
            [one, ref rest @ ..] => {
                found = reading.byte(one) == byte;
                rest
            }
            [] => set,
        };
    }
    while !set.is_empty() && !ends(set) {
        set = &set[1..];
    }
    (found, set.get(1..).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::{matches, matches_name};

    #[test]
    fn wildcards() {
        assert!(matches(b"*q3dm*.bsp", b"maps/Q3DM17.bsp"));
        assert!(
            matches(b"maps\\oa_[a-d]m?", b"maps/oa_dm6.bsp"),
            "the start is enough"
        );
        assert!(!matches(b"maps/oa_[!x]m?", b"maps/oa_dm6.bsp"));
        assert!(!matches(b"*.bsp", b"maps/oa_dm6.aas"));
        assert!(!matches(b"*aab", b"aacaa"));
    }

    #[test]
    fn long_paths_are_cut_off() {
        let path = [&[b'a'; 60][..], b".bsp"].concat();
        assert!(matches(b"*.bs", &path));
        assert!(!matches(b"*.bsp", &path));
    }

    #[test]
    fn names_keep_their_separators_and_length() {
        assert!(matches_name(b"cl_*", b"CL_maxpackets"));
        assert!(matches_name(b"a[:-\\]", b"a\\"), "a set range, not a path");
        assert!(!matches_name(b"a/", b"a\\"));
        let name = [&[b'a'; 70][..], b".bsp"].concat();
        assert!(matches_name(b"*.bsp", &name));
    }
}
