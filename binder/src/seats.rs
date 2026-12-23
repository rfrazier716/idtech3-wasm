//! Seat lookup for the operator's player commands, called by
//! `engine/code/server/sv_ccmds.c` (`SV_GetPlayerByHandle`,
//! `SV_GetPlayerByNum`). C keeps the clients and prints the refusals; Rust
//! decides which seat a handle or number names.
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};
use core::slice;
use server::Named;

/// Bytes of a client name field (`MAX_NAME_LENGTH`).
const NAME_FIELD: usize = 32;

/// # Safety
/// `text` is a NUL-terminated string.
unsafe fn bytes<'a>(text: *const c_char) -> &'a [u8] {
    unsafe { CStr::from_ptr(text) }.to_bytes()
}

/// The seat a handle (a number or a name) names, or -1.
///
/// # Safety
/// `handle` is a NUL-terminated string; `names` points at `count` name
/// fields of 32 bytes and `used` at `count` flags.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_player_handle(
    handle: *const c_char,
    names: *const u8,
    used: *const u8,
    count: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_PLAYER_HANDLE);
    let count = usize::try_from(count).unwrap_or(0);
    let (names, used) = unsafe {
        (
            slice::from_raw_parts(names, count * NAME_FIELD),
            slice::from_raw_parts(used, count),
        )
    };
    let seats: Vec<Option<&[u8]>> = names
        .chunks(NAME_FIELD)
        .zip(used)
        .map(|(field, &used)| {
            let end = field.iter().position(|&b| b == 0).unwrap_or(NAME_FIELD);
            (used != 0).then_some(&field[..end])
        })
        .collect();
    server::by_handle(unsafe { bytes(handle) }, &seats).map_or(-1, |seat| seat as i32)
}

/// The seat a number names: the seat, or -1 not digits, -2 out of range,
/// -3 nobody there.
///
/// # Safety
/// `text` is a NUL-terminated string; `used` points at `count` flags and
/// `idnum` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_player_number(
    text: *const c_char,
    used: *const u8,
    count: i32,
    idnum: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_PLAYER_NUMBER);
    let used: Vec<bool> =
        unsafe { slice::from_raw_parts(used, usize::try_from(count).unwrap_or(0)) }
            .iter()
            .map(|&u| u != 0)
            .collect();
    match server::by_number(unsafe { bytes(text) }, &used) {
        Named::NotANumber => -1,
        Named::OutOfRange(n) => {
            unsafe { *idnum = n };
            -2
        }
        Named::Empty(n) => {
            unsafe { *idnum = n };
            -3
        }
        Named::Taken(seat) => seat as i32,
    }
}

/// What the operator's `say` (0), `tell` (1) and `sayto` (2) speak: the
/// prefix and the typed words, cut to fit `cap`.
///
/// # Safety
/// `words` is a NUL-terminated string; `out` is writable for `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_console_line(
    kind: i32,
    words: *const c_char,
    out: *mut c_char,
    cap: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CONSOLE_LINE);
    let to = match kind {
        0 => server::Chat::Everyone,
        1 => server::Chat::Seat,
        _ => server::Chat::Named,
    };
    let mut line = Vec::new();
    server::console_line(to, unsafe { bytes(words) }, &mut line);
    let cap = usize::try_from(cap).unwrap_or(0);
    if cap == 0 {
        return;
    }
    let n = line.len().min(cap - 1);
    let out = unsafe { slice::from_raw_parts_mut(out.cast::<u8>(), n + 1) };
    out[..n].copy_from_slice(&line[..n]);
    out[n] = 0;
}

/// The seat `sayto` means by a name, or -1.
///
/// # Safety
/// `name` is a NUL-terminated string; `names` points at `count` name
/// fields of 32 bytes and `used` at `count` flags.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_sayto_seat(
    name: *const c_char,
    names: *const u8,
    used: *const u8,
    count: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_SAYTO_SEAT);
    let count = usize::try_from(count).unwrap_or(0);
    let (names, used) = unsafe {
        (
            slice::from_raw_parts(names, count * NAME_FIELD),
            slice::from_raw_parts(used, count),
        )
    };
    let seats: Vec<Option<&[u8]>> = names
        .chunks(NAME_FIELD)
        .zip(used)
        .map(|(field, &used)| {
            let end = field.iter().position(|&b| b == 0).unwrap_or(NAME_FIELD);
            (used != 0).then_some(&field[..end])
        })
        .collect();
    server::sayto_seat(unsafe { bytes(name) }, &seats).map_or(-1, |seat| seat as i32)
}

/// Which seats a kick drops. `kind`: 0 `kick <handle>`, 1 `kickall`, 2
/// `kickbots`, 3 `kicknum <n>` (`handle` is the seat number). `links[i]`: 0 nobody, 1 the host's own client, 2 a bot, 3
/// anyone else. Sets `drop[i]` to 1 for each seat to drop; returns 1 when
/// the handle named no one and 2 when it named the host.
///
/// # Safety
/// `handle` is a NUL-terminated string; `names` points at `count` name
/// fields of 32 bytes, `links` at `count` bytes and `drop` at `count`
/// writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_kick(
    kind: i32,
    handle: *const c_char,
    names: *const u8,
    links: *const u8,
    count: i32,
    drop: *mut u8,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_KICK);
    let count = usize::try_from(count).unwrap_or(0);
    let (names, links, drop) = unsafe {
        (
            slice::from_raw_parts(names, count * NAME_FIELD),
            slice::from_raw_parts(links, count),
            slice::from_raw_parts_mut(drop, count),
        )
    };
    let seats: Vec<Option<server::KickSeat>> = names
        .chunks(NAME_FIELD)
        .zip(links)
        .map(|(field, &link)| {
            let end = field.iter().position(|&b| b == 0).unwrap_or(NAME_FIELD);
            let link = match link {
                0 => return None,
                1 => server::Link::Host,
                2 => server::Link::Bot,
                _ => server::Link::Other,
            };
            Some((&field[..end], link))
        })
        .collect();
    let handle = unsafe { bytes(handle) };
    let what = match kind {
        0 => server::Kick::Handle(handle),
        1 => server::Kick::Everyone,
        3 => server::Kick::Seat(
            core::str::from_utf8(handle)
                .ok()
                .and_then(|n| n.parse().ok())
                .unwrap_or(usize::MAX),
        ),
        _ => server::Kick::Bots,
    };
    let kicked = server::kick(what, &seats);
    drop.fill(0);
    for seat in kicked.drop {
        drop[seat] = 1;
    }
    i32::from(kicked.unknown) + 2 * i32::from(kicked.host)
}

/// What a map command word asks for, given the running gametype: bit 1
/// single player, bit 2 cheats, bit 4 bots kicked, bit 8 the gametype is
/// set to `*gametype` before the level spawns.
///
/// # Safety
/// `command` is null or a C string; `gametype` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_map_order(command: *const c_char, gametype: *mut i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_MAP_ORDER);
    if gametype.is_null() {
        return 0;
    }
    let command = if command.is_null() {
        &[][..]
    } else {
        unsafe { bytes(command) }
    };
    let order = server::map_order(command, unsafe { *gametype });
    if let Some(next) = order.gametype {
        unsafe { *gametype = next };
    }
    i32::from(order.single_player)
        | i32::from(order.cheats) << 1
        | i32::from(order.kick_bots) << 2
        | i32::from(order.gametype.is_some()) << 3
}

/// What `map_restart` does: 0 nothing, 1 not running, 2 put off until
/// `*restart_time`, 3 spawn the level again, 4 restart in place. `*delay`
/// is the delay in seconds the operator asked for (5 when none was given).
///
/// # Safety
/// `delay_arg` is null or a C string; `restart_time` and `delay` are writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_map_restart(
    same_frame: i32,
    running: i32,
    pending: i32,
    delay_arg: *const c_char,
    warmup: i32,
    changed: i32,
    time: i32,
    restart_time: *mut i32,
    delay: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_MAP_RESTART);
    if restart_time.is_null() || delay.is_null() {
        return 0;
    }
    let delay_arg = (!delay_arg.is_null()).then(|| unsafe { bytes(delay_arg) });
    let ask = server::RestartAsk {
        same_frame: same_frame != 0,
        running: running != 0,
        pending: pending != 0,
        delay: delay_arg,
        warmup: warmup != 0,
        changed: changed != 0,
        time,
    };
    unsafe { *delay = server::restart_delay(delay_arg) };
    match server::map_restart(ask) {
        server::Restart::Ignored => 0,
        server::Restart::NotRunning => 1,
        server::Restart::After(at) => {
            unsafe { *restart_time = at };
            2
        }
        server::Restart::Respawn => 3,
        server::Restart::InPlace => 4,
    }
}
