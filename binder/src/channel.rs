//! The packet channel, called by `engine/code/qcommon/net_chan.c`.
//!
//! C keeps `netchan_t`, the sockets and the log. Each call gets the sequencing
//! numbers in a small struct that C fills from the channel and copies back.
//! Types mirror `net_chan_rust.h`.
use netcode::channel::{Arrival, Datagram, Link, Receiving, Sending, Verdict};

/// `idt3_chan_link_t`
#[repr(C)]
pub struct LinkC {
    client: i32,
    port: i32,
    challenge: i32,
    checksummed: i32,
}

/// `idt3_chan_sending_t`
#[repr(C)]
pub struct SendingC {
    sequence: i32,
    unfinished: i32,
    start: i32,
    length: i32,
}

/// `idt3_chan_receiving_t`
#[repr(C)]
pub struct ReceivingC {
    sequence: i32,
    dropped: i32,
    fragment_sequence: i32,
    fragment_length: i32,
}

/// `idt3_chan_sent_t`
#[repr(C)]
pub struct SentC {
    sequence: i32,
    /// -1 for a packet that is not a fragment.
    fragment_start: i32,
    fragment_length: i32,
}

/// `idt3_chan_arrival_t`
#[repr(C)]
pub struct ArrivalC {
    verdict: i32,
    sequence: i32,
    has_fragment: i32,
    fragment_start: i32,
    fragment_length: i32,
    dropped: i32,
    size: i32,
    bit: i32,
    position: i32,
    /// The length of the whole message when it is too large.
    large: i32,
}

const _: () = assert!(size_of::<LinkC>() == 16 && size_of::<SendingC>() == 16);
const _: () = assert!(size_of::<ReceivingC>() == 16 && size_of::<SentC>() == 12);
const _: () = assert!(size_of::<ArrivalC>() == 40);

impl LinkC {
    fn get(&self) -> Link {
        Link {
            client: self.client != 0,
            port: self.port,
            challenge: self.challenge,
            checksummed: self.checksummed != 0,
        }
    }
}

impl SendingC {
    fn get(&self) -> Sending {
        Sending {
            sequence: self.sequence,
            unfinished: self.unfinished != 0,
            start: self.start.max(0) as usize,
            length: self.length.max(0) as usize,
        }
    }

    fn set(&mut self, from: &Sending) {
        self.sequence = from.sequence;
        self.unfinished = from.unfinished.into();
        self.start = from.start as i32;
        self.length = from.length as i32;
    }
}

/// Copies the packet to `out`, which holds `capacity` bytes, and tells the
/// caller what it is.
unsafe fn put(datagram: &Datagram, out: *mut u8, capacity: usize, sent: &mut SentC) -> usize {
    let size = datagram.bytes.len().min(capacity);
    unsafe { out.copy_from_nonoverlapping(datagram.bytes.as_ptr(), size) };
    let (start, length) = datagram
        .fragment
        .map_or((-1, -1), |(s, l)| (s as i32, l as i32));
    *sent = SentC {
        sequence: datagram.sequence,
        fragment_start: start,
        fragment_length: length,
    };
    size
}

/// Packs `message` into the next packet, fragmenting it if it is long. Returns
/// the size of the packet in `out`.
///
/// # Safety
/// `message` is readable for `length` bytes, `held` is writable for as many
/// as the longest message, `out` is writable for `capacity` bytes, and all
/// else is a valid struct.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_chan_send(
    link: *const LinkC,
    sending: *mut SendingC,
    message: *const u8,
    length: usize,
    held: *mut u8,
    out: *mut u8,
    capacity: usize,
    sent: *mut SentC,
) -> usize {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CHAN_SEND);
    unsafe {
        let mut state = (*sending).get();
        let held =
            core::slice::from_raw_parts_mut(held, length.max(netcode::channel::FRAGMENT_SIZE));
        let datagram = state.emit(
            &(*link).get(),
            core::slice::from_raw_parts(message, length),
            held,
        );
        (*sending).set(&state);
        put(&datagram, out, capacity, &mut *sent)
    }
}

/// The next packet of a long message.
///
/// # Safety
/// `held` is readable for the length of the message, the rest as for
/// `idt3_rs_chan_send`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_chan_next_fragment(
    link: *const LinkC,
    sending: *mut SendingC,
    held: *const u8,
    out: *mut u8,
    capacity: usize,
    sent: *mut SentC,
) -> usize {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CHAN_NEXT_FRAGMENT);
    unsafe {
        let mut state = (*sending).get();
        let held = core::slice::from_raw_parts(held, state.length);
        let datagram = state.next_fragment(&(*link).get(), held);
        (*sending).set(&state);
        put(&datagram, out, capacity, &mut *sent)
    }
}

/// Judges the packet in `packet[..size]`; `capacity` is all the room the
/// caller has for a whole message. A message that is completed replaces it.
///
/// # Safety
/// `packet` is writable for `capacity` bytes, `pieces` for `pieces_capacity`,
/// and all else is a valid struct.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_chan_arrive(
    link: *const LinkC,
    receiving: *mut ReceivingC,
    packet: *mut u8,
    size: usize,
    capacity: usize,
    pieces: *mut u8,
    pieces_capacity: usize,
    arrival: *mut ArrivalC,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CHAN_ARRIVE);
    unsafe {
        let r = &mut *receiving;
        let mut state = Receiving {
            sequence: r.sequence,
            dropped: r.dropped,
            fragment_sequence: r.fragment_sequence,
            fragment_length: r.fragment_length.max(0) as usize,
        };
        let result: Arrival = state.arrive(
            &(*link).get(),
            core::slice::from_raw_parts_mut(packet, capacity),
            size,
            core::slice::from_raw_parts_mut(pieces, pieces_capacity),
        );
        *r = ReceivingC {
            sequence: state.sequence,
            dropped: state.dropped,
            fragment_sequence: state.fragment_sequence,
            fragment_length: state.fragment_length as i32,
        };
        let (verdict, large) = match result.verdict {
            Verdict::Spoofed => (0, 0),
            Verdict::Stale => (1, 0),
            Verdict::MissedFragment => (2, 0),
            Verdict::BadFragment => (3, 0),
            Verdict::Partial => (4, 0),
            Verdict::TooLarge(length) => (5, length as i32),
            Verdict::Whole => (6, 0),
            Verdict::Assembled => (7, 0),
        };
        let (start, length) = result.fragment.unwrap_or((0, 0));
        *arrival = ArrivalC {
            verdict,
            sequence: result.sequence,
            has_fragment: result.fragment.is_some().into(),
            fragment_start: start,
            fragment_length: length,
            dropped: result.dropped,
            size: result.size as i32,
            bit: result.bit as i32,
            position: result.position as i32,
            large,
        };
    }
}
