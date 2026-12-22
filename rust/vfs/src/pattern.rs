//! The wildcards of the `fdir` command and of file name completion.

/// Only this much of the pattern and of a path is compared.
const COMPARED: usize = 63;

fn fold(text: &[u8]) -> impl Iterator<Item = u8> + Clone {
    text.iter().take(COMPARED).map(|&byte| match byte {
        b'\\' | b':' => b'/',
        _ => byte.to_ascii_uppercase(),
    })
}

/// `*` is any text, `?` any character, `[a-c]` one of a set, `[[` a `[` that
/// starts a set. A pattern has to match the start of the path, not all of it,
/// and what follows a `*` is looked for only once, at its first occurrence.
pub fn matches(pattern: &[u8], path: &[u8]) -> bool {
    let mut folded = [0; COMPARED];
    let length = fold(pattern)
        .zip(&mut folded)
        .map(|(byte, slot)| *slot = byte)
        .count();
    let mut pattern = &folded[..length];
    let mut path = fold(path);

    while let Some((&first, rest)) = pattern.split_first() {
        pattern = rest;
        match first {
            b'*' => {
                let wildcard = |byte| matches!(byte, &b'*' | &b'?' | &b'[');
                let literal = rest.iter().position(wildcard).unwrap_or(rest.len());
                let (literal, rest) = rest.split_at(literal);
                pattern = rest;
                let Some(behind) = find_end(path, literal) else {
                    return false;
                };
                path = behind;
            }
            b'?' => _ = path.next(),
            b'[' if rest.first() == Some(&b'[') => {}
            b'[' => {
                // The end of the path is a character like any other, 0.
                let (found, rest) = match_set(rest, path.next().unwrap_or(0));
                if !found {
                    return false;
                }
                pattern = rest;
            }
            _ if path.next() != Some(first) => return false,
            _ => {}
        }
    }
    true
}

/// What follows the first occurrence of `literal`.
fn find_end<I: Iterator<Item = u8> + Clone>(mut path: I, literal: &[u8]) -> Option<I> {
    loop {
        let mut attempt = path.clone();
        if literal.iter().all(|&byte| attempt.next() == Some(byte)) {
            return Some(attempt);
        }
        path.next()?;
    }
}

/// Whether `byte` is in the set, and the pattern after the set.
fn match_set(mut set: &[u8], byte: u8) -> (bool, &[u8]) {
    let ends = |set: &[u8]| set[0] == b']' && set.get(1) != Some(&b']');
    let signed = |byte: u8| byte as i8;
    let mut found = false;
    while !set.is_empty() && !ends(set) && !found {
        set = match *set {
            [low, b'-', high, ref rest @ ..] if high != b']' || rest.first() == Some(&b']') => {
                found = (signed(low)..=signed(high)).contains(&signed(byte));
                rest
            }
            [one, ref rest @ ..] => {
                found = one == byte;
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
    use super::matches;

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
}
