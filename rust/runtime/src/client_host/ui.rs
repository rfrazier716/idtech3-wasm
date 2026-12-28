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
//!
//! `UI_UPDATESCREEN` (28) is a domain trap, not a service
//! trap: `SCR_UpdateScreen` reaches a nested UI refresh, so
//! dispatch answers with the Tier 0 nested-step protocol
//! (`sdk_types::HostStep`) and the guest drive loop enters
//! the refresh below the suspended trap, exactly as the
//! cgame update-screen path does. Screen calls before and
//! after the refresh settle through `RetainedServices` in
//! order; a cgame draw in that order settles through the
//! same service leg, because the cgame guest is a sibling
//! borrow this dispatch does not hold.

use alloc::{format, string::String, vec::Vec};
use client::{ClientCore, Effect, ScreenCall, ScreenFacts};
use qvm::{Activation, Exit, GuestMemory, Module, ModuleError};
use script::{FileLoader, SourceSet};

use super::{FrameArgs, Request, RetainedServices};
use crate::cinematics::{CinRequest, Cinematics};
use crate::console_ui::{ConsoleUi, KEYCATCH_CONSOLE};
use crate::output::Fault;
use crate::server_host::{BufferFill, GuestAccess, Trap};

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
    Screen(ScreenCall),
}

/// How dispatch settles one trap. `Nested` is
/// `UI_UPDATESCREEN`: run this nested UI call, then finish
/// the suspended trap through `nested_done`. The step type
/// is the SDK contract's, so the QVM adapter and a native UI
/// drive re-entrancy the same way.
pub type UiTrapStep = sdk_types::HostStep<i32, UiCall>;

pub trait UiTrapSink {
    fn dispatch(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<UiTrapStep, Fault>;
    fn nested_done(
        &mut self,
        call: UiCall,
        answer: Result<i32, Fault>,
        guest: &mut dyn GuestAccess,
    ) -> Result<UiTrapStep, Fault>;
    fn enter(&mut self, _call: UiCall, _guest: &dyn GuestAccess) {}
    fn exit(&mut self, _call: UiCall, _value: i32, _guest: &dyn GuestAccess) {}
}

/// UI guest surface. The real QVM ([`QvmUi`]) and test fakes
/// sit behind this; trap dispatch is the host's.
/// One UI dispatch value, both faces: the trap sink
/// the QVM guest traps into and the typed host a native
/// module calls. Neither face is encoded into the other.
pub trait UiSink: UiTrapSink {
    fn ui_host(&mut self) -> &mut dyn ui_api::UiHost;
}

pub trait UiGuest {
    fn call(&mut self, sink: &mut dyn UiSink, call: UiCall) -> Result<i32, Fault>;
    /// Whether loading reads a `vm/ui.qvm` image. A
    /// native SDK module is linked into the binary and
    /// names no image.
    fn needs_image(&self) -> bool {
        true
    }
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
}

struct Frame {
    activation: Activation,
    call: UiCall,
    trap: Option<(Trap, u32)>,
}

fn vm_fault(fault: impl core::fmt::Debug) -> Fault {
    Fault::Drop(format!("VM fault in UI guest: {fault:?}"))
}

impl QvmUi {
    pub fn empty() -> Self {
        Self {
            module: Module::empty(),
            image: Vec::new(),
            loaded: false,
        }
    }
    pub fn load_image(image: &[u8]) -> Result<Self, ModuleError> {
        Ok(Self {
            module: Module::load(image)?,
            image: image.to_vec(),
            loaded: true,
        })
    }
}

impl QvmUi {
    fn enter(&mut self, call: UiCall, stack_top: u32) -> Result<Frame, Fault> {
        let mut memory = GuestMemory::new(self.module.data_mut())
            .expect("module allocation is a power of two plus guard");
        let activation =
            Activation::enter(&mut memory, stack_top, &call.words()).map_err(vm_fault)?;
        Ok(Frame {
            activation,
            call,
            trap: None,
        })
    }
    fn drive(&mut self, sink: &mut dyn UiTrapSink, first: Frame) -> Result<i32, Fault> {
        let mut stack = alloc::vec![first];
        loop {
            let frame = stack.last_mut().expect("stack never empties mid-drive");
            let exit = {
                let (program, data) = self.module.program_and_data_mut();
                let mut memory =
                    GuestMemory::new(data).expect("module allocation is a power of two plus guard");
                frame
                    .activation
                    .run(program, &mut memory)
                    .map_err(vm_fault)?
            };
            match exit {
                Exit::Return(value) => {
                    let done = stack.pop().expect("the returning frame");
                    {
                        let memory = GuestMemory::new(self.module.data_mut())
                            .expect("module allocation is a power of two plus guard");
                        sink.exit(done.call, value.as_i32(), &memory);
                    }
                    let Some(parent) = stack.last_mut() else {
                        return Ok(value.as_i32());
                    };
                    let (trap, stack_top) = parent
                        .trap
                        .take()
                        .expect("a frame below the top is suspended on a trap");
                    let step = {
                        let mut memory = GuestMemory::new(self.module.data_mut())
                            .expect("module allocation is a power of two plus guard");
                        sink.nested_done(done.call, Ok(value.as_i32()), &mut memory)?
                    };
                    self.settle(sink, &mut stack, trap, stack_top, step)?;
                }
                Exit::Trap { args, stack_top } => {
                    let trap = {
                        let memory = GuestMemory::new(self.module.data_mut())
                            .expect("module allocation is a power of two plus guard");
                        let mut words = [0i32; abi::TRAP_ARGS];
                        for (i, word) in words.iter_mut().enumerate() {
                            *word = memory.word(args.wrapping_add(4 * i as u32));
                        }
                        Trap::new(words[0], &words[1..])
                    };
                    let step = {
                        let mut memory = GuestMemory::new(self.module.data_mut())
                            .expect("module allocation is a power of two plus guard");
                        sink.dispatch(&trap, &mut memory)?
                    };
                    self.settle(sink, &mut stack, trap, stack_top, step)?;
                }
            }
        }
    }
    fn settle(
        &mut self,
        sink: &mut dyn UiTrapSink,
        stack: &mut Vec<Frame>,
        trap: Trap,
        stack_top: u32,
        step: UiTrapStep,
    ) -> Result<(), Fault> {
        match step {
            sdk_types::HostStep::Done(value) => {
                let frame = stack.last_mut().expect("the suspended frame");
                let memory = GuestMemory::new(self.module.data_mut())
                    .expect("module allocation is a power of two plus guard");
                frame
                    .activation
                    .answer(&memory, abi::Word::from_i32(value))
                    .map_err(vm_fault)
            }
            sdk_types::HostStep::Nested(call) => {
                // The nested call enters below the suspended
                // trap's stack top, as VM_Call nesting does
                // through vm->programStack.
                stack.last_mut().expect("the suspended frame").trap = Some((trap, stack_top));
                {
                    let memory = GuestMemory::new(self.module.data_mut())
                        .expect("module allocation is a power of two plus guard");
                    sink.enter(call, &memory);
                }
                let nested = self.enter(call, stack_top)?;
                stack.push(nested);
                Ok(())
            }
        }
    }
}

impl UiGuest for QvmUi {
    fn call(&mut self, sink: &mut dyn UiSink, call: UiCall) -> Result<i32, Fault> {
        if !self.loaded {
            return Err(Fault::Drop(String::from("VM_Create on UI failed")));
        }
        // Enter hook before Activation writes the frame
        // header, so the transcript recorder snapshots guest
        // memory before host stack writes (VM_Call order).
        {
            let memory = GuestMemory::new(self.module.data_mut())
                .expect("module allocation is a power of two plus guard");
            sink.enter(call, &memory);
        }
        let first = self.enter(call, self.module.memory_size())?;
        self.drive(sink as &mut dyn UiTrapSink, first)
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

/// How dispatch settles one trap. Service traps route to
/// `RetainedServices::ui_trap`, whose default drops with
/// the C bad-trap wording; nothing returns a silent zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiTrapRoute {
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
        0 | 1 => (G::Misc, R::Domain),
        2 => (G::Misc, R::Service),
        3..=9 | 50 | 51 => (G::Cvar, R::Service),
        // E4.6: argv and key traps answer from the Rust
        // owner (command_argv seeded by the shim before the
        // UI console-command call; bindings/down state in
        // client input). The retained keys[] mirror is
        // written by the binder diff, never read by traps.
        10 | 11 => (G::Command, R::Domain),
        12 => (G::Command, R::Domain),
        13..=17 | 86 => (G::Filesystem, R::Service),
        18..=27 | 29 | 55 | 56 | 80 => (G::Renderer, R::Service),
        // UI_UPDATESCREEN: SCR_UpdateScreen nests a refresh.
        28 => (G::Renderer, R::Domain),
        31 | 32 | 62 | 63 => (G::Sound, R::Service),
        33..=41 => (G::KeyInput, R::Domain),
        42 => (G::Misc, R::Service),
        43 | 45 => (G::Misc, R::Domain),
        44 => (G::Misc, R::Service),
        46..=49 | 65..=70 | 73 | 74 | 82..=85 => (G::ServerBrowser, R::Domain),
        71 | 72 => (G::ServerBrowser, R::Service),
        52 => (G::Misc, R::Service),
        53 | 54 | 81 => (G::Misc, R::CdKey),
        57..=61 => (G::PcParser, R::PcParser),
        64 => (G::Misc, R::Service),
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

/// File bytes for PC sources and cinematic streams. The
/// product loader reads the VFS; tests serve fixtures.
/// Names arrive as the guest spelled them.
pub trait UiFileLoader {
    fn load(&mut self, name: &str) -> Option<Vec<u8>>;
}

struct ScriptLoader<'a>(&'a mut dyn UiFileLoader);
impl FileLoader for ScriptLoader<'_> {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
        self.0.load(filename)
    }
}

const GLCONFIG_SIZE: usize = 1024 * 3 + 8192 + 17 * 4;
/// `cbufExec_t` (q_shared.h:259-264).
const EXEC_NOW: i32 = 0;

fn browser_list(source: i32) -> client::BrowserList {
    match source {
        0 => client::BrowserList::Local,
        3 => client::BrowserList::Favorites,
        _ => client::BrowserList::Global,
    }
}

/// Host trap dispatch sink: split borrows, ordered effects.
/// Catcher truth for UI traps is `ConsoleUi` (E2.3); the
/// client core catcher mirrors on set until wiring names
/// the single owner and deletes the other copy.
pub struct UiDispatch<'a, S: RetainedServices, T: netcode::transport::Transport> {
    pub core: &'a mut ClientCore,
    pub transport: &'a mut T,
    pub services: &'a mut S,
    pub effects: &'a mut Vec<Effect>,
    pub requests: &'a mut Vec<Request>,
    pub transcript: &'a mut Vec<UiEvent>,
    pub frame: FrameArgs,
    pub console: &'a mut ConsoleUi,
    pub cinematics: &'a mut Cinematics,
    /// Frame/audio/alter-state requests the player settled,
    /// in order, for the wiring slice to perform.
    pub cin_requests: &'a mut Vec<CinRequest>,
    pub cin_draws: &'a mut Vec<i32>,
    pub script: &'a mut SourceSet,
    pub loader: &'a mut dyn UiFileLoader,
    pub screen_facts: ScreenFacts,
    /// Screen calls after the nested refresh (UI_UPDATESCREEN).
    pub pending_screen: Vec<ScreenCall>,
    pub pending_trap: Option<Trap>,
}

impl<S: RetainedServices, T: netcode::transport::Transport> UiDispatch<'_, S, T> {
    fn answer(&mut self, trap: &Trap, ret: i32) -> Result<UiTrapStep, Fault> {
        self.transcript.push(UiEvent::Trap {
            number: trap.number,
            args: trap.args,
            ret,
        });
        Ok(sdk_types::HostStep::Done(ret))
    }
    fn perform_screen(&mut self, calls: &[ScreenCall]) {
        for call in calls {
            self.transcript.push(UiEvent::Screen(*call));
            if *call == ScreenCall::UiIsFullscreen {
                self.screen_facts.ui_fullscreen = self.services.ui_is_fullscreen();
            }
            // A cgame draw in this order settles through the
            // service leg: the cgame guest is a sibling borrow
            // this dispatch does not hold, so it cannot nest
            // here the way the refresh does.
            self.services.screen_call(*call, self.frame);
        }
    }
    /// Perform screen calls up to the first UI refresh.
    /// Returns the nested refresh call when the order reaches
    /// one, with the remaining calls pending for nested_done.
    /// A second refresh in the pending order nests again from
    /// nested_done, so order is preserved however many
    /// refreshes one screen update carries.
    fn settle_screen(&mut self, calls: Vec<ScreenCall>) -> Option<UiCall> {
        let refresh = calls.iter().position(|c| *c == ScreenCall::UiRefresh);
        match refresh {
            Some(index) => {
                self.perform_screen(&calls[..index]);
                self.transcript.push(UiEvent::Screen(ScreenCall::UiRefresh));
                self.pending_screen = calls[index + 1..].to_vec();
                Some(UiCall::Refresh {
                    time_ms: self.frame.now_ms,
                })
            }
            None => {
                self.perform_screen(&calls);
                None
            }
        }
    }
    /// SCR_UpdateScreen performance (cl_scrn.c), as values
    /// from the client core plus the nested refresh.
    fn update_screen(&mut self) -> Option<UiCall> {
        let (calls, effects) = self.core.update_screen(&self.screen_facts);
        self.effects.extend(effects.effects);
        self.settle_screen(calls)
    }
    fn print(&mut self, line: Vec<u8>) {
        self.effects.push(Effect::Console {
            line,
            developer: false,
        });
    }
    fn drain_script_warnings(&mut self, handle: i32) {
        for warning in self.script.take_warnings(handle) {
            self.print(warning.into_bytes());
        }
    }
}

impl<S: RetainedServices, T: netcode::transport::Transport> UiTrapSink for UiDispatch<'_, S, T> {
    fn enter(&mut self, call: UiCall, guest: &dyn GuestAccess) {
        self.transcript.push(UiEvent::Enter(call));
        self.services.ui_call_hook(false, call, guest, 0);
    }
    fn exit(&mut self, call: UiCall, value: i32, guest: &dyn GuestAccess) {
        self.transcript.push(UiEvent::Ret { call, value });
        self.services.ui_call_hook(true, call, guest, value);
    }
    fn dispatch(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<UiTrapStep, Fault> {
        self.services.ui_trap_hook(false, trap, guest, 0);
        let result = self.dispatch_inner(trap, guest);
        if let Ok(sdk_types::HostStep::Done(value)) = result {
            self.services.ui_trap_hook(true, trap, guest, value);
        }
        result
    }
    fn nested_done(
        &mut self,
        _call: UiCall,
        answer: Result<i32, Fault>,
        guest: &mut dyn GuestAccess,
    ) -> Result<UiTrapStep, Fault> {
        answer?;
        let pending = core::mem::take(&mut self.pending_screen);
        if let Some(call) = self.settle_screen(pending) {
            return Ok(sdk_types::HostStep::Nested(call));
        }
        let trap = self.pending_trap.take().expect("updatescreen trap pending");
        self.services.ui_trap_hook(true, &trap, guest, 0);
        self.answer(&trap, 0)
    }
}

impl<S: RetainedServices, T: netcode::transport::Transport> UiDispatch<'_, S, T> {
    fn dispatch_inner(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<UiTrapStep, Fault> {
        let arg = |n: usize| trap.arg(n);
        let text = |guest: &dyn GuestAccess, n: usize| guest.string(arg(n) as u32);
        let Some((_, route)) = classify(trap.number) else {
            return Err(Fault::Drop(format!("Bad UI system trap: {}", trap.number)));
        };
        match route {
            UiTrapRoute::Service => {
                let ret = self.services.ui_trap(trap, guest)?;
                self.answer(trap, ret)
            }
            UiTrapRoute::CdKey => {
                // Named cut: no CD-key storage. Get writes the
                // empty string, set stores nothing, verify
                // answers invalid, as the STANDALONE C shape.
                if trap.number == 53 && arg(2) > 0 {
                    guest.set_byte(arg(1) as u32, 0);
                }
                self.answer(trap, 0)
            }
            UiTrapRoute::PcParser => self.pc_trap(trap, guest),
            UiTrapRoute::Cinematics => self.cin_trap(trap, guest),
            UiTrapRoute::Domain => match trap.number {
                0 => Err(Fault::Drop(
                    String::from_utf8_lossy(&text(guest, 1)).into_owned(),
                )),
                1 => {
                    let line = text(guest, 1);
                    self.print(line);
                    self.answer(trap, 0)
                }
                10 => self.answer(trap, self.core.command_argv.len() as i32),
                11 => {
                    let value = self
                        .core
                        .command_argv
                        .get(arg(1) as usize)
                        .cloned()
                        .unwrap_or_default();
                    guest.write_buffer(arg(2) as u32, arg(3), &value, BufferFill::Strncpyz);
                    self.answer(trap, 0)
                }
                12 => {
                    // EXEC_NOW rewrite (cl_ui.c:777-785):
                    // strncmp prefixes, so snd_restartXYZ
                    // rewrites and quit must be exact (the
                    // fifth compared byte is the NUL).
                    let command = text(guest, 2);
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
                    self.requests.push(Request::RunCommand {
                        command,
                        redirect: client::RedirectTarget::None,
                        capture: false,
                        execute_now,
                        insert: arg(1) == 1 || (arg(1) == EXEC_NOW && !execute_now),
                    });
                    self.answer(trap, 0)
                }
                28 => match self.update_screen() {
                    // UI_UPDATESCREEN (cl_ui.c): the screen
                    // order reaches a nested refresh; the trap
                    // settles in nested_done after the rest of
                    // the screen calls perform.
                    Some(call) => {
                        self.pending_trap = Some(*trap);
                        Ok(sdk_types::HostStep::Nested(call))
                    }
                    None => self.answer(trap, 0),
                },
                33 => {
                    let name = keynum_to_string(arg(1));
                    guest.write_buffer(arg(2) as u32, arg(3), &name, BufferFill::Strncpyz);
                    self.answer(trap, 0)
                }
                34 => {
                    let binding = self.core.binding(arg(1)).to_vec();
                    guest.write_buffer(arg(2) as u32, arg(3), &binding, BufferFill::Strncpyz);
                    self.answer(trap, 0)
                }
                35 => {
                    let binding = text(guest, 2);
                    self.core.set_binding(arg(1), &binding);
                    self.answer(trap, 0)
                }
                36 => {
                    let down = usize::try_from(arg(1))
                        .ok()
                        .and_then(|key| self.core.input.keys_down.get(key))
                        .copied()
                        .unwrap_or(false);
                    self.answer(trap, down as i32)
                }
                37 => self.answer(trap, self.console.overstrike() as i32),
                38 => {
                    self.console.set_overstrike(arg(1) != 0);
                    self.answer(trap, 0)
                }
                39 => {
                    let effects = self.core.clear_key_states(self.frame.now_ms as u32);
                    self.effects.extend(effects.effects);
                    // Mirror leg: retained down/repeat copy
                    // zeroes in settle, without re-entering
                    // key routing (Rust already parsed the
                    // binding-up effects above).
                    self.effects.push(Effect::Lifecycle {
                        call: client::LifecycleCall::ClearKeyStates,
                    });
                    self.answer(trap, 0)
                }
                40 => self.answer(trap, self.console.catcher()),
                41 => {
                    // Don't allow the UI module to close the
                    // console (cl_ui.c:895-897).
                    let catcher = arg(1) | (self.console.catcher() & KEYCATCH_CONSOLE);
                    self.console.set_catcher(catcher);
                    let effects = self.core.set_key_catcher(catcher, self.frame.now_ms as u32);
                    self.effects.extend(effects.effects);
                    self.answer(trap, 0)
                }
                43 => {
                    let mut bytes = alloc::vec![0u8; GLCONFIG_SIZE];
                    let n = self.core.glconfig.len().min(GLCONFIG_SIZE);
                    bytes[..n].copy_from_slice(&self.core.glconfig[..n]);
                    guest.write_bytes(arg(1) as u32, &bytes);
                    self.answer(trap, 0)
                }
                45 => {
                    // GetConfigString (cl_ui.c:684-702): unset
                    // or out of range writes one NUL, answers
                    // false.
                    let value = usize::try_from(arg(1))
                        .ok()
                        .and_then(|index| self.core.configstrings.get(index))
                        .filter(|value| !value.is_empty());
                    match value {
                        Some(value) => {
                            let value = value.clone();
                            guest.write_buffer(arg(2) as u32, arg(3), &value, BufferFill::Strncpyz);
                            self.answer(trap, 1)
                        }
                        None => {
                            if arg(3) > 0 {
                                guest.set_byte(arg(2) as u32, 0);
                            }
                            self.answer(trap, 0)
                        }
                    }
                }
                // Server browser (cl_ui.c LAN_* through the shim
                // adapter): answers from the Rust browser domain.
                // Source mapping matches the shim adapter:
                // 0 local, 3 favorites, anything else global.
                46 => self.answer(trap, self.core.ping_queue_count()),
                47 => {
                    self.core.clear_ping(arg(1));
                    self.answer(trap, 0)
                }
                48 => {
                    let (display, ping) = self.core.get_ping(arg(1), self.frame.now_ms);
                    guest.write_buffer(arg(2) as u32, arg(3), &display, BufferFill::Strncpyz);
                    guest.set_word(arg(4) as u32, ping);
                    self.answer(trap, 0)
                }
                49 => {
                    let info = self.core.get_ping_info(arg(1));
                    guest.write_buffer(arg(2) as u32, arg(3), &info, BufferFill::Strncpyz);
                    self.answer(trap, 0)
                }
                65 => self.answer(trap, self.core.browser_count(browser_list(arg(1)))),
                66 => {
                    let display = self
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
                    self.core
                        .mark_server_visible(browser_list(arg(1)), arg(2), arg(3) != 0);
                    self.answer(trap, 0)
                }
                69 => {
                    let (status, effects) = self
                        .core
                        .update_visible_pings(browser_list(arg(1)), self.frame.now_ms);
                    self.effects.extend(effects.effects);
                    self.answer(trap, status as i32)
                }
                73 => {
                    let name = text(guest, 2);
                    let address = text(guest, 3);
                    let value = match self.transport.resolve(&address) {
                        Ok(facts) => self.core.add_server(browser_list(arg(1)), &name, facts),
                        Err(_) => -1,
                    };
                    self.answer(trap, value)
                }
                74 => {
                    let address = text(guest, 2);
                    if let Ok(facts) = self.transport.resolve(&address) {
                        self.core.remove_server(browser_list(arg(1)), &facts);
                    }
                    self.answer(trap, 0)
                }
                82 => {
                    let address = text(guest, 1);
                    if address.is_empty() {
                        self.core.reset_status_requests();
                        self.answer(trap, 0)
                    } else {
                        match self.transport.resolve(&address) {
                            Ok(facts) => {
                                let (ok, status, effects) =
                                    self.core.poll_status(facts, self.frame.now_ms);
                                self.effects.extend(effects.effects);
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
                83 => self.answer(trap, self.core.server_ping(browser_list(arg(1)), arg(2))),
                84 => self.answer(
                    trap,
                    self.core.server_visible(browser_list(arg(1)), arg(2)) as i32,
                ),
                85 => self.answer(
                    trap,
                    self.core
                        .compare_servers(browser_list(arg(1)), arg(2), arg(3), arg(4), arg(5)),
                ),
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
            },
        }
    }
}

impl<S: RetainedServices, T: netcode::transport::Transport> UiDispatch<'_, S, T> {
    fn pc_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<UiTrapStep, Fault> {
        let arg = |n: usize| trap.arg(n);
        match trap.number {
            57 => {
                let define = String::from_utf8_lossy(&guest.string(arg(1) as u32)).into_owned();
                let ret = i32::from(self.script.add_global_define(&define).is_ok());
                self.answer(trap, ret)
            }
            58 => {
                let name = String::from_utf8_lossy(&guest.string(arg(1) as u32)).into_owned();
                let ret = self
                    .script
                    .load(&mut ScriptLoader(self.loader), &name)
                    .unwrap_or(0);
                self.answer(trap, ret)
            }
            59 => {
                self.drain_script_warnings(arg(1));
                let ret = i32::from(self.script.free(arg(1)).is_ok());
                self.answer(trap, ret)
            }
            60 => {
                let result = self
                    .script
                    .read_token(&mut ScriptLoader(self.loader), arg(1));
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
            61 => match self.script.file_and_line(arg(1)) {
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

    fn cin_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<UiTrapStep, Fault> {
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
                    Some(bytes) => self.cinematics.play(&name, arg(6), bytes),
                    None => -1,
                };
                if handle >= 0 {
                    self.cinematics
                        .set_extents(handle, arg(2), arg(3), arg(4), arg(5));
                }
                self.answer(trap, handle)
            }
            76 => {
                let (status, requests) = self.cinematics.stop(arg(1));
                self.cin_requests.extend(requests);
                self.answer(trap, status as i32)
            }
            77 => {
                let (status, requests) = self.cinematics.run(arg(1), self.frame.now_ms);
                self.cin_requests.extend(requests);
                self.answer(trap, status as i32)
            }
            78 => {
                self.cin_draws.push(arg(1));
                self.answer(trap, 0)
            }
            79 => {
                self.cinematics
                    .set_extents(arg(1), arg(2), arg(3), arg(4), arg(5));
                self.answer(trap, 0)
            }
            n => Err(Fault::Drop(format!("Bad UI system trap: {n}"))),
        }
    }
}

/// `Key_KeynumToString` (cl_retained.c:1049-1078): printable
/// ASCII as itself except quote and semicolon, then the
/// keynames table, then the hex fallback with C's nibble
/// arithmetic, quirk included for keys above 255.
pub fn keynum_to_string(keynum: i32) -> Vec<u8> {
    if keynum == -1 {
        return b"<KEY NOT FOUND>".to_vec();
    }
    if !(0..372).contains(&keynum) {
        return b"<OUT OF RANGE>".to_vec();
    }
    if keynum > 32 && keynum < 127 && keynum != b'"' as i32 && keynum != b';' as i32 {
        return alloc::vec![keynum as u8];
    }
    for &(num, name) in KEYNAMES {
        if num == keynum {
            return name.as_bytes().to_vec();
        }
    }
    let i = keynum >> 4;
    let j = keynum & 15;
    let hi = if i > 9 {
        (i - 10) as u8 + b'a'
    } else {
        i as u8 + b'0'
    };
    let lo = if j > 9 {
        (j - 10) as u8 + b'a'
    } else {
        j as u8 + b'0'
    };
    alloc::vec![b'0', b'x', hi, lo]
}

/// keynames (cl_retained.c:226-475) with keycodes.h values,
/// generated once and pinned by test below.
const KEYNAMES: &[(i32, &str)] = &[
    (9, "TAB"),
    (13, "ENTER"),
    (27, "ESCAPE"),
    (32, "SPACE"),
    (127, "BACKSPACE"),
    (132, "UPARROW"),
    (133, "DOWNARROW"),
    (134, "LEFTARROW"),
    (135, "RIGHTARROW"),
    (136, "ALT"),
    (137, "CTRL"),
    (138, "SHIFT"),
    (128, "COMMAND"),
    (129, "CAPSLOCK"),
    (145, "F1"),
    (146, "F2"),
    (147, "F3"),
    (148, "F4"),
    (149, "F5"),
    (150, "F6"),
    (151, "F7"),
    (152, "F8"),
    (153, "F9"),
    (154, "F10"),
    (155, "F11"),
    (156, "F12"),
    (157, "F13"),
    (158, "F14"),
    (159, "F15"),
    (139, "INS"),
    (140, "DEL"),
    (141, "PGDN"),
    (142, "PGUP"),
    (143, "HOME"),
    (144, "END"),
    (178, "MOUSE1"),
    (179, "MOUSE2"),
    (180, "MOUSE3"),
    (181, "MOUSE4"),
    (182, "MOUSE5"),
    (184, "MWHEELUP"),
    (183, "MWHEELDOWN"),
    (185, "JOY1"),
    (186, "JOY2"),
    (187, "JOY3"),
    (188, "JOY4"),
    (189, "JOY5"),
    (190, "JOY6"),
    (191, "JOY7"),
    (192, "JOY8"),
    (193, "JOY9"),
    (194, "JOY10"),
    (195, "JOY11"),
    (196, "JOY12"),
    (197, "JOY13"),
    (198, "JOY14"),
    (199, "JOY15"),
    (200, "JOY16"),
    (201, "JOY17"),
    (202, "JOY18"),
    (203, "JOY19"),
    (204, "JOY20"),
    (205, "JOY21"),
    (206, "JOY22"),
    (207, "JOY23"),
    (208, "JOY24"),
    (209, "JOY25"),
    (210, "JOY26"),
    (211, "JOY27"),
    (212, "JOY28"),
    (213, "JOY29"),
    (214, "JOY30"),
    (215, "JOY31"),
    (216, "JOY32"),
    (217, "AUX1"),
    (218, "AUX2"),
    (219, "AUX3"),
    (220, "AUX4"),
    (221, "AUX5"),
    (222, "AUX6"),
    (223, "AUX7"),
    (224, "AUX8"),
    (225, "AUX9"),
    (226, "AUX10"),
    (227, "AUX11"),
    (228, "AUX12"),
    (229, "AUX13"),
    (230, "AUX14"),
    (231, "AUX15"),
    (232, "AUX16"),
    (160, "KP_HOME"),
    (161, "KP_UPARROW"),
    (162, "KP_PGUP"),
    (163, "KP_LEFTARROW"),
    (164, "KP_5"),
    (165, "KP_RIGHTARROW"),
    (166, "KP_END"),
    (167, "KP_DOWNARROW"),
    (168, "KP_PGDN"),
    (169, "KP_ENTER"),
    (170, "KP_INS"),
    (171, "KP_DEL"),
    (172, "KP_SLASH"),
    (173, "KP_MINUS"),
    (174, "KP_PLUS"),
    (175, "KP_NUMLOCK"),
    (176, "KP_STAR"),
    (177, "KP_EQUALS"),
    (131, "PAUSE"),
    (59, "SEMICOLON"),
    (233, "WORLD_0"),
    (234, "WORLD_1"),
    (235, "WORLD_2"),
    (236, "WORLD_3"),
    (237, "WORLD_4"),
    (238, "WORLD_5"),
    (239, "WORLD_6"),
    (240, "WORLD_7"),
    (241, "WORLD_8"),
    (242, "WORLD_9"),
    (243, "WORLD_10"),
    (244, "WORLD_11"),
    (245, "WORLD_12"),
    (246, "WORLD_13"),
    (247, "WORLD_14"),
    (248, "WORLD_15"),
    (249, "WORLD_16"),
    (250, "WORLD_17"),
    (251, "WORLD_18"),
    (252, "WORLD_19"),
    (253, "WORLD_20"),
    (254, "WORLD_21"),
    (255, "WORLD_22"),
    (256, "WORLD_23"),
    (257, "WORLD_24"),
    (258, "WORLD_25"),
    (259, "WORLD_26"),
    (260, "WORLD_27"),
    (261, "WORLD_28"),
    (262, "WORLD_29"),
    (263, "WORLD_30"),
    (264, "WORLD_31"),
    (265, "WORLD_32"),
    (266, "WORLD_33"),
    (267, "WORLD_34"),
    (268, "WORLD_35"),
    (269, "WORLD_36"),
    (270, "WORLD_37"),
    (271, "WORLD_38"),
    (272, "WORLD_39"),
    (273, "WORLD_40"),
    (274, "WORLD_41"),
    (275, "WORLD_42"),
    (276, "WORLD_43"),
    (277, "WORLD_44"),
    (278, "WORLD_45"),
    (279, "WORLD_46"),
    (280, "WORLD_47"),
    (281, "WORLD_48"),
    (282, "WORLD_49"),
    (283, "WORLD_50"),
    (284, "WORLD_51"),
    (285, "WORLD_52"),
    (286, "WORLD_53"),
    (287, "WORLD_54"),
    (288, "WORLD_55"),
    (289, "WORLD_56"),
    (290, "WORLD_57"),
    (291, "WORLD_58"),
    (292, "WORLD_59"),
    (293, "WORLD_60"),
    (294, "WORLD_61"),
    (295, "WORLD_62"),
    (296, "WORLD_63"),
    (297, "WORLD_64"),
    (298, "WORLD_65"),
    (299, "WORLD_66"),
    (300, "WORLD_67"),
    (301, "WORLD_68"),
    (302, "WORLD_69"),
    (303, "WORLD_70"),
    (304, "WORLD_71"),
    (305, "WORLD_72"),
    (306, "WORLD_73"),
    (307, "WORLD_74"),
    (308, "WORLD_75"),
    (309, "WORLD_76"),
    (310, "WORLD_77"),
    (311, "WORLD_78"),
    (312, "WORLD_79"),
    (313, "WORLD_80"),
    (314, "WORLD_81"),
    (315, "WORLD_82"),
    (316, "WORLD_83"),
    (317, "WORLD_84"),
    (318, "WORLD_85"),
    (319, "WORLD_86"),
    (320, "WORLD_87"),
    (321, "WORLD_88"),
    (322, "WORLD_89"),
    (323, "WORLD_90"),
    (324, "WORLD_91"),
    (325, "WORLD_92"),
    (326, "WORLD_93"),
    (327, "WORLD_94"),
    (328, "WORLD_95"),
    (329, "WINDOWS"),
    (330, "COMPOSE"),
    (331, "MODE"),
    (332, "HELP"),
    (333, "PRINT"),
    (334, "SYSREQ"),
    (335, "SCROLLOCK"),
    (336, "BREAK"),
    (337, "MENU"),
    (130, "POWER"),
    (338, "EURO"),
    (339, "UNDO"),
    (340, "PAD0_A"),
    (341, "PAD0_B"),
    (342, "PAD0_X"),
    (343, "PAD0_Y"),
    (344, "PAD0_BACK"),
    (345, "PAD0_GUIDE"),
    (346, "PAD0_START"),
    (347, "PAD0_LEFTSTICK_CLICK"),
    (348, "PAD0_RIGHTSTICK_CLICK"),
    (349, "PAD0_LEFTSHOULDER"),
    (350, "PAD0_RIGHTSHOULDER"),
    (351, "PAD0_DPAD_UP"),
    (352, "PAD0_DPAD_DOWN"),
    (353, "PAD0_DPAD_LEFT"),
    (354, "PAD0_DPAD_RIGHT"),
    (355, "PAD0_LEFTSTICK_LEFT"),
    (356, "PAD0_LEFTSTICK_RIGHT"),
    (357, "PAD0_LEFTSTICK_UP"),
    (358, "PAD0_LEFTSTICK_DOWN"),
    (359, "PAD0_RIGHTSTICK_LEFT"),
    (360, "PAD0_RIGHTSTICK_RIGHT"),
    (361, "PAD0_RIGHTSTICK_UP"),
    (362, "PAD0_RIGHTSTICK_DOWN"),
    (363, "PAD0_LEFTTRIGGER"),
    (364, "PAD0_RIGHTTRIGGER"),
    (365, "PAD0_MISC1"),
    (366, "PAD0_PADDLE1"),
    (367, "PAD0_PADDLE2"),
    (368, "PAD0_PADDLE3"),
    (369, "PAD0_PADDLE4"),
    (370, "PAD0_TOUCHPAD"),
];

impl<S: RetainedServices, T: netcode::transport::Transport> UiSink for UiDispatch<'_, S, T> {
    fn ui_host(&mut self) -> &mut dyn ui_api::UiHost {
        self
    }
}

impl<S: RetainedServices, T: netcode::transport::Transport> ui_api::LegacyUi
    for UiDispatch<'_, S, T>
{
}

/// The typed host face of the UI dispatch: domain
/// answers from the client core and console, service
/// answers from the typed `RetainedServices` legs over
/// the same subsystems the trap face settles. No word
/// frame is encoded anywhere in this path.
impl<S: RetainedServices, T: netcode::transport::Transport> ui_api::UiHost
    for UiDispatch<'_, S, T>
{
    fn print(&mut self, message: &str) {
        self.print(message.as_bytes().to_vec());
    }
    fn milliseconds(&mut self) -> i32 {
        self.services.typed_milliseconds()
    }
    fn cvar_register(&mut self, name: &str, default: &str, flags: u32) -> sdk_types::CvarValue {
        self.services.typed_cvar_register(name, default, flags)
    }
    fn cvar_update(&mut self, name: &str) -> sdk_types::CvarValue {
        self.services.typed_cvar_update(name)
    }
    fn cvar_set(&mut self, name: &str, value: &str) {
        self.services.typed_cvar_set(name, value);
    }
    fn cvar_string(&mut self, name: &str) -> String {
        self.services.typed_cvar_string(name)
    }
    fn cvar_value(&mut self, name: &str) -> f32 {
        self.services.typed_cvar_value(name)
    }
    fn cmd_execute_text(
        &mut self,
        mode: ui_api::ExecMode,
        command: &str,
    ) -> Result<ui_api::UiStep, sdk_types::ModuleFault> {
        // EXEC_NOW rewrite (cl_ui.c:777-785), the same
        // observable stock behavior the trap face applies.
        let mut execute_now = mode == ui_api::ExecMode::Now;
        if execute_now
            && (command.starts_with("snd_restart")
                || command.starts_with("vid_restart")
                || command == "quit")
        {
            let shown = &command[..command.len().min(11)];
            self.print(format!("^3turning EXEC_NOW '{shown}' into EXEC_INSERT\n").into_bytes());
            execute_now = false;
        }
        // Queued through the request leg; the command
        // buffer is composition state this dispatch does
        // not hold, so immediate execution settles after
        // the current module call rather than nesting
        // inside it.
        self.requests.push(Request::RunCommand {
            command: command.as_bytes().to_vec(),
            redirect: client::RedirectTarget::None,
            capture: false,
            execute_now,
            insert: mode == ui_api::ExecMode::Insert
                || (mode == ui_api::ExecMode::Now && !execute_now),
        });
        Ok(sdk_types::HostStep::Done(()))
    }
    fn argv(&mut self) -> Vec<String> {
        self.core
            .command_argv
            .iter()
            .map(|arg| String::from_utf8_lossy(arg).into_owned())
            .collect()
    }
    fn update_screen(&mut self) -> Result<ui_api::UiStep, sdk_types::ModuleFault> {
        match UiDispatch::update_screen(self) {
            Some(call) => match super::native::sdk_ui_call(call) {
                Some(sdk_call) => Ok(sdk_types::HostStep::Nested(sdk_call)),
                None => Ok(sdk_types::HostStep::Done(())),
            },
            None => Ok(sdk_types::HostStep::Done(())),
        }
    }
    fn gl_config(&mut self) -> ui_api::GlConfig {
        let width = self.screen_facts.vid_width;
        let height = self.screen_facts.vid_height;
        ui_api::GlConfig {
            vid_width: width,
            vid_height: height,
            window_aspect: if height != 0 {
                width as f32 / height as f32
            } else {
                0.0
            },
            display_frequency: 0,
            is_fullscreen: false,
            stereo_enabled: self.screen_facts.stereo_enabled,
            smp_active: false,
        }
    }
    fn client_state(&mut self) -> ui_api::ClientState {
        ui_api::ClientState {
            conn_state: match self.core.state {
                client::SessionState::Disconnected => 0,
                client::SessionState::Challenging => 1,
                client::SessionState::Connecting => 2,
                client::SessionState::Connected => 3,
                client::SessionState::Loading => 4,
                client::SessionState::Primed => 5,
                client::SessionState::Active | client::SessionState::Demo => 6,
            },
            connect_packet_count: self.core.connect_packet_count,
            client_num: self.core.client_num,
            server_name: String::from_utf8_lossy(&self.core.settings.server_name).into_owned(),
            update_info_string: String::new(),
            message_string: String::from_utf8_lossy(&self.core.server_message).into_owned(),
        }
    }
    fn configstring(&mut self, index: usize) -> String {
        self.core
            .configstrings
            .get(index)
            .map(|value| String::from_utf8_lossy(value).into_owned())
            .unwrap_or_default()
    }
    fn clipboard(&mut self) -> String {
        // Empty until the read leg settles through the
        // host request queue, as the trap face answers.
        String::new()
    }
    fn register_model(&mut self, name: &str) -> sdk_types::ModelHandle {
        self.services.typed_register_model(name)
    }
    fn register_skin(&mut self, name: &str) -> sdk_types::SkinHandle {
        self.services.typed_register_skin(name)
    }
    fn register_shader_no_mip(&mut self, name: &str) -> sdk_types::ShaderHandle {
        self.services.typed_register_shader(name, false)
    }
    fn register_font(&mut self, name: &str, point_size: i32) -> sdk_types::FontHandle {
        self.services.typed_register_font(name, point_size)
    }
    fn model_bounds(
        &mut self,
        model: sdk_types::ModelHandle,
    ) -> (sdk_types::Vec3, sdk_types::Vec3) {
        self.services.typed_model_bounds(model)
    }
    fn clear_scene(&mut self) {
        self.services.typed_clear_scene();
    }
    fn render_scene(&mut self, view: &sdk_types::SceneView) {
        self.services.typed_render_scene(
            view,
            self.screen_facts.vid_width,
            self.screen_facts.vid_height,
        );
    }
    fn set_color(&mut self, color: Option<[f32; 4]>) {
        self.services.typed_set_color(color);
    }
    #[allow(clippy::too_many_arguments)]
    fn draw_stretch_pic(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        s1: f32,
        t1: f32,
        s2: f32,
        t2: f32,
        shader: sdk_types::ShaderHandle,
    ) {
        self.services
            .typed_draw_stretch_pic(x, y, width, height, s1, t1, s2, t2, shader);
    }
    fn remap_shader(&mut self, old: &str, new: &str, time_offset: &str) {
        self.services.typed_remap_shader(old, new, time_offset);
    }
    fn register_sound(&mut self, name: &str) -> sdk_types::SoundHandle {
        self.services.typed_register_sound(name)
    }
    fn start_local_sound(&mut self, sound: sdk_types::SoundHandle, channel: i32) {
        self.services.typed_start_local_sound(sound, channel);
    }
    fn start_background_track(&mut self, intro: &str, loop_track: &str) {
        self.services
            .typed_start_background_track(intro, loop_track);
    }
    fn stop_background_track(&mut self) {
        self.services.typed_stop_background_track();
    }
    fn key_is_down(&mut self, key: i32) -> bool {
        self.core.key_is_down(key)
    }
    fn key_binding(&mut self, key: i32) -> String {
        String::from_utf8_lossy(self.core.binding(key)).into_owned()
    }
    fn set_key_binding(&mut self, key: i32, binding: &str) {
        self.core.set_binding(key, binding.as_bytes());
    }
    fn key_name(&mut self, key: i32) -> String {
        String::from_utf8_lossy(&keynum_to_string(key)).into_owned()
    }
    fn key_catcher(&mut self) -> i32 {
        self.console.catcher()
    }
    fn set_key_catcher(&mut self, catcher: i32) {
        // Don't allow the UI module to close the console
        // (cl_ui.c:895-897).
        let catcher = catcher | (self.console.catcher() & KEYCATCH_CONSOLE);
        self.console.set_catcher(catcher);
        let effects = self.core.set_key_catcher(catcher, self.frame.now_ms as u32);
        self.effects.extend(effects.effects);
    }
    fn clear_key_states(&mut self) {
        let effects = self.core.clear_key_states(self.frame.now_ms as u32);
        self.effects.extend(effects.effects);
        self.effects.push(Effect::Lifecycle {
            call: client::LifecycleCall::ClearKeyStates,
        });
    }
    fn read_file(&mut self, name: &str) -> Option<Vec<u8>> {
        self.services.typed_read_file(name)
    }
    fn file_list(&mut self, directory: &str, extension: &str) -> Vec<String> {
        self.services.typed_file_list(directory, extension)
    }
    fn cvar_set_value(&mut self, name: &str, value: f32) {
        self.services
            .typed_cvar_set(name, &alloc::format!("{value}"));
    }
    fn cvar_reset(&mut self, name: &str) {
        self.services.typed_cvar_reset(name);
    }
    fn cvar_create(&mut self, name: &str, value: &str, flags: u32) {
        self.services.typed_cvar_create(name, value, flags);
    }
    fn cvar_info_string(&mut self, flags: u32) -> String {
        self.services.typed_cvar_info_string(flags)
    }
    fn write_file(&mut self, name: &str, bytes: &[u8]) -> bool {
        self.services.typed_write_file(name, bytes)
    }
    fn add_ref_entity(&mut self, entity: &sdk_types::RefEntity) {
        self.services.typed_add_ref_entity(entity);
    }
    fn add_poly(
        &mut self,
        shader: sdk_types::ShaderHandle,
        verts: &[(sdk_types::Vec3, [f32; 2], [u8; 4])],
    ) {
        self.services.typed_add_poly(shader, verts);
    }
    fn add_light(&mut self, origin: sdk_types::Vec3, intensity: f32, color: [f32; 3]) {
        self.services
            .typed_add_light(origin, intensity, color, false);
    }
    fn lerp_tag(
        &mut self,
        model: sdk_types::ModelHandle,
        start_frame: i32,
        end_frame: i32,
        fraction: f32,
        tag: &str,
    ) -> Option<(sdk_types::Vec3, [sdk_types::Vec3; 3])> {
        self.services
            .typed_lerp_tag(model, start_frame, end_frame, fraction, tag)
    }
    fn key_overstrike_mode(&mut self) -> bool {
        self.console.overstrike()
    }
    fn set_key_overstrike_mode(&mut self, overstrike: bool) {
        self.console.set_overstrike(overstrike);
    }
    fn cinematic(&mut self, call: sdk_types::Cinematic) -> i32 {
        self.services.typed_cinematic(call)
    }
    fn resume(
        &mut self,
        _call: ui_api::UiCall,
        _answer: ui_api::UiAnswer,
    ) -> Result<ui_api::UiStep, sdk_types::ModuleFault> {
        let pending = core::mem::take(&mut self.pending_screen);
        if let Some(call) = self.settle_screen(pending)
            && let Some(sdk_call) = super::native::sdk_ui_call(call)
        {
            return Ok(sdk_types::HostStep::Nested(sdk_call));
        }
        Ok(sdk_types::HostStep::Done(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_host::GuestBytes;
    use client::{Effect, Step};

    #[derive(Default)]
    struct Services {
        ui_traps: Vec<i32>,
        screen_calls: Vec<ScreenCall>,
    }
    impl RetainedServices for Services {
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
        fn screen_call(&mut self, call: ScreenCall, _args: FrameArgs) -> Step {
            self.screen_calls.push(call);
            Step::Done
        }
    }

    struct Loader(Vec<(&'static str, Vec<u8>)>);
    impl UiFileLoader for Loader {
        fn load(&mut self, name: &str) -> Option<Vec<u8>> {
            self.0
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, b)| b.clone())
        }
    }

    struct Harness {
        core: ClientCore,
        transport: netcode::transport::InMemoryTransport,
        services: Services,
        effects: Vec<Effect>,
        requests: Vec<Request>,
        transcript: Vec<UiEvent>,
        console: ConsoleUi,
        cinematics: Cinematics,
        cin_requests: Vec<CinRequest>,
        cin_draws: Vec<i32>,
        script: SourceSet,
        loader: Loader,
        guest: GuestBytes,
        pending_screen: Vec<ScreenCall>,
        pending_trap: Option<Trap>,
    }
    impl Harness {
        fn new() -> Self {
            Self {
                core: ClientCore::default(),
                transport: netcode::transport::InMemoryTransport::new(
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
                ),
                services: Services::default(),
                effects: Vec::new(),
                requests: Vec::new(),
                transcript: Vec::new(),
                console: ConsoleUi::new(),
                cinematics: Cinematics::new(),
                cin_requests: Vec::new(),
                cin_draws: Vec::new(),
                script: SourceSet::new(),
                loader: Loader(Vec::new()),
                guest: GuestBytes::new(1 << 16),
                pending_screen: Vec::new(),
                pending_trap: None,
            }
        }
        fn trap(&mut self, number: i32, args: &[i32]) -> Result<i32, Fault> {
            let mut dispatch = UiDispatch {
                core: &mut self.core,
                transport: &mut self.transport,
                services: &mut self.services,
                effects: &mut self.effects,
                requests: &mut self.requests,
                transcript: &mut self.transcript,
                frame: FrameArgs {
                    now_ms: 1000,
                    ..FrameArgs::default()
                },
                console: &mut self.console,
                cinematics: &mut self.cinematics,
                cin_requests: &mut self.cin_requests,
                cin_draws: &mut self.cin_draws,
                script: &mut self.script,
                loader: &mut self.loader,
                screen_facts: ScreenFacts::default(),
                pending_screen: core::mem::take(&mut self.pending_screen),
                pending_trap: self.pending_trap.take(),
            };
            let step = dispatch.dispatch(&Trap::new(number, args), &mut self.guest);
            self.pending_screen = dispatch.pending_screen;
            self.pending_trap = dispatch.pending_trap;
            match step? {
                sdk_types::HostStep::Done(value) => Ok(value),
                sdk_types::HostStep::Nested(call) => {
                    panic!("trap {number} nested {call:?} in a settled harness")
                }
            }
        }
        fn trap_step(&mut self, number: i32, args: &[i32]) -> Result<UiTrapStep, Fault> {
            let mut dispatch = UiDispatch {
                core: &mut self.core,
                transport: &mut self.transport,
                services: &mut self.services,
                effects: &mut self.effects,
                requests: &mut self.requests,
                transcript: &mut self.transcript,
                frame: FrameArgs {
                    now_ms: 1000,
                    ..FrameArgs::default()
                },
                console: &mut self.console,
                cinematics: &mut self.cinematics,
                cin_requests: &mut self.cin_requests,
                cin_draws: &mut self.cin_draws,
                script: &mut self.script,
                loader: &mut self.loader,
                screen_facts: ScreenFacts::default(),
                pending_screen: core::mem::take(&mut self.pending_screen),
                pending_trap: self.pending_trap.take(),
            };
            let step = dispatch.dispatch(&Trap::new(number, args), &mut self.guest);
            self.pending_screen = dispatch.pending_screen;
            self.pending_trap = dispatch.pending_trap;
            step
        }
        fn nested_done(&mut self, call: UiCall) -> Result<UiTrapStep, Fault> {
            let mut dispatch = UiDispatch {
                core: &mut self.core,
                transport: &mut self.transport,
                services: &mut self.services,
                effects: &mut self.effects,
                requests: &mut self.requests,
                transcript: &mut self.transcript,
                frame: FrameArgs {
                    now_ms: 1000,
                    ..FrameArgs::default()
                },
                console: &mut self.console,
                cinematics: &mut self.cinematics,
                cin_requests: &mut self.cin_requests,
                cin_draws: &mut self.cin_draws,
                script: &mut self.script,
                loader: &mut self.loader,
                screen_facts: ScreenFacts::default(),
                pending_screen: core::mem::take(&mut self.pending_screen),
                pending_trap: self.pending_trap.take(),
            };
            let step = dispatch.nested_done(call, Ok(0), &mut self.guest);
            self.pending_screen = dispatch.pending_screen;
            self.pending_trap = dispatch.pending_trap;
            step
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
        assert_eq!(
            classify(28),
            Some((UiTrapGroup::Renderer, UiTrapRoute::Domain)),
            "UI_UPDATESCREEN nests a refresh, never a service trap"
        );
        assert_eq!(classify(88), None);
        assert_eq!(classify(109), None);
        assert_eq!(classify(-1), None);
    }

    #[test]
    fn domain_answers_and_cdkey_empty() {
        let mut h = Harness::new();
        // E4.6: argv traps answer from Rust command_argv.
        h.core
            .set_command_argv(alloc::vec![b"ui".to_vec(), b"arg".to_vec()]);
        assert_eq!(h.trap(10, &[]), Ok(2));
        assert_eq!(h.trap(11, &[1, 100, 16]), Ok(0));
        assert_eq!(h.guest.string(100), b"arg");
        assert!(h.services.ui_traps.is_empty());
        h.put_str(200, "hello\n");
        assert_eq!(h.trap(1, &[200]), Ok(0));
        assert!(matches!(&h.effects[0], Effect::Console { line, .. } if line == b"hello\n"));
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
        h.core.configstrings = alloc::vec![Vec::new(), Vec::new(), Vec::new(), b"dm6".to_vec()];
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
            let Request::RunCommand { execute_now, .. } = h.requests.last().unwrap() else {
                panic!("run command request");
            };
            assert_eq!(*execute_now, !rewritten, "{command}");
        }
        // EXEC_APPEND never rewrites and never prints.
        let prints = h.effects.len();
        h.put_str(100, "quit");
        assert_eq!(h.trap(12, &[2, 100]), Ok(0));
        assert_eq!(h.effects.len(), prints);
        let Request::RunCommand { execute_now, .. } = h.requests.last().unwrap() else {
            panic!("run command request");
        };
        assert!(!execute_now);
        assert!(h.effects.iter().any(|e| matches!(e,
            Effect::Console { line, .. } if line.starts_with(b"^3turning EXEC_NOW 'quit'"))));
    }

    #[test]
    fn key_traps_read_rust_state() {
        let mut h = Harness::new();
        // E4.6: binding and key-down traps answer from the
        // Rust input owner, never the retained mirror.
        h.put_str(100, "+attack");
        assert_eq!(h.trap(35, &[340, 100]), Ok(0));
        assert_eq!(h.core.binding(340), b"+attack");
        assert_eq!(h.trap(34, &[340, 200, 16]), Ok(0));
        assert_eq!(h.guest.string(200), b"+attack");
        assert_eq!(h.trap(36, &[363]), Ok(0));
        h.core.input.keys_down[363] = true;
        assert_eq!(h.trap(36, &[363]), Ok(1));
        assert_eq!(h.trap(39, &[]), Ok(0));
        assert!(!h.core.input.keys_down[363]);
        assert!(h.services.ui_traps.is_empty());
        assert_eq!(h.trap(37, &[]), Ok(0));
        assert_eq!(h.trap(38, &[1]), Ok(0));
        assert_eq!(h.trap(37, &[]), Ok(1));
        // Catcher: UI cannot close the console.
        h.console.set_catcher(1);
        assert_eq!(h.trap(41, &[2]), Ok(0));
        assert_eq!(h.trap(40, &[]), Ok(3));
        assert_eq!(h.core.input.catcher, 3);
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
        assert_eq!(KEYNAMES.len(), 249);
    }

    #[test]
    fn service_traps_route_and_drop_loudly_by_default() {
        let mut h = Harness::new();
        assert_eq!(h.trap(18, &[100]), Ok(1018));
        // LAN count answers from the browser domain (empty
        // global list); cache seed stays a service trap.
        assert_eq!(h.trap(65, &[1]), Ok(0));
        assert_eq!(h.trap(71, &[]), Ok(1071));
        assert_eq!(h.services.ui_traps, alloc::vec![18, 71]);
        struct Bare;
        impl RetainedServices for Bare {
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
            bare.ui_trap(&Trap::new(18, &[]), &mut guest),
            Err(Fault::Drop(String::from("Bad UI system trap: 18")))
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
        assert_eq!(h.cinematics.draw_info(handle), None);
        assert_eq!(h.trap(79, &[handle, 10, 20, 320, 240]), Ok(0));
        // Run at frame time 1000: start anchors there.
        assert_eq!(h.trap(77, &[handle]), Ok(1));
        assert_eq!(h.trap(78, &[handle]), Ok(0));
        let (status, _) = h.cinematics.stop(handle);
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
    #[test]
    fn updatescreen_trap_nests_refresh_and_settles_in_order() {
        // UI_UPDATESCREEN (28) while connecting: dispatch
        // performs the screen calls before the refresh, answers
        // with a nested refresh call, and settles the remaining
        // calls in nested_done. The trap never reaches the
        // service leg, where it used to drop as a bad trap.
        let mut h = Harness::new();
        h.core.cgame.screen_initialized = true;
        h.core.state = client::SessionState::Connecting;
        let step = h.trap_step(28, &[]).unwrap();
        let sdk_types::HostStep::Nested(call) = step else {
            panic!("trap 28 nested a refresh, got {step:?}");
        };
        assert_eq!(call, UiCall::Refresh { time_ms: 1000 });
        assert!(h.services.ui_traps.is_empty(), "never a service trap");
        let before = h.services.screen_calls.clone();
        assert!(
            before.contains(&ScreenCall::BeginFrame(client::StereoFrame::Center)),
            "calls before the refresh performed: {before:?}"
        );
        assert!(
            !before.contains(&ScreenCall::ConsoleDraw),
            "calls after the refresh still pending: {before:?}"
        );
        assert!(
            !before.contains(&ScreenCall::EndFrame),
            "frame not ended before the refresh: {before:?}"
        );
        let settled = h.nested_done(call).unwrap();
        assert_eq!(settled, sdk_types::HostStep::Done(0));
        let all = &h.services.screen_calls;
        let console_at = all
            .iter()
            .position(|c| *c == ScreenCall::ConsoleDraw)
            .expect("console draw settled after the refresh");
        assert_eq!(all.last(), Some(&ScreenCall::EndFrame));
        assert!(console_at < all.len() - 1);
        // Transcript records the trap once, answered 0, after
        // the screen order.
        let traps: Vec<_> = h
            .transcript
            .iter()
            .filter(|e| matches!(e, UiEvent::Trap { number: 28, .. }))
            .collect();
        assert_eq!(traps.len(), 1);
        assert!(matches!(
            traps[0],
            UiEvent::Trap {
                number: 28,
                ret: 0,
                ..
            }
        ));
    }

    #[test]
    fn updatescreen_without_a_screen_answers_done() {
        // No screen initialized: SCR_UpdateScreen returns at
        // once in C, and the trap answers 0 without nesting.
        let mut h = Harness::new();
        assert_eq!(h.trap(28, &[]), Ok(0));
        assert!(h.services.ui_traps.is_empty());
        assert!(h.services.screen_calls.is_empty());
    }

    #[test]
    fn qvm_ui_nested_updatescreen_activation() {
        use alloc::vec;
        use qvm::Opcode::*;
        // vmMain: trap UI_UPDATESCREEN (28), return answer + 7.
        // The nested refresh re-enters vmMain, traps again, and
        // returns 42; nested_done settles the outer trap at 35,
        // so the outer call returns 42.
        let code: [(qvm::Opcode, i32); 8] = [
            (Enter, 64),
            (Const, 0),
            (Arg, 8),
            (Const, -29),
            (Call, 0),
            (Const, 7),
            (Add, 0),
            (Leave, 64),
        ];
        let mut bytes = Vec::new();
        for &(op, operand) in &code {
            bytes.push(op as u8);
            bytes.extend(&operand.to_le_bytes()[..op.operand().encoded_len()]);
        }
        let mut image = vec![0u8; 64];
        let put = |image: &mut Vec<u8>, index: usize, value: i32| {
            image[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        };
        put(&mut image, 0, 0x1272_1444);
        put(&mut image, 1, code.len() as i32);
        put(&mut image, 2, 64);
        put(&mut image, 3, bytes.len() as i32);
        put(&mut image, 4, 64 + bytes.len() as i32);
        put(&mut image, 7, 1 << 16);
        image.extend_from_slice(&bytes);

        #[derive(Default)]
        struct Sink {
            host: super::super::native::NullUiHost,
            traps: Vec<i32>,
            nested: usize,
        }
        impl UiSink for Sink {
            fn ui_host(&mut self) -> &mut dyn ui_api::UiHost {
                &mut self.host
            }
        }
        impl UiTrapSink for Sink {
            fn dispatch(
                &mut self,
                trap: &Trap,
                _guest: &mut dyn GuestAccess,
            ) -> Result<UiTrapStep, Fault> {
                self.traps.push(trap.number);
                if self.traps.len() == 1 {
                    Ok(sdk_types::HostStep::Nested(UiCall::Refresh {
                        time_ms: 100,
                    }))
                } else {
                    Ok(sdk_types::HostStep::Done(35))
                }
            }
            fn nested_done(
                &mut self,
                _call: UiCall,
                answer: Result<i32, Fault>,
                _guest: &mut dyn GuestAccess,
            ) -> Result<UiTrapStep, Fault> {
                self.nested += 1;
                assert_eq!(answer, Ok(42));
                Ok(sdk_types::HostStep::Done(35))
            }
        }
        let mut guest = QvmUi::load_image(&image).expect("loads");
        let mut sink = Sink::default();
        let value = guest
            .call(&mut sink, UiCall::Refresh { time_ms: 100 })
            .expect("refresh");
        assert_eq!(value, 42);
        assert_eq!(sink.traps, vec![28, 28]);
        assert_eq!(sink.nested, 1);
    }
}
