//! Bytes and markers, as libjpeg's memory source and marker reader give them.
//!
//! A file that ends early goes on as an endless run of end-of-image markers,
//! with a warning each time it runs out. That is what turns a cut file into a
//! picture with a gray or smeared bottom instead of no picture.
use super::Message;

/// What a file that has ended reads as.
const FAKE_END: [u8; 2] = [0xFF, EOI];

pub const RST0: u8 = 0xD0;
pub const SOI: u8 = 0xD8;
pub const EOI: u8 = 0xD9;

/// The first warning; libjpeg prints that one and counts the rest.
#[derive(Default)]
pub struct Log {
    pub first: Option<Message>,
    pub count: u32,
}

impl Log {
    pub fn warn(&mut self, message: Message) {
        if self.count == 0 {
            self.first = Some(message);
        }
        self.count = self.count.saturating_add(1);
    }
}

/// Where reading is. It does not keep the file, so that it can wait between
/// two calls; each method is lent the same file again.
#[derive(Default)]
pub struct Cursor {
    at: usize,
    /// Reading the end markers that follow the file, and which byte of them.
    past_end: Option<usize>,
    /// A marker that ended compressed data and has not been handled yet.
    pub unread_marker: u8,
    /// Bytes skipped while looking for a marker, reported with the next one.
    pub discarded: u32,
    pub next_restart: u8,
    pub saw_soi: bool,
}

/// A cursor lent a file and a log for one step.
pub struct Input<'a, 'b> {
    pub file: &'a [u8],
    pub cursor: &'b mut Cursor,
    pub log: &'b mut Log,
}

impl Input<'_, '_> {
    fn left(&self) -> usize {
        match self.cursor.past_end {
            Some(at) => FAKE_END.len() - at,
            None => self.file.len().saturating_sub(self.cursor.at),
        }
    }

    fn run_out(&mut self) {
        self.log.warn(Message::Eof);
        self.cursor.past_end = Some(0);
    }

    pub fn byte(&mut self) -> u8 {
        if self.left() == 0 {
            self.run_out();
        }
        match &mut self.cursor.past_end {
            Some(at) => {
                *at += 1;
                FAKE_END[*at - 1]
            }
            None => {
                self.cursor.at += 1;
                self.file[self.cursor.at - 1]
            }
        }
    }

    pub fn word(&mut self) -> u16 {
        u16::from(self.byte()) << 8 | u16::from(self.byte())
    }

    /// Skips `count` bytes; a negative count skips nothing.
    pub fn skip(&mut self, count: i32) {
        let Ok(mut count) = usize::try_from(count) else {
            return;
        };
        while count > self.left() {
            count -= self.left();
            self.run_out();
        }
        match &mut self.cursor.past_end {
            Some(at) => *at += count,
            None => self.cursor.at += count,
        }
    }

    /// The next marker, after anything that is not one.
    pub fn next_marker(&mut self) {
        let marker = loop {
            let mut byte = self.byte();
            while byte != 0xFF {
                self.cursor.discarded = self.cursor.discarded.wrapping_add(1);
                byte = self.byte();
            }
            // Padding: any number of 0xFF.
            while byte == 0xFF {
                byte = self.byte();
            }
            if byte != 0 {
                break byte;
            }
            // A stuffed zero is data, not a marker.
            self.cursor.discarded = self.cursor.discarded.wrapping_add(2);
        };
        if self.cursor.discarded != 0 {
            self.log.warn(Message::ExtraneousData {
                bytes: self.cursor.discarded,
                marker,
            });
            self.cursor.discarded = 0;
        }
        self.cursor.unread_marker = marker;
    }

    pub fn first_marker(&mut self) -> Result<(), Message> {
        let (first, second) = (self.byte(), self.byte());
        if first != 0xFF || second != SOI {
            return Err(Message::NoSoi(first, second));
        }
        self.cursor.unread_marker = SOI;
        Ok(())
    }

    /// Consumes the restart marker that should come next. A different marker
    /// is either skipped or left for later, as libjpeg resynchronizes.
    pub fn restart(&mut self) {
        if self.cursor.unread_marker == 0 {
            self.next_marker();
        }
        let wanted = self.cursor.next_restart;
        if self.cursor.unread_marker == RST0 + wanted {
            self.cursor.unread_marker = 0;
        } else {
            self.resync(wanted);
        }
        self.cursor.next_restart = (wanted + 1) & 7;
    }

    fn resync(&mut self, wanted: u8) {
        let mut marker = self.cursor.unread_marker;
        self.log.warn(Message::MustResync { marker, wanted });
        let near = |offset: u8| RST0 + (wanted.wrapping_add(offset) & 7);
        loop {
            let restart = (RST0..=RST0 + 7).contains(&marker);
            if marker < 0xC0 || restart && (marker == near(7) || marker == near(6)) {
                // Not a marker at all, or a restart we have passed: go on.
                self.next_marker();
                marker = self.cursor.unread_marker;
            } else if !restart || marker == near(1) || marker == near(2) {
                // Leave it for whoever comes next.
                return;
            } else {
                // The wanted one, or one too far away to tell.
                self.cursor.unread_marker = 0;
                return;
            }
        }
    }
}
