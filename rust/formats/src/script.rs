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
    let end = file
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(file.len());
    &file[..end]
}

fn separates(byte: u8) -> bool {
    byte <= b' ' || byte >= 0x80
}

/// Offset of `wanted` at or after `from`, or the end of the text.
fn seek(text: &[u8], from: usize, wanted: &[u8]) -> Option<usize> {
    let rest = text.get(from..)?;
    Some(
        from + rest
            .windows(wanted.len())
            .position(|window| window == wanted)?,
    )
}

impl<'a> Tokens<'a> {
    pub fn new(file: &'a [u8]) -> Self {
        Self {
            text: text_of(file),
            at: 0,
        }
    }

    /// The line of an offset, counted from 1.
    pub fn line_at(&self, offset: usize) -> usize {
        1 + self.text[..offset]
            .iter()
            .filter(|&&byte| byte == b'\n')
            .count()
    }

    fn skip_to_token(&mut self) {
        loop {
            let rest = &self.text[self.at..];
            self.at += rest
                .iter()
                .position(|&byte| !separates(byte))
                .unwrap_or(rest.len());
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
                let length = rest
                    .iter()
                    .position(|&byte| separates(byte))
                    .unwrap_or(rest.len());
                (&rest[..length], length)
            }
        };
        self.at = start + length;
        Some(Token {
            text,
            start,
            end: self.at,
        })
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

/// The number at the start of a word, as C's `atof` reads it: 0 if there is
/// none, and whatever follows is ignored. Hexadecimal, `inf` and `nan` count.
pub fn number(word: &[u8]) -> f64 {
    let blank = word
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t'..=b'\r'))
        .count();
    let word = &word[blank..];
    let (negative, digits) = match word {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        _ => (false, word),
    };
    let starts = |with: &[u8]| {
        digits
            .get(..with.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(with))
    };
    let size = if starts(b"nan") {
        f64::NAN
    } else if starts(b"inf") {
        f64::INFINITY
    } else if starts(b"0x") {
        hexadecimal(&digits[2..])
    } else {
        let Some(length) = decimal_length(digits) else {
            return 0.0;
        };
        core::str::from_utf8(&digits[..length])
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(0.0)
    };
    if negative { -size } else { size }
}

/// How much of the text is a decimal number. `None` without any digit.
fn decimal_length(text: &[u8]) -> Option<usize> {
    let digits = |from: usize| {
        text[from..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let whole = digits(0);
    let mut end = whole;
    if text.get(end) == Some(&b'.') {
        let fraction = digits(end + 1);
        if whole + fraction == 0 {
            return None;
        }
        end += 1 + fraction;
    } else if whole == 0 {
        return None;
    }
    if matches!(text.get(end), Some(b'e' | b'E')) {
        let first = end + 1 + usize::from(matches!(text.get(end + 1), Some(b'+' | b'-')));
        if text.get(first).is_some_and(u8::is_ascii_digit) {
            end = first + digits(first);
        }
    }
    Some(end)
}

/// The part behind `0x`. Digits beyond 60 bits are dropped, which can only
/// change the last bit of the result.
fn hexadecimal(text: &[u8]) -> f64 {
    let (mut value, mut power, mut seen, mut point) = (0_u64, 0_i32, false, false);
    let mut at = 0;
    while let Some(&byte) = text.get(at) {
        if byte == b'.' && !point {
            point = true;
        } else if let Some(digit) = char::from(byte).to_digit(16) {
            seen = true;
            if value >> 56 == 0 {
                value = value << 4 | u64::from(digit);
                power -= 4 * i32::from(point);
            } else {
                power += 4 * i32::from(!point);
            }
        } else {
            break;
        }
        at += 1;
    }
    if seen && matches!(text.get(at), Some(b'p' | b'P')) {
        let (down, digits) = match &text[at + 1..] {
            [b'-', rest @ ..] => (true, rest),
            [b'+', rest @ ..] => (false, rest),
            rest => (false, rest),
        };
        let exponent = digits
            .iter()
            .map_while(|byte| char::from(*byte).to_digit(10))
            .fold(0, |sum: i32, digit| (sum * 10 + digit as i32).min(100_000));
        power += if down { -exponent } else { exponent };
    }
    let step = if power < 0 { 0.5 } else { 2.0 };
    // Every step is exact until the result is 0, infinite or tiny
    (0..power.unsigned_abs().min(2_200)).fold(value as f64, |value, _| value * step)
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
