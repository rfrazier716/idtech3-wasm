//! Game files, called by `engine/code/qcommon/files_rust.c`.
//!
//! C does all file access. It mounts packs and directories under its own
//! numbers, asks where to look, and fetches the parts of a pk3 that a read
//! needs. Text goes to C's buffer, cut off if it does not fit. Types and codes
//! mirror `files_rust.h`.
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::mem::offset_of;

use vfs::{
    Candidate, Damaged, Directory, Extent, Listing, MountId, Mounts, Pack, PackedFile, Query,
    References, Request, ServerPack,
};

/// `idt3_fs_found_t`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Found {
    /// Where to continue the search.
    next: u32,
    mount: u32,
    header: u32,
    name_and_method: u32,
    crc: u32,
    packed_size: u32,
    size: u32,
}

/// `idt3_fs_mount_t`
#[repr(C)]
pub struct MountInfo {
    mount: u32,
    is_pack: i32,
    files: u32,
    checksum: u32,
    allowed: i32,
}

/// `idt3_fs_part_t`
#[repr(C)]
pub struct Part {
    offset: u32,
    length: u32,
}

// Asserted in files_rust.h as well.
const _: () = assert!(size_of::<Found>() == 28 && offset_of!(Found, size) == 24);
const _: () = assert!(size_of::<MountInfo>() == 20 && offset_of!(MountInfo, allowed) == 16);
const _: () = assert!(size_of::<Part>() == 8 && offset_of!(Part, length) == 4);
const _: () = assert!(size_of::<Directory>() == 16);
const _: () = assert!(vfs::TAIL == 0xffff && vfs::PART == 0x4000);

// `IDT3_FS_*` in files_rust.h
const NOWHERE: i32 = 0;
const PACKED: i32 = 1;
const DIRECTORY: i32 = 2;

const RESTRICTED: u32 = 1;
const NO_PACKS: u32 = 2;
const DEMO: u32 = 4;

impl From<Request> for Part {
    fn from(Request { offset, length }: Request) -> Self {
        Self { offset, length }
    }
}

impl Found {
    /// The code for C, and the details.
    fn new(candidate: Candidate, next: usize) -> (i32, Self) {
        let nothing = Extent {
            header: 0,
            name_length: 0,
            method: 0,
            crc: 0,
            packed_size: 0,
            size: 0,
        };
        let (kind, mount, extent) = match candidate {
            Candidate::Packed(mount, extent) => (PACKED, mount, extent),
            Candidate::Directory(mount) => (DIRECTORY, mount, nothing),
        };
        let found = Self {
            next: next as u32,
            mount: mount.0,
            header: extent.header,
            name_and_method: u32::from(extent.name_length) | u32::from(extent.method) << 16,
            crc: extent.crc,
            packed_size: extent.packed_size,
            size: extent.size,
        };
        (kind, found)
    }

    fn extent(&self) -> Extent {
        Extent {
            header: self.header,
            name_length: self.name_and_method as u16,
            method: (self.name_and_method >> 16) as u16,
            crc: self.crc,
            packed_size: self.packed_size,
            size: self.size,
        }
    }
}

/// # Safety
/// `data` is readable for `length` bytes, or `length` is 0.
unsafe fn bytes<'a>(data: *const u8, length: usize) -> &'a [u8] {
    if length == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(data, length) }
    }
}

/// Copies text with its terminator.
///
/// # Safety
/// `out` is writable for `capacity` bytes, at least one.
unsafe fn give_text(text: &[u8], out: *mut u8, capacity: usize) {
    let length = text.len().min(capacity - 1);
    unsafe {
        core::ptr::copy_nonoverlapping(text.as_ptr(), out, length);
        out.add(length).write(0);
    }
}

/// # Safety
/// `found` is writable.
unsafe fn give_found(candidate: Option<Candidate>, next: usize, found: *mut Found) -> i32 {
    let Some(candidate) = candidate else {
        return NOWHERE;
    };
    let (kind, details) = Found::new(candidate, next);
    unsafe { found.write(details) };
    kind
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_fs_new() -> *mut Mounts {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_NEW);
    Box::into_raw(Box::default())
}

/// # Safety
/// `fs` comes from `idt3_rs_fs_new`. So it does below.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_clear(fs: *mut Mounts, feed: u32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_CLEAR);
    unsafe { (*fs).clear(feed) }
}

/// # Safety
/// `tail` is the end of the file, `length` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_pack_locate(
    tail: *const u8,
    length: usize,
    file_size: u32,
    directory: *mut Directory,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PACK_LOCATE);
    let Some(found) = Directory::locate(unsafe { bytes(tail, length) }, file_size) else {
        return 0;
    };
    unsafe { directory.write(found) };
    1
}

/// # Safety
/// `records` is what `directory` says, `directory.length` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_pack_load(
    fs: *const Mounts,
    directory: *const Directory,
    records: *const u8,
) -> *mut Pack {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PACK_LOAD);
    let (fs, directory) = unsafe { (&*fs, &*directory) };
    let records = unsafe { bytes(records, directory.length as usize) };
    Box::into_raw(Box::new(Pack::new(directory, records, fs.feed())))
}

/// Frees the pack and returns whether the server has one like it.
///
/// # Safety
/// `pack` comes from `idt3_rs_pack_load` and is not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_expects_pack(fs: *const Mounts, pack: *mut Pack) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_EXPECTS_PACK);
    let pack = unsafe { Box::from_raw(pack) };
    unsafe { &*fs }.is_server_pack(pack.checksum()).into()
}

/// Takes the pack over.
///
/// # Safety
/// `pack` as in `idt3_rs_fs_expects_pack`. Text is readable for its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_mount_pack(
    fs: *mut Mounts,
    mount: u32,
    game: *const u8,
    game_length: usize,
    file: *const u8,
    file_length: usize,
    pack: *mut Pack,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_MOUNT_PACK);
    let (game, file) = unsafe { (bytes(game, game_length), bytes(file, file_length)) };
    let pack = unsafe { Box::from_raw(pack) };
    unsafe { &mut *fs }.mount_pack(MountId(mount), game, file, *pack);
}

/// `name` is that of a directory used like a pack, or null for the game
/// directory itself.
///
/// # Safety
/// Text is readable for its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_mount_directory(
    fs: *mut Mounts,
    mount: u32,
    name: *const u8,
    length: usize,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_MOUNT_DIRECTORY);
    let fs = unsafe { &mut *fs };
    if name.is_null() {
        fs.mount_game(MountId(mount));
    } else {
        fs.mount_unpacked(MountId(mount), unsafe { bytes(name, length) });
    }
}

/// The mount at a position in the search order. 0 after the last.
///
/// # Safety
/// `info` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_mount_at(
    fs: *const Mounts,
    position: u32,
    info: *mut MountInfo,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_MOUNT_AT);
    let Some(summary) = unsafe { &*fs }.summaries().nth(position as usize) else {
        return 0;
    };
    let (files, checksum) = summary.pack.unwrap_or_default();
    let is_pack = summary.pack.is_some().into();
    let allowed = summary.allowed.into();
    unsafe {
        info.write(MountInfo {
            mount: summary.id.0,
            is_pack,
            files,
            checksum,
            allowed,
        })
    };
    1
}

/// The next place to look for a file, from position `from` in the search
/// order on.
///
/// # Safety
/// Text is readable for its length, `found` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_find(
    fs: *const Mounts,
    name: *const u8,
    length: usize,
    rules: u32,
    from: u32,
    found: *mut Found,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_FIND);
    let query = query(unsafe { bytes(name, length) }, rules);
    let next = unsafe { &*fs }
        .candidates(query)
        .find(|(position, _)| *position >= from as usize);
    let position = next.map_or(0, |(position, _)| position);
    unsafe { give_found(next.map(|(_, candidate)| candidate), position + 1, found) }
}

fn query(name: &[u8], rules: u32) -> Query<'_> {
    Query {
        name,
        restricted: rules & RESTRICTED != 0,
        packs: rules & NO_PACKS == 0,
        directories: true,
        demo: rules & DEMO != 0,
    }
}

/// The same in one mount only.
///
/// # Safety
/// As `idt3_rs_fs_find`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_find_in(
    fs: *const Mounts,
    mount: u32,
    name: *const u8,
    length: usize,
    rules: u32,
    found: *mut Found,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_FIND_IN);
    let query = query(unsafe { bytes(name, length) }, rules);
    unsafe { give_found((*fs).candidate_in(MountId(mount), query), 0, found) }
}

/// The next place to look for a guest module, from position `from` in the
/// search order on. `failed` is the mount whose module did not load, or null.
///
/// # Safety
/// As `idt3_rs_fs_find`; `failed` is readable or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_next_module(
    fs: *const Mounts,
    name: *const u8,
    length: usize,
    failed: *const u32,
    from: u32,
    found: *mut Found,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_NEXT_MODULE);
    let failed = unsafe { failed.as_ref() }.map(|&mount| MountId(mount));
    let next = unsafe { (*fs).next_module(bytes(name, length), failed, from as usize) };
    let position = next.map_or(0, |(position, _)| position);
    unsafe { give_found(next.map(|(_, candidate)| candidate), position + 1, found) }
}

/// Whether a pack the server allows has this file, and that pack's pure
/// checksum.
///
/// # Safety
/// Text is readable for its length, `checksum` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_pure_checksum_of(
    fs: *const Mounts,
    name: *const u8,
    length: usize,
    checksum: *mut u32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_PURE_CHECKSUM_OF);
    let found = unsafe { (*fs).pure_checksum_of(bytes(name, length)) };
    if let Some(found) = found {
        unsafe { checksum.write(found) };
    }
    found.is_some().into()
}

/// Opens what a lookup of `name` found in a pack.
///
/// # Safety
/// Text is readable for its length; `found` was filled in by a lookup.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_open(
    fs: *mut Mounts,
    name: *const u8,
    length: usize,
    found: *const Found,
) -> *mut PackedFile {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_OPEN);
    let (found, name) = unsafe { (&*found, bytes(name, length)) };
    let file = unsafe { (*fs).open(MountId(found.mount), found.extent(), name) };
    Box::into_raw(Box::new(file))
}

/// Returns the number of bytes read, or -1 if the pk3 is damaged. If
/// `needs.length` is not 0 the read is not complete: that part of the pk3 has
/// to be supplied first.
///
/// # Safety
/// `file` comes from `idt3_rs_fs_open`. `out` is writable for `length` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_file_read(
    file: *mut PackedFile,
    out: *mut u8,
    length: usize,
    needs: *mut Part,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FILE_READ);
    let out = if length == 0 {
        &mut [][..]
    } else {
        unsafe { core::slice::from_raw_parts_mut(out, length) }
    };
    let (part, result) = match unsafe { (*file).read(out) } {
        Ok(progress) => (progress.needs, progress.written as i32),
        Err(Damaged) => (None, -1),
    };
    unsafe {
        needs.write(part.map_or(
            Part {
                offset: 0,
                length: 0,
            },
            Part::from,
        ))
    };
    result
}

/// # Safety
/// `file` as in `idt3_rs_file_read`. `data` is readable for `length` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_file_supply(
    file: *mut PackedFile,
    data: *const u8,
    length: usize,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FILE_SUPPLY);
    unsafe { (*file).supply(bytes(data, length)) }
}

/// # Safety
/// `file` as in `idt3_rs_file_read`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_file_seek(file: *mut PackedFile, position: u32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FILE_SEEK);
    unsafe { (*file).seek(position) }
}

/// # Safety
/// `file` as in `idt3_rs_file_read`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_file_position(file: *const PackedFile) -> u32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FILE_POSITION);
    unsafe { (*file).position() }
}

/// # Safety
/// `file` as in `idt3_rs_file_read`, not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_file_close(file: *mut PackedFile) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FILE_CLOSE);
    drop(unsafe { Box::from_raw(file) });
}

/// Lists by extension, or everything that matches a pattern.
///
/// # Safety
/// Text is readable for its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_list_new(
    directory: *const u8,
    directory_length: usize,
    text: *const u8,
    text_length: usize,
    is_pattern: i32,
    relative: i32,
    loose_files: i32,
) -> *mut Listing {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_LIST_NEW);
    let directory = unsafe { bytes(directory, directory_length) };
    let text = unsafe { bytes(text, text_length) };
    let new = if is_pattern != 0 {
        Listing::of_pattern
    } else {
        Listing::of_directory
    };
    Box::into_raw(Box::new(new(
        directory,
        text,
        relative != 0,
        loose_files != 0,
    )))
}

/// Adds names from packs up to the next directory. 1 if there is one: C adds
/// the names in it and calls this again. 0 when done.
///
/// # Safety
/// `list` comes from `idt3_rs_list_new`, `mount` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_list(
    fs: *const Mounts,
    list: *mut Listing,
    mount: *mut u32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_LIST);
    let Some(MountId(next)) = (unsafe { (*fs).collect(&mut *list) }) else {
        return 0;
    };
    unsafe { mount.write(next) };
    1
}

/// # Safety
/// `list` as above. Text is readable for its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_list_add(list: *mut Listing, name: *const u8, length: usize) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_LIST_ADD);
    unsafe { (*list).add(bytes(name, length)) }
}

/// # Safety
/// `list` as above.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_list_count(list: *const Listing) -> u32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_LIST_COUNT);
    unsafe { &*list }.names().len() as u32
}

/// # Safety
/// `list` as above, `position` is less than the count. `out` is writable for
/// `capacity` bytes, at least one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_list_name(
    list: *const Listing,
    position: u32,
    out: *mut u8,
    capacity: usize,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_LIST_NAME);
    unsafe { give_text(&(&*list).names()[position as usize], out, capacity) }
}

/// # Safety
/// `list` as above, not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_list_free(list: *mut Listing) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_LIST_FREE);
    drop(unsafe { Box::from_raw(list) });
}

/// One of the texts about packs that are sent between client and server.
///
/// # Safety
/// Text is readable for its length, `out` writable for `capacity` bytes, at
/// least one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_describe(
    fs: *const Mounts,
    what: u32,
    base_game: *const u8,
    length: usize,
    out: *mut u8,
    capacity: usize,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_DESCRIBE);
    let (fs, base_game) = unsafe { (&*fs, bytes(base_game, length)) };
    // `IDT3_FS_LOADED_CHECKSUMS` and so on in files_rust.h
    let text = match what {
        0 => fs.loaded_checksums(),
        1 => fs.loaded_pure_checksums(),
        2 => fs.loaded_names(),
        3 => fs.needed_checksums(base_game),
        4 => fs.needed_names(base_game),
        _ => fs.proof(),
    };
    unsafe { give_text(&text, out, capacity) }
}

/// # Safety
/// `fs` as above.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_forget_references(fs: *mut Mounts, kinds: u32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_FORGET_REFERENCES);
    unsafe { (*fs).forget_references(References::from_bits(kinds as u8)) }
}

/// # Safety
/// `checksums` has `count` elements.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_set_allowed(
    fs: *mut Mounts,
    checksums: *const u32,
    count: usize,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_SET_ALLOWED);
    let checksums: &[u32] = if count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(checksums, count) }
    };
    unsafe { (*fs).set_allowed(checksums.into()) }
}

/// Returns whether the search order is the server's now.
///
/// # Safety
/// `fs` as above.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_follow_server_order(fs: *mut Mounts) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_FOLLOW_SERVER_ORDER);
    unsafe { (*fs).follow_server_order().into() }
}

/// `names` go with the checksums, each with its terminator.
///
/// # Safety
/// `checksums` has `count` elements. Text is readable for its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_set_server_packs(
    fs: *mut Mounts,
    checksums: *const u32,
    count: usize,
    names: *const u8,
    length: usize,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_SET_SERVER_PACKS);
    let mut packs = Vec::new();
    if count > 0 {
        let checksums = unsafe { core::slice::from_raw_parts(checksums, count) };
        let names = unsafe { bytes(names, length) }.split(|&byte| byte == 0);
        packs.extend(
            checksums
                .iter()
                .zip(names)
                .map(|(&checksum, name)| ServerPack {
                    name: name.into(),
                    checksum,
                }),
        );
    }
    unsafe { (*fs).set_server_packs(packs) }
}

/// A pack of the server by position: 0 after the last, 1 if it is mounted
/// here too, 2 if not.
///
/// # Safety
/// `name` is writable for `capacity` bytes, at least one, `checksum` too.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fs_server_pack(
    fs: *const Mounts,
    position: u32,
    name: *mut u8,
    capacity: usize,
    checksum: *mut u32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FS_SERVER_PACK);
    let fs = unsafe { &*fs };
    let Some(pack) = fs.server_packs().get(position as usize) else {
        return 0;
    };
    unsafe {
        give_text(&pack.name, name, capacity);
        checksum.write(pack.checksum);
    }
    if fs.has_pack(pack.checksum) { 1 } else { 2 }
}

/// The checksum a map file is known by (`Com_BlockChecksum` of
/// `qcommon/md4.c`), asked by `cm_rust.c` when a map loads. A negative
/// length counts as none.
///
/// # Safety
/// `data` is readable for `length` bytes, or `length` is at most 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_block_checksum(data: *const u8, length: i32) -> u32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BLOCK_CHECKSUM);
    let data = unsafe { bytes(data, usize::try_from(length).unwrap_or(0)) };
    vfs::block_checksum(data.iter().copied())
}

/// The client's identity (`cl_guid`): the MD5 of its key file after an
/// optional prefix (`Com_MD5File` of `qcommon/md5.c`), written to `out` as 32
/// upper-case hex digits and a terminator.
///
/// # Safety
/// `prefix` is readable for `prefix_length` bytes and `data` for
/// `data_length`, unless those are at most 0. `out` has room for 33 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_md5_hex(
    prefix: *const u8,
    prefix_length: i32,
    data: *const u8,
    data_length: i32,
    out: *mut u8,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MD5_HEX);
    let prefix = unsafe { bytes(prefix, usize::try_from(prefix_length).unwrap_or(0)) };
    let data = unsafe { bytes(data, usize::try_from(data_length).unwrap_or(0)) };
    let hex = vfs::md5_hex(prefix.iter().chain(data).copied());
    unsafe {
        core::ptr::copy_nonoverlapping(hex.as_ptr(), out, hex.len());
        *out.add(hex.len()) = 0;
    }
}
