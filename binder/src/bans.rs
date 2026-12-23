//! The ban list's rules, called by `engine/code/server/sv_ccmds.c` (the ban
//! commands) and `sv_client.c` (`SV_IsBanned`). C keeps the list and the
//! text; Rust decides who is turned away and what a new entry replaces.
use core::slice;
use server::{Address, Ban, BanVerdict, Family};

/// One list entry or visitor, flattened by `SV_BanRecord` in `sv_bans.h`.
/// `family`: 0 other, 1 loopback, 2 IPv4, 3 IPv6.
#[repr(C)]
pub struct Record {
    family: i32,
    bytes: [u8; 16],
    subnet: i32,
    exception: i32,
}

impl Record {
    fn address(&self) -> Address {
        let family = match self.family {
            1 => Family::Loopback,
            2 => Family::V4,
            3 => Family::V6,
            _ => Family::Other,
        };
        Address {
            family,
            bytes: self.bytes,
        }
    }

    fn ban(&self) -> Ban {
        Ban {
            address: self.address(),
            subnet: self.subnet,
            exception: self.exception != 0,
        }
    }
}

/// # Safety
/// `list` is null or points at `count` records.
pub(crate) unsafe fn entries(list: *const Record, count: i32) -> alloc::vec::Vec<Ban> {
    let count = usize::try_from(count).unwrap_or(0);
    if list.is_null() {
        return alloc::vec::Vec::new();
    }
    unsafe { slice::from_raw_parts(list, count) }
        .iter()
        .map(Record::ban)
        .collect()
}

/// Whether the visitor is turned away.
///
/// # Safety
/// `list` points at `count` records, `visitor` at one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_ban_is_banned(
    list: *const Record,
    count: i32,
    visitor: *const Record,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BAN_IS_BANNED);
    let list = unsafe { entries(list, count) };
    i32::from(server::is_banned(&list, &unsafe { &*visitor }.address()))
}

/// Judges a new entry: 0 goes in, 1 an entry already covers it, 2 it would
/// cover an existing ban. `at` receives the index in the second and third
/// cases. When it goes in, `gone[i]` is set for each entry it replaces;
/// returns the verdict.
///
/// # Safety
/// `list` points at `count` records, `new` at one, `at` is writable, `gone`
/// is writable for `count` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_ban_judge(
    list: *const Record,
    count: i32,
    new: *const Record,
    at: *mut i32,
    gone: *mut u8,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BAN_JUDGE);
    let list = unsafe { entries(list, count) };
    let new = unsafe { &*new }.ban();
    match server::judge(&list, &new) {
        BanVerdict::Covered(i) => {
            unsafe { *at = i as i32 };
            1
        }
        BanVerdict::Covers(i) => {
            unsafe { *at = i as i32 };
            2
        }
        BanVerdict::Accepted => {
            let gone = unsafe { slice::from_raw_parts_mut(gone, list.len()) };
            for (flag, old) in gone.iter_mut().zip(&list) {
                *flag = u8::from(server::swept(old, &new));
            }
            0
        }
    }
}

/// Marks in `gone` the entries a delete by address lifts; returns how many.
///
/// # Safety
/// `list` points at `count` records, `target` at one, `gone` is writable
/// for `count` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_ban_lift(
    list: *const Record,
    count: i32,
    target: *const Record,
    exception: i32,
    gone: *mut u8,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BAN_LIFT);
    let list = unsafe { entries(list, count) };
    let target = unsafe { &*target };
    let address = target.address();
    let gone = unsafe { slice::from_raw_parts_mut(gone, list.len()) };
    let mut lifted = 0;
    for (flag, old) in gone.iter_mut().zip(&list) {
        *flag = u8::from(server::lifted(old, &address, target.subnet, exception != 0));
        lifted += i32::from(*flag);
    }
    lifted
}

/// The index of the `number`th entry of the kind, or -1.
///
/// # Safety
/// `list` points at `count` records.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_ban_nth(
    list: *const Record,
    count: i32,
    exception: i32,
    number: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BAN_NTH);
    let list = unsafe { entries(list, count) };
    server::nth(&list, exception != 0, number).map_or(-1, |i| i as i32)
}

/// One line of the ban file as `idt3_rs_sv_ban_file_read` hands it back:
/// the address is `text[address..address_end]`.
#[repr(C)]
pub struct SavedLine {
    exception: i32,
    address: i32,
    address_end: i32,
    subnet: i32,
}

/// Reads the lines of a ban file into `out` (at most `cap`); returns how
/// many.
///
/// # Safety
/// `text` is null or points at `len` bytes; `out` is writable for `cap`
/// lines.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_ban_file_read(
    text: *const u8,
    len: i32,
    out: *mut SavedLine,
    cap: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BAN_FILE_READ);
    let len = usize::try_from(len).unwrap_or(0);
    let cap = usize::try_from(cap).unwrap_or(0);
    if text.is_null() || out.is_null() {
        return 0;
    }
    let text = unsafe { slice::from_raw_parts(text, len) };
    let out = unsafe { slice::from_raw_parts_mut(out, cap) };
    let mut count = 0;
    for (slot, line) in out.iter_mut().zip(server::read_saved_bans(text)) {
        *slot = SavedLine {
            exception: i32::from(line.exception),
            address: line.address.start as i32,
            address_end: line.address.end as i32,
            subnet: line.subnet,
        };
        count += 1;
    }
    count
}

/// The subnet a saved line means for an address of this family (as in
/// `Record`).
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_ban_file_subnet(family: i32, subnet: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BAN_FILE_SUBNET);
    let record = Record {
        family,
        bytes: [0; 16],
        subnet,
        exception: 0,
    };
    server::saved_subnet(record.address().family, subnet)
}

/// The line that saves one entry, cut to fit `cap` and ended with a zero.
///
/// # Safety
/// `address` is a C string; `out` is writable for `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_ban_file_line(
    exception: i32,
    address: *const core::ffi::c_char,
    subnet: i32,
    out: *mut core::ffi::c_char,
    cap: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BAN_FILE_LINE);
    let cap = usize::try_from(cap).unwrap_or(0);
    if out.is_null() || cap == 0 {
        return;
    }
    let address = if address.is_null() {
        &[][..]
    } else {
        unsafe { core::ffi::CStr::from_ptr(address) }.to_bytes()
    };
    let line = server::write_saved_ban(exception, address, subnet);
    let n = line.len().min(cap - 1);
    let out = unsafe { slice::from_raw_parts_mut(out.cast::<u8>(), n + 1) };
    out[..n].copy_from_slice(&line[..n]);
    out[n] = 0;
}

/// What `listbans` prints, as lines of text in `out` (cut to fit `cap`, zero
/// ended). `kinds[i]` is 1 for an exception; address `i` is the C string at
/// `addresses + i * stride`.
///
/// # Safety
/// `kinds` points at `count` bytes, `addresses` at `count` strings of
/// `stride` bytes each, `subnets` at `count` ints, `out` is writable for
/// `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_ban_listing(
    kinds: *const i32,
    subnets: *const i32,
    addresses: *const core::ffi::c_char,
    stride: i32,
    count: i32,
    out: *mut core::ffi::c_char,
    cap: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BAN_LISTING);
    let cap = usize::try_from(cap).unwrap_or(0);
    if out.is_null() || cap == 0 {
        return;
    }
    let count = usize::try_from(count).unwrap_or(0);
    let stride = usize::try_from(stride).unwrap_or(0);
    let mut entries = alloc::vec::Vec::new();
    if count > 0 && !kinds.is_null() && !subnets.is_null() && !addresses.is_null() {
        let kinds = unsafe { slice::from_raw_parts(kinds, count) };
        let subnets = unsafe { slice::from_raw_parts(subnets, count) };
        for i in 0..count {
            let text = unsafe { core::ffi::CStr::from_ptr(addresses.add(i * stride)) };
            entries.push((kinds[i] != 0, text.to_bytes(), subnets[i]));
        }
    }
    let text: alloc::vec::Vec<u8> = server::listing(&entries).concat();
    let n = text.len().min(cap - 1);
    let out = unsafe { slice::from_raw_parts_mut(out.cast::<u8>(), n + 1) };
    out[..n].copy_from_slice(&text[..n]);
    out[n] = 0;
}
