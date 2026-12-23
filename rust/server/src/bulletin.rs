//! Configstrings: the server's numbered board of strings every client
//! mirrors. The board answers what a client is told when an entry changes,
//! which entries a client that was loading the map is still owed when it
//! enters the world, and how a long entry is cut into `bcs0`/`bcs1`/`bcs2`
//! pieces that fit one server command (`sv_init.c` is the reference).
//!
//! Entries are bytes, not text: the game may post anything, and the client
//! gets the same bytes back.
use alloc::boxed::Box;
use alloc::vec::Vec;

/// `MAX_CONFIGSTRINGS`: entry numbers run below this.
pub const ENTRIES: usize = 1024;
/// `MAX_CLIENTS`: client slots, one bit each in a [`Slots`] mask.
pub const SLOTS: usize = 64;
/// `CS_SERVERINFO`: the entry a client may ask not to be sent.
pub const SERVER_INFO: usize = 0;

/// Longest piece of an entry in one command: `MAX_STRING_CHARS - 24`,
/// less the terminator the C copy keeps. An entry this long or longer goes
/// out in pieces.
const PIECE: usize = 1024 - 24 - 1;

/// One bit per client slot, slot 0 lowest.
pub type Slots = u64;

/// Where a client stands when an entry changes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Standing {
    /// Not in the game yet (free, zombie, connected): told nothing now, and
    /// the gamestate it gets later holds the entry.
    Away,
    /// Has the gamestate, loading the map: owed the entry until it enters.
    Loading,
    /// In the world: told at once.
    Present,
}

/// A client as the board sees it.
#[derive(Clone, Copy, Debug)]
pub struct Reader {
    pub standing: Standing,
    /// The game set `SVF_NOSERVERINFO` on its entity: the server info entry
    /// is neither sent nor cleared from what it is owed.
    pub hides_server_info: bool,
}

impl Reader {
    fn reads(&self, entry: usize) -> bool {
        !(entry == SERVER_INFO && self.hides_server_info)
    }
}

/// The entry number is outside the board (C raises `ERR_DROP`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BadEntry;

/// The set of entries one client is owed, ascending when drained.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Owed([u64; ENTRIES / 64]);

impl Owed {
    fn mark(&mut self, entry: usize) {
        self.0[entry / 64] |= 1 << (entry % 64);
    }
    fn unmark(&mut self, entry: usize) {
        self.0[entry / 64] &= !(1 << (entry % 64));
    }
    pub fn holds(&self, entry: usize) -> bool {
        self.0[entry / 64] >> (entry % 64) & 1 != 0
    }
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        (0..ENTRIES).filter(|&e| self.holds(e))
    }
}

pub struct Bulletin {
    entries: Vec<Box<[u8]>>,
    owed: Vec<Owed>,
}

impl Default for Bulletin {
    fn default() -> Self {
        Self::new()
    }
}

impl Bulletin {
    /// Every entry empty, nobody owed anything.
    pub fn new() -> Self {
        Bulletin {
            entries: (0..ENTRIES).map(|_| Box::default()).collect(),
            owed: alloc::vec![Owed::default(); SLOTS],
        }
    }

    /// A new level: every entry empty. What clients are owed survives, as
    /// it does in C, where it lives with the client and not the level.
    pub fn wipe(&mut self) {
        self.entries.iter_mut().for_each(|e| *e = Box::default());
    }

    /// A client slot was taken by a new connection: it is owed nothing.
    pub fn seat(&mut self, slot: usize) {
        if let Some(o) = self.owed.get_mut(slot) {
            *o = Owed::default();
        }
    }

    pub fn entry(&self, entry: usize) -> Result<&[u8], BadEntry> {
        self.entries.get(entry).map(|e| &e[..]).ok_or(BadEntry)
    }

    /// Reads `entry` into `buf` as the game's `trap_GetConfigstring` gets
    /// it: cut to `buf.len() - 1` bytes, and every byte after the text is
    /// zero, not only the terminator. The reference copies with `strncpy`,
    /// which clears the rest of the buffer, and game code reads its stack
    /// buffers past the terminator (the bot matches diverge without it).
    /// Returns the entry's full length. An empty `buf` gets nothing.
    pub fn read_into(&self, entry: usize, buf: &mut [u8]) -> Result<usize, BadEntry> {
        let text = self.entry(entry);
        let bytes = text.unwrap_or(b"");
        let n = bytes.len().min(buf.len().saturating_sub(1));
        buf[..n].copy_from_slice(&bytes[..n]);
        buf[n..].fill(0);
        text.map(<[u8]>::len)
    }

    /// Posts `text` under `entry`. Returns the clients to tell now, in slot
    /// order; `None` if the entry already read so (nobody is told and
    /// nobody owed). While the level is still spawning (`live` false) the
    /// entry only changes: the gamestate carries it to everyone.
    /// `readers[slot]` is the client in that slot, for the slots in use.
    pub fn post(
        &mut self,
        entry: usize,
        text: &[u8],
        live: bool,
        readers: &[Reader],
    ) -> Result<Option<Slots>, BadEntry> {
        let held = self.entries.get_mut(entry).ok_or(BadEntry)?;
        if **held == *text {
            return Ok(None);
        }
        *held = text.into();
        if !live {
            return Ok(Some(0));
        }
        let mut tell: Slots = 0;
        for (slot, reader) in readers.iter().enumerate().take(SLOTS) {
            match reader.standing {
                Standing::Loading => self.owed[slot].mark(entry),
                Standing::Present if reader.reads(entry) => tell |= 1 << slot,
                _ => {}
            }
        }
        Ok(Some(tell))
    }

    /// The client in `slot` enters the world: hands over the entries it
    /// was owed and is allowed to read, which it is then no longer owed.
    pub fn settle(&mut self, slot: usize, reader: Reader) -> Owed {
        let Some(owed) = self.owed.get_mut(slot) else {
            return Owed::default();
        };
        let mut due = *owed;
        if !reader.reads(SERVER_INFO) {
            due.unmark(SERVER_INFO);
        }
        due.iter().for_each(|e| owed.unmark(e));
        due
    }

    /// The commands that tell a client entry `entry`, in order.
    pub fn notices(&self, entry: usize) -> Result<Notices<'_>, BadEntry> {
        let text = self.entry(entry)?;
        Ok(Notices { entry, text, at: 0 })
    }
}

/// How a piece of an entry is labelled.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// `cs`: the whole entry.
    Whole,
    /// `bcs0`: the first piece of a long entry.
    First,
    /// `bcs1`: a middle piece.
    Middle,
    /// `bcs2`: the last piece.
    Last,
}

impl Kind {
    pub fn command(self) -> &'static str {
        match self {
            Kind::Whole => "cs",
            Kind::First => "bcs0",
            Kind::Middle => "bcs1",
            Kind::Last => "bcs2",
        }
    }
}

/// One server command telling part or all of an entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Notice<'a> {
    pub kind: Kind,
    pub entry: usize,
    pub text: &'a [u8],
}

impl Notice<'_> {
    /// The command line, `<kind> <entry> "<text>"` and a newline, as the
    /// client parses it. The text is not escaped: a quote in an entry
    /// splits it on the client, as it does with C.
    pub fn line(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.text.len() + 16);
        out.extend_from_slice(self.kind.command().as_bytes());
        out.push(b' ');
        let mut digits = [0u8; 4];
        let mut n = self.entry;
        let mut i = digits.len();
        loop {
            i -= 1;
            digits[i] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        out.extend_from_slice(&digits[i..]);
        out.extend_from_slice(b" \"");
        out.extend_from_slice(self.text);
        out.extend_from_slice(b"\"\n");
        out
    }
}

pub struct Notices<'a> {
    entry: usize,
    text: &'a [u8],
    at: usize,
}

impl<'a> Iterator for Notices<'a> {
    type Item = Notice<'a>;
    fn next(&mut self) -> Option<Notice<'a>> {
        let (entry, len) = (self.entry, self.text.len());
        if len <= PIECE {
            // short entries (the empty one too) go whole, exactly once
            let first = self.at == 0;
            self.at = usize::MAX;
            return first.then_some(Notice {
                kind: Kind::Whole,
                entry,
                text: self.text,
            });
        }
        if self.at >= len {
            return None;
        }
        let end = (self.at + PIECE).min(len);
        let kind = match (self.at, end == len) {
            (0, _) => Kind::First,
            (_, true) => Kind::Last,
            _ => Kind::Middle,
        };
        let text = &self.text[self.at..end];
        self.at = end;
        Some(Notice { kind, entry, text })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const AWAY: Reader = Reader {
        standing: Standing::Away,
        hides_server_info: false,
    };
    const LOADING: Reader = Reader {
        standing: Standing::Loading,
        hides_server_info: false,
    };
    const PRESENT: Reader = Reader {
        standing: Standing::Present,
        hides_server_info: false,
    };
    const HIDDEN: Reader = Reader {
        standing: Standing::Present,
        hides_server_info: true,
    };
    const HIDDEN_LOADING: Reader = Reader {
        standing: Standing::Loading,
        hides_server_info: true,
    };

    fn kinds(b: &Bulletin, e: usize) -> Vec<(Kind, usize)> {
        b.notices(e)
            .unwrap()
            .map(|n| (n.kind, n.text.len()))
            .collect()
    }

    #[test]
    fn unchanged_entry_tells_nobody() {
        let mut b = Bulletin::new();
        assert_eq!(b.post(5, b"", true, &[PRESENT]), Ok(None));
        assert_eq!(
            b.post(5, b"x", true, &[PRESENT, AWAY, PRESENT]),
            Ok(Some(0b101))
        );
        assert_eq!(b.post(5, b"x", true, &[PRESENT]), Ok(None));
        assert_eq!(b.entry(5), Ok(&b"x"[..]));
    }

    #[test]
    fn spawning_level_changes_silently() {
        let mut b = Bulletin::new();
        assert_eq!(b.post(3, b"y", false, &[PRESENT, LOADING]), Ok(Some(0)));
        assert_eq!(b.settle(1, LOADING), Owed::default());
    }

    #[test]
    fn bad_entries_refused() {
        let mut b = Bulletin::new();
        assert_eq!(b.post(ENTRIES, b"x", true, &[]), Err(BadEntry));
        assert_eq!(b.entry(ENTRIES), Err(BadEntry));
        assert!(b.notices(ENTRIES).is_err());
    }

    #[test]
    fn loading_clients_are_owed_until_they_enter() {
        let mut b = Bulletin::new();
        b.post(7, b"a", true, &[LOADING, PRESENT]).unwrap();
        b.post(2, b"b", true, &[LOADING, PRESENT]).unwrap();
        b.post(7, b"c", true, &[LOADING, PRESENT]).unwrap();
        let due = b.settle(0, PRESENT);
        assert_eq!(due.iter().collect::<Vec<_>>(), vec![2, 7]);
        assert_eq!(b.settle(0, PRESENT), Owed::default());
        assert_eq!(b.settle(1, PRESENT), Owed::default());
    }

    #[test]
    fn hidden_server_info_is_neither_sent_nor_forgotten() {
        let mut b = Bulletin::new();
        assert_eq!(
            b.post(SERVER_INFO, b"s", true, &[HIDDEN, PRESENT]),
            Ok(Some(0b10))
        );
        // other entries reach a client hiding server info
        assert_eq!(b.post(1, b"t", true, &[HIDDEN]), Ok(Some(1)));
        b.post(SERVER_INFO, b"u", true, &[HIDDEN_LOADING]).unwrap();
        b.post(4, b"v", true, &[HIDDEN_LOADING]).unwrap();
        assert_eq!(b.settle(0, HIDDEN).iter().collect::<Vec<_>>(), vec![4]);
        // still owed: sent once the game lifts the flag
        assert_eq!(
            b.settle(0, PRESENT).iter().collect::<Vec<_>>(),
            vec![SERVER_INFO]
        );
    }

    #[test]
    fn owed_entries_outlive_the_level_but_not_the_seat() {
        let mut b = Bulletin::new();
        b.post(9, b"a", true, &[LOADING, LOADING]).unwrap();
        b.wipe();
        assert_eq!(b.entry(9), Ok(&b""[..]));
        b.seat(1);
        assert_eq!(b.settle(0, PRESENT).iter().collect::<Vec<_>>(), vec![9]);
        assert_eq!(b.settle(1, PRESENT), Owed::default());
    }

    #[test]
    fn long_entries_go_in_pieces() {
        let mut b = Bulletin::new();
        let at = |n| vec![b'x'; n];
        for (len, want) in [
            (0, vec![(Kind::Whole, 0)]),
            (999, vec![(Kind::Whole, 999)]),
            (1000, vec![(Kind::First, 999), (Kind::Last, 1)]),
            (1998, vec![(Kind::First, 999), (Kind::Last, 999)]),
            (
                1999,
                vec![(Kind::First, 999), (Kind::Middle, 999), (Kind::Last, 1)],
            ),
            (
                3000,
                vec![
                    (Kind::First, 999),
                    (Kind::Middle, 999),
                    (Kind::Middle, 999),
                    (Kind::Last, 3),
                ],
            ),
        ] {
            b.post(1, &at(len), false, &[]).unwrap();
            assert_eq!(kinds(&b, 1), want, "len {len}");
        }
    }

    #[test]
    fn reads_clear_the_whole_buffer_after_the_text() {
        let mut b = Bulletin::new();
        b.post(2, b"abc", false, &[]).unwrap();
        let mut buf = [0xAAu8; 8];
        assert_eq!(b.read_into(2, &mut buf), Ok(3));
        assert_eq!(buf, *b"abc\0\0\0\0\0");
        let mut short = [0xAAu8; 3];
        assert_eq!(b.read_into(2, &mut short), Ok(3));
        assert_eq!(short, *b"ab\0");
        let mut bad = [0xAAu8; 4];
        assert_eq!(b.read_into(ENTRIES, &mut bad), Err(BadEntry));
        assert_eq!(bad, [0; 4]);
    }

    #[test]
    fn lines_read_as_the_client_parses_them() {
        let mut b = Bulletin::new();
        b.post(1023, b"\\a\\b", false, &[]).unwrap();
        assert_eq!(
            b.notices(1023).unwrap().next().unwrap().line(),
            b"cs 1023 \"\\a\\b\"\n"
        );
        b.post(0, &[b'q'; 1000], false, &[]).unwrap();
        let lines: Vec<_> = b.notices(0).unwrap().map(|n| n.line()).collect();
        assert!(lines[0].starts_with(b"bcs0 0 \"qq"));
        assert_eq!(lines[1], b"bcs2 0 \"q\"\n");
    }
}
