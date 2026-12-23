//! The snapshot message: what a client is told about the frame just chosen
//! for it (`SV_WriteSnapshotToClient` and `SV_EmitPacketEntities` in
//! `sv_snapshot.c` are the reference).
//!
//! The rules:
//!
//! - the message builds on the last frame the client acknowledged, unless the
//!   client asked for a full resend (no acknowledgement, or not yet active),
//!   that frame is too old to still be kept (`PACKET_BACKUP - 3` messages or
//!   more), or its entity states have been overwritten in the server's ring;
//! - the player state is sent as a change from that frame's, or from nothing;
//! - the entity list is a merge of both frames' lists, by ascending number:
//!   an entity in both is sent only if it changed, one only in the new frame
//!   is sent whole against its baseline, one only in the old frame is
//!   removed; a number no entity can have ends the list.
//!
//! The age byte is the difference of sequence numbers cut to eight bits, even
//! for an acknowledgement from the future; that is what the client gets.
use abi::{DEFAULT_ENTITY_CAPACITY, EntityNum, EntityState, PlayerState, Word};
use netcode::{Writer, entity, player};

/// Frames a client keeps (`PACKET_BACKUP`).
pub const KEPT_FRAMES: i32 = 32;

const SNAPSHOT: u32 = 7; // svc_snapshot
const NOP: u32 = 1; // svc_nop
const RATE_DELAYED: u32 = 1; // SNAPFLAG_RATE_DELAYED
const NOT_ACTIVE: u32 = 2; // SNAPFLAG_NOT_ACTIVE
const END_OF_ENTITIES: u32 = DEFAULT_ENTITY_CAPACITY - 1;

/// The server's ring of recent entity states, which every frame's entity
/// list points into.
#[derive(Clone, Copy)]
pub struct Ring<'a> {
    pub states: &'a [EntityState],
    /// How many states were ever stored; the next goes at this count.
    pub stored: i32,
}

/// A frame's entity list: `count` states in the ring from the `first`-th
/// ever stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub first: i32,
    pub count: i32,
}

impl Ring<'_> {
    fn still_holds(&self, span: Span) -> bool {
        i64::from(span.first) > i64::from(self.stored) - self.states.len() as i64
    }

    fn list(&self, span: Span) -> impl Iterator<Item = &EntityState> + '_ {
        let len = self.states.len() as i64;
        (0..span.count.max(0)).map(move |i| {
            &self.states[(i64::from(span.first) + i64::from(i)).rem_euclid(len) as usize]
        })
    }
}

/// One frame as a client sees it.
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub player: &'a PlayerState,
    pub entities: Span,
}

/// Where the client stands.
#[derive(Clone, Copy, Debug)]
pub struct Client {
    /// The message number the client last acknowledged; 0 or less asks for
    /// a full resend.
    pub acknowledged: i32,
    /// The number this message goes out with.
    pub sequence: i32,
    pub active: bool,
    /// Whether its last turn was skipped for a full line.
    pub rate_delayed: bool,
}

/// What the message builds on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    /// The client asked for everything.
    Nothing,
    /// The acknowledged frame is no longer kept.
    TooOld,
    /// The acknowledged frame's entity states were overwritten.
    Overwritten,
    /// The frame this many messages back.
    Frame(i32),
}

impl Client {
    /// Chooses the basis; `acknowledged` is the frame the acknowledged
    /// number names.
    pub fn basis(&self, ring: &Ring, acknowledged: Span) -> Basis {
        if self.acknowledged <= 0 || !self.active {
            return Basis::Nothing;
        }
        let age = self.sequence.wrapping_sub(self.acknowledged);
        if age >= KEPT_FRAMES - 3 {
            Basis::TooOld
        } else if !ring.still_holds(acknowledged) {
            Basis::Overwritten
        } else {
            Basis::Frame(age)
        }
    }
}

/// Everything in the message besides the two frames.
#[derive(Clone, Copy)]
pub struct Header<'a> {
    /// The time the client is told, already shifted for one that has not
    /// acknowledged a restart.
    pub time: i32,
    /// The bit the server flips on every map change.
    pub server_flags: u32,
    /// The visible-area bits, at most 32 bytes are sent.
    pub areas: &'a [u8],
    /// Empty commands appended for rate testing.
    pub padding: i32,
}

/// An entity number that cannot go on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadNumber(pub i32);

fn number(state: &EntityState) -> i32 {
    state[0].as_i32()
}

/// Writes the snapshot `now` for `client`. `acknowledged` is the frame its
/// acknowledgement names (unused unless it is the basis) and `baseline` the
/// state a new entity is sent against.
pub fn write<'a>(
    out: &mut Writer,
    client: &Client,
    header: &Header,
    ring: &Ring<'a>,
    now: Frame,
    acknowledged: Frame,
    baseline: impl Fn(EntityNum) -> &'a EntityState,
) -> Result<Basis, BadNumber> {
    let basis = client.basis(ring, acknowledged.entities);
    let (age, from) = match basis {
        Basis::Frame(age) => (age, Some(acknowledged)),
        _ => (0, None),
    };
    out.put(SNAPSHOT, 8);
    out.put(header.time as u32, 32);
    out.put(age as u32, 8);
    let mut flags = header.server_flags;
    if client.rate_delayed {
        flags |= RATE_DELAYED;
    }
    if !client.active {
        flags |= NOT_ACTIVE;
    }
    out.put(flags, 8);
    let areas = &header.areas[..header.areas.len().min(32)];
    out.put(areas.len() as u32, 8);
    out.bytes(areas);

    const NOBODY: PlayerState = [Word::from_u32(0); _];
    player::write(out, from.map_or(&NOBODY, |f| f.player), now.player);

    let old = from
        .map(|f| f.entities)
        .unwrap_or(Span { first: 0, count: 0 });
    entities(out, ring.list(old), ring.list(now.entities), baseline)?;

    for _ in 0..header.padding {
        out.put(NOP, 8);
    }
    Ok(basis)
}

fn entities<'a, 'b>(
    out: &mut Writer,
    old: impl Iterator<Item = &'b EntityState>,
    new: impl Iterator<Item = &'b EntityState>,
    baseline: impl Fn(EntityNum) -> &'a EntityState,
) -> Result<(), BadNumber> {
    let valid = |state: &EntityState| {
        EntityNum::new(number(state), DEFAULT_ENTITY_CAPACITY).ok_or(BadNumber(number(state)))
    };
    let (mut old, mut new) = (old.peekable(), new.peekable());
    loop {
        // An exhausted list compares after every entity.
        let key = |s: Option<&&EntityState>| s.map_or(i64::MAX, |s| i64::from(number(s)));
        let (was, is) = (old.peek().copied(), new.peek().copied());
        match (was, is) {
            (None, None) => break,
            (Some(was), Some(is)) if number(was) == number(is) => {
                entity::write(out, valid(is)?, was, is, false);
                old.next();
                new.next();
            }
            (Some(gone), _) if key(Some(&gone)) < key(is.as_ref()) => {
                entity::send_removal(out, number(gone) as u32);
                old.next();
            }
            (_, Some(is)) => {
                let n = valid(is)?;
                entity::write(out, n, baseline(n), is, true);
                new.next();
            }
            (Some(_), None) => unreachable!("an old entity always sorts before the end"),
        }
    }
    out.put(END_OF_ENTITIES, entity::NUMBER_BITS);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    use netcode::{Framing, Reader};

    fn state(n: i32, frame: u32) -> EntityState {
        let mut s = [Word::from_u32(0); _];
        s[0] = Word::from_u32(n as u32);
        s[43] = Word::from_u32(frame);
        s
    }

    fn client(acknowledged: i32, sequence: i32) -> Client {
        Client {
            acknowledged,
            sequence,
            active: true,
            rate_delayed: false,
        }
    }

    fn ring(states: &[EntityState], stored: i32) -> Ring<'_> {
        Ring { states, stored }
    }

    #[test]
    fn basis_follows_the_acknowledgement() {
        let states = [state(0, 0); 8];
        let r = ring(&states, 20);
        let kept = Span {
            first: 14,
            count: 2,
        };
        assert_eq!(client(0, 10).basis(&r, kept), Basis::Nothing);
        assert_eq!(client(-1, 10).basis(&r, kept), Basis::Nothing);
        let idle = Client {
            active: false,
            ..client(9, 10)
        };
        assert_eq!(idle.basis(&r, kept), Basis::Nothing);
        assert_eq!(client(9, 10).basis(&r, kept), Basis::Frame(1));
        assert_eq!(client(10, 38).basis(&r, kept), Basis::Frame(28));
        assert_eq!(client(10, 39).basis(&r, kept), Basis::TooOld);
        // first == stored - len is already overwritten
        assert_eq!(
            client(9, 10).basis(
                &r,
                Span {
                    first: 12,
                    count: 1
                }
            ),
            Basis::Overwritten
        );
        assert_eq!(
            client(9, 10).basis(
                &r,
                Span {
                    first: 13,
                    count: 1
                }
            ),
            Basis::Frame(1)
        );
        // an acknowledgement from the future is a negative age
        assert_eq!(client(12, 10).basis(&r, kept), Basis::Frame(-2));
    }

    fn run(old: &[EntityState], new: &[EntityState], base: &EntityState) -> Vec<u8> {
        let mut data = [0u8; 512];
        let mut out = Writer {
            data: &mut data,
            framing: Framing::Compressed,
            bit: 0,
            size: 0,
            overflowed: false,
        };
        entities(&mut out, old.iter(), new.iter(), |_| base).unwrap();
        let size = out.size;
        data[..size].to_vec()
    }

    #[test]
    fn merge_adds_updates_and_removes() {
        let base = state(0, 0);
        let old = [state(1, 5), state(3, 5), state(7, 5)];
        let new = [state(1, 5), state(2, 4), state(7, 6), state(9, 1)];
        let bytes = run(&old, &new, &base);

        // the same merge, step by step
        let mut data = [0u8; 512];
        let mut out = Writer {
            data: &mut data,
            framing: Framing::Compressed,
            bit: 0,
            size: 0,
            overflowed: false,
        };
        let n = |i| EntityNum::new(i, DEFAULT_ENTITY_CAPACITY).unwrap();
        entity::write(&mut out, n(2), &base, &new[1], true);
        entity::send_removal(&mut out, 3);
        entity::write(&mut out, n(7), &old[2], &new[2], false);
        entity::write(&mut out, n(9), &base, &new[3], true);
        out.put(END_OF_ENTITIES, entity::NUMBER_BITS);
        let size = out.size;
        assert_eq!(bytes, &data[..size]);

        // what a receiver reads back
        let mut input = Reader {
            data: &bytes,
            framing: Framing::Compressed,
            bit: 0,
            position: 0,
        };
        let mut seen = Vec::new();
        loop {
            let num = input.take(entity::NUMBER_BITS) as i32;
            if num == END_OF_ENTITIES as i32 {
                break;
            }
            let mut s = state(num, 0);
            let update = entity::read(&mut input, n(num), &mut s).unwrap();
            seen.push((num, update == entity::Update::Removed));
        }
        assert_eq!(seen, [(2, false), (3, true), (7, false), (9, false)]);
    }

    #[test]
    fn nothing_changed_is_only_the_end() {
        let base = state(0, 0);
        let list = [state(4, 1), state(5, 2)];
        let bytes = run(&list, &list, &base);
        let mut input = Reader {
            data: &bytes,
            framing: Framing::Compressed,
            bit: 0,
            position: 0,
        };
        assert_eq!(input.take(entity::NUMBER_BITS), END_OF_ENTITIES);
    }

    #[test]
    fn impossible_numbers_are_refused() {
        let base = state(0, 0);
        let mut data = [0u8; 64];
        let mut out = Writer {
            data: &mut data,
            framing: Framing::Compressed,
            bit: 0,
            size: 0,
            overflowed: false,
        };
        let new = [state(1024, 0)];
        assert_eq!(
            entities(&mut out, [].iter(), new.iter(), |_| &base),
            Err(BadNumber(1024))
        );
    }

    #[test]
    fn ring_lists_wrap() {
        let states = [state(10, 0), state(11, 0), state(12, 0), state(13, 0)];
        let r = ring(&states, 6);
        let numbers: Vec<i32> = r.list(Span { first: 3, count: 3 }).map(number).collect();
        assert_eq!(numbers, [13, 10, 11]);
    }

    #[test]
    fn header_and_flags() {
        let states = [state(1, 0); 4];
        let r = ring(&states, 2);
        let mut player = [Word::from_u32(0); _];
        player[1] = Word::from_u32(5);
        let frame = Frame {
            player: &player,
            entities: Span { first: 0, count: 0 },
        };
        let header = Header {
            time: 1234,
            server_flags: 4,
            areas: &[0xAB, 0xCD],
            padding: 2,
        };
        let mut data = [0u8; 128];
        let mut out = Writer {
            data: &mut data,
            framing: Framing::Compressed,
            bit: 0,
            size: 0,
            overflowed: false,
        };
        let c = Client {
            rate_delayed: true,
            active: false,
            ..client(1, 2)
        };
        let basis = write(&mut out, &c, &header, &r, frame, frame, |_| &states[0]).unwrap();
        assert_eq!(basis, Basis::Nothing);
        let size = out.size;
        let mut input = Reader {
            data: &data[..size],
            framing: Framing::Compressed,
            bit: 0,
            position: 0,
        };
        let head: Vec<u32> = [8, 32, 8, 8, 8, 8, 8]
            .iter()
            .map(|&b| input.take(b))
            .collect();
        assert_eq!(head, [7, 1234, 0, 4 | 1 | 2, 2, 0xAB, 0xCD]);
        let mut seen = [Word::from_u32(0); _];
        player::read(&mut input, &mut seen).unwrap();
        assert_eq!(seen, player);
        assert_eq!(input.take(entity::NUMBER_BITS), END_OF_ENTITIES);
        assert_eq!([input.take(8), input.take(8)], [NOP, NOP]);
    }
}
