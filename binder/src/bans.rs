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
unsafe fn entries(list: *const Record, count: i32) -> alloc::vec::Vec<Ban> {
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
