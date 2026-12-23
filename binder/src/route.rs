//! Packet routing, called by `engine/code/server/sv_main.c`
//! (`SV_PacketEvent`, `SV_ConnectionlessPacket`). Rust decides whether a
//! datagram is a connectionless question or game traffic, which seat game
//! traffic belongs to (and whether the seat takes a new port), whether a
//! question's text is Huffman compressed, and which question it asks; C
//! reads the message, prints, and runs the netchan and the handlers.
//! Removed by 7.1 Server host, when the network intake moves to Rust.
use core::ffi::{CStr, c_char};
use core::slice;

use server::{Occupancy, Question, Route};

use crate::challenges::CPeer;

/// A seat as C hands it over (`idt3_sv_berth_t` in `sv_main.c`).
#[repr(C)]
pub struct CBerth {
    in_use: i32,
    qport: i32,
    peer: CPeer,
}

/// Returned for a connectionless packet.
const QUESTION: i32 = -2;
/// Returned for game traffic no seat claims.
const NOBODY: i32 = -1;

/// Where a datagram goes: `QUESTION` (-2, and `squeezed` says whether its
/// text is compressed), `NOBODY` (-1, `complaints` is how many seats drew a
/// bad-address-type complaint) or the seat's index (`new_port` is the port
/// the seat takes, or -1 to keep its own).
///
/// # Safety
/// `data` points at `maxsize` readable bytes of which `cursize` were
/// received; `from` is valid; `seats` points at `count` seats; the out
/// pointers are writable.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn idt3_rs_sv_route(
    data: *const u8,
    cursize: i32,
    maxsize: i32,
    from: *const CPeer,
    seats: *const CBerth,
    count: i32,
    complaints: *mut i32,
    new_port: *mut i32,
    squeezed: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_ROUTE);
    let maxsize = usize::try_from(maxsize).unwrap_or(0);
    let buffer = if data.is_null() {
        &[][..]
    } else {
        unsafe { slice::from_raw_parts(data, maxsize) }
    };
    let packet = &buffer[..usize::try_from(cursize).unwrap_or(0).min(maxsize)];
    let seats = match usize::try_from(count) {
        Ok(count) if count > 0 && !seats.is_null() => unsafe {
            slice::from_raw_parts(seats, count)
        },
        _ => &[][..],
    };
    let seats: alloc::vec::Vec<Occupancy> = seats
        .iter()
        .map(|seat| Occupancy {
            in_use: seat.in_use != 0,
            qport: seat.qport,
            peer: seat.peer.peer(),
        })
        .collect();
    let from = unsafe { (*from).peer() };
    let (complaints, new_port, squeezed) =
        unsafe { (&mut *complaints, &mut *new_port, &mut *squeezed) };
    *complaints = 0;
    *new_port = -1;
    *squeezed = 0;
    match server::route(packet, &from, &seats) {
        Route::Question => {
            *squeezed = i32::from(server::squeezed(buffer));
            QUESTION
        }
        Route::Nobody { complaints: n } => {
            *complaints = i32::try_from(n).unwrap_or(i32::MAX);
            NOBODY
        }
        Route::Seat {
            seat,
            new_port: port,
        } => {
            *new_port = port.map_or(-1, i32::from);
            i32::try_from(seat).unwrap_or(NOBODY)
        }
    }
}

/// Which question a connectionless packet whose first word is `word` asks:
/// 0 getstatus, 1 getinfo, 2 getchallenge, 3 connect, 4 ipAuthorize, 5 rcon,
/// 6 disconnect, 7 a bad packet. `authorizing` is nonzero when the build
/// talks to the authorize server.
///
/// # Safety
/// `word` is NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_question(word: *const c_char, authorizing: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_QUESTION);
    let word = unsafe { CStr::from_ptr(word) }.to_bytes();
    match server::question(word, authorizing != 0) {
        Question::Status => 0,
        Question::Info => 1,
        Question::Challenge => 2,
        Question::Connect => 3,
        Question::Authorize => 4,
        Question::Rcon => 5,
        Question::Goodbye => 6,
        Question::Bad => 7,
    }
}
