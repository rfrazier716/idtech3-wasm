//! A command line split into words (`Cmd_TokenizeString`).
//!
//! Words are separated by spaces and control characters; `"` quotes a word
//! (no escapes, and a quote ends a word it is not at the start of); `//`
//! ends the line and `/* */` is skipped, also inside a word, where either
//! ends the word. Without quoting, `"` is an ordinary character. At most
//! 1024 words are kept.
//!
//! The words sit in one buffer, each ended by a zero byte, which never moves
//! or grows: engine code is handed addresses in it that stay good until the
//! next line is split, and may write into the words in place.
use alloc::boxed::Box;
use alloc::vec::Vec;

/// Words kept from one line (`MAX_STRING_TOKENS`).
pub const MAX_WORDS: usize = 1024;
/// The original line kept for `Cmd_Cmd`, terminator included.
pub const LINE: usize = 8192;
/// Room for every word and its terminator.
pub const STORAGE: usize = LINE + MAX_WORDS;

pub struct Tokens {
    storage: Box<[u8]>,
    starts: Vec<usize>,
    line: Vec<u8>,
}

impl Default for Tokens {
    fn default() -> Self {
        Self {
            storage: alloc::vec![0; STORAGE].into_boxed_slice(),
            starts: Vec::with_capacity(MAX_WORDS),
            line: Vec::new(),
        }
    }
}

impl Tokens {
    pub fn count(&self) -> usize {
        self.starts.len()
    }

    /// Words already split, as a caller that tokenized
    /// elsewhere hands them over: each word is kept whole,
    /// spaces and quotes included, cut at its first zero
    /// byte, and the line is the words joined by single
    /// spaces. At most [`MAX_WORDS`] words are kept, and
    /// words past the storage room are cut.
    pub fn from_words(words: &[&[u8]]) -> Self {
        let mut tokens = Self::default();
        let mut out = 0;
        for word in words.iter().take(MAX_WORDS) {
            let word = &word[..word.iter().position(|&c| c == 0).unwrap_or(word.len())];
            if out >= STORAGE {
                break;
            }
            tokens.starts.push(out);
            let room = STORAGE - out - 1;
            let kept = word.len().min(room);
            tokens.storage[out..out + kept].copy_from_slice(&word[..kept]);
            out += kept;
            tokens.storage[out] = 0;
            out += 1;
            if !tokens.line.is_empty() {
                tokens.line.push(b' ');
            }
            tokens.line.extend_from_slice(word);
        }
        tokens.line.truncate(LINE - 1);
        tokens
    }

    /// Word `n`, empty past the last.
    pub fn arg(&self, n: usize) -> &[u8] {
        match self.starts.get(n) {
            Some(&start) => {
                let rest = &self.storage[start..];
                &rest[..rest.iter().position(|&c| c == 0).unwrap_or(rest.len())]
            }
            None => &[],
        }
    }

    /// Where word `n` starts in [`storage`](Self::storage).
    pub fn start(&self, n: usize) -> Option<usize> {
        self.starts.get(n).copied()
    }

    /// The words' buffer, for handing addresses to engine code.
    pub fn storage(&mut self) -> &mut [u8] {
        &mut self.storage
    }

    /// The line as it was given, cut to 8191 bytes.
    pub fn line(&self) -> &[u8] {
        &self.line
    }

    /// Words `from` to the last, joined by single spaces (`Cmd_ArgsFrom`).
    pub fn args_from(&self, from: usize) -> Vec<u8> {
        let mut joined = Vec::new();
        for n in from..self.count() {
            joined.extend_from_slice(self.arg(n));
            if n + 1 != self.count() {
                joined.push(b' ');
            }
        }
        joined
    }

    /// `Cmd_Args`: words 1 to the last.
    pub fn args(&self) -> Vec<u8> {
        self.args_from(1)
    }

    /// Splits `text`, honoring quotes unless `ignore_quotes`.
    pub fn split(&mut self, text: &[u8], ignore_quotes: bool) {
        self.starts.clear();
        // The line ends at its first zero byte, as a C string does.
        let text = &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())];
        self.line = text[..text.len().min(LINE - 1)].to_vec();
        let at = |i: usize| text.get(i).copied().unwrap_or(0);
        let mut i = 0;
        let mut out = 0;
        let storage = &mut self.storage;
        let mut put = |out: &mut usize, c: u8| {
            if *out < STORAGE {
                storage[*out] = c;
                *out += 1;
            }
        };
        loop {
            if self.starts.len() == MAX_WORDS {
                return;
            }
            loop {
                while at(i) != 0 && at(i) <= b' ' {
                    i += 1;
                }
                if at(i) == 0 {
                    return;
                }
                if at(i) == b'/' && at(i + 1) == b'/' {
                    return;
                }
                if at(i) == b'/' && at(i + 1) == b'*' {
                    while at(i) != 0 && (at(i) != b'*' || at(i + 1) != b'/') {
                        i += 1;
                    }
                    if at(i) == 0 {
                        return;
                    }
                    i += 2;
                } else {
                    break;
                }
            }
            if !ignore_quotes && at(i) == b'"' {
                self.starts.push(out.min(STORAGE - 1));
                i += 1;
                while at(i) != 0 && at(i) != b'"' {
                    put(&mut out, at(i));
                    i += 1;
                }
                put(&mut out, 0);
                if at(i) == 0 {
                    return;
                }
                i += 1;
                continue;
            }
            self.starts.push(out.min(STORAGE - 1));
            while at(i) > b' ' {
                if !ignore_quotes && at(i) == b'"' {
                    break;
                }
                if at(i) == b'/' && (at(i + 1) == b'/' || at(i + 1) == b'*') {
                    break;
                }
                put(&mut out, at(i));
                i += 1;
            }
            put(&mut out, 0);
            if at(i) == 0 {
                return;
            }
        }
    }

    /// `Cmd_Args_Sanitize`: words after the first are cut to 255 bytes and
    /// lose their line and command separators, which become spaces.
    pub fn sanitize(&mut self) {
        for n in 1..self.count() {
            let start = self.starts[n];
            let len = self.arg(n).len();
            if len > 255 {
                self.storage[start + 255] = 0;
            }
            let len = self.arg(n).len();
            for c in &mut self.storage[start..start + len] {
                if matches!(*c, b'\n' | b'\r' | b';') {
                    *c = b' ';
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {

    use alloc::vec::Vec;

    use super::*;

    fn words(text: &[u8], ignore_quotes: bool) -> Vec<Vec<u8>> {
        let mut t = Tokens::default();
        t.split(text, ignore_quotes);
        (0..t.count()).map(|n| t.arg(n).to_vec()).collect()
    }

    #[test]
    fn quotes_comments_and_spaces() {
        assert_eq!(
            words(b"set  name \"a b\"", false),
            [&b"set"[..], b"name", b"a b"]
        );
        assert_eq!(words(b"say hi // rest", false), [&b"say"[..], b"hi"]);
        assert_eq!(words(b"a/*x*/b", false), [&b"a"[..], b"b"]);
        assert_eq!(words(b"a\"b c\"", false), [&b"a"[..], b"b c"]);
        assert_eq!(words(b"\"open", false), [&b"open"[..]]);
        assert_eq!(words(b"a\"b c\"", true), [&b"a\"b"[..], b"c\""]);
        assert_eq!(words(b"/* never closed", false), Vec::<Vec<u8>>::new());
        assert_eq!(words(b"\"\"", false), [&b""[..]]);
    }

    #[test]
    fn args_join_and_sanitize() {
        let mut t = Tokens::default();
        t.split(b"say \"a;b\" c", false);
        assert_eq!(t.args(), b"a;b c");
        t.sanitize();
        assert_eq!(t.args(), b"a b c");
        assert_eq!(t.arg(7), b"");
    }

    #[test]
    fn at_most_1024_words() {
        let line = b"x ".repeat(2000);
        assert_eq!(words(&line, false).len(), MAX_WORDS);
    }

    #[test]
    fn words_handed_over_whole_stay_whole() {
        let tokens = Tokens::from_words(&[b"say", b"\"hello all\"", b"x y"]);
        assert_eq!(tokens.count(), 3);
        assert_eq!(tokens.arg(1), b"\"hello all\"");
        assert_eq!(tokens.args(), b"\"hello all\" x y");
        assert_eq!(tokens.args_from(2), b"x y");
        assert_eq!(tokens.line(), b"say \"hello all\" x y");
    }
}
