//! The command buffer: console text waiting to run, one command at a time,
//! in the order `exec`, key bindings, guests and the network add it.
//!
//! - text is appended, or inserted ahead of what waits (with a line break);
//!   the buffer holds less than 128 KiB, and text that would not fit is
//!   dropped whole with a warning;
//! - a command ends at a line break, or at `;` outside quotes and comments;
//!   `//` comments run to the line break and `/* */` comments may span
//!   lines; quotes are counted from the start of each command;
//! - a command longer than 1023 bytes is cut there: the byte after the cut
//!   is lost and the rest runs as the next command;
//! - `wait` holds the rest for as many frames as it says.
use alloc::vec::Vec;

use crate::output::Output;

/// Room in the buffer (`MAX_CMD_BUFFER`).
pub const CAPACITY: usize = 128 * 1024;
/// Longest command taken at once, terminator included (`MAX_CMD_LINE`).
pub const MAX_LINE: usize = 1024;

#[derive(Default)]
pub struct CommandBuffer {
    text: Vec<u8>,
    /// Frames to hold the rest for.
    pub wait: i32,
}

/// The comment state of one run through the buffer: a run that starts
/// inside another (`exec` of a file that runs the buffer) has its own.
#[derive(Clone, Copy, Default, Debug)]
pub struct Reading {
    star_comment: bool,
    slash_comment: bool,
}

impl Reading {
    /// The state as two flags, for a caller that keeps it outside Rust.
    pub fn from_bits(bits: [u8; 2]) -> Self {
        Self {
            star_comment: bits[0] != 0,
            slash_comment: bits[1] != 0,
        }
    }

    pub fn bits(self) -> [u8; 2] {
        [u8::from(self.star_comment), u8::from(self.slash_comment)]
    }
}

impl CommandBuffer {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn text(&self) -> &[u8] {
        &self.text
    }

    /// `Cbuf_AddText`: appends, without a line break.
    pub fn add(&mut self, text: &[u8], out: &mut Output) {
        if self.text.len() + text.len() >= CAPACITY {
            out.print(b"Cbuf_AddText: overflow\n");
            return;
        }
        self.text.extend_from_slice(text);
    }

    /// `Cbuf_InsertText`: puts the text and a line break ahead of the rest.
    pub fn insert(&mut self, text: &[u8], out: &mut Output) {
        if text.len() + 1 + self.text.len() > CAPACITY {
            out.print(b"Cbuf_InsertText overflowed\n");
            return;
        }
        let mut front = Vec::with_capacity(text.len() + 1 + self.text.len());
        front.extend_from_slice(text);
        front.push(b'\n');
        front.extend_from_slice(&self.text);
        self.text = front;
    }

    /// The next command, taken out of the buffer, or `None` when the buffer
    /// is empty or a `wait` holds it (which uses up one frame of the wait).
    pub fn next(&mut self, reading: &mut Reading) -> Option<Vec<u8>> {
        if self.text.is_empty() {
            return None;
        }
        if self.wait > 0 {
            self.wait -= 1;
            return None;
        }
        let text = &self.text;
        let len = text.len();
        let mut quotes = 0;
        let mut i = 0;
        while i < len {
            if text[i] == b'"' {
                quotes += 1;
            }
            if quotes & 1 == 0 {
                if i < len - 1 {
                    let pair = (text[i], text[i + 1]);
                    if !reading.star_comment && pair == (b'/', b'/') {
                        reading.slash_comment = true;
                    } else if !reading.slash_comment && pair == (b'/', b'*') {
                        reading.star_comment = true;
                    } else if reading.star_comment && pair == (b'*', b'/') {
                        reading.star_comment = false;
                        i += 1;
                        break;
                    }
                }
                if !reading.slash_comment && !reading.star_comment && text[i] == b';' {
                    break;
                }
            }
            if !reading.star_comment && (text[i] == b'\n' || text[i] == b'\r') {
                reading.slash_comment = false;
                break;
            }
            i += 1;
        }
        let i = i.min(MAX_LINE - 1);
        // A zero byte ends the command as it ends a C string.
        let line = text[..i].split(|&c| c == 0).next().unwrap_or(&[]).to_vec();
        if i == len {
            self.text.clear();
        } else {
            self.text.drain(..=i);
        }
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use alloc::vec::Vec;

    use super::*;

    fn lines(text: &[u8]) -> Vec<Vec<u8>> {
        let mut b = CommandBuffer::default();
        let mut out = Output::default();
        b.add(text, &mut out);
        let mut r = Reading::default();
        core::iter::from_fn(|| b.next(&mut r)).collect()
    }

    #[test]
    fn splits_on_breaks_semicolons_outside_quotes() {
        assert_eq!(
            lines(b"a;b\nsay \"x;y\";c"),
            [&b"a"[..], b"b", b"say \"x;y\"", b"c"]
        );
    }

    #[test]
    fn comments() {
        assert_eq!(lines(b"a // b;c\nd"), [&b"a // b;c"[..], b"d"]);
        assert_eq!(
            lines(b"a /* b;\nc */ d;e"),
            [&b"a /* b;\nc *"[..], b" d", b"e"]
        );
    }

    #[test]
    fn long_command_loses_a_byte() {
        let mut text = vec![b'x'; 1500];
        text[1023] = b'Y';
        let got = lines(&text);
        assert_eq!(got[0].len(), 1023);
        assert_eq!(got[1].len(), 1500 - 1024);
        assert!(!got[1].contains(&b'Y'));
    }

    #[test]
    fn insert_goes_first_and_wait_holds() {
        let mut b = CommandBuffer::default();
        let mut out = Output::default();
        b.add(b"two", &mut out);
        b.insert(b"one", &mut out);
        let mut r = Reading::default();
        assert_eq!(b.next(&mut r).unwrap(), b"one");
        b.wait = 1;
        assert_eq!(b.next(&mut r), None);
        assert_eq!(b.next(&mut r).unwrap(), b"two");
    }

    #[test]
    fn overflow_drops_whole_text() {
        let mut b = CommandBuffer::default();
        let mut out = Output::default();
        b.add(&vec![b'a'; CAPACITY], &mut out);
        assert!(b.is_empty());
        assert_eq!(out.take(), vec![b"Cbuf_AddText: overflow\n".to_vec()]);
    }
}
