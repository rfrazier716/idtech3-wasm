//! Entity sectors, called by `engine/code/server/sv_world.c`
//! (`SV_ClearWorld`, `SV_LinkEntity`, `SV_UnlinkEntity`, `SV_AreaEntities`,
//! `SV_SectorList_f`). C keeps the entity's link state, solid encoding,
//! box and clusters; Rust keeps where each entity is filed and answers box
//! queries. Queries read each candidate's current box from the game's
//! shared entity array, whose base and stride `SV_LocateGameData` gave the
//! engine (that layout is QVM ABI).
use alloc::boxed::Box;

use server::{Bounds, Found, Sectors};

/// C owns it for the process lifetime: the index and the query buffer.
pub struct Index {
    pub(crate) sectors: Sectors,
    pub(crate) found: Found,
}

/// # Safety
/// `p` is readable for 6 floats.
unsafe fn bounds_at(p: *const f32) -> Bounds {
    let f = |i| unsafe { p.add(i).read_unaligned() };
    Bounds {
        mins: [f(0), f(1), f(2)],
        maxs: [f(3), f(4), f(5)],
    }
}

/// Rebuilds the sectors for a world box (mins then maxs, 6 floats) and
/// forgets every entity; creates the index on the first call. Returns it.
///
/// # Safety
/// `index` is null or came from this function; `world` is readable for 6
/// floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_sectors_clear(
    index: *mut Index,
    world: *const f32,
) -> *mut Index {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_SECTORS_CLEAR);
    let world = unsafe { bounds_at(world) };
    if index.is_null() {
        return Box::into_raw(Box::new(Index {
            sectors: Sectors::new(world),
            found: Found::default(),
        }));
    }
    unsafe { (*index).sectors.reset(world) };
    index
}

/// Files entity `number` with its abs box (6 floats), moving it if it was
/// filed elsewhere.
///
/// # Safety
/// `index` is null or came from `idt3_rs_sv_sectors_clear`; `bounds` is
/// readable for 6 floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_sectors_file(
    index: *mut Index,
    number: i32,
    bounds: *const f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_SECTORS_FILE);
    let (Some(index), Ok(number)) = (unsafe { index.as_mut() }, u16::try_from(number)) else {
        return;
    };
    index.sectors.file(number, &unsafe { bounds_at(bounds) });
}

/// Takes entity `number` out of its sector; 1 if it was filed, else 0.
///
/// # Safety
/// `index` is null or came from `idt3_rs_sv_sectors_clear`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_sectors_unfile(index: *mut Index, number: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_SECTORS_UNFILE);
    let (Some(index), Ok(number)) = (unsafe { index.as_mut() }, u16::try_from(number)) else {
        return 0;
    };
    i32::from(index.sectors.unfile(number))
}

/// How many entities sector `sector` holds.
///
/// # Safety
/// `index` is null or came from `idt3_rs_sv_sectors_clear`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_sectors_count(index: *const Index, sector: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_SECTORS_COUNT);
    match (unsafe { index.as_ref() }, usize::try_from(sector)) {
        (Some(index), Ok(sector)) => index.sectors.count(sector) as i32,
        _ => 0,
    }
}

/// Writes to `list` up to `limit` numbers of filed entities whose current
/// abs box meets `query` (6 floats); returns how many. `overflows` gets how
/// many matches a full list turned away (C prints MAXCOUNT for each).
/// Entity `n`'s abs box is the 6 floats at `entities + n * stride + offset`.
///
/// # Safety
/// `index` is null or came from `idt3_rs_sv_sectors_clear`; `query` is
/// readable for 6 floats; for every filed entity number `n`,
/// `entities + n * stride + offset` is readable for 6 floats; `list` is
/// writable for `limit` ints; `overflows` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_sectors_find(
    index: *mut Index,
    query: *const f32,
    entities: *const u8,
    stride: i32,
    offset: i32,
    list: *mut i32,
    limit: i32,
    overflows: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_SECTORS_FIND);
    unsafe { *overflows = 0 };
    let Some(index) = (unsafe { index.as_mut() }) else {
        return 0;
    };
    let query = unsafe { bounds_at(query) };
    let (stride, offset) = (stride as isize, offset as isize);
    let bounds_of =
        |n: u16| unsafe { bounds_at(entities.offset(n as isize * stride + offset).cast()) };
    let limit = usize::try_from(limit).unwrap_or(0);
    index
        .sectors
        .find(&query, limit, bounds_of, &mut index.found);
    for (i, &n) in index.found.numbers.iter().enumerate() {
        unsafe { *list.add(i) = i32::from(n) };
    }
    unsafe { *overflows = index.found.overflows as i32 };
    index.found.numbers.len() as i32
}
