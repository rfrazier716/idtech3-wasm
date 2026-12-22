//! Comparing paths. Letter case never matters, and in lookups neither does
//! the direction of slashes.
use core::cmp::Ordering;

fn fold(byte: &u8) -> u8 {
    if *byte == b'\\' {
        b'/'
    } else {
        byte.to_ascii_lowercase()
    }
}

/// The order entries of a pack are indexed in. Equal means: the same file.
pub fn compare(a: &[u8], b: &[u8]) -> Ordering {
    a.iter().map(fold).cmp(b.iter().map(fold))
}

/// The order packs of one directory are searched in, last one first. Upper
/// case, so `_` sorts after letters; bytes above 127 sort before everything.
/// Which of two packs wins depends on this.
pub fn precedence(a: &[u8], b: &[u8]) -> Ordering {
    let key = |byte: &u8| match byte {
        b'\\' | b':' => b'/' as i8,
        _ => byte.to_ascii_uppercase() as i8,
    };
    // The end of a name counts as 0.
    a.iter()
        .map(key)
        .chain([0])
        .cmp(b.iter().map(key).chain([0]))
}

pub fn ends_with(path: &[u8], suffix: &[u8]) -> bool {
    path.len() >= suffix.len() && path[path.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

pub fn starts_with(path: &[u8], prefix: &[u8]) -> bool {
    path.len() >= prefix.len() && path[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// Case matters here.
pub fn contains(path: &[u8], part: &[u8]) -> bool {
    path.windows(part.len()).any(|window| window == part)
}

/// A game path as it is looked up: without one leading slash. None if it
/// could lead out of the game directory.
pub fn relative(path: &[u8]) -> Option<&[u8]> {
    let path = path
        .strip_prefix(b"/")
        .or(path.strip_prefix(b"\\"))
        .unwrap_or(path);
    (!contains(path, b"..") && !contains(path, b"::")).then_some(path)
}

pub fn depth(path: &[u8]) -> usize {
    path.iter().filter(|&byte| fold(byte) == b'/').count()
}

/// Length of the part before the last slash.
pub fn parent_len(path: &[u8]) -> usize {
    path.iter()
        .rposition(|byte| fold(byte) == b'/')
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_a_name_sorts_between_high_bytes_and_letters() {
        assert_eq!(precedence(b"pak0.pk3", b"PAK1.pk3"), Ordering::Less);
        assert_eq!(precedence(b"pak_a", b"pakA"), Ordering::Greater);
        assert_eq!(precedence(b"pak", b"pak0"), Ordering::Less);
        assert_eq!(precedence(b"pak", b"pak\xe9"), Ordering::Greater);
    }

    #[test]
    fn paths_stay_inside_the_game_directory() {
        assert_eq!(relative(b"/maps/a.bsp"), Some(&b"maps/a.bsp"[..]));
        assert_eq!(relative(b"//a"), Some(&b"/a"[..]));
        assert_eq!(relative(b"maps/../../a"), None);
        assert_eq!(relative(b"a::b"), None);
    }
}
