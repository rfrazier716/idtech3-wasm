//! E2.1 UI guest ownership and trap dispatch.
//!
//! C spec: `cl_ui.c` `CL_UISystemCalls` and the shim LAN
//! adapter in `cl_rust.c`. Same shape as `QvmCgame`: the
//! guest suspends on each trap, domain traps are answered
//! from client state, service traps route to
//! `RetainedServices` so one service surface serves both
//! guests. PC parser traps answer from `rust/script`;
//! cinematic traps answer from the runtime player; CD key
//! traps answer empty state, a named cut with no storage.
//! Server browser traps answer from the Rust browser domain
//! in dispatch; cache seed/save (71/72) still route as
//! service traps to the retained cache legs, named remainder
//! for the guest-lifecycle wiring slice.
//!
//! Trap count reconciliation: `uiImport_t` names 97 traps
//! (0..=87, 100..=108). `CL_UISystemCalls_C` plus the LAN
//! adapter dispatch 96; `UI_CM_LOADMODEL` (30) has no C
//! case and drops as a bad trap, exactly as here.
//!
//! Beside the product until the 7.2 `cl_rust.c` collision
//! clears; wiring deletes `cl_ui.c` and the shim LAN
//! adapter from the build.

use alloc::{format, string::String, vec::Vec};
pub use client::{key_for_name, keynum_to_string};
use contracts::{
    ClientCtx, CvarFlags, KeyCatcher, ModelHandle, SessionCtx, ShaderHandle, SoundHandle,
};
use qvm::{Activation, Exit, Module, ModuleError};
use script::FileLoader;

use engine::client::ClientState;
use engine::client::cinematics::Cinematics;
use engine::client::console_ui::KEYCATCH_CONSOLE;
use engine::client::services::{FrameArgs, Request};
use engine::cvars::GuestCopy;
use engine::guest::{BufferFill, GuestAccess, Trap};
use engine::output::Fault;

use super::guestio;

/// One entry into the UI module (`uiExport_t`, ui_public.h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiCall {
    GetApiVersion,
    Init { in_game_load: bool },
    Shutdown,
    KeyEvent { key: i32, down: bool },
    MouseEvent { dx: i32, dy: i32 },
    Refresh { time_ms: i32 },
    IsFullscreen,
    SetActiveMenu { menu: i32 },
    ConsoleCommand { real_time_ms: i32 },
    DrawConnectScreen { overlay: bool },
    HasUniqueCdKey,
}

impl UiCall {
    /// Export number and arguments, `uiExport_t` order.
    /// `UI_GETAPIVERSION` is 0, asked by the host at load
    /// before `UI_INIT` at 1 (cl_ui.c CL_InitUI).
    pub fn export(self) -> (i32, [i32; 3], usize) {
        match self {
            Self::GetApiVersion => (0, [0; 3], 0),
            Self::Init { in_game_load } => (1, [in_game_load as i32, 0, 0], 1),
            Self::Shutdown => (2, [0; 3], 0),
            Self::KeyEvent { key, down } => (3, [key, down as i32, 0], 2),
            Self::MouseEvent { dx, dy } => (4, [dx, dy, 0], 2),
            Self::Refresh { time_ms } => (5, [time_ms, 0, 0], 1),
            Self::IsFullscreen => (6, [0; 3], 0),
            Self::SetActiveMenu { menu } => (7, [menu, 0, 0], 1),
            Self::ConsoleCommand { real_time_ms } => (8, [real_time_ms, 0, 0], 1),
            Self::DrawConnectScreen { overlay } => (9, [overlay as i32, 0, 0], 1),
            Self::HasUniqueCdKey => (10, [0; 3], 0),
        }
    }
    fn words(self) -> [abi::Word; abi::VMMAIN_ARGS] {
        let (id, args, _) = self.export();
        let mut words = [abi::Word::default(); abi::VMMAIN_ARGS];
        words[0] = abi::Word::from_i32(id);
        for (i, arg) in args.iter().enumerate() {
            words[i + 1] = abi::Word::from_i32(*arg);
        }
        words
    }
}

/// Trap-order transcript event, mirroring `CgameEvent`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiEvent {
    Enter(UiCall),
    Trap {
        number: i32,
        args: [i32; 15],
        ret: i32,
    },
    Ret {
        call: UiCall,
        value: i32,
    },
}

pub trait UiTrapSink {
    fn dispatch(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault>;
    fn enter(&mut self, _call: UiCall, _guest: &dyn GuestAccess) {}
    fn exit(&mut self, _call: UiCall, _value: i32, _guest: &dyn GuestAccess) {}
}

/// UI guest surface. The real QVM ([`QvmUi`]) and test fakes
/// sit behind this; trap dispatch is the host's.
pub trait UiGuest {
    fn call(&mut self, sink: &mut dyn UiTrapSink, call: UiCall) -> Result<i32, Fault>;
    fn load(&mut self, _image: &[u8]) -> Result<(), Fault> {
        Ok(())
    }
    fn unload(&mut self) {}
    fn loaded(&self) -> bool {
        true
    }
    fn guest_data(&self) -> &[u8] {
        &[]
    }
    fn code_length(&self) -> i32 {
        0
    }
}

/// The real UI QVM, owned by the host from init to shutdown.
pub struct QvmUi {
    module: Module,
    image: Vec<u8>,
    loaded: bool,
    /// Program stack top of the suspended outer activation,
    /// set while a trap dispatch runs so a reentrant guest
    /// call (UI_UPDATESCREEN refresh) enters below it, as
    /// VM_Call nesting does through vm->programStack.
    stack_top: Option<u32>,
}

impl QvmUi {
    pub fn empty() -> Self {
        Self {
            module: Module::empty(),
            image: Vec::new(),
            loaded: false,
            stack_top: None,
        }
    }
    pub fn load_image(image: &[u8]) -> Result<Self, ModuleError> {
        Ok(Self {
            module: Module::load(image)?,
            image: image.to_vec(),
            loaded: true,
            stack_top: None,
        })
    }
}

impl UiGuest for QvmUi {
    fn call(&mut self, sink: &mut dyn UiTrapSink, call: UiCall) -> Result<i32, Fault> {
        if !self.loaded {
            return Err(Fault::Drop(String::from("VM_Create on UI failed")));
        }
        let outer_top = self.stack_top;
        let stack_top = outer_top.unwrap_or_else(|| self.module.memory_size());
        // Enter hook before Activation writes the frame
        // header, so the transcript recorder snapshots guest
        // memory before host stack writes (VM_Call order).
        {
            let memory = crate::GuestMemoryAccess::new(self.module.data_mut())
                .expect("module allocation is a power of two plus guard");
            sink.enter(call, &memory);
        }
        let mut activation = {
            let mut memory = crate::GuestMemoryAccess::new(self.module.data_mut())
                .expect("module allocation is a power of two plus guard");
            Activation::enter(&mut memory, stack_top, &call.words())
                .map_err(|_| Fault::Drop(String::from("VM program stack out of range")))?
        };
        loop {
            let exit = {
                let (program, data) = self.module.program_and_data_mut();
                let mut memory = crate::GuestMemoryAccess::new(data)
                    .expect("module allocation is a power of two plus guard");
                activation
                    .run(program, &mut memory)
                    .map_err(|fault| Fault::Drop(format!("VM fault in UI guest: {fault:?}")))?
            };
            match exit {
                Exit::Return(value) => {
                    self.stack_top = outer_top;
                    let memory = crate::GuestMemoryAccess::new(self.module.data_mut())
                        .expect("module allocation is a power of two plus guard");
                    sink.exit(call, value.as_i32(), &memory);
                    return Ok(value.as_i32());
                }
                Exit::Trap { args, stack_top } => {
                    self.stack_top = Some(stack_top);
                    let trap = {
                        let memory = crate::GuestMemoryAccess::new(self.module.data_mut())
                            .expect("module allocation is a power of two plus guard");
                        let mut words = [0i32; abi::TRAP_ARGS];
                        for (i, word) in words.iter_mut().enumerate() {
                            *word = memory.word(args.wrapping_add(4 * i as u32));
                        }
                        Trap::new(words[0], &words[1..])
                    };
                    let answer = {
                        let mut memory = crate::GuestMemoryAccess::new(self.module.data_mut())
                            .expect("module allocation is a power of two plus guard");
                        sink.dispatch(&trap, &mut memory)?
                    };
                    let memory = crate::GuestMemoryAccess::new(self.module.data_mut())
                        .expect("module allocation is a power of two plus guard");
                    activation
                        .answer(&memory, abi::Word::from_i32(answer))
                        .map_err(|_| Fault::Drop(String::from("VM program stack out of range")))?;
                }
            }
        }
    }
    fn load(&mut self, image: &[u8]) -> Result<(), Fault> {
        self.module =
            Module::load(image).map_err(|_| Fault::Drop(String::from("VM_Create on UI failed")))?;
        self.image = image.to_vec();
        self.loaded = true;
        Ok(())
    }
    fn unload(&mut self) {
        self.loaded = false;
        self.image.clear();
    }
    fn loaded(&self) -> bool {
        self.loaded
    }
    fn guest_data(&self) -> &[u8] {
        if self.loaded {
            &self.module.data()[..self.module.memory_size() as usize]
        } else {
            &[]
        }
    }
    fn code_length(&self) -> i32 {
        self.module.code_length()
    }
}

/// Ledger service group for one trap (`uiImport_t`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiTrapGroup {
    Misc,
    Cvar,
    Command,
    Filesystem,
    Renderer,
    Sound,
    KeyInput,
    PcParser,
    Cinematics,
    ServerBrowser,
}

/// How dispatch settles one trap (#127 review 1, B1). Capability
/// traps decode onto the capability contexts a native game gets;
/// the legacy set's service traps route to
/// `RetainedServices::ui_trap`, whose default drops with the C
/// bad-trap wording; nothing returns a silent zero. Domain traps
/// are the module plumbing and the LAN browser answered here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiTrapRoute {
    Capability,
    Domain,
    Service,
    PcParser,
    Cinematics,
    CdKey,
}

/// Classification of every dispatched trap. `None` is a
/// bad trap in C too: `UI_CM_LOADMODEL` (30) and anything
/// outside `uiImport_t`.
pub fn classify(number: i32) -> Option<(UiTrapGroup, UiTrapRoute)> {
    use UiTrapGroup as G;
    use UiTrapRoute as R;
    Some(match number {
        0 => (G::Misc, R::Domain),
        1 | 2 | 64 => (G::Misc, R::Capability),
        3..=9 | 50 | 51 => (G::Cvar, R::Capability),
        10 | 11 => (G::Command, R::Capability),
        // EXEC_APPEND decodes onto `commands().queue`; EXEC_NOW
        // and EXEC_INSERT are the legacy set's immediate legs.
        12 => (G::Command, R::Domain),
        13..=16 | 86 => (G::Filesystem, R::Service),
        17 => (G::Filesystem, R::Capability),
        18..=27 | 29 | 55 | 56 | 80 => (G::Renderer, R::Capability),
        // UI_UPDATESCREEN: legacy nested refresh, which the
        // retained services do not perform (bad trap there).
        28 => (G::Renderer, R::Service),
        31 | 32 | 62 | 63 => (G::Sound, R::Capability),
        33..=36 | 39 | 41 => (G::KeyInput, R::Capability),
        // Overstrike and the catcher read stay on the console's
        // own copy (a second catcher owner the host has not
        // retired).
        37 | 38 | 40 => (G::KeyInput, R::Domain),
        42 => (G::Misc, R::Service),
        43 => (G::Misc, R::Domain),
        45 => (G::Misc, R::Capability),
        44 => (G::Misc, R::Service),
        46..=49 | 65..=70 | 73 | 74 | 82..=85 => (G::ServerBrowser, R::Domain),
        71 | 72 => (G::ServerBrowser, R::Service),
        52 => (G::Misc, R::Service),
        53 | 54 | 81 => (G::Misc, R::CdKey),
        57..=61 => (G::PcParser, R::PcParser),
        75..=79 => (G::Cinematics, R::Cinematics),
        87 => (G::Misc, R::Domain),
        100..=102 => (G::Misc, R::Domain),
        103..=108 => (G::Misc, R::Service),
        _ => return None,
    })
}

/// Trap name for transcripts (`uiImport_t`, ui_public.h).
pub fn ui_trap_name(number: i32) -> &'static str {
    match number {
        0 => "UI_ERROR",
        1 => "UI_PRINT",
        2 => "UI_MILLISECONDS",
        3 => "UI_CVAR_SET",
        4 => "UI_CVAR_VARIABLEVALUE",
        5 => "UI_CVAR_VARIABLESTRINGBUFFER",
        6 => "UI_CVAR_SETVALUE",
        7 => "UI_CVAR_RESET",
        8 => "UI_CVAR_CREATE",
        9 => "UI_CVAR_INFOSTRINGBUFFER",
        10 => "UI_ARGC",
        11 => "UI_ARGV",
        12 => "UI_CMD_EXECUTETEXT",
        13 => "UI_FS_FOPENFILE",
        14 => "UI_FS_READ",
        15 => "UI_FS_WRITE",
        16 => "UI_FS_FCLOSEFILE",
        17 => "UI_FS_GETFILELIST",
        18 => "UI_R_REGISTERMODEL",
        19 => "UI_R_REGISTERSKIN",
        20 => "UI_R_REGISTERSHADERNOMIP",
        21 => "UI_R_CLEARSCENE",
        22 => "UI_R_ADDREFENTITYTOSCENE",
        23 => "UI_R_ADDPOLYTOSCENE",
        24 => "UI_R_ADDLIGHTTOSCENE",
        25 => "UI_R_RENDERSCENE",
        26 => "UI_R_SETCOLOR",
        27 => "UI_R_DRAWSTRETCHPIC",
        28 => "UI_UPDATESCREEN",
        29 => "UI_CM_LERPTAG",
        30 => "UI_CM_LOADMODEL",
        31 => "UI_S_REGISTERSOUND",
        32 => "UI_S_STARTLOCALSOUND",
        33 => "UI_KEY_KEYNUMTOSTRINGBUF",
        34 => "UI_KEY_GETBINDINGBUF",
        35 => "UI_KEY_SETBINDING",
        36 => "UI_KEY_ISDOWN",
        37 => "UI_KEY_GETOVERSTRIKEMODE",
        38 => "UI_KEY_SETOVERSTRIKEMODE",
        39 => "UI_KEY_CLEARSTATES",
        40 => "UI_KEY_GETCATCHER",
        41 => "UI_KEY_SETCATCHER",
        42 => "UI_GETCLIPBOARDDATA",
        43 => "UI_GETGLCONFIG",
        44 => "UI_GETCLIENTSTATE",
        45 => "UI_GETCONFIGSTRING",
        46 => "UI_LAN_GETPINGQUEUECOUNT",
        47 => "UI_LAN_CLEARPING",
        48 => "UI_LAN_GETPING",
        49 => "UI_LAN_GETPINGINFO",
        50 => "UI_CVAR_REGISTER",
        51 => "UI_CVAR_UPDATE",
        52 => "UI_MEMORY_REMAINING",
        53 => "UI_GET_CDKEY",
        54 => "UI_SET_CDKEY",
        55 => "UI_R_REGISTERFONT",
        56 => "UI_R_MODELBOUNDS",
        57 => "UI_PC_ADD_GLOBAL_DEFINE",
        58 => "UI_PC_LOAD_SOURCE",
        59 => "UI_PC_FREE_SOURCE",
        60 => "UI_PC_READ_TOKEN",
        61 => "UI_PC_SOURCE_FILE_AND_LINE",
        62 => "UI_S_STOPBACKGROUNDTRACK",
        63 => "UI_S_STARTBACKGROUNDTRACK",
        64 => "UI_REAL_TIME",
        65 => "UI_LAN_GETSERVERCOUNT",
        66 => "UI_LAN_GETSERVERADDRESSSTRING",
        67 => "UI_LAN_GETSERVERINFO",
        68 => "UI_LAN_MARKSERVERVISIBLE",
        69 => "UI_LAN_UPDATEVISIBLEPINGS",
        70 => "UI_LAN_RESETPINGS",
        71 => "UI_LAN_LOADCACHEDSERVERS",
        72 => "UI_LAN_SAVECACHEDSERVERS",
        73 => "UI_LAN_ADDSERVER",
        74 => "UI_LAN_REMOVESERVER",
        75 => "UI_CIN_PLAYCINEMATIC",
        76 => "UI_CIN_STOPCINEMATIC",
        77 => "UI_CIN_RUNCINEMATIC",
        78 => "UI_CIN_DRAWCINEMATIC",
        79 => "UI_CIN_SETEXTENTS",
        80 => "UI_R_REMAP_SHADER",
        81 => "UI_VERIFY_CDKEY",
        82 => "UI_LAN_SERVERSTATUS",
        83 => "UI_LAN_GETSERVERPING",
        84 => "UI_LAN_SERVERISVISIBLE",
        85 => "UI_LAN_COMPARESERVERS",
        86 => "UI_FS_SEEK",
        87 => "UI_SET_PBCLSTATUS",
        100 => "UI_MEMSET",
        101 => "UI_MEMCPY",
        102 => "UI_STRNCPY",
        103 => "UI_SIN",
        104 => "UI_COS",
        105 => "UI_ATAN2",
        106 => "UI_SQRT",
        107 => "UI_FLOOR",
        108 => "UI_CEIL",
        _ => "UI_BAD_TRAP",
    }
}

/// `cbufExec_t` (q_shared.h:259-264).
const EXEC_NOW: i32 = 0;
const EXEC_INSERT: i32 = 1;

fn browser_list(source: i32) -> client::BrowserList {
    match source {
        0 => client::BrowserList::Local,
        3 => client::BrowserList::Favorites,
        _ => client::BrowserList::Global,
    }
}

/// Host trap dispatch sink over the typed host's state.
/// Capability traps decode onto the contexts a native game gets
/// ([`ClientCtx`] / [`SessionCtx`] around the same state); the
/// legacy set (file handles, LAN, PC, cinematics, clipboard, CD
/// key) and the module plumbing reach the state directly.
/// Effects, requests and cinematic legs queue on the state in
/// trap order. Catcher reads answer from `ConsoleUi`'s copy, as
/// before; a catcher write goes through `Input::set_catcher`,
/// which keeps both copies.
pub struct UiDispatch<'a> {
    pub state: &'a mut ClientState,
    pub transcript: &'a mut engine::observe::Record<UiEvent>,
    pub frame: FrameArgs,
    pub loader: &'a mut dyn FileLoader,
}

impl UiDispatch<'_> {
    fn ctx(&mut self) -> ClientCtx<'_> {
        ClientCtx::new(&mut *self.state)
    }
    fn answer(&mut self, trap: &Trap, ret: i32) -> Result<i32, Fault> {
        self.transcript.record(|| UiEvent::Trap {
            number: trap.number,
            args: trap.args,
            ret,
        });
        Ok(ret)
    }
    fn print(&mut self, line: Vec<u8>) {
        self.ctx().log().print(&line);
    }
    fn drain_script_warnings(&mut self, handle: i32) {
        for warning in self.state.script.take_warnings(handle) {
            self.print(warning.into_bytes());
        }
    }
}

impl UiTrapSink for UiDispatch<'_> {
    fn enter(&mut self, call: UiCall, guest: &dyn GuestAccess) {
        self.transcript.record(|| UiEvent::Enter(call));
        self.state
            .services
            .guest_call_hook(1, false, call.export(), guest, 0);
    }
    fn exit(&mut self, call: UiCall, value: i32, guest: &dyn GuestAccess) {
        self.transcript.record(|| UiEvent::Ret { call, value });
        self.state
            .services
            .guest_call_hook(1, true, call.export(), guest, value);
    }
    fn dispatch(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        self.state
            .services
            .guest_trap_hook(1, false, trap, guest, 0);
        let result = self.dispatch_inner(trap, guest);
        if let Ok(value) = result {
            self.state
                .services
                .guest_trap_hook(1, true, trap, guest, value);
        }
        result
    }
}

impl UiDispatch<'_> {
    fn dispatch_inner(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        let Some((_, route)) = classify(trap.number) else {
            return Err(Fault::Drop(format!("Bad UI system trap: {}", trap.number)));
        };
        match route {
            UiTrapRoute::Capability => self.capability_trap(trap, guest),
            UiTrapRoute::Service => {
                let ret = self.state.services.ui_trap(trap, guest)?;
                self.answer(trap, ret)
            }
            UiTrapRoute::CdKey => {
                // Named cut: no CD-key storage. Get writes the
                // empty string, set stores nothing, verify
                // answers invalid, as the STANDALONE C shape.
                if trap.number == 53 && trap.arg(2) > 0 {
                    guest.set_byte(trap.arg(1) as u32, 0);
                }
                self.answer(trap, 0)
            }
            UiTrapRoute::PcParser => self.pc_trap(trap, guest),
            UiTrapRoute::Cinematics => self.cin_trap(trap, guest),
            UiTrapRoute::Domain => self.domain_trap(trap, guest),
        }
    }

    /// The capability families, decoded onto the contexts.
    fn capability_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        let arg = |n: usize| trap.arg(n);
        let text = |guest: &dyn GuestAccess, n: usize| guest.string(arg(n) as u32);
        match trap.number {
            1 => {
                let line = text(guest, 1);
                self.print(line);
                self.answer(trap, 0)
            }
            2 => {
                let now = self.ctx().clock().milliseconds();
                self.answer(trap, now)
            }
            64 => {
                let time = self.ctx().clock().real_time();
                let seconds = guestio::write_real_time(guest, arg(1), &time);
                self.answer(trap, seconds)
            }
            // Cvars (cl_ui.c shapes): set, value as float bits,
            // string buffer, set value, reset, create, info
            // string buffer, register, update.
            3 => {
                let name = text(guest, 1);
                let value = text(guest, 2);
                self.ctx()
                    .cvars()
                    .set(&name, Some(&value))
                    .map_err(guestio::fault)?;
                self.answer(trap, 0)
            }
            4 => {
                let name = text(guest, 1);
                let value = self.ctx().cvars().value(&name);
                self.answer(trap, value.to_bits() as i32)
            }
            5 => {
                let name = text(guest, 1);
                let value = self.ctx().cvars().string(&name).unwrap_or(&[]).to_vec();
                guest.write_buffer(arg(2) as u32, arg(3), &value, BufferFill::Strncpyz);
                self.answer(trap, 0)
            }
            6 => {
                let name = text(guest, 1);
                let value = format!("{}", f32::from_bits(arg(2) as u32));
                self.ctx()
                    .cvars()
                    .set(&name, Some(value.as_bytes()))
                    .map_err(guestio::fault)?;
                self.answer(trap, 0)
            }
            7 => {
                let name = text(guest, 1);
                self.ctx().cvars().reset(&name);
                self.answer(trap, 0)
            }
            8 => {
                let name = text(guest, 1);
                let value = text(guest, 2);
                self.ctx()
                    .cvars()
                    .register(&name, &value, CvarFlags(arg(3)))
                    .map_err(guestio::fault)?;
                self.answer(trap, 0)
            }
            9 => {
                let info = self.ctx().cvars().info(CvarFlags(arg(1)));
                guest.write_buffer(arg(2) as u32, arg(3), &info, BufferFill::Strncpyz);
                self.answer(trap, 0)
            }
            50 => {
                let name = text(guest, 2);
                let default = text(guest, 3);
                let handle = self
                    .ctx()
                    .cvars()
                    .register(&name, &default, CvarFlags(arg(4)))
                    .map_err(guestio::fault)?;
                let handle = handle.0 as i32;
                let copy =
                    guestio::cvar_copy(self.ctx().cvars(), handle, -1)?.unwrap_or(GuestCopy {
                        handle,
                        modification_count: -1,
                        ..GuestCopy::default()
                    });
                guestio::write_cvar_copy(guest, arg(1), &copy);
                self.answer(trap, 0)
            }
            51 => {
                let at = arg(1) as u32;
                let (handle, count) = (guest.word(at), guest.word(at.wrapping_add(4)));
                if let Some(copy) = guestio::cvar_copy(self.ctx().cvars(), handle, count)? {
                    guestio::write_cvar_copy(guest, arg(1), &copy);
                }
                self.answer(trap, 0)
            }
            // Commands.
            10 => {
                let argc = self.ctx().commands().argc() as i32;
                self.answer(trap, argc)
            }
            11 => {
                let value = self.ctx().commands().argv(arg(1) as usize).to_vec();
                guest.write_buffer(arg(2) as u32, arg(3), &value, BufferFill::Strncpyz);
                self.answer(trap, 0)
            }
            // Files: the listing (handles are legacy).
            17 => {
                // GetFileList(path, extension, buffer, size)
                let dir = text(guest, 1);
                let ext = text(guest, 2);
                let names = self.ctx().vfs().list(&dir, &ext);
                let mut packed = Vec::new();
                let mut count = 0;
                for name in &names {
                    if packed.len() + name.len() + 1 > arg(4).max(0) as usize {
                        break;
                    }
                    packed.extend_from_slice(name);
                    packed.push(0);
                    count += 1;
                }
                guest.write_bytes(arg(3) as u32, &packed);
                self.answer(trap, count)
            }
            // Assets, scene and 2D (cl_ui.c argument shapes).
            18 => {
                let name = text(guest, 1);
                let handle = self.ctx().assets().register_model(&name);
                self.answer(trap, handle.0)
            }
            19 => {
                let name = text(guest, 1);
                let handle = self.ctx().assets().register_skin(&name);
                self.answer(trap, handle.0)
            }
            20 => {
                let name = text(guest, 1);
                let handle = self
                    .ctx()
                    .assets()
                    .register_shader(&name, true)
                    .map_err(guestio::fault)?;
                self.answer(trap, handle.0)
            }
            21 => {
                self.ctx().scene().clear();
                self.answer(trap, 0)
            }
            22 => {
                let entity = guestio::read_ref_entity(guest, arg(1) as u32);
                self.ctx().scene().add_entity(&entity);
                self.answer(trap, 0)
            }
            23 => {
                let verts = guestio::read_poly(guest, arg(3) as u32, 0, arg(2).max(0) as usize);
                self.ctx().scene().add_poly(ShaderHandle(arg(1)), &verts);
                self.answer(trap, 0)
            }
            24 => {
                let origin = guestio::vec3(guest, arg(1));
                self.ctx().scene().add_light(
                    origin,
                    trap.float_arg(2),
                    [trap.float_arg(3), trap.float_arg(4), trap.float_arg(5)],
                    false,
                );
                self.answer(trap, 0)
            }
            25 => {
                let view = guestio::read_ref_def(guest, arg(1) as u32);
                self.ctx().scene().render(&view).map_err(guestio::fault)?;
                self.answer(trap, 0)
            }
            26 => {
                let color = (arg(1) != 0).then(|| {
                    let at = arg(1) as u32;
                    [
                        guest.float(at),
                        guest.float(at + 4),
                        guest.float(at + 8),
                        guest.float(at + 12),
                    ]
                });
                self.ctx().draw2d().set_color(color);
                self.answer(trap, 0)
            }
            27 => {
                self.ctx().draw2d().draw_pic(
                    trap.float_arg(1),
                    trap.float_arg(2),
                    trap.float_arg(3),
                    trap.float_arg(4),
                    [
                        trap.float_arg(5),
                        trap.float_arg(6),
                        trap.float_arg(7),
                        trap.float_arg(8),
                    ],
                    ShaderHandle(arg(9)),
                );
                self.answer(trap, 0)
            }
            29 => {
                // LerpTag(tag, handle, start, end, frac, name)
                let name = text(guest, 6);
                let placed = self.ctx().assets().tag_transform(
                    ModelHandle(arg(2)),
                    arg(3),
                    arg(4),
                    trap.float_arg(5),
                    &name,
                );
                match placed {
                    Some((axis, origin)) => {
                        guestio::write_orientation(guest, arg(1) as u32, &axis, origin);
                        self.answer(trap, 1)
                    }
                    None => self.answer(trap, 0),
                }
            }
            55 => {
                let name = text(guest, 1);
                if let Some(font) = self.ctx().assets().register_font(&name, arg(2)) {
                    guestio::write_font(guest, arg(3) as u32, &font);
                }
                self.answer(trap, 0)
            }
            56 => {
                if let Some((mins, maxs)) = self.ctx().assets().model_bounds(ModelHandle(arg(1))) {
                    guest.write_bytes(arg(2) as u32, &guestio::vec3_bytes(mins));
                    guest.write_bytes(arg(3) as u32, &guestio::vec3_bytes(maxs));
                }
                self.answer(trap, 0)
            }
            80 => {
                let old = text(guest, 1);
                let new = text(guest, 2);
                let offset = text(guest, 3);
                self.ctx()
                    .assets()
                    .remap_shader(&old, &new, &offset)
                    .map_err(guestio::fault)?;
                self.answer(trap, 0)
            }
            // Sound.
            31 => {
                let name = text(guest, 1);
                let handle = self.ctx().assets().register_sound(&name);
                self.answer(trap, handle.0)
            }
            32 => {
                self.ctx()
                    .sound()
                    .start_local_sound(SoundHandle(arg(1)), arg(2));
                self.answer(trap, 0)
            }
            62 => {
                self.ctx().sound().stop_background_track();
                self.answer(trap, 0)
            }
            63 => {
                let intro = text(guest, 1);
                let loop_track = text(guest, 2);
                self.ctx()
                    .sound()
                    .start_background_track(&intro, &loop_track);
                self.answer(trap, 0)
            }
            // Input.
            33 => {
                let name = self.ctx().input().key_name(arg(1));
                guest.write_buffer(arg(2) as u32, arg(3), &name, BufferFill::Strncpyz);
                self.answer(trap, 0)
            }
            34 => {
                let binding = self.ctx().input().binding(arg(1));
                guest.write_buffer(arg(2) as u32, arg(3), &binding, BufferFill::Strncpyz);
                self.answer(trap, 0)
            }
            35 => {
                let binding = text(guest, 2);
                self.ctx().input().set_binding(arg(1), &binding);
                self.answer(trap, 0)
            }
            36 => {
                let down = self.ctx().input().is_down(arg(1));
                self.answer(trap, down as i32)
            }
            39 => {
                self.ctx().input().clear_states();
                self.answer(trap, 0)
            }
            41 => {
                // Don't allow the UI module to close the console
                // (cl_ui.c:895-897): the console copy's bit.
                let catcher = arg(1) | (self.state.console.catcher() & KEYCATCH_CONSOLE);
                self.ctx().input().set_catcher(KeyCatcher(catcher));
                self.answer(trap, 0)
            }
            // The gamestate's configstrings, as UI_GETCONFIGSTRING
            // (cl_ui.c:684-702) reads them: unset or out of range
            // writes one NUL and answers false.
            45 => {
                let value = SessionCtx::new(&mut *self.state)
                    .snapshots()
                    .configstring(arg(1) as u32)
                    .to_vec();
                if value.is_empty() {
                    if arg(3) > 0 {
                        guest.set_byte(arg(2) as u32, 0);
                    }
                    self.answer(trap, 0)
                } else {
                    guest.write_buffer(arg(2) as u32, arg(3), &value, BufferFill::Strncpyz);
                    self.answer(trap, 1)
                }
            }
            n => Err(Fault::Drop(format!("Bad UI system trap: {n}"))),
        }
    }

    /// Module plumbing, the immediate command legs, the console's
    /// catcher copy and the LAN browser.
    fn domain_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        let arg = |n: usize| trap.arg(n);
        let text = |guest: &dyn GuestAccess, n: usize| guest.string(arg(n) as u32);
        match trap.number {
            0 => Err(Fault::Drop(
                String::from_utf8_lossy(&text(guest, 1)).into_owned(),
            )),
            12 => {
                let command = text(guest, 2);
                if arg(1) != EXEC_NOW && arg(1) != EXEC_INSERT {
                    // EXEC_APPEND: Cbuf_AddText.
                    self.ctx().commands().queue(&command);
                    return self.answer(trap, 0);
                }
                // Legacy set: EXEC_NOW / EXEC_INSERT. The EXEC_NOW
                // rewrite (cl_ui.c:777-785): strncmp prefixes, so
                // snd_restartXYZ rewrites and quit must be exact
                // (the fifth compared byte is the NUL).
                let mut execute_now = arg(1) == EXEC_NOW;
                if execute_now
                    && (command.starts_with(b"snd_restart")
                        || command.starts_with(b"vid_restart")
                        || command == b"quit")
                {
                    let shown = &command[..command.len().min(11)];
                    let mut line = b"^3turning EXEC_NOW '".to_vec();
                    line.extend_from_slice(shown);
                    line.extend_from_slice(b"' into EXEC_INSERT\n");
                    self.print(line);
                    execute_now = false;
                }
                self.state.pending_requests.push(Request::RunCommand {
                    command,
                    redirect: client::RedirectTarget::None,
                    capture: false,
                    execute_now,
                    insert: !execute_now,
                });
                self.answer(trap, 0)
            }
            37 => {
                let overstrike = self.state.console.overstrike() as i32;
                self.answer(trap, overstrike)
            }
            38 => {
                self.state.console.set_overstrike(arg(1) != 0);
                self.answer(trap, 0)
            }
            40 => {
                let catcher = self.state.console.catcher();
                self.answer(trap, catcher)
            }
            43 => {
                let mut bytes = alloc::vec![0u8; guestio::GLCONFIG_SIZE];
                let n = self.state.core.glconfig.len().min(guestio::GLCONFIG_SIZE);
                bytes[..n].copy_from_slice(&self.state.core.glconfig[..n]);
                guest.write_bytes(arg(1) as u32, &bytes);
                self.answer(trap, 0)
            }
            // Server browser (cl_ui.c LAN_* through the shim
            // adapter): answers from the Rust browser domain.
            // Source mapping matches the shim adapter:
            // 0 local, 3 favorites, anything else global.
            46 => {
                let count = self.state.core.ping_queue_count();
                self.answer(trap, count)
            }
            47 => {
                self.state.core.clear_ping(arg(1));
                self.answer(trap, 0)
            }
            48 => {
                let (display, ping) = self.state.core.get_ping(arg(1), self.frame.now_ms);
                guest.write_buffer(arg(2) as u32, arg(3), &display, BufferFill::Strncpyz);
                guest.set_word(arg(4) as u32, ping);
                self.answer(trap, 0)
            }
            49 => {
                let info = self.state.core.get_ping_info(arg(1));
                guest.write_buffer(arg(2) as u32, arg(3), &info, BufferFill::Strncpyz);
                self.answer(trap, 0)
            }
            65 => {
                let count = self.state.core.browser_count(browser_list(arg(1)));
                self.answer(trap, count)
            }
            66 => {
                let display = self
                    .state
                    .core
                    .browser_entries(browser_list(arg(1)))
                    .get(arg(2) as usize)
                    .map(|entry| entry.endpoint.display.clone())
                    .unwrap_or_default();
                guest.write_buffer(arg(3) as u32, arg(4), &display, BufferFill::Strncpyz);
                self.answer(trap, 0)
            }
            67 => {
                let info = self
                    .state
                    .core
                    .browser_entries(browser_list(arg(1)))
                    .get(arg(2) as usize)
                    .map(|entry| {
                        format!(
                            "\\hostname\\{}\\mapname\\{}\\clients\\{}\\sv_maxclients\\{}\\ping\\{}\\minping\\{}\\maxping\\{}\\game\\{}\\gametype\\{}\\nettype\\{}\\addr\\{}\\punkbuster\\{}\\g_needpass\\{}\\g_humanplayers\\{}",
                            String::from_utf8_lossy(&entry.hostname),
                            String::from_utf8_lossy(&entry.mapname),
                            entry.clients,
                            entry.max_clients,
                            entry.ping_ms,
                            entry.min_ping,
                            entry.max_ping,
                            String::from_utf8_lossy(&entry.game),
                            entry.game_type,
                            entry.net_type,
                            String::from_utf8_lossy(&entry.endpoint.display),
                            entry.punkbuster,
                            entry.need_pass,
                            entry.human_players,
                        )
                        .into_bytes()
                    })
                    .unwrap_or_default();
                guest.write_buffer(arg(3) as u32, arg(4), &info, BufferFill::Strncpyz);
                self.answer(trap, 0)
            }
            68 => {
                self.state
                    .core
                    .mark_server_visible(browser_list(arg(1)), arg(2), arg(3) != 0);
                self.answer(trap, 0)
            }
            69 => {
                let (status, effects) = self
                    .state
                    .core
                    .update_visible_pings(browser_list(arg(1)), self.frame.now_ms);
                self.state.pending_effects.extend(effects.effects);
                self.answer(trap, status as i32)
            }
            73 => {
                let name = text(guest, 2);
                let address = text(guest, 3);
                let value = match self.state.transport.resolve(&address) {
                    Ok(facts) => self
                        .state
                        .core
                        .add_server(browser_list(arg(1)), &name, facts),
                    Err(_) => -1,
                };
                self.answer(trap, value)
            }
            74 => {
                let address = text(guest, 2);
                if let Ok(facts) = self.state.transport.resolve(&address) {
                    self.state.core.remove_server(browser_list(arg(1)), &facts);
                }
                self.answer(trap, 0)
            }
            82 => {
                let address = text(guest, 1);
                if address.is_empty() {
                    self.state.core.reset_status_requests();
                    self.answer(trap, 0)
                } else {
                    match self.state.transport.resolve(&address) {
                        Ok(facts) => {
                            let (ok, status, effects) =
                                self.state.core.poll_status(facts, self.frame.now_ms);
                            self.state.pending_effects.extend(effects.effects);
                            guest.write_buffer(
                                arg(2) as u32,
                                arg(3),
                                &status,
                                BufferFill::Strncpyz,
                            );
                            self.answer(trap, ok as i32)
                        }
                        Err(_) => self.answer(trap, 0),
                    }
                }
            }
            83 => {
                let ping = self.state.core.server_ping(browser_list(arg(1)), arg(2));
                self.answer(trap, ping)
            }
            84 => {
                let visible = self.state.core.server_visible(browser_list(arg(1)), arg(2));
                self.answer(trap, visible as i32)
            }
            85 => {
                let order = self.state.core.compare_servers(
                    browser_list(arg(1)),
                    arg(2),
                    arg(3),
                    arg(4),
                    arg(5),
                );
                self.answer(trap, order)
            }
            87 => self.answer(trap, 0),
            100 => {
                let len = arg(3).max(0) as usize;
                for i in 0..len {
                    guest.set_byte((arg(1) as u32).wrapping_add(i as u32), arg(2) as u8);
                }
                self.answer(trap, 0)
            }
            101 => {
                let len = arg(3).max(0) as usize;
                let mut bytes = alloc::vec![0u8; len];
                guest.bytes(arg(2) as u32, &mut bytes);
                guest.write_bytes(arg(1) as u32, &bytes);
                self.answer(trap, 0)
            }
            102 => {
                let len = arg(3).max(0) as usize;
                let mut bytes = alloc::vec![0u8; len];
                guest.bytes(arg(2) as u32, &mut bytes);
                let mut seen_nul = false;
                for (i, byte) in bytes.iter_mut().enumerate() {
                    if seen_nul {
                        *byte = 0;
                    } else if *byte == 0 {
                        seen_nul = true;
                    }
                    guest.set_byte((arg(1) as u32).wrapping_add(i as u32), *byte);
                }
                self.answer(trap, arg(1))
            }
            n => Err(Fault::Drop(format!("Bad UI system trap: {n}"))),
        }
    }

    fn pc_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        let arg = |n: usize| trap.arg(n);
        match trap.number {
            57 => {
                let define = String::from_utf8_lossy(&guest.string(arg(1) as u32)).into_owned();
                let ret = i32::from(self.state.script.add_global_define(&define).is_ok());
                self.answer(trap, ret)
            }
            58 => {
                let name = String::from_utf8_lossy(&guest.string(arg(1) as u32)).into_owned();
                let ret = self.state.script.load(self.loader, &name).unwrap_or(0);
                self.answer(trap, ret)
            }
            59 => {
                self.drain_script_warnings(arg(1));
                let ret = i32::from(self.state.script.free(arg(1)).is_ok());
                self.answer(trap, ret)
            }
            60 => {
                let result = self.state.script.read_token(self.loader, arg(1));
                self.drain_script_warnings(arg(1));
                match result {
                    Ok(Some(token)) => {
                        // pc_token_t (q_shared.h:757-763):
                        // type, subtype, intvalue, floatvalue,
                        // string[1024] at offset 16.
                        let at = arg(2) as u32;
                        guest.set_word(at, token.ty as i32);
                        guest.set_word(at.wrapping_add(4), token.subtype);
                        guest.set_word(at.wrapping_add(8), token.int_value);
                        guest.set_float(at.wrapping_add(12), token.float_value);
                        let bytes: Vec<u8> = token.text.chars().map(|c| c as u32 as u8).collect();
                        guest.write_buffer(at.wrapping_add(16), 1024, &bytes, BufferFill::Strncpyz);
                        self.answer(trap, 1)
                    }
                    _ => self.answer(trap, 0),
                }
            }
            61 => match self.state.script.file_and_line(arg(1)) {
                Ok((filename, line)) => {
                    guest.write_buffer(
                        arg(2) as u32,
                        1024,
                        filename.as_bytes(),
                        BufferFill::Strncpyz,
                    );
                    guest.set_word(arg(3) as u32, line);
                    self.answer(trap, 1)
                }
                Err(_) => self.answer(trap, 0),
            },
            n => Err(Fault::Drop(format!("Bad UI system trap: {n}"))),
        }
    }

    fn cin_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        let arg = |n: usize| trap.arg(n);
        match trap.number {
            75 => {
                // CIN_PlayCinematic(name, x, y, w, h, bits).
                let name = String::from_utf8_lossy(&guest.string(arg(1) as u32)).into_owned();
                let load_name = Cinematics::normalized_name(&name);
                let handle = match self
                    .loader
                    .load(&load_name)
                    .or_else(|| self.loader.load(&name))
                {
                    Some(bytes) => self.state.cinematics.play(&name, arg(6), bytes),
                    None => -1,
                };
                if handle >= 0 {
                    self.state
                        .cinematics
                        .set_extents(handle, arg(2), arg(3), arg(4), arg(5));
                }
                self.answer(trap, handle)
            }
            76 => {
                let (status, requests) = self.state.cinematics.stop(arg(1));
                self.state.pending_cin_requests.extend(requests);
                self.answer(trap, status as i32)
            }
            77 => {
                let (status, requests) = self.state.cinematics.run(arg(1), self.frame.now_ms);
                self.state.pending_cin_requests.extend(requests);
                self.answer(trap, status as i32)
            }
            78 => {
                self.state.pending_cin_draws.push(arg(1));
                self.answer(trap, 0)
            }
            79 => {
                self.state
                    .cinematics
                    .set_extents(arg(1), arg(2), arg(3), arg(4), arg(5));
                self.answer(trap, 0)
            }
            n => Err(Fault::Drop(format!("Bad UI system trap: {n}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest::GuestBytes;
    use client::{Effect, Step};

    use alloc::boxed::Box;
    use client::ClientCore;
    use engine::client::services::{InputService, RetainedServices};

    /// Legacy-set services: every trap-shaped call recorded and
    /// answered `1000 + number`; capability bodies are the trait
    /// defaults.
    #[derive(Default)]
    struct Services {
        ui_traps: Vec<i32>,
    }
    impl RetainedServices for Services {
        fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
            self
        }
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
        fn render_frame(&mut self, _args: FrameArgs) -> Step {
            Step::Done
        }
        fn audio_frame(&mut self, _args: FrameArgs) -> Step {
            Step::Done
        }
        fn ui_frame(&mut self, _args: FrameArgs) -> Step {
            Step::Done
        }
        fn console_frame(&mut self, _args: FrameArgs) -> Step {
            Step::Done
        }
        fn cinematic_frame(&mut self, _args: FrameArgs) -> Step {
            Step::Done
        }
        fn voice_frame(&mut self, _args: FrameArgs) -> Step {
            Step::Done
        }
        fn avi_frame(&mut self, _args: FrameArgs) -> Step {
            Step::Done
        }
        fn ui_trap(&mut self, trap: &Trap, _guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
            self.ui_traps.push(trap.number);
            Ok(1000 + trap.number)
        }
    }

    struct NoInput;
    impl InputService for NoInput {
        fn poll(&mut self, _core: &mut ClientCore) -> Step {
            Step::Done
        }
    }

    struct Loader(Vec<(&'static str, Vec<u8>)>);
    impl FileLoader for Loader {
        fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
            let name = filename;
            self.0
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, b)| b.clone())
        }
    }

    struct Harness {
        state: ClientState,
        transcript: engine::observe::Record<UiEvent>,
        loader: Loader,
        guest: GuestBytes,
    }
    impl Harness {
        fn new() -> Self {
            let transport = netcode::transport::InMemoryTransport::new(
                netcode::transport::Capabilities {
                    max_datagram: 1400,
                    broadcast: true,
                    multicast: true,
                    discovery: true,
                    master_server: true,
                    authorize_server: true,
                    resolve: true,
                },
                Vec::new(),
            );
            Self {
                state: ClientState::new(
                    ClientCore::default(),
                    Box::new(transport),
                    Box::new(Services::default()),
                    Box::new(NoInput),
                ),
                transcript: engine::observe::Record::new(),
                loader: Loader(Vec::new()),
                guest: GuestBytes::new(1 << 16),
            }
        }
        fn trap(&mut self, number: i32, args: &[i32]) -> Result<i32, Fault> {
            let mut dispatch = UiDispatch {
                state: &mut self.state,
                transcript: &mut self.transcript,
                frame: FrameArgs {
                    now_ms: 1000,
                    ..FrameArgs::default()
                },
                loader: &mut self.loader,
            };
            dispatch.dispatch(&Trap::new(number, args), &mut self.guest)
        }
        fn ui_traps(&self) -> &[i32] {
            &self
                .state
                .services
                .as_any()
                .downcast_ref::<Services>()
                .expect("test services")
                .ui_traps
        }
        fn put_str(&mut self, at: u32, text: &str) {
            self.guest.write_bytes(at, text.as_bytes());
            self.guest.set_byte(at + text.len() as u32, 0);
        }
    }

    #[test]
    fn export_table_matches_ui_public() {
        let cases = [
            (UiCall::GetApiVersion, (0, [0; 3], 0)),
            (UiCall::Init { in_game_load: true }, (1, [1, 0, 0], 1)),
            (UiCall::Shutdown, (2, [0; 3], 0)),
            (
                UiCall::KeyEvent {
                    key: 27,
                    down: true,
                },
                (3, [27, 1, 0], 2),
            ),
            (UiCall::MouseEvent { dx: 3, dy: -2 }, (4, [3, -2, 0], 2)),
            (UiCall::Refresh { time_ms: 42 }, (5, [42, 0, 0], 1)),
            (UiCall::IsFullscreen, (6, [0; 3], 0)),
            (UiCall::SetActiveMenu { menu: 1 }, (7, [1, 0, 0], 1)),
            (
                UiCall::ConsoleCommand { real_time_ms: 7 },
                (8, [7, 0, 0], 1),
            ),
            (
                UiCall::DrawConnectScreen { overlay: false },
                (9, [0, 0, 0], 1),
            ),
            (UiCall::HasUniqueCdKey, (10, [0; 3], 0)),
        ];
        for (call, expected) in cases {
            assert_eq!(call.export(), expected, "{call:?}");
        }
    }

    #[test]
    fn classification_covers_96_dispatched_traps() {
        let mut counts = [0usize; 10];
        let mut total = 0;
        for n in (0..=87).chain(100..=108) {
            assert_ne!(ui_trap_name(n), "UI_BAD_TRAP", "trap {n} named");
            if n == 30 {
                assert_eq!(classify(n), None, "UI_CM_LOADMODEL has no C case");
                continue;
            }
            let (group, _) = classify(n).unwrap_or_else(|| panic!("trap {n} classified"));
            counts[group as usize] += 1;
            total += 1;
        }
        assert_eq!(total, 96);
        // Ledger groups: misc 22, cvar 9, command 3, fs 6,
        // renderer 15, sound 4, key 9, PC 5, cin 5, LAN 18.
        assert_eq!(counts, [22, 9, 3, 6, 15, 4, 9, 5, 5, 18]);
        assert_eq!(classify(88), None);
        assert_eq!(classify(109), None);
        assert_eq!(classify(-1), None);
    }

    #[test]
    fn domain_answers_and_cdkey_empty() {
        let mut h = Harness::new();
        // E4.6: argv traps answer from Rust command_argv.
        h.state
            .core
            .set_command_argv(alloc::vec![b"ui".to_vec(), b"arg".to_vec()]);
        assert_eq!(h.trap(10, &[]), Ok(2));
        assert_eq!(h.trap(11, &[1, 100, 16]), Ok(0));
        assert_eq!(h.guest.string(100), b"arg");
        assert!(h.ui_traps().is_empty());
        h.put_str(200, "hello\n");
        assert_eq!(h.trap(1, &[200]), Ok(0));
        assert!(
            matches!(&h.state.pending_effects[0], Effect::Console { line, .. } if line == b"hello\n")
        );
        // CD key: get writes empty, set stores nothing,
        // verify answers invalid.
        h.guest.set_byte(300, b'X');
        assert_eq!(h.trap(53, &[300, 17]), Ok(0));
        assert_eq!(h.guest.byte(300), 0);
        h.put_str(320, "AAAAAAAAAAAAAAAA");
        assert_eq!(h.trap(54, &[320]), Ok(0));
        assert_eq!(h.trap(53, &[300, 17]), Ok(0));
        assert_eq!(h.guest.string(300), b"");
        assert_eq!(h.trap(81, &[320, 320]), Ok(0));
        // Configstring unset answers false with one NUL.
        h.guest.set_byte(400, b'X');
        assert_eq!(h.trap(45, &[3, 400, 16]), Ok(0));
        assert_eq!(h.guest.byte(400), 0);
        h.state.core.configstrings =
            alloc::vec![Vec::new(), Vec::new(), Vec::new(), b"dm6".to_vec()];
        assert_eq!(h.trap(45, &[3, 400, 16]), Ok(1));
        assert_eq!(h.guest.string(400), b"dm6");
        // Bad traps drop with C wording, including 30.
        assert_eq!(
            h.trap(30, &[]),
            Err(Fault::Drop(String::from("Bad UI system trap: 30")))
        );
        assert_eq!(
            h.trap(999, &[]),
            Err(Fault::Drop(String::from("Bad UI system trap: 999")))
        );
    }

    #[test]
    fn exec_now_rewrite_rule() {
        let mut h = Harness::new();
        for (command, rewritten) in [
            ("quit", true),
            ("quit now", false),
            ("snd_restart", true),
            ("snd_restartXYZ", true),
            ("vid_restart", true),
            ("map dm6", false),
        ] {
            h.put_str(100, command);
            assert_eq!(h.trap(12, &[0, 100]), Ok(0), "{command}");
            let Request::RunCommand {
                execute_now,
                insert,
                ..
            } = h.state.pending_requests.last().unwrap()
            else {
                panic!("run command request");
            };
            assert_eq!(*execute_now, !rewritten, "{command}");
            assert_eq!(*insert, rewritten, "{command}");
        }
        // EXEC_APPEND never rewrites and never prints.
        // It decodes onto `ClientCommands::queue` (Cbuf_AddText).
        let prints = h.state.pending_effects.len();
        h.put_str(100, "quit");
        assert_eq!(h.trap(12, &[2, 100]), Ok(0));
        assert_eq!(h.state.pending_effects.len(), prints);
        let Request::RunCommand {
            execute_now,
            insert,
            command,
            ..
        } = h.state.pending_requests.last().unwrap()
        else {
            panic!("run command request");
        };
        assert!(!execute_now);
        assert!(!insert);
        assert_eq!(command.as_slice(), b"quit");
        // EXEC_INSERT inserts without the rewrite print.
        h.put_str(100, "vid_restart");
        assert_eq!(h.trap(12, &[1, 100]), Ok(0));
        assert_eq!(h.state.pending_effects.len(), prints);
        let Request::RunCommand {
            execute_now,
            insert,
            ..
        } = h.state.pending_requests.last().unwrap()
        else {
            panic!("run command request");
        };
        assert!(!execute_now);
        assert!(insert);
        assert!(h.state.pending_effects.iter().any(|e| matches!(e,
            Effect::Console { line, .. } if line.starts_with(b"^3turning EXEC_NOW 'quit'"))));
    }

    #[test]
    fn key_traps_read_rust_state() {
        let mut h = Harness::new();
        // E4.6: binding and key-down traps answer from the
        // Rust input owner, never the retained mirror.
        h.put_str(100, "+attack");
        assert_eq!(h.trap(35, &[340, 100]), Ok(0));
        assert_eq!(h.state.core.binding(340), b"+attack");
        assert_eq!(h.trap(34, &[340, 200, 16]), Ok(0));
        assert_eq!(h.guest.string(200), b"+attack");
        assert_eq!(h.trap(36, &[363]), Ok(0));
        h.state.core.input.keys_down[363] = true;
        assert_eq!(h.trap(36, &[363]), Ok(1));
        assert_eq!(h.trap(39, &[]), Ok(0));
        assert!(!h.state.core.input.keys_down[363]);
        assert!(h.ui_traps().is_empty());
        assert_eq!(h.trap(37, &[]), Ok(0));
        assert_eq!(h.trap(38, &[1]), Ok(0));
        assert_eq!(h.trap(37, &[]), Ok(1));
        // Catcher: UI cannot close the console.
        h.state.console.set_catcher(1);
        assert_eq!(h.trap(41, &[2]), Ok(0));
        assert_eq!(h.trap(40, &[]), Ok(3));
        assert_eq!(h.state.core.input.catcher, 3);
        // Key names: table, printable, semicolon, hex quirk.
        for (key, name) in [
            (27, &b"ESCAPE"[..]),
            (340, b"PAD0_A"),
            (363, b"PAD0_LEFTTRIGGER"),
            (97, b"a"),
            (59, b"SEMICOLON"),
            (371, b"0xn3"),
            (-1, b"<KEY NOT FOUND>"),
            (372, b"<OUT OF RANGE>"),
        ] {
            assert_eq!(keynum_to_string(key), name, "key {key}");
        }
        assert_eq!(client::KEYNAMES.len(), 249);
        // Names back to keys: every table name in any case.
        for &(key, name) in client::KEYNAMES {
            assert_eq!(key_for_name(name.as_bytes()), Some(key), "{name}");
            assert_eq!(key_for_name(name.to_lowercase().as_bytes()), Some(key));
        }
        for (name, key) in [
            (&b"W"[..], Some(119)),
            (b"`", Some(96)),
            (b"0xb2", Some(178)),
            (b"0x", None),
            (b"0x+1", None),
            (b"0x174", None),
            (b"nokey", None),
            (b"", None),
        ] {
            assert_eq!(key_for_name(name), key, "{name:?}");
        }
    }

    #[test]
    fn service_traps_route_and_drop_loudly_by_default() {
        let mut h = Harness::new();
        // Capability traps never reach the legacy set: model
        // registration decodes onto `Assets` (no renderer: 0).
        h.put_str(100, "models/x.md3");
        assert_eq!(h.trap(18, &[100]), Ok(0));
        // File handles are the legacy set.
        assert_eq!(h.trap(13, &[100, 200, 0]), Ok(1013));
        // LAN count answers from the browser domain (empty
        // global list); cache seed stays a service trap.
        assert_eq!(h.trap(65, &[1]), Ok(0));
        assert_eq!(h.trap(71, &[]), Ok(1071));
        assert_eq!(h.ui_traps(), &[13, 71]);
        struct Bare;
        impl RetainedServices for Bare {
            fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
                self
            }
            fn as_any(&self) -> &dyn core::any::Any {
                self
            }
            fn render_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
            fn audio_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
            fn ui_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
            fn console_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
            fn cinematic_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
            fn voice_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
            fn avi_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
        }
        let mut bare = Bare;
        let mut guest = GuestBytes::new(4096);
        assert_eq!(
            bare.ui_trap(&Trap::new(13, &[]), &mut guest),
            Err(Fault::Drop(String::from("Bad UI system trap: 13")))
        );
    }

    #[test]
    fn pc_leg_reads_tokens_from_script() {
        let mut h = Harness::new();
        h.loader = Loader(alloc::vec![(
            "menu.txt",
            b"itemDef { name \"play\" }".to_vec()
        )]);
        h.put_str(100, "menu.txt");
        let handle = h.trap(58, &[100]).expect("load");
        assert!(handle >= 1, "handle {handle}");
        assert_eq!(h.trap(60, &[handle, 1000]), Ok(1));
        assert_eq!(h.guest.string(1016), b"itemDef");
        assert_eq!(h.guest.word(1000), 4);
        assert_eq!(h.trap(61, &[handle, 2000, 3000]), Ok(1));
        assert_eq!(h.guest.string(2000), b"menu.txt");
        assert_eq!(h.guest.word(3000), 1);
        assert_eq!(h.trap(59, &[handle]), Ok(1));
        assert_eq!(h.trap(60, &[handle, 1000]), Ok(0));
        h.put_str(100, "missing.txt");
        assert_eq!(h.trap(58, &[100]), Ok(0));
    }

    #[test]
    fn cinematic_leg_play_run_stop() {
        let mut h = Harness::new();
        // Minimal RoQ: signature chunk plus quad info, the
        // shape formats tests build; reuse through loader.
        h.loader = Loader(alloc::vec![("intro.roq", roq_fixture())]);
        h.put_str(100, "intro.roq");
        let handle = h.trap(75, &[100, 0, 0, 640, 480, 0]).expect("play");
        assert_eq!(handle, 0);
        assert_eq!(h.state.cinematics.draw_info(handle), None);
        assert_eq!(h.trap(79, &[handle, 10, 20, 320, 240]), Ok(0));
        // Run at frame time 1000: start anchors there.
        assert_eq!(h.trap(77, &[handle]), Ok(1));
        assert_eq!(h.trap(78, &[handle]), Ok(0));
        let (status, _) = h.state.cinematics.stop(handle);
        assert_eq!(status as i32, 2);
        assert_eq!(h.trap(76, &[handle]), Ok(2));
        h.put_str(100, "missing.roq");
        assert_eq!(h.trap(75, &[100, 0, 0, 1, 1, 0]), Ok(-1));
    }

    fn roq_fixture() -> Vec<u8> {
        // Signature 0x1084, fps 30; quad info 16x16. Enough
        // for play to accept; frame decode is formats' check.
        let mut bytes = Vec::new();
        let chunk = |bytes: &mut Vec<u8>, id: u16, payload: &[u8], arg: u16| {
            bytes.extend_from_slice(&id.to_le_bytes());
            bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes()[..3]);
            bytes.extend_from_slice(&arg.to_le_bytes());
            bytes.extend_from_slice(payload);
        };
        chunk(&mut bytes, 0x1084, &[], 30);
        let mut info = Vec::new();
        info.extend_from_slice(&16u16.to_le_bytes());
        info.extend_from_slice(&16u16.to_le_bytes());
        info.extend_from_slice(&8u16.to_le_bytes());
        info.extend_from_slice(&8u16.to_le_bytes());
        chunk(&mut bytes, 0x1001, &info, 0);
        bytes
    }
}
