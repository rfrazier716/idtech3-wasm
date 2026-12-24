use crate::{bits, prefix_code};

/// How values are laid out in a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// Whole little-endian bytes: packet headers and connectionless packets.
    /// Only 8, 16 and 32 bit values exist.
    Plain,
    /// Everything inside a connection. Of each value, the lowest `n % 8` bits
    /// are sent as they are, then the rest byte by byte as code words.
    Compressed,
}

/// Appends to a message. A value that does not fit sets `overflowed`, after
/// which nothing is written any more.
#[derive(Debug)]
pub struct Writer<'a> {
    /// The whole buffer; its length is the limit.
    pub data: &'a mut [u8],
    pub framing: Framing,
    /// Where the next bit goes.
    pub bit: usize,
    /// Bytes to send. One more than needed if the last one is full.
    pub size: usize,
    pub overflowed: bool,
}

impl Writer<'_> {
    /// Sends the low `count` bits, 1 to 32.
    pub fn put(&mut self, value: u32, count: usize) {
        if self.overflowed {
            return;
        }
        match self.framing {
            Framing::Plain => {
                let Some(space) = self.data[self.size..].get_mut(..count / 8) else {
                    self.overflowed = true;
                    return;
                };
                space.copy_from_slice(&value.to_le_bytes()[..count / 8]);
                self.size += count / 8;
                self.bit += count;
            }
            Framing::Compressed => {
                self.overflowed = !self.put_compressed(value, count);
                if !self.overflowed {
                    self.size = self.bit / 8 + 1;
                    // A bitstream ending byte-aligned counts one byte
                    // no write touched; it must not go out as whatever
                    // the caller's buffer held.
                    if self.bit % 8 == 0 {
                        if let Some(trailing) = self.data.get_mut(self.size - 1) {
                            *trailing = 0;
                        }
                    }
                }
            }
        }
    }

    /// False if the message is full. A message filled to the last bit counts
    /// as overflowed too.
    fn put_compressed(&mut self, value: u32, count: usize) -> bool {
        let limit = self.data.len() * 8;
        let low = count % 8;
        if low > 0 {
            if self.bit + low >= limit {
                return false;
            }
            bits::store(self.data, self.bit, value.into(), low);
            self.bit += low;
        }
        (low..count).step_by(8).all(|shift| {
            let word = prefix_code::encode((value >> shift) as u8);
            self.bit = bits::store_within(self.data, self.bit, limit, word);
            self.bit < limit
        })
    }

    pub fn flag(&mut self, value: bool) {
        self.put(value.into(), 1);
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.put(byte.into(), 8);
        }
    }

    /// Text and its terminator.
    pub fn text(&mut self, text: &[u8]) {
        for &byte in text {
            self.put(portable(byte).into(), 8);
        }
        self.put(0, 8);
    }
}

/// Old clients print received text as a format string and cannot show
/// characters above 127.
pub(crate) fn portable(byte: u8) -> u8 {
    if byte > 127 || byte == b'%' {
        b'.'
    } else {
        byte
    }
}

/// What ends a text, besides its terminator and the end of the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEnd {
    Terminator,
    Newline,
}

/// Takes values from a message in the order they were written.
#[derive(Debug)]
pub struct Reader<'a> {
    pub data: &'a [u8],
    pub framing: Framing,
    /// The next bit.
    pub bit: usize,
    /// Bytes used so far, counting one that is only partly used. Past the end
    /// of `data` once something could not be read.
    pub position: usize,
}

impl Reader<'_> {
    /// A value did not fit in what was left. All later values are zero.
    ///
    /// Also true right after a compressed message that fills its last byte.
    /// [`Writer::size`] always leaves room for that.
    pub fn exhausted(&self) -> bool {
        self.position > self.data.len()
    }

    fn exhaust(&mut self) -> u32 {
        self.position = self.data.len() + 1;
        0
    }

    /// `count` bits, 1 to 32. Plain 16-bit values are sign-extended.
    pub fn take(&mut self, count: usize) -> u32 {
        if self.exhausted() {
            return 0;
        }
        match self.framing {
            Framing::Plain => {
                let Some(bytes) = self.data[self.position..].get(..count / 8) else {
                    return self.exhaust();
                };
                self.position += count / 8;
                self.bit += count;
                match *bytes {
                    [a, b] => i16::from_le_bytes([a, b]) as u32,
                    _ => bytes
                        .iter()
                        .rev()
                        .fold(0, |value, &byte| value << 8 | u32::from(byte)),
                }
            }
            Framing::Compressed => self.take_compressed(count),
        }
    }

    fn take_compressed(&mut self, count: usize) -> u32 {
        let end = self.data.len() * 8;
        let low = count % 8;
        if self.bit + low > end {
            return self.exhaust();
        }
        let mut value = bits::peek(self.data, self.bit) & ((1 << low) - 1);
        self.bit += low;
        for shift in (low..count).step_by(8) {
            let (symbol, len) = prefix_code::decode(bits::peek(self.data, self.bit));
            if self.bit + len > end {
                self.bit = end + 1;
                return self.exhaust();
            }
            self.bit += len;
            value |= symbol << shift;
        }
        self.position = self.bit / 8 + 1;
        value
    }

    /// A signed value of `count` bits. The sign is the highest bit of its
    /// whole bytes; nothing signed has any other size.
    pub fn take_signed(&mut self, count: usize) -> i32 {
        let value = self.take(count);
        match count / 8 * 8 {
            0 | 32 => value as i32,
            whole if value >> (whole - 1) & 1 != 0 => (value | !0 << whole) as i32,
            _ => value as i32,
        }
    }

    pub fn flag(&mut self) -> bool {
        self.take(1) != 0
    }

    /// `None` if the message has ended.
    pub fn byte(&mut self) -> Option<u8> {
        let value = self.take(8) as u8;
        (!self.exhausted()).then_some(value)
    }

    /// `None` if the message has ended.
    pub fn short(&mut self) -> Option<i16> {
        let value = self.take(16) as i16;
        (!self.exhausted()).then_some(value)
    }

    /// `None` if the message has ended.
    pub fn long(&mut self) -> Option<i32> {
        let value = self.take(32) as i32;
        (!self.exhausted()).then_some(value)
    }

    /// The characters of a text, without what ends it. They are read as the
    /// iterator advances: whoever stops early leaves the rest in the message.
    pub fn text(&mut self, end: TextEnd) -> impl Iterator<Item = u8> {
        core::iter::from_fn(move || match self.byte()? {
            0 => None,
            b'\n' if end == TextEnd::Newline => None,
            byte => Some(portable(byte)),
        })
    }
}
