//! The console (`rust/runtime`: cvars, commands, the command buffer),
//! called by `engine/code/qcommon/console_rust.c`, which keeps the C names
//! (`Cvar_*`, `Cmd_*`, `Cbuf_*`).
//!
//! Rust never calls C here. What the console prints is queued and the shim
//! prints it after each call; an error is kept and the shim raises it; a
//! command handled by engine code, or a script file to read, comes back as
//! the answer of `idt3_rs_cmd_execute`.
//!
//! Engine code reads cvars through `cvar_t` records that it holds pointers
//! to for the whole run. Those records are mirrors: Rust owns them, in one
//! block that never moves, and rewrites the ones a call changed before
//! returning. Engine code may write `modified` (and some writes `integer`);
//! the reads that C's own `cvar.c` made from the record are made from it
//! here too.
use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};
use core::ptr::{null, null_mut};

use runtime::cvars::{CAPACITY, GUEST_TEXT, Handle};
use runtime::{Console, Fault, GuestCopy, Handler, Outcome, Range, Reading};

/// `cvar_t`. Engine code keeps pointers to these for the whole run.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CvarC {
    name: *mut c_char,
    string: *mut c_char,
    reset_string: *mut c_char,
    latched_string: *mut c_char,
    flags: i32,
    modified: i32,
    modification_count: i32,
    value: f32,
    integer: i32,
    validate: i32,
    integral: i32,
    min: f32,
    max: f32,
    description: *mut c_char,
    next: *mut CvarC,
    prev: *mut CvarC,
    hash_next: *mut CvarC,
    hash_prev: *mut CvarC,
    hash_index: i32,
}
const _: () = assert!(core::mem::size_of::<CvarC>() == 76);
const _: () = assert!(core::mem::offset_of!(CvarC, flags) == 16);
const _: () = assert!(core::mem::offset_of!(CvarC, integer) == 32);
const _: () = assert!(core::mem::offset_of!(CvarC, description) == 52);

const EMPTY: CvarC = CvarC {
    name: null_mut(),
    string: null_mut(),
    reset_string: null_mut(),
    latched_string: null_mut(),
    flags: 0,
    modified: 0,
    modification_count: 0,
    value: 0.0,
    integer: 0,
    validate: 0,
    integral: 0,
    min: 0.0,
    max: 0.0,
    description: null_mut(),
    next: null_mut(),
    prev: null_mut(),
    hash_next: null_mut(),
    hash_prev: null_mut(),
    hash_index: 0,
};

/// `vmCvar_t`, in guest memory.
#[repr(C)]
pub struct GuestCvarC {
    handle: i32,
    modification_count: i32,
    value: f32,
    integer: i32,
    string: [u8; GUEST_TEXT],
}
const _: () = assert!(core::mem::size_of::<GuestCvarC>() == 272);

/// The texts a record points at, each ending in a zero byte.
#[derive(Default)]
struct Texts {
    name: Vec<u8>,
    string: Vec<u8>,
    reset: Vec<u8>,
    latched: Option<Vec<u8>>,
    description: Option<Vec<u8>>,
}

fn terminated(text: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(text.len() + 1);
    v.extend_from_slice(text);
    v.push(0);
    v
}

/// Replaces `held` when the text changed, so a pointer to an unchanged text
/// stays good, as it does in C.
fn keep(held: &mut Vec<u8>, text: &[u8]) -> *mut c_char {
    if held.len() != text.len() + 1 || &held[..text.len()] != text {
        *held = terminated(text);
    }
    held.as_mut_ptr().cast()
}

/// A fixed buffer for a text handed to C, like the static buffers of
/// `cmd.c`: the address never changes, the text is cut to fit.
struct Scratch(Box<[u8]>);

impl Scratch {
    fn new(size: usize) -> Self {
        Self(vec![0; size].into_boxed_slice())
    }

    fn put(&mut self, text: &[u8]) -> *mut c_char {
        let len = text.len().min(self.0.len() - 1);
        self.0[..len].copy_from_slice(&text[..len]);
        self.0[len] = 0;
        self.0.as_mut_ptr().cast()
    }
}

pub type Command = unsafe extern "C" fn();
pub type Completion = unsafe extern "C" fn(*mut c_char, i32);

pub struct Engine {
    console: Console,
    /// The server host, once `idt3_rs_sv_host_init` ran
    /// (M3.11). It owns the shared console from then on;
    /// `console` above is a placeholder. Flag off, the C
    /// server never calls init and this stays `None`.
    host: Option<alloc::boxed::Box<crate::server_host::Host>>,
    /// The client host, once `idt3_rs_client_init` ran (M7.1 flip).
    /// Flag off, the C client never calls it and this stays `None`.
    client: Option<alloc::boxed::Box<crate::client_host::BinderClient>>,
    /// The cbot host (cbot campaign, slice 1a): the client-side
    /// bot instrument's instance and lifecycle, held here so no
    /// Rust global exists. Only in `cbot`-feature profiling builds;
    /// distribution builds have no host and no shim to cross. Even
    /// then `cl_cbot` defaults off.
    #[cfg(feature = "cbot")]
    cbot: runtime::CbotHost,
    /// The operator command `idt3_rs_cmd_execute` answered 4
    /// for, awaiting the shim's resume kind 6 (M3.11).
    pending_operator: Option<usize>,
    records: Box<[CvarC]>,
    texts: Vec<Texts>,
    pending: VecDeque<Vec<u8>>,
    fault: Option<(i32, Vec<u8>)>,
    commands: Vec<Command>,
    completions: Vec<Completion>,
    printing: Vec<u8>,
    info: Scratch,
    info_big: Scratch,
    args: Scratch,
    args_big: Scratch,
    line: Scratch,
    command_line: Scratch,
    file: Scratch,
    name: Vec<u8>,
    archive: Vec<u8>,
}

/// `ERR_FATAL` and `ERR_DROP`.
const ERR_FATAL: i32 = 0;
const ERR_DROP: i32 = 1;

impl Engine {
    /// The shared console: the host's once it exists, else
    /// this Engine's own (M3.11 console sharing).
    pub(crate) fn console(&self) -> &Console {
        match &self.host {
            Some(host) => host.console(),
            None => &self.console,
        }
    }

    pub(crate) fn client_mut(
        &mut self,
    ) -> &mut Option<alloc::boxed::Box<crate::client_host::BinderClient>> {
        &mut self.client
    }

    pub(crate) fn console_mut(&mut self) -> &mut Console {
        match &mut self.host {
            Some(host) => host.console_mut(),
            None => &mut self.console,
        }
    }

    pub(crate) fn host_mut(&mut self) -> Option<&mut crate::server_host::Host> {
        self.host.as_deref_mut()
    }

    #[cfg(feature = "cbot")]
    pub(crate) fn cbot_host_mut(&mut self) -> &mut runtime::CbotHost {
        &mut self.cbot
    }

    /// Moves this Engine's console out for the host to own;
    /// a placeholder stays behind.
    pub(crate) fn take_console(&mut self) -> Console {
        core::mem::replace(&mut self.console, Console::new())
    }

    pub(crate) fn take_pending_operator(&mut self) -> Option<usize> {
        self.pending_operator.take()
    }

    pub(crate) fn install_host(&mut self, host: alloc::boxed::Box<crate::server_host::Host>) {
        self.host = Some(host);
    }

    fn new() -> Self {
        let mut texts = Vec::with_capacity(CAPACITY);
        texts.resize_with(CAPACITY, Texts::default);
        Self {
            console: Console::new(),
            host: None,
            client: None,
            #[cfg(feature = "cbot")]
            cbot: runtime::CbotHost::new(),
            pending_operator: None,
            records: vec![EMPTY; CAPACITY].into_boxed_slice(),
            texts,
            pending: VecDeque::new(),
            fault: None,
            commands: Vec::new(),
            completions: Vec::new(),
            printing: Vec::new(),
            info: Scratch::new(1024),
            info_big: Scratch::new(8192),
            args: Scratch::new(1024),
            args_big: Scratch::new(8192),
            line: Scratch::new(runtime::buffer::MAX_LINE),
            command_line: Scratch::new(runtime::tokens::LINE),
            file: Scratch::new(64),
            name: Vec::new(),
            archive: Vec::new(),
        }
    }

    /// After every call: what was printed is queued, changed records are
    /// rewritten.
    pub(crate) fn settle(&mut self) {
        let out = self.console_mut().out.take();
        self.pending.extend(out);
        let touched = self.console_mut().cvars.take_touched();
        for handle in touched {
            self.mirror(handle);
        }
    }

    fn mirror(&mut self, handle: Handle) {
        let cvar = self.console().cvars.slot(handle).cloned();
        let record = &mut self.records[handle];
        let texts = &mut self.texts[handle];
        let Some(cvar) = cvar else {
            *record = EMPTY;
            *texts = Texts::default();
            return;
        };
        let fresh = record.name.is_null();
        record.name = keep(&mut texts.name, &cvar.name);
        record.string = keep(&mut texts.string, &cvar.string);
        record.reset_string = keep(&mut texts.reset, &cvar.reset);
        record.latched_string = match &cvar.latched {
            Some(l) => keep(texts.latched.get_or_insert_with(Vec::new), l),
            None => {
                texts.latched = None;
                null_mut()
            }
        };
        record.description = match &cvar.description {
            Some(d) => keep(texts.description.get_or_insert_with(Vec::new), d),
            None => {
                texts.description = None;
                null_mut()
            }
        };
        record.flags = cvar.flags as i32;
        if fresh || record.modification_count != cvar.modification_count {
            record.modified = 1;
        }
        record.modification_count = cvar.modification_count;
        record.value = cvar.value;
        record.integer = cvar.integer;
        match cvar.range {
            Some(Range { min, max, integral }) => {
                record.validate = 1;
                record.min = min;
                record.max = max;
                record.integral = i32::from(integral);
            }
            None => record.validate = 0,
        }
        record.hash_index = handle as i32;
    }

    fn record(&mut self, handle: Option<Handle>) -> *mut CvarC {
        match handle {
            Some(h) => &mut self.records[h],
            None => null_mut(),
        }
    }

    /// The slot of a record engine code holds.
    fn handle_of(&self, record: *const CvarC) -> Option<Handle> {
        let base = self.records.as_ptr() as usize;
        let at = (record as usize).checked_sub(base)?;
        let handle = at / core::mem::size_of::<CvarC>();
        (at % core::mem::size_of::<CvarC>() == 0 && handle < CAPACITY).then_some(handle)
    }

    fn raise(&mut self, fault: Fault) {
        self.fault = Some(match fault {
            Fault::Fatal(m) => (ERR_FATAL, m.into_bytes()),
            Fault::Drop(m) => (ERR_DROP, m.into_bytes()),
        });
    }
}

/// # Safety
/// `text` is null or a C string.
unsafe fn text<'a>(text: *const c_char) -> Option<&'a [u8]> {
    (!text.is_null()).then(|| unsafe { CStr::from_ptr(text) }.to_bytes())
}

/// # Safety
/// `text` is a C string.
unsafe fn bytes<'a>(text: *const c_char) -> &'a [u8] {
    unsafe { CStr::from_ptr(text) }.to_bytes()
}

/// Creates the console. C holds it for the process.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_console_new() -> *mut Engine {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CONSOLE_NEW);
    Box::into_raw(Box::new(Engine::new()))
}

/// The next text to print, or null. Good until the next call.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_console_output(e: *mut Engine) -> *const c_char {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CONSOLE_OUTPUT);
    let e = unsafe { &mut *e };
    match e.pending.pop_front() {
        Some(t) => {
            e.printing = terminated(&t);
            e.printing.as_ptr().cast()
        }
        None => null(),
    }
}

/// The error the last call raised, or null; `kind` gets `ERR_FATAL` or
/// `ERR_DROP`. Taking it clears it.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `kind` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_console_fault(e: *mut Engine, kind: *mut i32) -> *const c_char {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CONSOLE_FAULT);
    let e = unsafe { &mut *e };
    match e.fault.take() {
        Some((k, m)) => {
            unsafe { *kind = k };
            e.printing = terminated(&m);
            e.printing.as_ptr().cast()
        }
        None => null(),
    }
}

/// `Cvar_Init`: `sv_cheats` and the cvar commands.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_init(e: *mut Engine) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_INIT);
    let e = unsafe { &mut *e };
    if let Err(f) = e.console_mut().init_cvars() {
        e.raise(f);
    }
    e.settle();
}

/// `Cvar_Get`. Null after an error.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `name` and `value` are C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_get(
    e: *mut Engine,
    name: *const c_char,
    value: *const c_char,
    flags: i32,
) -> *mut CvarC {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_GET);
    let e = unsafe { &mut *e };
    let (name, value) = unsafe { (bytes(name).to_vec(), bytes(value).to_vec()) };
    let (cvars, out) = e.console_mut().cvars_and_out();
    let got = cvars.get(&name, &value, flags as u32, out);
    let handle = got.map_err(|f| e.raise(f)).ok();
    e.settle();
    e.record(handle)
}

/// `Cvar_Set2`: `value` null for the default.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `name` is a C string, `value` null
/// or one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_set(
    e: *mut Engine,
    name: *const c_char,
    value: *const c_char,
    force: i32,
) -> *mut CvarC {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_SET);
    let e = unsafe { &mut *e };
    let (name, value) = unsafe { (bytes(name).to_vec(), text(value).map(<[u8]>::to_vec)) };
    let (cvars, out) = e.console_mut().cvars_and_out();
    let handle = cvars.set(&name, value.as_deref(), force != 0, out);
    e.settle();
    e.record(handle)
}

/// `Cvar_SetSafe`: an error for a protected cvar.
///
/// # Safety
/// As `idt3_rs_cvar_set`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_set_safe(
    e: *mut Engine,
    name: *const c_char,
    value: *const c_char,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_SET_SAFE);
    let e = unsafe { &mut *e };
    let (name, value) = unsafe { (bytes(name).to_vec(), text(value).map(<[u8]>::to_vec)) };
    let (cvars, out) = e.console_mut().cvars_and_out();
    if let Err(f) = cvars.set_safe(&name, value.as_deref(), out) {
        e.raise(f);
    }
    e.settle();
}

/// The record of `name`, or null.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `name` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_find(e: *mut Engine, name: *const c_char) -> *mut CvarC {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_FIND);
    let e = unsafe { &mut *e };
    let handle = e.console_mut().cvars.find(unsafe { bytes(name) });
    e.record(handle)
}

fn guest_copy(c: &GuestCvarC) -> GuestCopy {
    GuestCopy {
        handle: c.handle,
        modification_count: c.modification_count,
        value: c.value,
        integer: c.integer,
        string: Vec::new(),
    }
}

/// Fills a guest's copy (`Cvar_Update`), the numbers from the record.
fn update_guest(e: &mut Engine, guest: &mut GuestCvarC) {
    let mut copy = guest_copy(guest);
    let current = usize::try_from(copy.handle)
        .ok()
        .filter(|&h| h < CAPACITY)
        .map(|h| (e.records[h].value, e.records[h].integer));
    match e.console_mut().cvars.update(&mut copy, current) {
        Ok(true) => {
            guest.modification_count = copy.modification_count;
            guest.value = copy.value;
            guest.integer = copy.integer;
            // Q_strncpyz: strncpy fills the rest of the buffer with zeros,
            // and the guest can see that.
            let len = copy.string.len().min(GUEST_TEXT - 1);
            guest.string[..len].copy_from_slice(&copy.string[..len]);
            guest.string[len..].fill(0);
        }
        Ok(false) => {}
        Err(f) => e.raise(f),
    }
}

/// `Cvar_Register`: a guest's cvar, and its copy when `guest` is not null.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `guest` is null or a writable
/// `vmCvar_t`; `name` and `value` are C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_register(
    e: *mut Engine,
    guest: *mut GuestCvarC,
    name: *const c_char,
    value: *const c_char,
    flags: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_REGISTER);
    let e = unsafe { &mut *e };
    let (name, value) = unsafe { (bytes(name).to_vec(), bytes(value).to_vec()) };
    let (cvars, out) = e.console_mut().cvars_and_out();
    match cvars.register(&name, &value, flags as u32, out) {
        Ok(handle) => {
            e.settle();
            if let Some(guest) = unsafe { guest.as_mut() } {
                guest.handle = handle as i32;
                guest.modification_count = -1;
                update_guest(e, guest);
            }
        }
        Err(f) => e.raise(f),
    }
    e.settle();
}

/// `Cvar_Update`.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `guest` is a writable `vmCvar_t`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_update(e: *mut Engine, guest: *mut GuestCvarC) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_UPDATE);
    let e = unsafe { &mut *e };
    update_guest(e, unsafe { &mut *guest });
    e.settle();
}

/// `Cvar_SetCheatState`.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_reset_cheats(e: *mut Engine) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_RESET_CHEATS);
    let e = unsafe { &mut *e };
    let (cvars, out) = e.console_mut().cvars_and_out();
    cvars.reset_cheats(out);
    e.settle();
}

/// `Cvar_CheckRange`.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `cvar` is one of its records.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_check_range(
    e: *mut Engine,
    cvar: *const CvarC,
    min: f32,
    max: f32,
    integral: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_CHECK_RANGE);
    let e = unsafe { &mut *e };
    if let Some(h) = e
        .handle_of(cvar)
        .filter(|&h| e.console_mut().cvars.slot(h).is_some())
    {
        let range = Range {
            min,
            max,
            integral: integral != 0,
        };
        let (cvars, out) = e.console_mut().cvars_and_out();
        cvars.check_range(h, range, out);
    }
    e.settle();
}

/// `Cvar_SetDescription`.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `cvar` is one of its records;
/// `description` is null or a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_describe(
    e: *mut Engine,
    cvar: *const CvarC,
    description: *const c_char,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_DESCRIBE);
    let e = unsafe { &mut *e };
    if let (Some(h), Some(d)) = (e.handle_of(cvar), unsafe { text(description) })
        && e.console_mut().cvars.slot(h).is_some()
    {
        e.console_mut().cvars.describe(h, d);
    }
    e.settle();
}

/// `Cvar_Restart`.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_restart(e: *mut Engine, unset_guests: i32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_RESTART);
    let e = unsafe { &mut *e };
    let (cvars, out) = e.console_mut().cvars_and_out();
    cvars.restart(unset_guests != 0, out);
    e.settle();
}

/// `Cvar_InfoString` (`big` 0) or `Cvar_InfoString_Big`. The text stays
/// until the next call of the same kind.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_info(e: *mut Engine, bit: i32, big: i32) -> *const c_char {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_INFO);
    let e = unsafe { &mut *e };
    let (cvars, out) = e.console_mut().cvars_and_out();
    let info = cvars.info_string(bit as u32, big != 0, out);
    e.settle();
    if big != 0 {
        e.info_big.put(&info)
    } else {
        e.info.put(&info)
    }
}

/// The archive lines (`Cvar_WriteVariables`), until the next call.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_archive(e: *mut Engine) -> *const c_char {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_ARCHIVE);
    let e = unsafe { &mut *e };
    let (cvars, out) = e.console_mut().cvars_and_out();
    e.archive = terminated(&cvars.archive(out));
    e.settle();
    e.archive.as_ptr().cast()
}

/// The name of cvar `n` in listing order, null past the last. Until the
/// next call.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_name(e: *mut Engine, n: i32) -> *const c_char {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_NAME);
    let e = unsafe { &mut *e };
    let name = usize::try_from(n)
        .ok()
        .and_then(|n| e.console_mut().cvars.newest_first().nth(n))
        .map(|(_, c)| terminated(&c.name));
    match name {
        Some(name) => {
            e.name = name;
            e.name.as_ptr().cast()
        }
        None => null(),
    }
}

/// Where the kinds of cvars changed since last looked are kept
/// (`cvar_modifiedFlags`). Engine code reads and clears bits there.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; the address is good while `e` is.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cvar_modified_flags(e: *mut Engine) -> *mut i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CVAR_MODIFIED_FLAGS);
    let e = unsafe { &mut *e };
    (&raw mut e.console_mut().cvars.modified_flags).cast()
}

/// `Cmd_Init`: the script commands.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_init(e: *mut Engine) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_INIT);
    let e = unsafe { &mut *e };
    e.console_mut().init_commands();
    e.settle();
}

/// `Cmd_AddCommand`: a null `function` leaves the command to a guest.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `name` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_add(
    e: *mut Engine,
    name: *const c_char,
    function: Option<Command>,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_ADD);
    let e = unsafe { &mut *e };
    let handler = match function {
        Some(f) => {
            e.commands.push(f);
            Handler::Foreign(e.commands.len() - 1)
        }
        None => Handler::Guest,
    };
    e.console_mut().add_command(unsafe { bytes(name) }, handler);
    e.settle();
}

/// `Cmd_SetCommandCompletionFunc`.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `name` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_set_completion(
    e: *mut Engine,
    name: *const c_char,
    completion: Option<Completion>,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_SET_COMPLETION);
    let e = unsafe { &mut *e };
    if let Some(f) = completion {
        e.completions.push(f);
        let n = e.completions.len() - 1;
        e.console_mut()
            .commands
            .set_completion(unsafe { bytes(name) }, n);
    }
}

/// `Cmd_RemoveCommand`.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `name` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_remove(e: *mut Engine, name: *const c_char) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_REMOVE);
    let e = unsafe { &mut *e };
    e.console_mut().commands.remove(unsafe { bytes(name) });
}

/// `Cmd_RemoveCommandSafe`.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `name` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_remove_guest(e: *mut Engine, name: *const c_char) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_REMOVE_GUEST);
    let e = unsafe { &mut *e };
    if let Err(f) = e.console_mut().remove_guest_command(unsafe { bytes(name) }) {
        e.raise(f);
    }
}

/// The argument completion of the command `name`, if it has one.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `name` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_completion(
    e: *mut Engine,
    name: *const c_char,
) -> Option<Completion> {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_COMPLETION);
    let e = unsafe { &mut *e };
    let n = e
        .console_mut()
        .commands
        .find(unsafe { bytes(name) })?
        .completion?;
    e.completions.get(n).copied()
}

/// The name of command `n` in list order, null past the last. Until the
/// next call.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_name(e: *mut Engine, n: i32) -> *const c_char {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_NAME);
    let e = unsafe { &mut *e };
    let name = usize::try_from(n)
        .ok()
        .and_then(|n| e.console_mut().commands.iter().nth(n))
        .map(|c| terminated(&c.name));
    match name {
        Some(name) => {
            e.name = name;
            e.name.as_ptr().cast()
        }
        None => null(),
    }
}

/// `Cmd_TokenizeString`, `Cmd_TokenizeStringIgnoreQuotes`.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `line` is null or a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_tokenize(
    e: *mut Engine,
    line: *const c_char,
    ignore_quotes: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_TOKENIZE);
    let e = unsafe { &mut *e };
    let line = unsafe { text(line) }.unwrap_or(&[]).to_vec();
    e.console_mut().tokens.split(&line, ignore_quotes != 0);
}

/// `Cmd_Argc`.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_argc(e: *mut Engine) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_ARGC);
    unsafe { &*e }.console().tokens.count() as i32
}

/// `Cmd_Argv`: an address in the words' buffer, good until the next line
/// is split; engine code may write into the word.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_argv(e: *mut Engine, n: i32) -> *mut c_char {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_ARGV);
    let e = unsafe { &mut *e };
    let tokens = &mut e.console_mut().tokens;
    match usize::try_from(n).ok().and_then(|n| tokens.start(n)) {
        Some(start) => tokens.storage()[start..].as_mut_ptr().cast(),
        None => c"".as_ptr().cast_mut(),
    }
}

/// `Cmd_ArgsFrom`, in a 1024-byte buffer for `Cmd_Args` (`big` 0) or an
/// 8192-byte one.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_args(e: *mut Engine, from: i32, big: i32) -> *mut c_char {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_ARGS);
    let e = unsafe { &mut *e };
    let joined = e
        .console_mut()
        .tokens
        .args_from(usize::try_from(from).unwrap_or(0));
    if big != 0 {
        e.args_big.put(&joined)
    } else {
        e.args.put(&joined)
    }
}

/// `Cmd_Cmd`: the line as given.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_line(e: *mut Engine) -> *mut c_char {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_LINE);
    let e = unsafe { &mut *e };
    let line = e.console_mut().tokens.line().to_vec();
    e.command_line.put(&line)
}

/// `Cmd_Args_Sanitize`.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_sanitize(e: *mut Engine) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_SANITIZE);
    unsafe { &mut *e }.console_mut().tokens.sanitize();
}

/// `Cmd_ExecuteString`. Returns 0 when done, 1 with `function` set when an
/// engine command must run, 2 when nobody here knows the line, 3 with
/// `file` and `quiet` set when `exec` needs a script read (answer with
/// `idt3_rs_cmd_exec_file`).
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `line` is a C string; the others
/// are writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_execute(
    e: *mut Engine,
    line: *const c_char,
    function: *mut Option<Command>,
    file: *mut *const c_char,
    quiet: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_EXECUTE);
    let e = unsafe { &mut *e };
    let line = unsafe { bytes(line) }.to_vec();
    let outcome = e.console_mut().execute(&line);
    e.settle();
    match outcome {
        Outcome::Done => 0,
        // Operator commands register only on the server host's
        // shared console at SV_Init (M3.11). Flag off no name
        // carries the handler and this arm is unreachable, so
        // the flag-off product is unchanged. Answer 4: the
        // shim settles, builds the operator externals, and
        // re-enters through resume kind 6; the line's words
        // stay current in the console tokens meanwhile.
        Outcome::Operator(op) => {
            e.pending_operator = Some(op);
            4
        }
        Outcome::Foreign(n) => {
            unsafe { *function = e.commands.get(n).copied() };
            1
        }
        Outcome::Unclaimed => 2,
        Outcome::ReadScript {
            file: name,
            quiet: q,
        } => {
            unsafe {
                *file = e.file.put(&name);
                *quiet = i32::from(q);
            }
            3
        }
    }
}

/// `exec`'s second half: `contents` is the script, null when unreadable.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `file` is a C string, `contents`
/// null or one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cmd_exec_file(
    e: *mut Engine,
    file: *const c_char,
    quiet: i32,
    contents: *const c_char,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CMD_EXEC_FILE);
    let e = unsafe { &mut *e };
    let file = unsafe { bytes(file) }.to_vec();
    let contents = unsafe { text(contents) }.map(<[u8]>::to_vec);
    e.console_mut()
        .exec_file(&file, quiet != 0, contents.as_deref());
    e.settle();
}

/// `Cbuf_AddText`.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `text` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cbuf_add(e: *mut Engine, text: *const c_char) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CBUF_ADD);
    let e = unsafe { &mut *e };
    let text = unsafe { bytes(text) }.to_vec();
    e.console_mut().add_text(&text);
    e.settle();
}

/// `Cbuf_InsertText`.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `text` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cbuf_insert(e: *mut Engine, text: *const c_char) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CBUF_INSERT);
    let e = unsafe { &mut *e };
    let text = unsafe { bytes(text) }.to_vec();
    e.console_mut().insert_text(&text);
    e.settle();
}

/// `idt3_cbuf_reading_t`: the comment state of one `Cbuf_Execute`.
#[repr(C)]
pub struct ReadingC {
    state: [u8; 2],
}

/// The next buffered command, null when none may run now. Until the next
/// call.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `reading` belongs to one
/// `Cbuf_Execute`, zeroed at its start.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cbuf_next(
    e: *mut Engine,
    reading: *mut ReadingC,
) -> *const c_char {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CBUF_NEXT);
    let e = unsafe { &mut *e };
    let reading = unsafe { &mut *reading };
    let mut r = Reading::from_bits(reading.state);
    let line = e.console_mut().next_command(&mut r);
    reading.state = r.bits();
    match line {
        Some(line) => e.line.put(&line),
        None => null(),
    }
}

/// Notes an `EXEC_NOW` for developers; `text` null when the buffer runs.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `text` is null or a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cbuf_note_now(e: *mut Engine, text: *const c_char) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CBUF_NOTE_NOW);
    let e = unsafe { &mut *e };
    let text = unsafe { self::text(text) }.map(<[u8]>::to_vec);
    e.console_mut().note_now(text.as_deref());
    e.settle();
}
