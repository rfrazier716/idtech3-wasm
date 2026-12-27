//! Rust arm for the pk3-files check (E5 re-root): calls
//! rust/vfs `Mounts`, `Pack`, `PackedFile` and `Listing`
//! natively, never the binder. The file-system layer of
//! `files.c` and `files_rust.c` (mounting, handles, pure
//! servers, the printed lines), the host of host.c, the
//! borrowed directory listing of sys_unix.c and common.c, and
//! the case format of driver.c are mirrored here so both arms
//! print identical lines over the same corpus. Faults 1-31
//! mirror faults.c at the boundary the binder wrapper showed;
//! fault 32 is the does-nothing file system from stub.c.
//!
//! usage: drive FAULT CORPUS DIST [SECTION]

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::rc::Rc;

use vfs::{Candidate, Directory, Extent, Listing, MountId, Mounts, Pack, PackedFile, Query};

type Bytes = Vec<u8>;

const MAX_OSPATH: usize = 4096;
const MAX_ZPATH: usize = 256;
const MAX_QPATH: usize = 64;
const MAX_STRING_CHARS: usize = 1024;
const MAX_STRING_TOKENS: usize = 1024;
const BIG_INFO_STRING: usize = 8192;
const MAX_PRINT_MSG: usize = 4096;
const MAX_FILE_HANDLES: usize = 64;
const MAX_SEARCH_PATHS: usize = 4096;
const MAX_FOUND_FILES: usize = 0x1000;
const HASH_START: u64 = 14695981039346656037;
const BASEGAME: &[u8] = b"baseq3";
const BASETA: &[u8] = b"missionpack";
const NUM_ID_PAKS: i32 = 9;
const NUM_TA_PAKS: i32 = 4;
const DEMO_PAK0_CHECKSUM: u32 = 2985612116;
const PAK_CHECKSUMS: [u32; 9] = [
    1566731103, 298122907, 412165236, 2991495316, 1197932710, 4087071573, 3709064859, 908855077,
    977125798,
];
const MISSIONPAK_CHECKSUMS: [u32; 4] = [2430342401, 511014160, 2662638993, 1438664554];

// Lookup rules, idt3_fs_* in files_rust.h.
const RESTRICTED: u32 = 1;
const NO_PACKS: u32 = 2;
const DEMO: u32 = 4;
// Texts for and from servers.
const LOADED_CHECKSUMS: u32 = 0;
const LOADED_PURE_CHECKSUMS: u32 = 1;
const LOADED_NAMES: u32 = 2;
const NEEDED_CHECKSUMS: u32 = 3;
const NEEDED_NAMES: u32 = 4;
const PROOF: u32 = 5;
// fsOrigin_t in q_shared.h.
const SEEK_CUR: i32 = 0;
const SEEK_END: i32 = 1;
const SEEK_SET: i32 = 2;

fn hash(mut hash: u64, data: &[u8]) -> u64 {
    for &byte in data {
        hash = (hash ^ u64::from(byte)).wrapping_mul(1099511628211);
    }
    hash
}

/// Q_strncpyz into a buffer of `size`: at most size-1 bytes.
fn truncated(text: &[u8], size: usize) -> Bytes {
    text[..text.len().min(size.saturating_sub(1))].to_vec()
}

/// Com_sprintf into a buffer of `size`.
fn formatted(text: Bytes, size: usize) -> Bytes {
    truncated(&text, size)
}

fn upper(byte: u8) -> u8 {
    byte.to_ascii_uppercase()
}

/// Q_stricmp: equal without regard to case.
fn stricmp(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| upper(x) == upper(y))
}

/// Q_stricmpn(s1, s2, n) == 0.
fn stricmpn(a: &[u8], b: &[u8], n: usize) -> bool {
    let mut i = 0;
    loop {
        let (x, y) = (
            a.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if i >= n {
            return true;
        }
        if upper(x) != upper(y) {
            return false;
        }
        if x == 0 {
            return true;
        }
        i += 1;
    }
}

fn contains(text: &[u8], part: &[u8]) -> bool {
    part.is_empty() || text.windows(part.len()).any(|window| window == part)
}

/// atoi, wrapping as the sums it is fed fit an int.
fn atoi(text: &[u8]) -> i32 {
    let mut i = 0;
    while text.get(i).is_some_and(|byte| byte.is_ascii_whitespace()) {
        i += 1;
    }
    let sign = match text.get(i) {
        Some(b'-') => {
            i += 1;
            -1i64
        }
        Some(b'+') => {
            i += 1;
            1
        }
        _ => 1,
    };
    let mut value: i64 = 0;
    while let Some(&byte) = text.get(i) {
        if !byte.is_ascii_digit() {
            break;
        }
        value = value.wrapping_mul(10).wrapping_add(i64::from(byte - b'0'));
        i += 1;
    }
    (sign.wrapping_mul(value)) as i32
}

/// FS_FilenameCompare: true when the names differ, ignoring
/// case and separator distinctions.
fn filename_differs(a: &[u8], b: &[u8]) -> bool {
    let mut i = 0;
    loop {
        let fold = |byte: u8| match upper(byte) {
            b'\\' | b':' => b'/',
            other => other,
        };
        let (x, y) = (
            fold(a.get(i).copied().unwrap_or(0)),
            fold(b.get(i).copied().unwrap_or(0)),
        );
        if x != y {
            return true;
        }
        if x == 0 {
            return false;
        }
        i += 1;
    }
}

/// FS_IsExt.
fn is_ext(filename: &[u8], ext: &[u8]) -> bool {
    filename.len() >= ext.len() && stricmp(&filename[filename.len() - ext.len()..], ext)
}

/// COM_StripExtension into a buffer of `size`.
fn strip_extension(name: &[u8], size: usize) -> Bytes {
    let dot = name.iter().rposition(|&byte| byte == b'.');
    let slash = name.iter().rposition(|&byte| byte == b'/');
    let size = match dot {
        Some(dot) if slash.is_none_or(|slash| slash < dot) => size.min(dot + 1),
        _ => size,
    };
    truncated(name, size)
}

/// Com_StringContains without regard to case: where `part`
/// starts in `text`.
fn string_contains(text: &[u8], part: &[u8]) -> Option<usize> {
    if part.len() > text.len() {
        return None;
    }
    (0..=text.len() - part.len()).find(|&at| {
        text[at..at + part.len()]
            .iter()
            .zip(part)
            .all(|(&x, &y)| upper(x) == upper(y))
    })
}

/// Com_Filter without regard to case, as borrowed from
/// common.c for both arms of the check.
fn com_filter(filter: &[u8], name: &[u8]) -> bool {
    let at = |text: &[u8], i: usize| text.get(i).copied().unwrap_or(0);
    let (mut f, mut n) = (0usize, 0usize);
    while at(filter, f) != 0 {
        match at(filter, f) {
            b'*' => {
                f += 1;
                let start = f;
                while at(filter, f) != 0 && !matches!(at(filter, f), b'*' | b'?' | b'[') {
                    f += 1;
                }
                let buf = &filter[start..f];
                if !buf.is_empty() {
                    let Some(found) = string_contains(&name[n.min(name.len())..], buf) else {
                        return false;
                    };
                    n += found + buf.len();
                }
            }
            b'?' => {
                f += 1;
                n += 1;
            }
            b'[' if at(filter, f + 1) == b'[' => {
                f += 1;
            }
            b'[' => {
                f += 1;
                let mut found = false;
                while at(filter, f) != 0 && !found {
                    if at(filter, f) == b']' && at(filter, f + 1) != b']' {
                        break;
                    }
                    if at(filter, f + 1) == b'-'
                        && at(filter, f + 2) != 0
                        && (at(filter, f + 2) != b']' || at(filter, f + 3) == b']')
                    {
                        if upper(at(name, n)) >= upper(at(filter, f))
                            && upper(at(name, n)) <= upper(at(filter, f + 2))
                        {
                            found = true;
                        }
                        f += 3;
                    } else {
                        if upper(at(filter, f)) == upper(at(name, n)) {
                            found = true;
                        }
                        f += 1;
                    }
                }
                if !found {
                    return false;
                }
                while at(filter, f) != 0 {
                    if at(filter, f) == b']' && at(filter, f + 1) != b']' {
                        break;
                    }
                    f += 1;
                }
                f += 1;
                n += 1;
            }
            _ => {
                if upper(at(filter, f)) != upper(at(name, n)) {
                    return false;
                }
                f += 1;
                n += 1;
            }
        }
    }
    true
}

/// Com_FilterPath: cut to MAX_QPATH, separators made slashes.
fn com_filter_path(filter: &[u8], name: &[u8]) -> bool {
    let fix = |text: &[u8]| -> Bytes {
        truncated(text, MAX_QPATH)
            .iter()
            .map(|&byte| {
                if matches!(byte, b'\\' | b':') {
                    b'/'
                } else {
                    byte
                }
            })
            .collect()
    };
    com_filter(&fix(filter), &fix(name))
}

/// Cmd_TokenizeString from cmd.c.
fn tokenize(text: &[u8]) -> Vec<Bytes> {
    let mut tokens = Vec::new();
    let mut i = 0usize;
    let at = |i: usize| text.get(i).copied().unwrap_or(0);
    'outer: loop {
        if tokens.len() == MAX_STRING_TOKENS {
            return tokens;
        }
        loop {
            while at(i) != 0 && at(i) <= b' ' {
                i += 1;
            }
            if at(i) == 0 {
                return tokens;
            }
            if at(i) == b'/' && at(i + 1) == b'/' {
                return tokens;
            }
            if at(i) == b'/' && at(i + 1) == b'*' {
                while at(i) != 0 && !(at(i) == b'*' && at(i + 1) == b'/') {
                    i += 1;
                }
                if at(i) == 0 {
                    return tokens;
                }
                i += 2;
            } else {
                break;
            }
        }
        if at(i) == b'"' {
            i += 1;
            let start = i;
            while at(i) != 0 && at(i) != b'"' {
                i += 1;
            }
            tokens.push(text[start..i].to_vec());
            if at(i) == 0 {
                return tokens;
            }
            i += 1;
            continue 'outer;
        }
        let start = i;
        while at(i) > b' ' {
            if at(i) == b'"' || (at(i) == b'/' && matches!(at(i + 1), b'/' | b'*')) {
                break;
            }
            i += 1;
        }
        tokens.push(text[start..i].to_vec());
        if at(i) == 0 {
            return tokens;
        }
    }
}

/// FS_ReplaceSeparators: one slash where separators run
/// together, skipping the character after a removed one as
/// the C loop did.
fn replace_separators(path: &mut Bytes) {
    let mut last_was_sep = false;
    let mut i = 0;
    while i < path.len() {
        if matches!(path[i], b'/' | b'\\') {
            if !last_was_sep {
                path[i] = b'/';
                last_was_sep = true;
            } else {
                path.remove(i);
            }
        } else {
            last_was_sep = false;
        }
        i += 1;
    }
}

fn os_path(bytes: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(bytes))
}

/// Sys_FOpen: nothing for a directory.
fn sys_fopen(path: &[u8]) -> Option<File> {
    if std::fs::metadata(os_path(path)).is_ok_and(|meta| meta.is_dir()) {
        return None;
    }
    File::open(os_path(path)).ok()
}

fn read_dir_names(directory: &[u8]) -> Option<Vec<Bytes>> {
    let entries = std::fs::read_dir(os_path(directory)).ok()?;
    // readdir yields "." and ".." first; std::fs::read_dir does
    // not. Sys_ListFiles keeps them when listing directories,
    // and Sys_ListFilteredFiles keeps "/." and "/..", so they
    // count toward the list cap as they did in C.
    let mut names = vec![b".".to_vec(), b"..".to_vec()];
    names.extend(
        entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().as_bytes().to_vec()),
    );
    Some(names)
}

fn is_directory(path: &[u8]) -> Option<bool> {
    std::fs::metadata(os_path(path))
        .ok()
        .map(|meta| meta.is_dir())
}

/// Sys_ListFilteredFiles from sys_unix.c, as borrowed.
fn sys_list_filtered(basedir: &[u8], subdirs: &[u8], filter: &[u8], list: &mut Vec<Bytes>) {
    if list.len() >= MAX_FOUND_FILES - 1 || basedir.is_empty() {
        return;
    }
    let search = if subdirs.is_empty() {
        basedir.to_vec()
    } else {
        formatted([basedir, b"/", subdirs].concat(), MAX_OSPATH)
    };
    let Some(names) = read_dir_names(&search) else {
        return;
    };
    for name in names {
        let filename = formatted([&search[..], b"/", &name].concat(), MAX_OSPATH);
        let Some(directory) = is_directory(&filename) else {
            continue;
        };
        if directory && !stricmp(&name, b".") && !stricmp(&name, b"..") {
            let newsubdirs = if subdirs.is_empty() {
                formatted(name.clone(), MAX_OSPATH)
            } else {
                formatted([subdirs, b"/", &name].concat(), MAX_OSPATH)
            };
            sys_list_filtered(basedir, &newsubdirs, filter, list);
        }
        if list.len() >= MAX_FOUND_FILES - 1 {
            break;
        }
        let filename = formatted([subdirs, b"/", &name].concat(), MAX_OSPATH);
        if com_filter_path(filter, &filename) {
            list.push(filename);
        }
    }
}

/// Sys_ListFiles from sys_unix.c, as borrowed. None when
/// nothing is found, as C returned NULL.
fn sys_list_files(
    directory: &[u8],
    extension: Option<&[u8]>,
    filter: Option<&[u8]>,
    wantsubs: bool,
) -> Option<Vec<Bytes>> {
    if let Some(filter) = filter {
        let mut list = Vec::new();
        sys_list_filtered(directory, b"", filter, &mut list);
        return (!list.is_empty()).then_some(list);
    }
    if directory.is_empty() {
        return None;
    }
    let mut extension = extension.unwrap_or(b"");
    let mut dironly = wantsubs;
    if extension == b"/" {
        extension = b"";
        dironly = true;
    }
    let names = read_dir_names(directory)?;
    let mut list = Vec::new();
    for name in names {
        let search = formatted([directory, b"/", &name].concat(), MAX_OSPATH);
        let Some(directory_entry) = is_directory(&search) else {
            continue;
        };
        if dironly != directory_entry {
            continue;
        }
        if !extension.is_empty()
            && (name.len() < extension.len()
                || !stricmp(&name[name.len() - extension.len()..], extension))
        {
            continue;
        }
        if list.len() == MAX_FOUND_FILES - 1 {
            break;
        }
        list.push(name);
    }
    (!list.is_empty()).then_some(list)
}

/// Com_Error in host.c: the text driver.c catches.
struct HostError(Bytes);

#[derive(Clone)]
struct Cvar {
    name: Bytes,
    string: Bytes,
    integer: i32,
    modified: bool,
}

/// fsMount_t in files_rust.c: where a mount is on disk.
struct Mount {
    path: Bytes,
    pak_gamename: Bytes,
    pak_filename: Bytes,
    pak_basename: Bytes,
    handle: Option<Rc<RefCell<File>>>,
    checksum: u32,
}

enum PakFile {
    Shared(Rc<RefCell<File>>),
    Unique(File),
}

impl PakFile {
    /// fseek then fread, as FS_ReadPacked supplied a part.
    fn read_at(&mut self, offset: u32, out: &mut [u8]) -> usize {
        let mut read = |file: &mut File| -> usize {
            if file.seek(SeekFrom::Start(u64::from(offset))).is_err() {
                return 0;
            }
            let mut done = 0;
            while done < out.len() {
                match file.read(&mut out[done..]) {
                    Ok(0) | Err(_) => break,
                    Ok(count) => done += count,
                }
            }
            done
        };
        match self {
            PakFile::Shared(file) => read(&mut file.borrow_mut()),
            PakFile::Unique(file) => read(file),
        }
    }
}

enum HandleKind {
    Loose(File),
    Packed { file: Box<PackedFile>, pak: PakFile },
}

/// fileHandleData_t in files.c.
struct Handle {
    kind: HandleKind,
    unique: bool,
    file_size: i64,
    zip_len: i64,
    name: Bytes,
}

/// idt3_fs_found_t, with the kind of the lookup.
#[derive(Clone, Copy)]
struct Found {
    kind: u32, // 1 packed, 2 directory; 0 is nowhere, as None here
    next: usize,
    mount: u32,
    extent: Extent,
    size: u32,
}

struct Driver {
    fault: i32,
    out: Vec<u8>,
    printed: u64,
    verbose: bool,
    random_state: u32,
    section: Bytes,
    names: Vec<Bytes>,
    patterns: Vec<Bytes>,
    corpus: Bytes,
    cvars: Vec<Cvar>,
    commands: HashSet<Bytes>,
    tokens: Vec<Bytes>,
    vfs: Mounts,
    searchpaths: bool,
    mounts: Vec<Mount>,
    handles: Vec<Option<Handle>>,
    gamedir: Bytes,
    pack_files: i32,
    checksum_feed: i32,
    reordered: bool,
    num_server_paks: usize,
    last_valid_base: Bytes,
    last_valid_com_basegame: Bytes,
    last_valid_fs_basegame: Bytes,
    last_valid_game: Bytes,
    fully_initialized: bool,
    stub_started: bool,
}

impl Driver {
    fn stub(&self) -> bool {
        self.fault == 32
    }

    fn error(&self, text: Bytes) -> ! {
        std::panic::panic_any(HostError(truncated(&text, 1024)))
    }

    /// TRY in driver.c: a Com_Error becomes an ERROR case.
    fn attempt(&mut self, work: impl FnOnce(&mut Self)) {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(self)));
        if let Err(payload) = result {
            match payload.downcast::<HostError>() {
                Ok(error) => {
                    let mut line = b"ERROR ".to_vec();
                    line.extend_from_slice(&error.0);
                    self.case(&line);
                }
                Err(payload) => std::panic::resume_unwind(payload),
            }
        }
    }

    /// Host_Printed in driver.c.
    fn host_printed(&mut self, text: &[u8]) {
        if self.verbose {
            self.out.extend_from_slice(b"    | ");
            self.out.extend_from_slice(text);
        }
        self.printed = hash(self.printed, text);
    }

    /// Com_Printf and Com_DPrintf in host.c.
    fn com_printf(&mut self, text: &[u8]) {
        let text = truncated(text, MAX_PRINT_MSG);
        self.host_printed(&text);
    }

    /// CASE in driver.c.
    fn case(&mut self, line: &[u8]) {
        self.out.extend_from_slice(&self.section);
        self.out.push(b' ');
        self.out.extend_from_slice(line);
        self.out
            .extend_from_slice(format!(" printed {:016x}\n", self.printed).as_bytes());
        self.printed = HASH_START;
    }

    fn random(&mut self, limit: i32) -> i32 {
        self.random_state = self
            .random_state
            .wrapping_mul(1103515245)
            .wrapping_add(12345);
        ((self.random_state >> 8) % limit as u32) as i32
    }

    // Cvars, as host.c held them.
    fn cvar_get(&mut self, name: &[u8], value: &[u8]) -> usize {
        if let Some(at) = self.cvars.iter().position(|var| stricmp(&var.name, name)) {
            return at;
        }
        self.cvars.push(Cvar {
            name: name.to_vec(),
            string: value.to_vec(),
            integer: atoi(value),
            modified: false,
        });
        self.cvars.len() - 1
    }

    fn cvar_string(&mut self, name: &[u8]) -> Bytes {
        let at = self.cvar_get(name, b"");
        self.cvars[at].string.clone()
    }

    fn cvar_integer(&mut self, name: &[u8]) -> i32 {
        let at = self.cvar_get(name, b"");
        self.cvars[at].integer
    }

    fn cvar_set(&mut self, name: &[u8], value: &[u8]) {
        let at = self.cvar_get(name, value);
        if self.cvars[at].string != value {
            self.cvars[at].modified = true;
        }
        self.cvars[at].string = value.to_vec();
        self.cvars[at].integer = atoi(value);
    }

    fn cmd_tokenize(&mut self, text: &[u8]) {
        self.tokens = tokenize(text);
    }

    fn cmd_argv(&self, arg: usize) -> Bytes {
        self.tokens.get(arg).cloned().unwrap_or_default()
    }

    fn cmd_add_command(&mut self, name: &[u8]) {
        if !self.commands.insert(name.to_vec()) {
            let mut text = b"Cmd_AddCommand: ".to_vec();
            text.extend_from_slice(name);
            text.extend_from_slice(b" already defined\n");
            self.com_printf(&text);
        }
    }

    /// FS_BuildOSPath. An empty game is fs_gamedir.
    fn build_os_path(&self, base: &[u8], game: &[u8], qpath: &[u8]) -> Bytes {
        let game = if game.is_empty() {
            &self.gamedir[..]
        } else {
            game
        };
        let mut temp = formatted([b"/", game, b"/", qpath].concat(), MAX_OSPATH);
        replace_separators(&mut temp);
        formatted([base, &temp].concat(), MAX_OSPATH)
    }

    /// FS_BaseDir_BuildOSPath.
    fn base_dir_os_path(&self, base: &[u8], qpath: &[u8]) -> Bytes {
        let mut path = self.build_os_path(base, qpath, b"");
        path.pop();
        path
    }

    /// fs_pathVars: the path cvars in order, duplicates by
    /// value at FS_InitPathVars time left out. The values are
    /// read as they are now, as C held pointers to the cvars.
    fn path_vars(&mut self) -> Vec<(Bytes, Bytes)> {
        // Names in FS_InitPathVars order; fs_apppath is not
        // created on this platform.
        let names: [&[u8]; 7] = [
            b"fs_homeconfigpath",
            b"fs_homedatapath",
            b"fs_homestatepath",
            b"fs_basepath",
            b"fs_steampath",
            b"fs_gogpath",
            b"fs_microsoftstorepath",
        ];
        let mut vars: Vec<(Bytes, Bytes)> = Vec::new();
        for name in names {
            let value = self.cvar_string(name);
            if value.is_empty() || vars.iter().any(|(_, known)| stricmp(known, &value)) {
                continue;
            }
            vars.push((name.to_vec(), value));
        }
        vars
    }

    fn handle_for_file(&mut self) -> usize {
        for at in 1..MAX_FILE_HANDLES {
            if self.handles[at].is_none() {
                return at;
            }
        }
        self.error(b"FS_HandleForFile: none free".to_vec())
    }

    fn require_searchpaths(&self) {
        if !self.searchpaths {
            self.error(b"Filesystem call made without initialization".to_vec());
        }
    }

    /// idt3_rs_fs_clear with fault 18 around it.
    fn fs_clear(&mut self) {
        let feed = if self.fault == 18 {
            0
        } else {
            self.checksum_feed as u32
        };
        self.vfs.clear(feed);
    }

    fn query<'a>(&self, name: &'a [u8], rules: u32) -> Query<'a> {
        Query {
            name,
            restricted: rules & RESTRICTED != 0,
            packs: rules & NO_PACKS == 0,
            directories: true,
            demo: rules & DEMO != 0,
        }
    }

    fn found_of(candidate: Candidate, next: usize) -> Found {
        let nothing = Extent {
            header: 0,
            name_length: 0,
            method: 0,
            crc: 0,
            packed_size: 0,
            size: 0,
        };
        match candidate {
            Candidate::Packed(mount, extent) => Found {
                kind: 1,
                next,
                mount: mount.0,
                extent,
                size: extent.size,
            },
            Candidate::Directory(mount) => Found {
                kind: 2,
                next,
                mount: mount.0,
                extent: nothing,
                size: 0,
            },
        }
    }

    /// idt3_rs_fs_find with faults 1-4 around it.
    fn fs_find(&self, name: &[u8], mut rules: u32, from: usize) -> Option<Found> {
        if self.fault == 1 {
            rules &= !RESTRICTED;
        }
        if self.fault == 2 {
            rules &= !NO_PACKS;
        }
        if self.fault == 3 {
            rules &= !DEMO;
        }
        let real = |from: usize| {
            self.vfs
                .candidates(self.query(name, rules))
                .find(|(position, _)| *position >= from)
                .map(|(position, candidate)| Self::found_of(candidate, position + 1))
        };
        let found = real(from)?;
        if self.fault == 4 && found.kind == 1 {
            if let Some(other) = real(found.next) {
                if other.kind == 1 {
                    return Some(other);
                }
            }
        }
        Some(found)
    }

    /// idt3_rs_fs_find_in with fault 5 around it.
    fn fs_find_in(&self, mount: u32, name: &[u8], mut rules: u32) -> Option<Found> {
        if self.fault == 5 {
            rules &= !RESTRICTED;
        }
        self.vfs
            .candidate_in(MountId(mount), self.query(name, rules))
            .map(|candidate| Self::found_of(candidate, 0))
    }

    /// idt3_rs_fs_next_module with fault 6 around it.
    fn fs_next_module(&self, name: &[u8], failed: Option<u32>, from: usize) -> Option<Found> {
        if self.fault == 6 {
            if let Some(failed) = failed {
                // Allows an older pack of the same game directory.
                let mut found = self.fs_find(name, 0, from);
                while let Some(current) = found {
                    if from != 0 || current.mount == failed {
                        break;
                    }
                    found = self.fs_find(name, 0, current.next);
                }
                return match found {
                    Some(current) if from == 0 => self.fs_find(name, 0, current.next),
                    other => other,
                };
            }
        }
        self.vfs
            .next_module(name, failed.map(MountId), from)
            .map(|(position, candidate)| Self::found_of(candidate, position + 1))
    }

    /// idt3_rs_fs_mount_at with faults 24 and 25 around it:
    /// mount, is-pack, files, checksum, allowed.
    fn mount_at(&self, position: usize) -> Option<(u32, bool, u32, u32, bool)> {
        let summary = self.vfs.summaries().nth(position)?;
        let (mut files, checksum) = summary.pack.unwrap_or_default();
        let mut allowed = summary.allowed;
        if self.fault == 24 {
            allowed = !allowed;
        }
        if self.fault == 25 {
            files = files.wrapping_add(1);
        }
        Some((
            summary.id.0,
            summary.pack.is_some(),
            files,
            checksum,
            allowed,
        ))
    }

    /// FS_NextPack in files_rust.c.
    fn next_pack(&mut self, position: &mut usize) -> Option<usize> {
        while self.searchpaths {
            let at = *position;
            *position += 1;
            let (mount, is_pack, _, checksum, _) = self.mount_at(at)?;
            if is_pack {
                self.mounts[mount as usize].checksum = checksum;
                return Some(mount as usize);
            }
        }
        None
    }
}

impl Driver {
    fn is_hidden(&self, filename: &[u8]) -> bool {
        self.fully_initialized && contains(filename, b"q3key")
    }

    fn is_demo_ext(&mut self, filename: &[u8]) -> bool {
        let Some(dot) = filename.iter().rposition(|&byte| byte == b'.') else {
            return false;
        };
        if !stricmpn(&filename[dot + 1..], b"dm_", 3) {
            return false;
        }
        let protocol = atoi(&filename[dot + 4.min(filename.len() - dot)..]);
        protocol == 71 || protocol == 68 || [67, 66].contains(&protocol)
    }

    fn lookup_rules(&mut self, filename: &[u8], restricted: bool) -> u32 {
        let mut rules = 0;
        if restricted && self.num_server_paks > 0 {
            rules = RESTRICTED;
            if self.is_demo_ext(filename) {
                rules |= DEMO;
            }
        }
        rules
    }

    /// FS_OpenFound in files_rust.c. With no handle wanted,
    /// only tells whether it is there.
    fn open_found(
        &mut self,
        filename: &[u8],
        found: Found,
        want_handle: bool,
        unique: bool,
    ) -> (i64, usize) {
        let qpath: &[u8] = if matches!(filename.first(), Some(b'/') | Some(b'\\')) {
            &filename[1..]
        } else {
            filename
        };
        let handle = if want_handle {
            self.handle_for_file()
        } else {
            0
        };
        let mount = &self.mounts[found.mount as usize];
        let (mount_path, mount_game, pak_filename) = (
            mount.path.clone(),
            mount.pak_gamename.clone(),
            mount.pak_filename.clone(),
        );
        let debug = self.cvar_integer(b"fs_debug") != 0;
        let (len, kind) = if found.kind == 2 {
            let ospath = self.build_os_path(&mount_path, &mount_game, qpath);
            let Some(mut file) = sys_fopen(&ospath) else {
                return (if want_handle { -1 } else { 0 }, 0);
            };
            let len = file_length(&mut file);
            if !want_handle {
                return (if len != 0 { len } else { 1 }, 0);
            }
            if debug {
                let mut text = b"FS_FOpenFileRead: ".to_vec();
                text.extend_from_slice(qpath);
                text.extend_from_slice(b" (found in '");
                text.extend_from_slice(&mount_path);
                text.push(b'/');
                text.extend_from_slice(&mount_game);
                text.extend_from_slice(b"')\n");
                self.com_printf(&text);
            }
            (len, HandleKind::Loose(file))
        } else {
            let len = i64::from(found.size);
            if !want_handle {
                return (if len != 0 { len } else { 1 }, 0);
            }
            let pak = if unique {
                match sys_fopen(&pak_filename) {
                    Some(file) => PakFile::Unique(file),
                    None => {
                        let mut text = b"Couldn't open ".to_vec();
                        text.extend_from_slice(&pak_filename);
                        self.error(text)
                    }
                }
            } else {
                PakFile::Shared(
                    self.mounts[found.mount as usize]
                        .handle
                        .clone()
                        .expect("a pack mount has its file"),
                )
            };
            // idt3_rs_fs_open, with fault 8 naming another file.
            let name: &[u8] = if self.fault == 8 { b"a.cfg" } else { filename };
            let file = self.vfs.open(MountId(found.mount), found.extent, name);
            if debug {
                let mut text = b"FS_FOpenFileRead: ".to_vec();
                text.extend_from_slice(qpath);
                text.extend_from_slice(b" (found in '");
                text.extend_from_slice(&pak_filename);
                text.extend_from_slice(b"')\n");
                self.com_printf(&text);
            }
            (
                len,
                HandleKind::Packed {
                    file: Box::new(file),
                    pak,
                },
            )
        };
        self.handles[handle] = Some(Handle {
            kind,
            unique,
            file_size: 0,
            zip_len: if found.kind == 1 { len } else { 0 },
            name: truncated(qpath, MAX_ZPATH),
        });
        (len, handle)
    }

    /// FS_FOpenFileReadDir in files_rust.c. The mount is the
    /// search path FS_FindVM returned.
    fn fopen_read_dir(
        &mut self,
        filename: &[u8],
        mount: u32,
        want_handle: bool,
        unique: bool,
        unpure: bool,
    ) -> (i64, usize) {
        if self.stub() {
            return (if want_handle { -1 } else { 0 }, 0);
        }
        let found = if self.is_hidden(filename) {
            None
        } else {
            let rules = self.lookup_rules(filename, want_handle && !unpure);
            self.fs_find_in(mount, filename, rules)
        };
        match found {
            None => (if want_handle { -1 } else { 0 }, 0),
            Some(found) => self.open_found(filename, found, want_handle, unique),
        }
    }

    /// FS_FOpenFileRead in files_rust.c.
    fn fopen_read(&mut self, filename: &[u8], want_handle: bool, unique: bool) -> (i64, usize) {
        if self.stub() {
            return (if want_handle { -1 } else { 0 }, 0);
        }
        self.require_searchpaths();
        if !self.is_hidden(filename) {
            let mut rules = self.lookup_rules(filename, want_handle);
            if filename == b"autoexec.cfg" || filename == b"q3config.cfg" {
                rules |= NO_PACKS;
            }
            let mut from = 0;
            while let Some(found) = self.fs_find(filename, rules, from) {
                from = found.next;
                let (len, handle) = self.open_found(filename, found, want_handle, unique);
                if if want_handle { len >= 0 } else { len > 0 } {
                    return (len, handle);
                }
            }
        }
        (if want_handle { -1 } else { 0 }, 0)
    }

    /// FS_FindVM in files_rust.c: kind and the mount to
    /// continue from, with the found name for a library.
    fn find_vm(
        &mut self,
        start: Option<u32>,
        name: &[u8],
        enable_dll: bool,
    ) -> (i32, Option<u32>, Bytes) {
        if self.stub() {
            return (-1, start, Vec::new());
        }
        self.require_searchpaths();
        let qvm_name = formatted([b"vm/", name, b".qvm"].concat(), MAX_OSPATH);
        let mut from = 0;
        while let Some(found) = self.fs_next_module(&qvm_name, start, from) {
            from = found.next;
            if found.kind == 2 && enable_dll {
                for format in [b".wasm".as_slice(), b"wasm32.wasm".as_slice()] {
                    let dll_name = formatted([name, format].concat(), MAX_OSPATH);
                    let mount = &self.mounts[found.mount as usize];
                    let netpath = self.build_os_path(
                        &mount.path.clone(),
                        &mount.pak_gamename.clone(),
                        &dll_name,
                    );
                    if sys_fopen(&netpath).is_some() {
                        return (0, Some(found.mount), truncated(&netpath, MAX_OSPATH));
                    }
                }
            }
            if self.open_found(&qvm_name, found, false, false).0 > 0 {
                return (2, Some(found.mount), Vec::new());
            }
        }
        (-1, start, Vec::new())
    }

    /// FS_FileIsInPAK in files_rust.c, with fault 7 around
    /// the checksum.
    fn file_is_in_pak(&mut self, filename: &[u8]) -> (i32, Option<i32>) {
        if self.stub() {
            return (-1, None);
        }
        self.require_searchpaths();
        match self.vfs.pure_checksum_of(filename) {
            Some(checksum) => {
                let checksum = if self.fault == 7 {
                    checksum ^ 1
                } else {
                    checksum
                };
                (1, Some(checksum as i32))
            }
            None => (-1, None),
        }
    }

    /// FS_ReadPacked in files_rust.c, with faults 9 and 10
    /// around each read of the packed file.
    fn read_packed(handle: &mut Handle, out: &mut [u8], fault: i32) -> i32 {
        if out.is_empty() {
            return 0;
        }
        let HandleKind::Packed { file, pak } = &mut handle.kind else {
            unreachable!()
        };
        let mut total = 0;
        loop {
            let progress = file.read(&mut out[total..]);
            let progress = match progress {
                Ok(progress) => progress,
                Err(_) => {
                    if fault == 10 {
                        return total as i32;
                    }
                    out[total..].fill(0);
                    return -1;
                }
            };
            if fault == 9 && progress.written > 0 {
                out[total + progress.written - 1] ^= 1;
            }
            total += progress.written;
            let Some(needs) = progress.needs else {
                return total as i32;
            };
            let mut data = vec![0u8; needs.length as usize];
            let supplied = pak.read_at(needs.offset, &mut data);
            file.supply(&data[..supplied]);
        }
    }

    /// FS_Read in files.c.
    fn fs_read(&mut self, handle: usize, out: &mut [u8]) -> i32 {
        if self.stub() {
            return 0;
        }
        self.require_searchpaths();
        if handle == 0 {
            return 0;
        }
        let fault = self.fault;
        let Some(entry) = &mut self.handles[handle] else {
            // A closed handle: C read through a null FILE.
            return 0;
        };
        match &mut entry.kind {
            HandleKind::Loose(file) => {
                let mut done = 0;
                let mut tries = 0;
                while done < out.len() {
                    match file.read(&mut out[done..]) {
                        Ok(0) | Err(_) => {
                            if tries == 0 {
                                tries = 1;
                            } else {
                                return done as i32;
                            }
                        }
                        Ok(count) => done += count,
                    }
                }
                out.len() as i32
            }
            HandleKind::Packed { .. } => Self::read_packed(entry, out, fault),
        }
    }

    /// FS_FTell in files.c.
    fn fs_tell(&mut self, handle: usize) -> i32 {
        if self.stub() {
            return 0;
        }
        let fault = self.fault;
        match &mut self.handles[handle] {
            Some(entry) => match &mut entry.kind {
                HandleKind::Packed { file, .. } => {
                    (file.position() + u32::from(fault == 12)) as i32
                }
                HandleKind::Loose(file) => {
                    file.stream_position().map(|pos| pos as i32).unwrap_or(-1)
                }
            },
            None => 0,
        }
    }

    /// FS_Seek in files.c, with FS_SeekPacked of
    /// files_rust.c and faults 11 and 12 around it.
    fn fs_seek(&mut self, handle: usize, offset: i32, origin: i32) -> i32 {
        if self.stub() {
            return offset;
        }
        self.require_searchpaths();
        let fault = self.fault;
        let Some(entry) = &mut self.handles[handle] else {
            return -1;
        };
        match &mut entry.kind {
            HandleKind::Packed { file, .. } => {
                let target: i64 = match origin {
                    SEEK_END => entry.zip_len + i64::from(offset),
                    SEEK_CUR => {
                        i64::from(file.position() + u32::from(fault == 12)) + i64::from(offset)
                    }
                    _ => {
                        if origin != SEEK_SET && offset >= 0 {
                            self.error(b"Bad origin in FS_Seek".to_vec());
                        }
                        i64::from(offset)
                    }
                };
                let clamped = target.clamp(0, entry.zip_len) as u32;
                // idt3_rs_file_seek, with fault 11 past it.
                file.seek(clamped + u32::from(fault == 11));
                offset
            }
            HandleKind::Loose(file) => {
                let from = match origin {
                    SEEK_CUR => SeekFrom::Current(i64::from(offset)),
                    SEEK_END => SeekFrom::End(i64::from(offset)),
                    SEEK_SET => SeekFrom::Start(offset.max(0) as u64),
                    _ => self.error(b"Bad origin in FS_Seek".to_vec()),
                };
                if origin == SEEK_SET && offset < 0 {
                    return -1;
                }
                if file.seek(from).is_ok() { 0 } else { -1 }
            }
        }
    }

    /// FS_FCloseFile in files.c.
    fn fs_close(&mut self, handle: usize) {
        if self.stub() {
            return;
        }
        self.require_searchpaths();
        self.handles[handle] = None;
    }

    /// FS_FOpenFileByMode for reading, as driver.c used it.
    fn fopen_by_mode_read(&mut self, qpath: &[u8]) -> (i32, usize) {
        if self.stub() {
            return (0, 1);
        }
        let (len, handle) = self.fopen_read(qpath, true, true);
        if handle != 0 {
            self.handles[handle].as_mut().unwrap().file_size = len;
        }
        (len as i32, handle)
    }

    /// FS_ReadFileDir in files.c. The buffer, when wanted,
    /// holds the file and its terminating zero.
    fn read_file_dir(
        &mut self,
        qpath: &[u8],
        search: Option<u32>,
        unpure: bool,
        want_buffer: bool,
    ) -> (i64, Option<Bytes>) {
        if self.stub() {
            return (-1, None);
        }
        self.require_searchpaths();
        if qpath.is_empty() {
            self.error(b"FS_ReadFile with empty name".to_vec());
        }
        let (len, handle) = match search {
            None => self.fopen_read(qpath, true, false),
            Some(mount) => self.fopen_read_dir(qpath, mount, true, false, unpure),
        };
        if handle == 0 {
            return (-1, None);
        }
        if !want_buffer {
            self.fs_close(handle);
            return (len, None);
        }
        // Hunk_AllocateTempMemory fills with 0xff, so a short
        // read shows.
        let mut buffer = vec![0xff; len as usize + 1];
        self.fs_read(handle, &mut buffer[..len as usize]);
        buffer[len as usize] = 0;
        self.fs_close(handle);
        (len, Some(buffer))
    }

    fn read_file(&mut self, qpath: &[u8], want_buffer: bool) -> (i64, Option<Bytes>) {
        self.read_file_dir(qpath, None, false, want_buffer)
    }

    /// FS_FreeFile in files.c: only its errors show.
    fn free_file(&mut self, buffer: &Option<Bytes>) {
        if self.stub() {
            return;
        }
        self.require_searchpaths();
        if buffer.is_none() {
            self.error(b"FS_FreeFile( NULL )".to_vec());
        }
    }
}

fn file_length(file: &mut File) -> i64 {
    let pos = file.stream_position().unwrap_or(0);
    let end = file.seek(SeekFrom::End(0)).unwrap_or(0);
    let _ = file.seek(SeekFrom::Start(pos));
    end as i64
}

impl Driver {
    /// FS_LoadPack in files_rust.c.
    fn load_pack(&mut self, pak: &mut File) -> Option<(Pack, u32)> {
        let size = file_length(pak);
        if size <= 0 {
            return None;
        }
        let tail_size = size.min(vfs::TAIL as i64) as usize;
        let mut tail = vec![0u8; tail_size];
        pak.seek(SeekFrom::Start((size as usize - tail_size) as u64))
            .ok()?;
        pak.read_exact(&mut tail).ok()?;
        let directory: Directory = Directory::locate(&tail, size as u32)?;
        let mut records = vec![0u8; directory.length as usize];
        pak.seek(SeekFrom::Start(u64::from(directory.offset)))
            .ok()?;
        pak.read_exact(&mut records).ok()?;
        let files = directory.files;
        Some((Pack::new(&directory, &records, self.vfs.feed()), files))
    }

    /// FS_CompareZipChecksum in files_rust.c, with fault 19
    /// around whether the server expects the pack.
    fn compare_zip_checksum(&mut self, zipfile: &[u8]) -> bool {
        if self.stub() {
            return false;
        }
        let Some(mut pak) = sys_fopen(zipfile) else {
            return false;
        };
        match self.load_pack(&mut pak) {
            Some((pack, _)) => self.fault == 19 || self.vfs.is_server_pack(pack.checksum()),
            None => false,
        }
    }

    fn new_mount(&mut self, path: &[u8], gamedir: &[u8]) -> usize {
        if self.mounts.len() == MAX_SEARCH_PATHS {
            self.error(
                format!("FS_NewMount: more than {MAX_SEARCH_PATHS} packs and directories")
                    .into_bytes(),
            );
        }
        self.mounts.push(Mount {
            path: truncated(path, MAX_OSPATH),
            pak_gamename: truncated(gamedir, MAX_OSPATH),
            pak_filename: Vec::new(),
            pak_basename: Vec::new(),
            handle: None,
            checksum: 0,
        });
        self.mounts.len() - 1
    }

    /// FS_AddGameDirectory in files_rust.c.
    fn add_game_directory(&mut self, path: &[u8], dir: &[u8]) {
        for mount in &self.mounts {
            if mount.handle.is_none()
                && stricmp(&mount.path, path)
                && stricmp(&mount.pak_gamename, dir)
            {
                return;
            }
        }
        if !self.searchpaths {
            self.fs_clear();
        }
        self.gamedir = truncated(dir, MAX_OSPATH);
        let curpath = truncated(&self.base_dir_os_path(path, dir), MAX_OSPATH + 1);

        let names = sys_list_files(&curpath, Some(b".pk3"), None, false).unwrap_or_default();
        for name in &names {
            let filename = self.build_os_path(path, dir, name);
            let Some(mut handle) = sys_fopen(&filename) else {
                continue;
            };
            let Some((pack, files)) = self.load_pack(&mut handle) else {
                continue;
            };
            let at = self.new_mount(path, dir);
            self.mounts[at].handle = Some(Rc::new(RefCell::new(handle)));
            self.mounts[at].pak_filename = truncated(&filename, MAX_OSPATH);
            self.mounts[at].pak_basename = strip_extension(name, MAX_OSPATH);
            // idt3_rs_fs_mount_pack, with fault 17 naming
            // another file so the order must not come from here.
            let file: &[u8] = if self.fault == 17 { b"x.pk3" } else { name };
            self.vfs.mount_pack(MountId(at as u32), dir, file, pack);
            self.pack_files += files as i32;
        }

        if self.num_server_paks == 0 {
            let names = sys_list_files(&curpath, Some(b"/"), None, false).unwrap_or_default();
            for name in &names {
                if is_ext(name, b".pk3dir") {
                    let at = self.new_mount(&curpath, name);
                    self.vfs.mount_unpacked(MountId(at as u32), name);
                }
            }
        }

        let at = self.new_mount(path, dir);
        self.vfs.mount_game(MountId(at as u32));
        self.searchpaths = true;
    }

    fn add_game_directories(&mut self, dir: &[u8]) {
        let vars = self.path_vars();
        for (_, path) in vars.iter().rev() {
            self.add_game_directory(path, dir);
        }
    }

    /// FS_Unmount in files_rust.c.
    fn unmount(&mut self) {
        for at in 1..MAX_FILE_HANDLES {
            let close = matches!(
                &self.handles[at],
                Some(Handle {
                    kind: HandleKind::Packed { .. },
                    unique: false,
                    ..
                })
            );
            if close {
                self.fs_close(at);
            }
        }
        self.mounts.clear();
        if self.searchpaths {
            self.fs_clear();
        }
    }

    /// FS_Shutdown in files.c.
    fn shutdown(&mut self) {
        if self.stub() {
            return;
        }
        for at in 0..MAX_FILE_HANDLES {
            if self.handles[at]
                .as_ref()
                .is_some_and(|handle| handle.file_size != 0)
            {
                self.fs_close(at);
            }
        }
        self.unmount();
        self.searchpaths = false;
        for name in [b"path".as_slice(), b"dir", b"fdir", b"touchFile", b"which"] {
            self.commands.remove(name);
        }
    }

    fn initialized(&self) -> bool {
        if self.stub() {
            self.stub_started
        } else {
            self.searchpaths
        }
    }

    /// FS_CreatePath in files.c. Sys_Mkdir in host.c always
    /// succeeds and creates nothing.
    fn create_path(&mut self, ospath: &[u8]) {
        if ospath.is_empty() {
            return;
        }
        if contains(ospath, b"..") || contains(ospath, b"::") {
            let mut text = b"WARNING: refusing to create relative path \"".to_vec();
            text.extend_from_slice(ospath);
            text.extend_from_slice(b"\"\n");
            self.com_printf(&text);
        }
    }

    /// FS_ListFilteredFiles in files_rust.c, with faults
    /// 13-16 around the listing.
    fn list_filtered_files(
        &mut self,
        path: &[u8],
        extension: Option<&[u8]>,
        filter: Option<&[u8]>,
        strip: bool,
        loose: bool,
    ) -> Option<Vec<Bytes>> {
        if self.stub() {
            return None;
        }
        self.require_searchpaths();
        let extension = extension.unwrap_or(b"");
        let text = filter.unwrap_or(extension);
        let relative = if self.fault == 13 { !strip } else { strip };
        let loose_files = if self.fault == 14 { !loose } else { loose };
        let mut listing = if filter.is_some() {
            Listing::of_pattern(path, text, relative, loose_files)
        } else {
            Listing::of_directory(path, text, relative, loose_files)
        };
        // idt3_rs_fs_list, with fault 15 ending it at once.
        while self.fault != 15 {
            let Some(MountId(mount)) = self.vfs.collect(&mut listing) else {
                break;
            };
            let dir = &self.mounts[mount as usize];
            let directory = self.build_os_path(&dir.path.clone(), &dir.pak_gamename.clone(), path);
            let sys_files =
                sys_list_files(&directory, Some(extension), filter, false).unwrap_or_default();
            for name in &sys_files {
                listing.add(name);
            }
        }
        let mut names: Vec<Bytes> = listing.names().iter().map(|name| name.to_vec()).collect();
        // idt3_rs_list_name, with fault 16 reading backwards.
        if self.fault == 16 {
            names.reverse();
        }
        // Names were cut to MAX_OSPATH on the way to C.
        for name in &mut names {
            *name = truncated(name, MAX_OSPATH);
        }
        (!names.is_empty()).then_some(names)
    }

    fn list_files(&mut self, path: &[u8], extension: &[u8]) -> Option<Vec<Bytes>> {
        self.list_filtered_files(path, Some(extension), None, true, false)
    }

    /// FS_GetFileList in files.c, into a buffer of `bufsize`.
    fn get_file_list(&mut self, path: &[u8], extension: &[u8], buffer: &mut [u8]) -> i32 {
        if self.stub() {
            return 0;
        }
        if !buffer.is_empty() {
            buffer[0] = 0;
        }
        if stricmp(path, b"$modlist") {
            return self.get_mod_list(buffer);
        }
        let files = self.list_files(path, extension).unwrap_or_default();
        let mut total = 0usize;
        let mut count = files.len();
        for (i, name) in files.iter().enumerate() {
            let length = name.len() + 1;
            if total + length + 1 < buffer.len() {
                buffer[total..total + name.len()].copy_from_slice(name);
                buffer[total + name.len()] = 0;
                total += length;
            } else {
                count = i;
                break;
            }
        }
        count as i32
    }

    /// FS_BaseDir_FOpenFileRead in files.c, for mod
    /// descriptions.
    fn base_dir_fopen_read(&mut self, filename: &[u8]) -> (i64, usize) {
        self.require_searchpaths();
        let handle = self.handle_for_file();
        let debug = self.cvar_integer(b"fs_debug") != 0;
        for (name, path) in self.path_vars() {
            let ospath = self.base_dir_os_path(&path, filename);
            if debug {
                let mut text = b"FS_BaseDir_FOpenFileRead (".to_vec();
                text.extend_from_slice(&name);
                text.extend_from_slice(b"): ");
                text.extend_from_slice(&ospath);
                text.push(b'\n');
                self.com_printf(&text);
            }
            if let Some(mut file) = sys_fopen(&ospath) {
                let len = file_length(&mut file);
                self.handles[handle] = Some(Handle {
                    kind: HandleKind::Loose(file),
                    unique: false,
                    file_size: 0,
                    zip_len: 0,
                    name: truncated(filename, MAX_ZPATH),
                });
                return (len, handle);
            }
        }
        (-1, 0)
    }

    /// FS_GetModDescription in files.c.
    fn get_mod_description(&mut self, mod_dir: &[u8]) -> Bytes {
        let desc_path = formatted([mod_dir, b"/description.txt"].concat(), MAX_QPATH);
        let (len, handle) = self.base_dir_fopen_read(&desc_path);
        let description = if len > 0 {
            let mut buffer = vec![0u8; MAX_OSPATH];
            let read = match &mut self.handles[handle] {
                Some(entry) => match &mut entry.kind {
                    HandleKind::Loose(file) => file.read(&mut buffer).unwrap_or(0),
                    HandleKind::Packed { .. } => 0,
                },
                None => 0,
            };
            buffer.truncate(read);
            buffer
        } else {
            truncated(mod_dir, MAX_OSPATH)
        };
        if handle != 0 {
            self.fs_close(handle);
        }
        description
    }

    /// FS_GetModList in files.c.
    fn get_mod_list(&mut self, buffer: &mut [u8]) -> i32 {
        if !buffer.is_empty() {
            buffer[0] = 0;
        }
        let vars = self.path_vars();
        let mut potential: Vec<Bytes> = Vec::new();
        for (_, path) in &vars {
            if let Some(names) = sys_list_files(path, None, None, true) {
                potential.extend(names);
            }
        }
        let basegame = self.cvar_string(b"com_basegame");
        let mut mods = 0;
        let mut total = 0usize;
        for i in 0..potential.len() {
            let name = potential[i].clone();
            let duplicate = potential[..i].iter().any(|known| stricmp(known, &name));
            if duplicate || stricmp(&name, &basegame) || name.first() == Some(&b'.') {
                continue;
            }
            let mut valid = false;
            for (_, path) in &vars {
                let dir = self.base_dir_os_path(path, &name);
                let paks =
                    sys_list_files(&dir, Some(b".pk3"), None, false).map_or(0, |names| names.len());
                let dirs = sys_list_files(&dir, Some(b"/"), None, false).unwrap_or_default();
                let pakdirs = dirs.iter().filter(|dir| is_ext(dir, b".pk3dir")).count();
                if paks > 0 || pakdirs > 0 {
                    valid = true;
                    break;
                }
            }
            if !valid {
                continue;
            }
            let description = self.get_mod_description(&name);
            let length = name.len() + 1 + description.len() + 1;
            if total + length + 1 < buffer.len() {
                buffer[total..total + name.len()].copy_from_slice(&name);
                buffer[total + name.len()] = 0;
                let at = total + name.len() + 1;
                buffer[at..at + description.len()].copy_from_slice(&description);
                buffer[at + description.len()] = 0;
                total += length;
                mods += 1;
            } else {
                break;
            }
        }
        mods
    }

    /// FS_Path_f in files_rust.c.
    fn path_f(&mut self) {
        if self.stub() {
            return;
        }
        self.com_printf(b"We are looking in the current search path:\n");
        let mut position = 0;
        while self.searchpaths {
            let Some((mount, is_pack, files, _, allowed)) = self.mount_at(position) else {
                break;
            };
            position += 1;
            let mount = &self.mounts[mount as usize];
            if !is_pack {
                let mut text = mount.path.clone();
                text.push(b'/');
                text.extend_from_slice(&mount.pak_gamename);
                text.push(b'\n');
                self.com_printf(&text);
                continue;
            }
            let mut text = mount.pak_filename.clone();
            text.extend_from_slice(format!(" ({files} files)\n").as_bytes());
            self.com_printf(&text);
            if self.num_server_paks > 0 {
                self.com_printf(if allowed {
                    b"    on the pure list\n"
                } else {
                    b"    not on the pure list\n"
                });
            }
        }
        self.com_printf(b"\n");
        for at in 1..MAX_FILE_HANDLES {
            if let Some(handle) = &self.handles[at] {
                let mut text = format!("handle {at}: ").into_bytes();
                text.extend_from_slice(&handle.name);
                text.push(b'\n');
                self.com_printf(&text);
            }
        }
    }

    /// FS_Which in files_rust.c.
    fn which(&mut self, filename: &[u8], mount: u32) -> bool {
        if self.stub() {
            return false;
        }
        if self.fopen_read_dir(filename, mount, false, false, false).0 <= 0 {
            return false;
        }
        let mount = &self.mounts[mount as usize];
        let mut text = b"File \"".to_vec();
        text.extend_from_slice(filename);
        if mount.handle.is_some() {
            text.extend_from_slice(b"\" found in \"");
            text.extend_from_slice(&mount.pak_filename.clone());
        } else {
            text.extend_from_slice(b"\" found at \"");
            let at = self.base_dir_os_path(&mount.path.clone(), &mount.pak_gamename.clone());
            text.extend_from_slice(&at);
        }
        text.extend_from_slice(b"\"\n");
        self.com_printf(&text);
        true
    }

    /// FS_Which_f in files_rust.c.
    fn which_f(&mut self) {
        if self.stub() {
            return;
        }
        let filename = self.cmd_argv(1);
        if filename.is_empty() {
            self.com_printf(b"Usage: which <file>\n");
            return;
        }
        let filename: &[u8] = if matches!(filename.first(), Some(b'/') | Some(b'\\')) {
            &filename[1..]
        } else {
            &filename
        };
        let filename = filename.to_vec();
        let mut position = 0;
        while let Some((mount, ..)) = self.mount_at(position) {
            position += 1;
            if self.which(&filename, mount) {
                return;
            }
        }
        let mut text = b"File not found: \"".to_vec();
        text.extend_from_slice(&filename);
        text.extend_from_slice(b"\"\n");
        self.com_printf(&text);
    }
}

impl Driver {
    /// idt3_rs_fs_describe with faults 26-31 around it, one
    /// for each text.
    fn describe(&mut self, what: u32) -> Bytes {
        if self.stub() {
            return Vec::new();
        }
        let basegame = self.cvar_string(b"com_basegame");
        let text = match what {
            LOADED_CHECKSUMS => self.vfs.loaded_checksums(),
            LOADED_PURE_CHECKSUMS => self.vfs.loaded_pure_checksums(),
            LOADED_NAMES => self.vfs.loaded_names(),
            NEEDED_CHECKSUMS => self.vfs.needed_checksums(&basegame),
            NEEDED_NAMES => self.vfs.needed_names(&basegame),
            _ => self.vfs.proof(),
        };
        let mut text = truncated(&text, BIG_INFO_STRING);
        if self.fault == 26 + what as i32 && text.len() >= 2 {
            let at = text.len() - 2;
            text[at] ^= 1;
        }
        text
    }

    /// FS_ClearPakReferences in files_rust.c, with fault 20
    /// skipping it.
    fn clear_pak_references(&mut self, flags: i32) {
        if self.stub() || self.fault == 20 {
            return;
        }
        let kinds = if flags != 0 { flags as u32 } else { u32::MAX };
        self.vfs
            .forget_references(vfs::References::from_bits(kinds as u8));
    }

    fn tokenize_checksums(&mut self, sums: &[u8]) -> Vec<u32> {
        self.cmd_tokenize(sums);
        self.tokens.iter().map(|token| atoi(token) as u32).collect()
    }

    /// FS_PureServerSetLoadedPaks in files_rust.c, with
    /// fault 21 around the allowed checksums.
    fn pure_set_loaded(&mut self, pak_sums: &[u8]) {
        if self.stub() {
            return;
        }
        let sums = self.tokenize_checksums(pak_sums);
        self.num_server_paks = sums.len();
        let count = if self.fault == 21 && sums.len() > 1 {
            sums.len() - 1
        } else {
            sums.len()
        };
        self.vfs.set_allowed(sums[..count].to_vec());
        if self.num_server_paks > 0 {
            self.com_printf(b"Connected to a pure server.\n");
        } else if self.reordered {
            self.com_printf(b"FS search reorder is required\n");
            let feed = self.checksum_feed;
            self.restart(feed);
        }
    }

    /// FS_PureServerSetReferencedPaks in files_rust.c.
    fn pure_set_referenced(&mut self, pak_sums: &[u8], pak_names: &[u8]) {
        if self.stub() {
            return;
        }
        let sums = self.tokenize_checksums(pak_sums);
        self.cmd_tokenize(pak_names);
        let count = sums.len().min(self.tokens.len());
        let packs = (0..count)
            .map(|i| vfs::ServerPack {
                name: self.tokens[i].clone(),
                checksum: sums[i],
            })
            .collect();
        self.vfs.set_server_packs(packs);
    }

    /// idt3_rs_fs_server_pack with fault 23 around it:
    /// status, name, checksum.
    fn server_pack(&self, position: usize) -> Option<(i32, Bytes, u32)> {
        let pack = self.vfs.server_packs().get(position)?;
        let status = if self.vfs.has_pack(pack.checksum) {
            1
        } else {
            2
        };
        let status = if self.fault == 23 { 1 } else { status };
        Some((
            status,
            truncated(&pack.name, MAX_STRING_CHARS),
            pack.checksum,
        ))
    }

    fn id_pak(&self, pak: &[u8], base: &[u8], num_paks: i32) -> bool {
        for i in 0..NUM_ID_PAKS {
            let mut name = base.to_vec();
            name.extend_from_slice(format!("/pak{i}").as_bytes());
            if !filename_differs(pak, &name) {
                return i < num_paks;
            }
        }
        false
    }

    /// FS_ComparePaks in files_rust.c, into a buffer of
    /// `len` that starts as driver.c left it.
    fn compare_paks(&mut self, needed: &mut Bytes, len: usize, dlstring: bool) -> bool {
        if self.stub() {
            return false;
        }
        let mut position = 0;
        while let Some((status, name, checksum)) = self.server_pack(position) {
            if position == 0 {
                needed.clear();
            }
            position += 1;
            if self.id_pak(&name, BASEGAME, NUM_ID_PAKS) || self.id_pak(&name, BASETA, NUM_TA_PAKS)
            {
                continue;
            }
            if contains(&name, b"../") || contains(&name, b"..\\") {
                let mut text = b"WARNING: Invalid download name ".to_vec();
                text.extend_from_slice(&name);
                text.push(b'\n');
                self.com_printf(&text);
                continue;
            }
            if status == 1 || name.is_empty() {
                continue;
            }
            let homedata = self.cvar_string(b"fs_homedatapath");
            let mut file = name.clone();
            file.extend_from_slice(b".pk3");
            let taken = sys_fopen(&self.base_dir_os_path(&homedata, &file)).is_some();
            // Q_strcat into the buffer: what fits, cut there.
            let cat = |needed: &mut Bytes, text: &[u8]| {
                let room = len.saturating_sub(1).saturating_sub(needed.len());
                needed.extend_from_slice(&text[..text.len().min(room)]);
            };
            if !dlstring {
                cat(needed, &name);
                cat(needed, b".pk3");
                if taken {
                    cat(needed, b" (local file exists with wrong checksum)");
                }
                cat(needed, b"\n");
                continue;
            }
            let end = needed.len();
            cat(needed, b"@");
            cat(needed, &name);
            cat(needed, b".pk3");
            if taken {
                let st = formatted(
                    [name.clone(), format!(".{checksum:08x}.pk3").into_bytes()].concat(),
                    MAX_ZPATH,
                );
                cat(needed, b"@");
                cat(needed, &st);
            } else {
                cat(needed, b"@");
                cat(needed, &name);
                cat(needed, b".pk3");
            }
            if needed.len() >= len - 1 {
                needed.truncate(end);
                break;
            }
        }
        self.server_pack(0).is_some() && !needed.is_empty()
    }

    /// FS_ReorderPurePaks in files_rust.c, with fault 22
    /// claiming the order followed.
    fn reorder_pure_paks(&mut self) {
        let followed = if self.fault == 22 {
            true
        } else {
            self.vfs.follow_server_order()
        };
        self.reordered = self.num_server_paks > 0 && followed;
    }

    fn invalid_game_dir(&self, gamedir: &[u8]) -> bool {
        gamedir == b"." || gamedir == b".." || contains(gamedir, b"/") || contains(gamedir, b"\\")
    }

    /// FS_Startup in files.c.
    fn startup(&mut self, game_name: &[u8]) {
        let homepath = self.cvar_string(b"fs_homepath");
        let (config, data, state) = if !homepath.is_empty() {
            (homepath.clone(), homepath.clone(), homepath)
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };
        self.com_printf(b"----- FS_Startup -----\n");
        self.pack_files = 0;
        self.cvar_get(b"fs_debug", b"0");
        self.cvar_get(b"fs_basepath", b"");
        self.cvar_get(b"fs_basegame", b"");
        self.cvar_get(b"fs_homeconfigpath", &config);
        self.cvar_get(b"fs_homedatapath", &data);
        self.cvar_get(b"fs_homestatepath", &state);
        self.cvar_get(b"fs_game", b"");
        self.cvar_get(b"fs_steampath", b"");
        self.cvar_get(b"fs_gogpath", b"");
        self.cvar_get(b"fs_microsoftstorepath", b"");

        if game_name.is_empty() {
            self.cvar_set(b"com_basegame", b"");
        }
        let game = self.cvar_string(b"fs_game");
        if !filename_differs(&game, game_name) {
            self.cvar_set(b"fs_game", b"");
        }
        for (what, dir) in [
            (b"com_basegame".as_slice(), game_name.to_vec()),
            (b"fs_basegame".as_slice(), self.cvar_string(b"fs_basegame")),
            (b"fs_game".as_slice(), self.cvar_string(b"fs_game")),
        ] {
            if self.invalid_game_dir(&dir) {
                let mut text = b"Invalid ".to_vec();
                text.extend_from_slice(what);
                text.extend_from_slice(b" '");
                text.extend_from_slice(&dir);
                text.push(b'\'');
                self.error(text);
            }
        }
        for name in [
            b"fs_homeconfigpath".as_slice(),
            b"fs_homedatapath",
            b"fs_homestatepath",
        ] {
            let path = self.cvar_string(name);
            self.create_path(&path);
        }
        self.add_game_directories(game_name);
        let basegame = self.cvar_string(b"fs_basegame");
        if !basegame.is_empty() && !stricmp(&basegame, game_name) {
            self.add_game_directories(&basegame);
        }
        let game = self.cvar_string(b"fs_game");
        if !game.is_empty() && !stricmp(&game, game_name) {
            self.add_game_directories(&game);
        }
        for name in [b"path".as_slice(), b"dir", b"fdir", b"touchFile", b"which"] {
            self.cmd_add_command(name);
        }
        self.reorder_pure_paks();
        self.path_f();
        let at = self.cvar_get(b"fs_game", b"");
        self.cvars[at].modified = false;
        self.com_printf(b"----------------------\n");
        self.com_printf(format!("{} files in pk3 files\n", self.pack_files).as_bytes());
    }

    /// FS_CheckPak0 in files.c.
    fn check_pak0(&mut self) {
        let mut found_demo = false;
        let mut found_pak: u32 = 0;
        let mut found_ta: u32 = 0;
        let mut position = 0;
        while let Some(at) = self.next_pack(&mut position) {
            let mount = &self.mounts[at];
            let (basename, gamename, filename, checksum) = (
                mount.pak_basename.clone(),
                mount.pak_gamename.clone(),
                mount.pak_filename.clone(),
                mount.checksum,
            );
            let pak_digit = |basename: &[u8], most: u8| {
                basename.len() == 4
                    && stricmpn(basename, b"pak", 3)
                    && (b'0'..=b'0' + most - 1).contains(&basename[3])
            };
            if stricmpn(&gamename, b"demoq3", MAX_OSPATH)
                && stricmpn(&basename, b"pak0", MAX_OSPATH)
            {
                if checksum == DEMO_PAK0_CHECKSUM {
                    found_demo = true;
                }
            } else if stricmpn(&gamename, BASEGAME, MAX_OSPATH)
                && pak_digit(&basename, NUM_ID_PAKS as u8)
            {
                let digit = basename[3] - b'0';
                if checksum != PAK_CHECKSUMS[digit as usize] {
                    let warning = if digit == 0 {
                        format!(
                            "\n\n**************************************************\nWARNING: baseq3/pak0.pk3 is present but its checksum ({checksum})\nis not correct. Please re-copy pak0.pk3 from your\nlegitimate Q3 CDROM.\n**************************************************\n\n\n"
                        )
                    } else {
                        format!(
                            "\n\n**************************************************\nWARNING: baseq3/pak{digit}.pk3 is present but its checksum ({checksum})\nis not correct. Please re-install the point release\n**************************************************\n\n\n"
                        )
                    };
                    self.com_printf(warning.as_bytes());
                }
                found_pak |= 1 << digit;
            } else if stricmpn(&gamename, BASETA, MAX_OSPATH)
                && pak_digit(&basename, NUM_TA_PAKS as u8)
            {
                let digit = basename[3] - b'0';
                if checksum != MISSIONPAK_CHECKSUMS[digit as usize] {
                    self.com_printf(
                        format!(
                            "\n\n**************************************************\nWARNING: missionpack/pak{digit}.pk3 is present but its checksum ({checksum})\nis not correct. Please re-install Team Arena\n**************************************************\n\n\n"
                        )
                        .as_bytes(),
                    );
                }
                found_ta |= 1 << digit;
            } else {
                for (index, known) in PAK_CHECKSUMS.iter().enumerate() {
                    if checksum == *known {
                        let mut text =
                            b"\n\n**************************************************\nWARNING: "
                                .to_vec();
                        text.extend_from_slice(&filename);
                        text.extend_from_slice(
                            format!(
                                " is renamed pak file baseq3/pak{index}.pk3\nRunning in standalone mode won't work\nPlease rename, or remove this file\n**************************************************\n\n\n"
                            )
                            .as_bytes(),
                        );
                        self.com_printf(&text);
                        found_pak |= 0x80000000;
                    }
                }
                for (index, known) in MISSIONPAK_CHECKSUMS.iter().enumerate() {
                    if checksum == *known {
                        let mut text =
                            b"\n\n**************************************************\nWARNING: "
                                .to_vec();
                        text.extend_from_slice(&filename);
                        text.extend_from_slice(
                            format!(
                                " is renamed pak file missionpack/pak{index}.pk3\nRunning in standalone mode won't work\nPlease rename, or remove this file\n**************************************************\n\n\n"
                            )
                            .as_bytes(),
                        );
                        self.com_printf(&text);
                        found_ta |= 0x80000000;
                    }
                }
            }
        }
        let basegame = self.cvar_string(b"com_basegame");
        if found_pak == 0 && found_ta == 0 && !stricmp(&basegame, BASEGAME) {
            self.cvar_set(b"com_standalone", b"1");
        } else {
            self.cvar_set(b"com_standalone", b"0");
        }
        if self.cvar_integer(b"com_standalone") == 0 && found_pak & 1 == 0 && found_demo {
            self.com_printf(b"\n\n**************************************************\nWARNING: It looks like you're using pak0.pk3\nfrom the demo. This may work fine, but it is not\nguaranteed or supported.\n**************************************************\n\n\n");
            found_pak |= 1;
        }
        let install_home = std::env::var_os("FLATPAK_ID").is_some_and(|value| !value.is_empty());
        let install_path = if install_home {
            self.cvar_string(b"fs_homedatapath")
        } else {
            self.cvar_string(b"fs_basepath")
        };
        if self.cvar_integer(b"com_standalone") == 0
            && found_pak & ((1 << NUM_ID_PAKS) - 1) != (1 << NUM_ID_PAKS) - 1
        {
            let mut text = b"Quake 3 data files are missing. Please copy".to_vec();
            text.extend_from_slice(&append_pak_list(found_pak, NUM_ID_PAKS));
            text.extend_from_slice(
                b" from the \"baseq3\" directory in your Quake 3 install or CD-ROM to:\n\n",
            );
            text.extend_from_slice(&install_path);
            text.extend_from_slice(b"/baseq3/\n\nQuake 3 must be purchased to legitimately obtain pak0. Quake 3 1.32 point release files (pak1 through pak8) are freely available. For details see:\n\nhttps://buy.ioquake3.org\n\n");
            text.extend_from_slice(if install_home {
                b"Also check that every file in the \"baseq3\" directory is present and readable".as_slice()
            } else {
                b"Also check that your ioq3 executable is in the correct place and that every file in the \"baseq3\" directory is present and readable".as_slice()
            });
            self.error(text);
        }
        let game = self.cvar_string(b"fs_game");
        let fs_basegame = self.cvar_string(b"fs_basegame");
        if self.cvar_integer(b"com_standalone") == 0
            && found_ta & ((1 << NUM_TA_PAKS) - 1) != (1 << NUM_TA_PAKS) - 1
            && (stricmp(&game, BASETA) || stricmp(&fs_basegame, BASETA))
        {
            let mut text = b"Quake 3 Team Arena data files are missing. Please copy".to_vec();
            text.extend_from_slice(&append_pak_list(found_ta, NUM_TA_PAKS));
            text.extend_from_slice(b" from the \"missionpack\" directory in your Quake 3 Team Arena install or CD-ROM to:\n\n");
            text.extend_from_slice(&install_path);
            text.extend_from_slice(b"/missionpack/\n\nQuake 3 Team Arena must be purchased to legitimately obtain pak0. Quake 3 Team Arena point release files (pak1 through pak3) are freely available. For details see:\n\nhttps://buy.ioquake3.org\n\n");
            text.extend_from_slice(if install_home {
                b"Also check that every file in the \"missionpack\" directory is present and readable".as_slice()
            } else {
                b"Also check that your ioq3 executable is in the correct place and that every file in the \"missionpack\" directory is present and readable".as_slice()
            });
            self.error(text);
        }
    }

    fn save_last_valid(&mut self) {
        self.last_valid_base = truncated(&self.cvar_string(b"fs_basepath"), MAX_OSPATH);
        self.last_valid_com_basegame = truncated(&self.cvar_string(b"com_basegame"), MAX_OSPATH);
        self.last_valid_fs_basegame = truncated(&self.cvar_string(b"fs_basegame"), MAX_OSPATH);
        self.last_valid_game = truncated(&self.cvar_string(b"fs_game"), MAX_OSPATH);
    }

    /// FS_InitFilesystem in files.c.
    fn init_filesystem(&mut self) {
        if self.stub() {
            self.stub_started = true;
            return;
        }
        let game = self.cvar_string(b"fs_game");
        let basegame = self.cvar_string(b"com_basegame");
        if !filename_differs(&game, &basegame) {
            self.cvar_set(b"fs_game", b"");
        }
        let basegame = self.cvar_string(b"com_basegame");
        self.startup(&basegame);
        self.check_pak0();
        if self.read_file(b"default.cfg", false).0 <= 0 {
            self.error(b"Couldn't load default.cfg".to_vec());
        }
        self.save_last_valid();
    }

    /// FS_Restart in files.c.
    fn restart(&mut self, checksum_feed: i32) {
        if self.stub() {
            return;
        }
        self.shutdown();
        self.checksum_feed = checksum_feed;
        self.clear_pak_references(0);
        let basegame = self.cvar_string(b"com_basegame");
        self.startup(&basegame);
        self.check_pak0();
        if self.read_file(b"default.cfg", false).0 <= 0 {
            if !self.last_valid_base.is_empty() {
                self.pure_set_loaded(b"");
                let (base, com_basegame, fs_basegame, game) = (
                    self.last_valid_base.clone(),
                    self.last_valid_com_basegame.clone(),
                    self.last_valid_fs_basegame.clone(),
                    self.last_valid_game.clone(),
                );
                self.cvar_set(b"fs_basepath", &base);
                self.cvar_set(b"com_basegame", &com_basegame);
                self.cvar_set(b"fs_basegame", &fs_basegame);
                self.cvar_set(b"fs_game", &game);
                self.last_valid_base.clear();
                self.last_valid_com_basegame.clear();
                self.last_valid_fs_basegame.clear();
                self.last_valid_game.clear();
                self.restart(checksum_feed);
                self.error(b"Invalid game folder".to_vec());
            }
            self.error(b"Couldn't load default.cfg".to_vec());
        }
        self.save_last_valid();
    }

    /// FS_ConditionalRestart in files.c.
    fn conditional_restart(&mut self, checksum_feed: i32) -> bool {
        if self.stub() {
            return false;
        }
        let at = self.cvar_get(b"fs_game", b"");
        if self.cvars[at].modified {
            let game = self.cvars[at].string.clone();
            let basegame = self.cvar_string(b"com_basegame");
            if filename_differs(&self.last_valid_game.clone(), &game)
                && (!self.last_valid_game.is_empty() || filename_differs(&game, &basegame))
                && (!game.is_empty() || filename_differs(&self.last_valid_game.clone(), &basegame))
            {
                self.restart(checksum_feed);
                return true;
            }
            let at = self.cvar_get(b"fs_game", b"");
            self.cvars[at].modified = false;
        }
        if checksum_feed != self.checksum_feed {
            self.restart(checksum_feed);
        } else if self.num_server_paks > 0 && !self.reordered {
            self.reorder_pure_paks();
        }
        false
    }
}

/// FS_AppendUserFriendlyPakList in files.c.
fn append_pak_list(found: u32, num_paks: i32) -> Bytes {
    let missing: Vec<i32> = (0..num_paks).filter(|i| found & (1 << i) == 0).collect();
    let mut text = Vec::new();
    if missing.is_empty() {
        return text;
    }
    let (min, max) = (*missing.first().unwrap(), *missing.last().unwrap());
    let consecutive = missing
        .iter()
        .all(|&i| i == min || found & (1 << (i - 1)) == 0);
    if consecutive && max >= min + 2 {
        text.extend_from_slice(format!(" \"pak{min}.pk3\" through \"pak{max}.pk3\"").as_bytes());
        return text;
    }
    for (index, i) in missing.iter().enumerate() {
        if index > 0 && missing.len() > 2 {
            text.extend_from_slice(b",");
        }
        if index == missing.len() - 1 && missing.len() > 1 {
            text.extend_from_slice(b" and");
        }
        text.extend_from_slice(format!(" \"pak{i}.pk3\"").as_bytes());
    }
    text
}

impl Driver {
    fn random_name(&mut self) -> Bytes {
        let at = self.random(self.names.len() as i32) as usize;
        self.names[at].clone()
    }

    fn read_all(&mut self, handle: usize, piece: usize) -> (u64, i32) {
        let mut buffer = vec![0u8; 1 << 20];
        let mut hash = HASH_START;
        let mut total = 0i32;
        loop {
            let count = self.fs_read(handle, &mut buffer[..piece]);
            if count <= 0 {
                if count < 0 {
                    total = -1 - total;
                }
                return (hash, total);
            }
            hash = crate::hash(hash, &buffer[..count as usize]);
            total += count;
            if (count as usize) < piece {
                return (hash, total);
            }
        }
    }

    fn lookup(&mut self, name: &[u8]) {
        const PIECES: [usize; 5] = [1 << 20, 1 << 20, 40000, 16384, 777];
        let exists = self.fopen_read(name, false, false).0;
        let unique = self.random(2) != 0;
        let (length, handle) = self.fopen_read(name, true, unique);
        let (mut hash, mut total, mut tell) = (0u64, 0i32, 0i32);
        if handle != 0 {
            let piece = PIECES[self.random(PIECES.len() as i32) as usize];
            (hash, total) = self.read_all(handle, piece);
            tell = self.fs_tell(handle);
            self.fs_close(handle);
        }
        let mut line = name.to_vec();
        line.extend_from_slice(
            format!(
                ": exists {exists} length {length} handle {handle} read {total} to {} {hash:016x}",
                if total < 0 { 0 } else { tell }
            )
            .as_bytes(),
        );
        self.case(&line);

        let (in_pack, checksum) = self.file_is_in_pak(name);
        let checksum = checksum.unwrap_or(0);
        let (length, buffer) = self.read_file(name, true);
        let hash = match &buffer {
            Some(buffer) if total >= 0 => crate::hash(HASH_START, buffer),
            _ => 0,
        };
        if buffer.is_some() {
            self.free_file(&buffer);
        }
        let null_length = self.read_file(name, false).0;
        let mut line = name.to_vec();
        line.extend_from_slice(
            format!(": in pack {in_pack} {checksum} file {length} {hash:016x} null {null_length}")
                .as_bytes(),
        );
        self.case(&line);
    }

    fn packs(&mut self) {
        self.path_f();
        self.case(b"path");
        let mut line = b"loaded ".to_vec();
        line.extend_from_slice(&self.describe(LOADED_CHECKSUMS));
        line.extend_from_slice(b" | ");
        line.extend_from_slice(&self.describe(LOADED_NAMES));
        line.extend_from_slice(b" | ");
        line.extend_from_slice(&self.describe(LOADED_PURE_CHECKSUMS));
        self.case(&line);
    }

    fn references(&mut self) {
        let mut line = b"referenced ".to_vec();
        line.extend_from_slice(&self.describe(NEEDED_CHECKSUMS));
        line.extend_from_slice(b" | ");
        line.extend_from_slice(&self.describe(NEEDED_NAMES));
        line.extend_from_slice(b" | ");
        line.extend_from_slice(&self.describe(PROOF));
        self.case(&line);
    }

    fn list(
        &mut self,
        path: &[u8],
        extension: Option<&[u8]>,
        filter: Option<&[u8]>,
        strip: bool,
        loose: bool,
    ) {
        let list = self.list_filtered_files(path, extension, filter, strip, loose);
        let count = list.as_ref().map_or(0, |names| names.len());
        let mut hash = HASH_START;
        if let Some(names) = &list {
            for name in names {
                hash = crate::hash(hash, name);
                hash = crate::hash(hash, &[0]);
                let mut printed = name.clone();
                printed.push(b'\n');
                self.host_printed(&printed);
            }
        }
        let mut line = b"list '".to_vec();
        line.extend_from_slice(path);
        line.extend_from_slice(b"' '");
        line.extend_from_slice(extension.unwrap_or(b"-"));
        line.extend_from_slice(b"' '");
        line.extend_from_slice(filter.unwrap_or(b"-"));
        line.extend_from_slice(
            format!(
                "' {} {}: {count}, ends {}, {hash:016x}",
                i32::from(strip),
                i32::from(loose),
                i32::from(list.is_some())
            )
            .as_bytes(),
        );
        self.case(&line);
    }

    fn lists(&mut self) {
        const PATHS: [&[u8]; 12] = [
            b"",
            b"maps",
            b"maps/",
            b"scripts",
            b"models",
            b"models/players",
            b"models/players/sarge",
            b"MODELS\\players",
            b"models/pl",
            b"a/b",
            b"nowhere",
            b"textures/base_wall/",
        ];
        const EXTENSIONS: [&[u8]; 9] = [
            b"", b".bsp", b"bsp", b"/", b".shader", b".TGA", b".cfg", b"gz", b".tga",
        ];
        for path in PATHS {
            for extension in EXTENSIONS {
                if !path.is_empty() {
                    let strip = self.random(2) != 0;
                    let loose = self.random(2) != 0;
                    self.list(path, Some(extension), None, strip, loose);
                }
                if !path.is_empty() {
                    let mut buffer = vec![0u8; 400];
                    let count = self.get_file_list(path, extension, &mut buffer);
                    let mut line = b"get ".to_vec();
                    line.extend_from_slice(path);
                    line.push(b' ');
                    line.extend_from_slice(extension);
                    line.extend_from_slice(
                        format!(": {count} {:016x}", crate::hash(HASH_START, &buffer)).as_bytes(),
                    );
                    self.case(&line);
                }
            }
        }
        self.list(b"maps", None, None, true, false);
        for i in 0..self.patterns.len() {
            let pattern = self.patterns[i].clone();
            let loose = self.random(2) != 0;
            self.list(b" ", Some(b""), Some(&pattern), false, loose);
        }
        self.list(b"maps", Some(b""), Some(b"maps/*"), true, false);
    }

    fn modules(&mut self) {
        const MODULES: [&[u8]; 4] = [b"qagame", b"cgame", b"ui", b"nothing"];
        for i in 0..8 {
            let mut where_mount: Option<u32> = None;
            let mut steps = 0;
            let kind = loop {
                let (kind, mount, found) = self.find_vm(where_mount, MODULES[i / 2], i & 1 != 0);
                where_mount = mount;
                if kind < 0 {
                    break kind;
                }
                let mut name = b"vm/".to_vec();
                name.extend_from_slice(MODULES[i / 2]);
                name.extend_from_slice(b".qvm");
                let which = self.which(&name, mount.unwrap_or(0));
                let (length, buffer) = self.read_file_dir(&name, mount, i & 2 != 0, true);
                let hash = match &buffer {
                    Some(buffer) => crate::hash(HASH_START, &buffer[..length.max(0) as usize]),
                    None => 0,
                };
                let mut line = b"module ".to_vec();
                line.extend_from_slice(MODULES[i / 2]);
                line.extend_from_slice(format!(" {}: {kind} '", i & 1).as_bytes());
                line.extend_from_slice(&found);
                line.extend_from_slice(
                    format!("' which {} length {length} {hash:016x}", i32::from(which)).as_bytes(),
                );
                self.case(&line);
                if buffer.is_some() {
                    self.free_file(&buffer);
                }
                steps += 1;
                if steps >= 50 {
                    break kind;
                }
            };
            let mut line = b"module ".to_vec();
            line.extend_from_slice(MODULES[i / 2]);
            line.extend_from_slice(format!(" {}: {kind} after {steps}", i & 1).as_bytes());
            self.case(&line);
        }
    }

    fn which_named(&mut self, name: &[u8]) {
        let mut command = b"which \"".to_vec();
        command.extend_from_slice(name);
        command.push(b'"');
        self.cmd_tokenize(&command);
        self.which_f();
        let mut line = b"which ".to_vec();
        line.extend_from_slice(name);
        self.case(&line);
    }

    fn seeks(&mut self, rounds: i32) {
        for _ in 0..rounds {
            let mut files = [0usize; 4];
            let mut lengths = [0i32; 4];
            for i in 0..4 {
                loop {
                    let name = self.random_name();
                    let (length, handle) = self.fopen_by_mode_read(&name);
                    lengths[i] = length;
                    files[i] = handle;
                    if handle != 0 {
                        break;
                    }
                }
            }
            for _ in 0..30 {
                let i = self.random(4) as usize;
                let origin = self.random(3);
                let mut offset = self.random(lengths[i] + 100);
                if origin != SEEK_SET || self.random(8) == 0 {
                    offset -= (lengths[i] + 100) / (1 + self.random(3));
                }
                let mut result = 0;
                if self.random(3) != 0 {
                    result = self.fs_seek(files[i], offset, origin);
                }
                let mut buffer = vec![0u8; 60000];
                let count_len = (self.random(60000) >> self.random(16)) as usize;
                let count = self.fs_read(files[i], &mut buffer[..count_len]);
                let tell = self.fs_tell(files[i]);
                self.case(
                    format!(
                        "seek file {} to {offset} from {origin}: {result}, read {count} to {tell} {:016x}",
                        files[i],
                        crate::hash(HASH_START, &buffer)
                    )
                    .as_bytes(),
                );
            }
            for handle in files {
                self.fs_close(handle);
            }
        }
    }

    fn everything(&mut self, lookups: i32) {
        self.packs();
        self.clear_pak_references(0);
        for i in 0..lookups {
            let name = self.random_name();
            self.attempt(|driver| driver.lookup(&name));
            if i % 16 == 0 {
                self.references();
            }
            if i % 50 == 49 {
                let flags = self.random(8);
                self.clear_pak_references(flags);
            }
        }
        self.attempt(|driver| driver.modules());
        self.references();
    }

    fn choose_packs(&mut self) -> (Bytes, Bytes) {
        const GAMES: [&[u8]; 8] = [
            b"base/some",
            b"mod/pak0",
            b"baseq3/pak3",
            b"missionpack/pak1",
            b"../evil",
            b"mod/a..\\b",
            b"base/pak3",
            b"base/pak0",
        ];
        let all = truncated(&self.describe(LOADED_CHECKSUMS), BIG_INFO_STRING);
        let mut chosen: Vec<Bytes> = all
            .split(|&byte| byte == b' ')
            .filter(|token| !token.is_empty())
            .take(60)
            .map(|token| token.to_vec())
            .collect();
        chosen.push(b"12345".to_vec());
        chosen.push(b"-77".to_vec());
        let count = chosen.len() as i32;
        let (mut sums, mut pack_names) = (Vec::new(), Vec::new());
        let cat = |text: &mut Bytes, part: &[u8]| {
            let room = 2000usize.saturating_sub(1).saturating_sub(text.len());
            text.extend_from_slice(&part[..part.len().min(room)]);
        };
        for _ in 0..self.random(count) + 1 {
            let sum = chosen[self.random(count) as usize].clone();
            cat(&mut sums, &sum);
            cat(&mut sums, b" ");
            let game = GAMES[self.random(GAMES.len() as i32) as usize];
            cat(&mut pack_names, game);
            cat(&mut pack_names, b" ");
        }
        (sums, pack_names)
    }

    fn downloads(&mut self, sums: &[u8], pack_names: &[u8]) {
        self.pure_set_referenced(sums, pack_names);
        for (i, size) in [1024usize, 1024, 100, 60, 40, 30].iter().enumerate() {
            let mut needed = b"untouched".to_vec();
            let result = self.compare_paks(&mut needed, *size, i != 1);
            let mut line = format!("needed {size} of '").into_bytes();
            line.extend_from_slice(sums);
            line.extend_from_slice(b"' '");
            line.extend_from_slice(pack_names);
            line.extend_from_slice(format!("': {} '", i32::from(result)).as_bytes());
            line.extend_from_slice(&needed);
            line.push(b'\'');
            self.case(&line);
        }
    }

    fn restart_named(&mut self, game: &[u8], base_game: &[u8], feed: i32) {
        self.cvar_set(b"fs_game", game);
        self.cvar_set(b"fs_basegame", base_game);
        self.restart(feed);
        let mut line = b"restart '".to_vec();
        line.extend_from_slice(game);
        line.extend_from_slice(b"' '");
        line.extend_from_slice(base_game);
        line.extend_from_slice(format!("' {feed}").as_bytes());
        self.case(&line);
    }

    fn start(&mut self, base: &[u8], home: &[u8], game: &[u8]) {
        if self.initialized() {
            self.pure_set_loaded(b"");
            self.pure_set_referenced(b"", b"");
            self.shutdown();
        }
        self.cvar_set(b"fs_basepath", base);
        self.cvar_set(b"fs_homepath", home);
        self.cvar_set(b"fs_homeconfigpath", home);
        self.cvar_set(b"fs_homedatapath", home);
        self.cvar_set(b"fs_homestatepath", home);
        self.cvar_set(b"com_basegame", game);
        self.cvar_set(b"fs_game", b"");
        self.cvar_set(b"fs_basegame", b"");
        self.fully_initialized = false;
        self.attempt(|driver| driver.init_filesystem());
        self.fully_initialized = true;
        self.case(b"started");
    }

    fn tree(&mut self) {
        let install = [self.corpus.clone(), b"/tree/install".to_vec()].concat();
        let home = [self.corpus.clone(), b"/tree/home".to_vec()].concat();
        self.start(&install, &home, b"base");
    }

    fn run(&mut self, dist: &[u8], only: Option<&[u8]>) {
        let wanted = |section: &[u8]| only.is_none_or(|only| only == section);

        self.section = b"lookup".to_vec();
        if wanted(b"lookup") {
            self.tree();
            self.packs();
            for i in 0..self.names.len() {
                let name = self.names[i].clone();
                self.attempt(|driver| driver.lookup(&name));
                if i % 4 == 0 {
                    self.which_named(&name);
                }
            }
            self.references();
        }

        self.section = b"games".to_vec();
        if wanted(b"games") {
            const GAMES: [(&[u8], &[u8]); 6] = [
                (b"mod", b""),
                (b"mod", b"other"),
                (b"other", b"mod"),
                (b"", b"mod"),
                (b"BASE", b"base"),
                (b"missing", b""),
            ];
            self.tree();
            for (i, (game, base_game)) in GAMES.iter().enumerate() {
                self.attempt(|driver| driver.restart_named(game, base_game, i as i32 * 1000));
                self.attempt(|driver| driver.everything(60));
                let mut mods = vec![0u8; 2000];
                let count = self.get_file_list(b"$modlist", b"", &mut mods);
                let first = mods
                    .iter()
                    .position(|&byte| byte == 0)
                    .unwrap_or(mods.len());
                let mut line = format!("mods {count} ").into_bytes();
                line.extend_from_slice(&mods[..first]);
                self.case(&line);
            }
        }

        self.section = b"seek".to_vec();
        if wanted(b"seek") {
            self.tree();
            self.seeks(120);
        }

        self.section = b"list".to_vec();
        if wanted(b"list") {
            self.tree();
            self.attempt(|driver| driver.lists());
        }

        self.section = b"pure".to_vec();
        if wanted(b"pure") {
            self.tree();
            self.attempt(|driver| driver.restart_named(b"mod", b"", 5));
            for round in 0..40 {
                let (sums, pack_names) = self.choose_packs();
                self.attempt(|driver| driver.downloads(&sums, &pack_names));
                self.pure_set_loaded(&sums);
                self.attempt(|driver| {
                    driver.conditional_restart(round / 2);
                });
                let mut line = b"server ".to_vec();
                line.extend_from_slice(&sums);
                self.case(&line);
                self.attempt(|driver| driver.everything(40));
                if round % 8 == 0 {
                    self.attempt(|driver| driver.lists());
                    self.seeks(2);
                }
                let name = self.random_name();
                self.which_named(&name);
                if round % 3 == 0 {
                    self.pure_set_loaded(b"");
                    self.case(b"disconnected");
                    self.packs();
                }
            }
        }

        self.section = b"damaged".to_vec();
        if wanted(b"damaged") {
            let damaged = read_lines(&self.corpus, b"damaged.txt");
            let damaged_names = read_lines(&self.corpus, b"damaged-names.txt");
            self.tree();
            let sums = self.describe(LOADED_CHECKSUMS);
            let names = self.describe(LOADED_NAMES);
            self.pure_set_referenced(&sums, &names);
            for name in &damaged {
                let path = [self.corpus.clone(), b"/damaged/".to_vec(), name.clone()].concat();
                let pak = [path.clone(), b"/base/pak.pk3".to_vec()].concat();
                let expected = self.compare_zip_checksum(&pak);
                let mut line = name.clone();
                line.extend_from_slice(format!(" expected {}", i32::from(expected)).as_bytes());
                self.case(&line);
                self.start(&path, &path, b"base");
                self.packs();
                let sums = self.describe(LOADED_CHECKSUMS);
                self.pure_set_referenced(&sums, b"base/pak");
                let expected = self.compare_zip_checksum(&pak);
                let mut line = name.clone();
                line.extend_from_slice(format!(" expected {}", i32::from(expected)).as_bytes());
                self.case(&line);
                for file in &damaged_names {
                    for _ in 0..3 {
                        self.attempt(|driver| driver.lookup(file));
                    }
                }
            }
        }

        self.section = b"build".to_vec();
        if wanted(b"build") {
            self.start(dist, dist, b"baseoa");
            self.packs();
            self.attempt(|driver| driver.modules());
            let list = self
                .list_filtered_files(b"", Some(b""), Some(b"*"), false, false)
                .unwrap_or_default();
            let mut read = 0;
            for name in &list {
                if name.first() != Some(&b'/') {
                    self.lookup(name);
                    read += 1;
                }
            }
            self.list(b"maps", Some(b".bsp"), None, true, false);
            self.list(b"models/players", Some(b"/"), None, true, false);
            self.list(b"scripts", Some(b".shader"), None, true, false);
            self.references();
            self.case(format!("total: {read} files").as_bytes());
        }
    }
}

/// ReadLines in driver.c.
fn read_lines(corpus: &[u8], name: &[u8]) -> Vec<Bytes> {
    let path = [corpus, b"/", name].concat();
    let text = std::fs::read(os_path(&path)).unwrap_or_default();
    let mut lines = Vec::new();
    let mut rest = &text[..];
    while !rest.is_empty() && lines.len() < 20000 {
        let end = rest
            .iter()
            .position(|&byte| byte == b'\n')
            .unwrap_or(rest.len());
        lines.push(truncated(&rest[..end], 1024));
        if end == rest.len() {
            break;
        }
        rest = &rest[end + 1..];
    }
    if lines.is_empty() {
        eprintln!("cannot read {}", String::from_utf8_lossy(&path));
        std::process::exit(2);
    }
    lines
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let args: Vec<Bytes> = std::env::args_os()
        .map(|arg| arg.as_bytes().to_vec())
        .collect();
    let fault = args.get(1).map_or(0, |arg| atoi(arg));
    let corpus = args.get(2).cloned().unwrap_or_default();
    let dist = args.get(3).cloned().unwrap_or_default();
    let only = args.get(4).cloned();
    let mut driver = Driver {
        fault,
        out: Vec::new(),
        printed: HASH_START,
        verbose: std::env::var_os("VERBOSE").is_some(),
        random_state: 1,
        section: Vec::new(),
        names: read_lines(&corpus, b"names.txt"),
        patterns: read_lines(&corpus, b"patterns.txt"),
        corpus,
        cvars: Vec::new(),
        commands: HashSet::new(),
        tokens: Vec::new(),
        vfs: Mounts::default(),
        searchpaths: false,
        mounts: Vec::new(),
        handles: (0..MAX_FILE_HANDLES).map(|_| None).collect(),
        gamedir: Vec::new(),
        pack_files: 0,
        checksum_feed: 0,
        reordered: false,
        num_server_paks: 0,
        last_valid_base: Vec::new(),
        last_valid_com_basegame: Vec::new(),
        last_valid_fs_basegame: Vec::new(),
        last_valid_game: Vec::new(),
        fully_initialized: false,
        stub_started: false,
    };
    // Host_Init in host.c, then driver.c sets fs_debug.
    driver.cvar_get(b"com_basegame", b"base");
    driver.cvar_get(b"com_standalone", b"1");
    driver.cvar_set(b"fs_debug", b"1");
    driver.run(&dist, only.as_deref());
    std::io::stdout().write_all(&driver.out).unwrap();
}
