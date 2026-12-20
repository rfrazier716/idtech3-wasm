//! The token syntax of id Tech 3 text files, as material scripts use it.
//!
//! A token is a run of characters above the space, or anything between double
//! quotes. Comments are C's, recognized where a token could start. Files are
//! bytes, not UTF-8: everything from 0x80 up separates tokens, unless quoted.
//! A NUL ends the text.
use alloc::vec::Vec;

/// A token and where it is in the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token<'a> {
    /// Without the quotes. Empty for `""`.
    pub text: &'a [u8],
    /// Offset of the first character, the opening quote included.
    pub start: usize,
    /// Offset just behind the token, the closing quote included.
    pub end: usize,
}

/// Reads tokens across line breaks.
#[derive(Clone, Debug)]
pub struct Tokens<'a> {
    text: &'a [u8],
    at: usize,
}

/// The part of a file that counts as text: up to the first NUL.
pub fn text_of(file: &[u8]) -> &[u8] {
    let end = file.iter().position(|&byte| byte == 0).unwrap_or(file.len());
    &file[..end]
}

fn separates(byte: u8) -> bool {
    byte <= b' ' || byte >= 0x80
}

/// Offset of `wanted` at or after `from`, or the end of the text.
fn seek(text: &[u8], from: usize, wanted: &[u8]) -> Option<usize> {
    let rest = text.get(from..)?;
    Some(from + rest.windows(wanted.len()).position(|window| window == wanted)?)
}

impl<'a> Tokens<'a> {
    pub fn new(file: &'a [u8]) -> Self {
        Self { text: text_of(file), at: 0 }
    }

    /// The line of an offset, counted from 1.
    pub fn line_at(&self, offset: usize) -> usize {
        1 + self.text[..offset].iter().filter(|&&byte| byte == b'\n').count()
    }

    fn skip_to_token(&mut self) {
        loop {
            let rest = &self.text[self.at..];
            self.at += rest.iter().position(|&byte| !separates(byte)).unwrap_or(rest.len());
            let rest = &self.text[self.at..];
            let resume = if rest.starts_with(b"//") {
                seek(self.text, self.at, b"\n")
            } else if rest.starts_with(b"/*") {
                // The star of the opening does not also close: `/*/` is open.
                seek(self.text, self.at + 2, b"*/").map(|close| close + 2)
            } else {
                return;
            };
            self.at = resume.unwrap_or(self.text.len());
        }
    }

    /// Next token on the current line. Stops before a line break (leaving the
    /// cursor at the first non-separator byte of the next line, matching
    /// `COM_ParseExt(text, qfalse)`). Returns `None` if a line break or end of
    /// text comes before the next token.
    pub fn next_on_line(&mut self) -> Option<Token<'a>> {
        let mut crossed_line = false;
        loop {
            while let Some(&byte) = self.text.get(self.at) {
                if !separates(byte) {
                    break;
                }
                if byte == b'\n' {
                    crossed_line = true;
                }
                self.at += 1;
            }
            if self.at >= self.text.len() || crossed_line {
                return None;
            }
            let rest = &self.text[self.at..];
            let resume = if rest.starts_with(b"//") {
                seek(self.text, self.at + 2, b"\n")
            } else if rest.starts_with(b"/*") {
                seek(self.text, self.at + 2, b"*/").map(|close| close + 2)
            } else {
                break;
            };
            self.at = resume.unwrap_or(self.text.len());
        }
        self.read_token()
    }

    /// Advances past the next `\n`, or to the end of the text.
    pub fn skip_line(&mut self) {
        if self.at >= self.text.len() {
            return;
        }
        self.at = seek(self.text, self.at, b"\n").map_or(self.text.len(), |nl| nl + 1);
    }

    fn read_token(&mut self) -> Option<Token<'a>> {
        let start = self.at;
        let rest = &self.text[start..];
        let (text, length) = match rest.split_first()? {
            (b'"', quoted) => match quoted.iter().position(|&byte| byte == b'"') {
                Some(close) => (&quoted[..close], close + 2),
                None => (quoted, rest.len()),
            },
            _ => {
                let length = rest.iter().position(|&byte| separates(byte)).unwrap_or(rest.len());
                (&rest[..length], length)
            }
        };
        self.at = start + length;
        Some(Token { text, start, end: self.at })
    }

    /// Reads on behind the `}` that brings the depth back to 0. The depth
    /// counts braces that are open already; with 0, the first token is
    /// expected to open one, and if it does not, only that token is skipped.
    /// Quoted braces count too. False if the text ends first.
    pub fn skip_block(&mut self, open: u32) -> bool {
        let mut depth = i64::from(open);
        for token in self {
            match token.text {
                b"{" => depth += 1,
                b"}" => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return true;
            }
        }
        false
    }
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        self.skip_to_token();
        self.read_token()
    }
}

/// Drops the extension after the last `/` (if any).
pub fn without_extension(path: &[u8]) -> &[u8] {
    let Some(dot) = path.iter().rposition(|&b| b == b'.') else {
        return path;
    };
    let slash = path.iter().rposition(|&b| b == b'/');
    if slash.is_none_or(|s| s < dot) { &path[..dot] } else { path }
}

/// Parses a C-style floating-point prefix (like `atof`), returning `0.0` when
/// no valid number begins the slice.
pub fn parse_number(bytes: &[u8]) -> f64 {
    let start = bytes
        .iter()
        .position(|&b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
        .unwrap_or(bytes.len());
    let rest = &bytes[start..];
    if rest.is_empty() {
        return 0.0;
    }

    let (neg, body) = match rest[0] {
        b'-' => (true, &rest[1..]),
        b'+' => (false, &rest[1..]),
        _ => (false, rest),
    };
    if body.len() >= 3 && body[..3].eq_ignore_ascii_case(b"inf") {
        return if neg { f64::NEG_INFINITY } else { f64::INFINITY };
    }
    if body.len() >= 3 && body[..3].eq_ignore_ascii_case(b"nan") {
        return f64::NAN;
    }

    let mut i = 0;
    let mut digits = 0usize;
    while i < body.len() && body[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < body.len() && body[i] == b'.' {
        i += 1;
        while i < body.len() && body[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return 0.0;
    }

    let mut end = i;
    if i < body.len() && matches!(body[i], b'e' | b'E') {
        let mut e = i + 1;
        if e < body.len() && matches!(body[e], b'+' | b'-') {
            e += 1;
        }
        let exp_start = e;
        while e < body.len() && body[e].is_ascii_digit() {
            e += 1;
        }
        if e > exp_start {
            end = e;
        }
    }

    let signed_len = end + usize::from(matches!(rest[0], b'+' | b'-'));
    let Ok(slice) = core::str::from_utf8(&rest[..signed_len]) else {
        return 0.0;
    };
    slice.parse::<f64>().unwrap_or(0.0)
}

/// Removes comments, and reduces each gap to one line break, or else one
/// space. Quoted text is kept.
///
/// This sees comments and quotes inside words too, where [`Tokens`] does not:
/// `a/**/b` becomes `ab`. Packs are read that way, so it is kept.
pub fn condense(file: &[u8]) -> Vec<u8> {
    let text = text_of(file);
    let mut out = Vec::with_capacity(text.len() + 1);
    let mut gap = None;
    let mut at = 0;
    while let Some(&byte) = text.get(at) {
        let rest = &text[at..];
        if rest.starts_with(b"//") {
            at = seek(text, at, b"\n").unwrap_or(text.len());
        } else if rest.starts_with(b"/*") {
            // Here `/*/` is a whole comment.
            at = seek(text, at + 1, b"*/").map_or(text.len(), |close| close + 2);
        } else if matches!(byte, b'\n' | b'\r') {
            gap = Some(b'\n');
            at += 1;
        } else if matches!(byte, b' ' | b'\t') {
            gap = gap.or(Some(b' '));
            at += 1;
        } else {
            out.extend(gap.take());
            let end = match byte {
                b'"' => seek(text, at + 1, b"\"").map_or(text.len(), |close| close + 1),
                _ => at + 1,
            };
            out.extend_from_slice(&text[at..end]);
            at = end;
        }
    }
    out
}
