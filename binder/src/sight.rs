//! `inPVS` for guests, called by `engine/code/renderergl2/tr_sight_rust.c`.
//!
//! C hands over the map once after loading; for a query it asks Rust for the
//! cluster of the first point, gets that cluster's row of visibility from
//! collision, and asks Rust whether the second point is in it.
use alloc::boxed::Box;
use core::{ptr, slice};

use formats::bsp::Bsp;
use render::{Sight, Vec3};

/// NULL if the map cannot be used.
///
/// # Safety
/// `map` has `length` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sight_new(map: *const u8, length: usize) -> *mut Sight {
    let map = unsafe { slice::from_raw_parts(map, length) };
    let sight = Bsp::open(map).map_err(Into::into).and_then(|map| Sight::new(&map));
    sight.map_or(ptr::null_mut(), |sight| Box::into_raw(Box::new(sight)))
}

/// # Safety
/// `sight` is from `idt3_rs_sight_new` and not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sight_free(sight: *mut Sight) {
    drop(unsafe { Box::from_raw(sight) });
}

/// # Safety
/// `sight` is live; `point` has three floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sight_cluster(sight: *const Sight, point: *const Vec3) -> i32 {
    unsafe { (*sight).cluster(ptr::read_unaligned(point)) }
}

/// 1 if `to` lies in a cluster that `seen` marks visible. NULL `seen` (no
/// collision map) sees nothing.
///
/// # Safety
/// `sight` is live; `to` has three floats; `seen`, if not NULL, has
/// `Sight::row_bytes` bytes, as rows of collision's visibility do.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sight_sees(sight: *const Sight, seen: *const u8, to: *const Vec3) -> i32 {
    let sight = unsafe { &*sight };
    if seen.is_null() {
        return 0;
    }
    let seen = unsafe { slice::from_raw_parts(seen, sight.row_bytes()) };
    i32::from(sight.sees(seen, unsafe { ptr::read_unaligned(to) }))
}
