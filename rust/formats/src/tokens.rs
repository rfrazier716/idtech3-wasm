//! The tokenizer of the engine's text parsers (cvar and command text, map
//! entities, menu and shader scripts): one token per call, quotes and C
//! comments understood, line numbers counted for the warnings.
//!
//! Unlike [`crate::script`], this reads text whose end is not known up front
//! (a NUL ends it), so the caller supplies a [`Text`] and the cost of a call
//! depends on the token, not on the length of the file.

/// Longest token, NUL included. Longer words are cut, the rest is skipped.
pub const MAX_TOKEN: usize = 1024;

/// Text that ends at its first NUL. `byte` is only asked about positions up to
/// the NUL and the one behind a `/` or `*` that is not the NUL.
pub trait Text {
    fn byte(&self, at: usize) -> u8;
}

impl Text for [u8] {
    /// A slice ends where it ends, as well as at a NUL.
    fn byte(&self, at: usize) -> u8 {
        self.get(at).copied().unwrap_or(0)
    }
}

/// Where the parser is in the text, for messages: the line it has read up to
/// and the line the last token began on (0 when the last call gave no token).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lines {
    pub read: i32,
    pub token: i32,
}

impl Lines {
    pub const fn start() -> Self {
        Self { read: 1, token: 0 }
    }
}

/// Reads the token at or after `at`; returns where reading goes on, `None` at
/// the end of the text. The token is NUL-terminated in `out`. Without
/// `breaks`, a line break before the token gives an empty token and stops
/// there.
pub fn next<T: Text + ?Sized>(
    text: &T,
    mut at: usize,
    breaks: bool,
    lines: &mut Lines,
    out: &mut [u8; MAX_TOKEN],
) -> Option<usize> {
    out[0] = 0;
    lines.token = 0;
    let mut crossed = false;
    let first = loop {
        loop {
            match text.byte(at) {
                0 => return None,
                b'\n' => {
                    lines.read += 1;
                    crossed = true;
                }
                c if c > b' ' => break,
                _ => {}
            }
            at += 1;
        }
        if crossed && !breaks {
            return Some(at);
        }
        let c = text.byte(at);
        match (c, text.byte(at + 1)) {
            (b'/', b'/') => {
                at += 2;
                while !matches!(text.byte(at), 0 | b'\n') {
                    at += 1;
                }
            }
            (b'/', b'*') => {
                at += 2;
                loop {
                    match text.byte(at) {
                        0 => break,
                        b'*' if text.byte(at + 1) == b'/' => {
                            at += 2;
                            break;
                        }
                        b'\n' => lines.read += 1,
                        _ => {}
                    }
                    at += 1;
                }
            }
            _ => break c,
        }
    };
    lines.token = lines.read;
    let mut len = 0;
    let mut keep = |c: u8| {
        if len < MAX_TOKEN - 1 {
            out[len] = c;
            len += 1;
        }
    };
    if first == b'"' {
        at += 1;
        loop {
            let c = text.byte(at);
            at += 1;
            match c {
                b'"' | 0 => break,
                b'\n' => lines.read += 1,
                _ => {}
            }
            keep(c);
        }
    } else {
        let mut c = first;
        while c > b' ' {
            keep(c);
            at += 1;
            c = text.byte(at);
        }
    }
    out[len] = 0;
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &[u8], breaks: bool) -> alloc::vec::Vec<(alloc::string::String, i32)> {
        let (mut at, mut lines, mut out) = (0, Lines::start(), [0; MAX_TOKEN]);
        let mut found = alloc::vec::Vec::new();
        while let Some(next_at) = next(text, at, breaks, &mut lines, &mut out) {
            at = next_at;
            let n = out.iter().position(|&b| b == 0).unwrap();
            found.push((
                alloc::string::String::from_utf8_lossy(&out[..n]).into(),
                lines.token,
            ));
        }
        found
    }

    #[test]
    fn words_quotes_comments() {
        let found = all(b"a b // x\n \"c d\" /* \n */ e/f", true);
        let words: alloc::vec::Vec<_> = found.iter().map(|t| t.0.as_str()).collect();
        assert_eq!(words, ["a", "b", "c d", "e/f"]);
        assert_eq!(found[2].1, 2);
        assert_eq!(found[3].1, 3);
    }

    #[test]
    fn line_break_stops() {
        let (mut lines, mut out) = (Lines::start(), [0; MAX_TOKEN]);
        assert_eq!(next(&b"a\n b"[..], 1, false, &mut lines, &mut out), Some(3));
        assert_eq!(out[0], 0);
        assert_eq!(lines.token, 0);
    }

    #[test]
    fn unterminated_quote_goes_past_the_end() {
        let (mut lines, mut out) = (Lines::start(), [0; MAX_TOKEN]);
        assert_eq!(next(&b"\"ab"[..], 0, true, &mut lines, &mut out), Some(4));
    }
}
