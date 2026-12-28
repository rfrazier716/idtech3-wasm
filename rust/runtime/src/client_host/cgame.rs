//! M6.4 cgame guest ownership and trap dispatch.
//!
//! C spec: cl_cgame.c CL_CgameSystemCalls / CL_InitCGame /
//! CL_ShutdownCGame / CL_CGameRendering and cl_scrn.c screen order.
//! The guest suspends on each trap (the server-host QVM shape);
//! dispatch holds split borrows of client domain and retained
//! services, never the guest. CG_UPDATESCREEN is the one reentrant
//! trap: it performs SCR_UpdateScreen, whose cgame draw enters a
//! nested activation below the suspended trap, exactly as
//! VM_Call recursion lays it out in C.
//!
//! Domain traps (print/error/time/argv/snapshot/usercmd/server
//! command/configstring/key/catcher/memory/math) are answered here
//! from client state. Service traps route to RetainedServices with
//! guest memory: cvars/commands/console/UI/cinematics 8.1, botlib
//! PC 8.2, sound/renderer/collision/filesystem Phase 9 retained
//! glue. A service that does not implement a trap drops with the
//! C bad-trap wording; nothing returns a silent zero.

use alloc::{format, string::String, vec::Vec};
use client::{ClientCore, Effect, Effects, ScreenCall, ScreenFacts, Step, StereoFrame};
use qvm::{Activation, Exit, GuestMemory, Module, ModuleError};

use super::{FrameArgs, PendingScreen, Request, RetainedServices};
use crate::output::Fault;
use crate::server_host::{BufferFill, GuestAccess, Trap};

/// One entry into the cgame module (`cgameExport_t`, cg_public.h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CgameCall {
    Init {
        server_message_num: i32,
        last_executed_server_command: i32,
        client_num: i32,
    },
    Shutdown,
    ConsoleCommand,
    DrawActiveFrame {
        server_time_ms: i32,
        stereo: StereoFrame,
        demo_playing: bool,
    },
    CrosshairPlayer,
    LastAttacker,
    KeyEvent {
        key: i32,
        down: bool,
    },
    MouseEvent {
        dx: i32,
        dy: i32,
    },
    EventHandling {
        kind: i32,
    },
}

impl CgameCall {
    pub fn export(self) -> (i32, [i32; 3], usize) {
        match self {
            Self::Init {
                server_message_num,
                last_executed_server_command,
                client_num,
            } => (
                0,
                [server_message_num, last_executed_server_command, client_num],
                3,
            ),
            Self::Shutdown => (1, [0; 3], 0),
            Self::ConsoleCommand => (2, [0; 3], 0),
            Self::DrawActiveFrame {
                server_time_ms,
                stereo,
                demo_playing,
            } => (3, [server_time_ms, stereo.as_i32(), demo_playing as i32], 3),
            Self::CrosshairPlayer => (4, [0; 3], 0),
            Self::LastAttacker => (5, [0; 3], 0),
            Self::KeyEvent { key, down } => (6, [key, down as i32, 0], 2),
            Self::MouseEvent { dx, dy } => (7, [dx, dy, 0], 2),
            Self::EventHandling { kind } => (8, [kind, 0, 0], 1),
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

/// Trap-order transcript event. Compared in tests; the product
/// qvm-traps transcript is the flip-time counterpart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CgameEvent {
    Enter(CgameCall),
    Trap {
        number: i32,
        args: [i32; 15],
        ret: i32,
    },
    Ret {
        call: CgameCall,
        value: i32,
    },
    Screen(ScreenCall),
}

/// How dispatch settles one trap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CgameTrapStep {
    Answer(i32),
    /// CG_UPDATESCREEN: run this nested cgame call, then finish
    /// the suspended trap through `nested_done`.
    Nested(CgameCall),
}

/// External trap result: step plus ordered effects/requests/actions.
pub type ExternalTrapResult = Result<
    (
        CgameTrapStep,
        Vec<Effect>,
        Vec<Request>,
        Vec<super::HostAction>,
    ),
    Fault,
>;

pub trait CgameTrapSink {
    fn dispatch(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<CgameTrapStep, Fault>;
    fn nested_done(
        &mut self,
        call: CgameCall,
        answer: Result<i32, Fault>,
        guest: &mut dyn GuestAccess,
    ) -> Result<CgameTrapStep, Fault>;
    fn enter(&mut self, _call: CgameCall, _guest: &dyn GuestAccess) {}
    fn exit(&mut self, _call: CgameCall, _value: i32, _guest: &dyn GuestAccess) {}
}

/// Cgame guest surface. The real QVM ([`QvmCgame`]) and test fakes
/// sit behind this; trap dispatch is the host's, never the guest's.
pub trait CgameGuest {
    fn call(&mut self, sink: &mut dyn CgameTrapSink, call: CgameCall) -> Result<i32, Fault>;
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

/// The real cgame QVM, owned by the host from init to shutdown.
pub struct QvmCgame {
    module: Module,
    image: Vec<u8>,
    loaded: bool,
}

struct Frame {
    activation: Activation,
    call: CgameCall,
    trap: Option<(Trap, u32)>,
}

impl QvmCgame {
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
    fn enter(&mut self, call: CgameCall, stack_top: u32) -> Result<Frame, Fault> {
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
    fn drive(&mut self, sink: &mut dyn CgameTrapSink, first: Frame) -> Result<i32, Fault> {
        let mut stack = alloc::vec![first];
        {
            let memory = GuestMemory::new(self.module.data_mut())
                .expect("module allocation is a power of two plus guard");
            sink.enter(stack[0].call, &memory);
        }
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
        sink: &mut dyn CgameTrapSink,
        stack: &mut Vec<Frame>,
        trap: Trap,
        stack_top: u32,
        step: CgameTrapStep,
    ) -> Result<(), Fault> {
        match step {
            CgameTrapStep::Answer(value) => {
                let frame = stack.last_mut().expect("the suspended frame");
                let memory = GuestMemory::new(self.module.data_mut())
                    .expect("module allocation is a power of two plus guard");
                frame
                    .activation
                    .answer(&memory, abi::Word::from_i32(value))
                    .map_err(vm_fault)
            }
            CgameTrapStep::Nested(call) => {
                if stack.len() > sdk_types::MAX_NESTED_DEPTH {
                    return Err(Fault::Fatal(String::from(
                        "nested cgame call depth exceeded",
                    )));
                }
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

impl CgameGuest for QvmCgame {
    fn call(&mut self, sink: &mut dyn CgameTrapSink, call: CgameCall) -> Result<i32, Fault> {
        if !self.loaded {
            return Err(Fault::Drop(String::from("VM_Create on cgame failed")));
        }
        let first = self.enter(call, self.module.memory_size())?;
        self.drive(sink, first)
    }
    fn load(&mut self, image: &[u8]) -> Result<(), Fault> {
        self.module = Module::load(image)
            .map_err(|_| Fault::Drop(String::from("VM_Create on cgame failed")))?;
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

fn vm_fault(fault: qvm::Fault) -> Fault {
    Fault::Drop(match fault {
        qvm::Fault::DivideByZero(op) => format!(
            "VM division by zero in {}",
            match op {
                qvm::Opcode::DivI => "OP_DIVI",
                qvm::Opcode::DivU => "OP_DIVU",
                qvm::Opcode::ModI => "OP_MODI",
                _ => "OP_MODU",
            }
        ),
        qvm::Fault::Target(op) => format!(
            "VM program counter out of range in {}",
            match op {
                qvm::Opcode::Call => "OP_CALL",
                qvm::Opcode::Jump => "OP_JUMP",
                _ => "OP_LEAVE",
            }
        ),
        qvm::Fault::NotAnInstruction => String::from("VM pc out of range"),
        qvm::Fault::BlockCopy => String::from("OP_BLOCK_COPY out of range!"),
        qvm::Fault::ProgramStack => String::from("VM program stack out of range"),
        qvm::Fault::Unbalanced { bottom, height } => {
            format!("Interpreter error: opStack[0] = {bottom:X}, opStackOfs = {height}")
        }
    })
}

/// Trap name for transcripts and divergence records (cg_public.h).
pub fn trap_name(number: i32) -> &'static str {
    match number {
        0 => "CG_PRINT",
        1 => "CG_ERROR",
        2 => "CG_MILLISECONDS",
        3 => "CG_CVAR_REGISTER",
        4 => "CG_CVAR_UPDATE",
        5 => "CG_CVAR_SET",
        6 => "CG_CVAR_VARIABLESTRINGBUFFER",
        7 => "CG_ARGC",
        8 => "CG_ARGV",
        9 => "CG_ARGS",
        10 => "CG_FS_FOPENFILE",
        11 => "CG_FS_READ",
        12 => "CG_FS_WRITE",
        13 => "CG_FS_FCLOSEFILE",
        14 => "CG_SENDCONSOLECOMMAND",
        15 => "CG_ADDCOMMAND",
        16 => "CG_SENDCLIENTCOMMAND",
        17 => "CG_UPDATESCREEN",
        18 => "CG_CM_LOADMAP",
        19 => "CG_CM_NUMINLINEMODELS",
        20 => "CG_CM_INLINEMODEL",
        22 => "CG_CM_TEMPBOXMODEL",
        23 => "CG_CM_POINTCONTENTS",
        24 => "CG_CM_TRANSFORMEDPOINTCONTENTS",
        25 => "CG_CM_BOXTRACE",
        26 => "CG_CM_TRANSFORMEDBOXTRACE",
        27 => "CG_CM_MARKFRAGMENTS",
        28 => "CG_S_STARTSOUND",
        29 => "CG_S_STARTLOCALSOUND",
        30 => "CG_S_CLEARLOOPINGSOUNDS",
        31 => "CG_S_ADDLOOPINGSOUND",
        32 => "CG_S_UPDATEENTITYPOSITION",
        33 => "CG_S_RESPATIALIZE",
        34 => "CG_S_REGISTERSOUND",
        35 => "CG_S_STARTBACKGROUNDTRACK",
        36 => "CG_R_LOADWORLDMAP",
        37 => "CG_R_REGISTERMODEL",
        38 => "CG_R_REGISTERSKIN",
        39 => "CG_R_REGISTERSHADER",
        40 => "CG_R_CLEARSCENE",
        41 => "CG_R_ADDREFENTITYTOSCENE",
        42 => "CG_R_ADDPOLYTOSCENE",
        43 => "CG_R_ADDLIGHTTOSCENE",
        44 => "CG_R_RENDERSCENE",
        45 => "CG_R_SETCOLOR",
        46 => "CG_R_DRAWSTRETCHPIC",
        47 => "CG_R_MODELBOUNDS",
        48 => "CG_R_LERPTAG",
        49 => "CG_GETGLCONFIG",
        50 => "CG_GETGAMESTATE",
        51 => "CG_GETCURRENTSNAPSHOTNUMBER",
        52 => "CG_GETSNAPSHOT",
        53 => "CG_GETSERVERCOMMAND",
        54 => "CG_GETCURRENTCMDNUMBER",
        55 => "CG_GETUSERCMD",
        56 => "CG_SETUSERCMDVALUE",
        57 => "CG_R_REGISTERSHADERNOMIP",
        58 => "CG_MEMORY_REMAINING",
        59 => "CG_R_REGISTERFONT",
        60 => "CG_KEY_ISDOWN",
        61 => "CG_KEY_GETCATCHER",
        62 => "CG_KEY_SETCATCHER",
        63 => "CG_KEY_GETKEY",
        64 => "CG_PC_ADD_GLOBAL_DEFINE",
        65 => "CG_PC_LOAD_SOURCE",
        66 => "CG_PC_FREE_SOURCE",
        67 => "CG_PC_READ_TOKEN",
        68 => "CG_PC_SOURCE_FILE_AND_LINE",
        69 => "CG_S_STOPBACKGROUNDTRACK",
        70 => "CG_REAL_TIME",
        71 => "CG_SNAPVECTOR",
        72 => "CG_REMOVECOMMAND",
        73 => "CG_R_LIGHTFORPOINT",
        74 => "CG_CIN_PLAYCINEMATIC",
        75 => "CG_CIN_STOPCINEMATIC",
        76 => "CG_CIN_RUNCINEMATIC",
        77 => "CG_CIN_DRAWCINEMATIC",
        78 => "CG_CIN_SETEXTENTS",
        79 => "CG_R_REMAP_SHADER",
        80 => "CG_S_ADDREALLOOPINGSOUND",
        81 => "CG_S_STOPLOOPINGSOUND",
        82 => "CG_CM_TEMPCAPSULEMODEL",
        83 => "CG_CM_CAPSULETRACE",
        84 => "CG_CM_TRANSFORMEDCAPSULETRACE",
        85 => "CG_R_ADDADDITIVELIGHTTOSCENE",
        86 => "CG_GET_ENTITY_TOKEN",
        87 => "CG_R_ADDPOLYSTOSCENE",
        88 => "CG_R_INPVS",
        89 => "CG_FS_SEEK",
        100 => "CG_MEMSET",
        101 => "CG_MEMCPY",
        102 => "CG_STRNCPY",
        103 => "CG_SIN",
        104 => "CG_COS",
        105 => "CG_ATAN2",
        106 => "CG_SQRT",
        107 => "CG_FLOOR",
        108 => "CG_CEIL",
        109 => "CG_TESTPRINTINT",
        110 => "CG_TESTPRINTFLOAT",
        111 => "CG_ACOS",
        _ => "CG_BAD_TRAP",
    }
}

/// Service-owned trap numbers. Everything else is domain or bad.
pub(crate) fn is_service_trap(number: i32) -> bool {
    matches!(
        number,
        2                // CG_MILLISECONDS: Sys_Milliseconds (cl_cgame.c:502)
        | 3..=6          // cvars, 8.1
        | 10..=13 | 89   // filesystem, Phase 9
        | 18..=20 | 22..=27 | 82..=84 | 88 // collision, Phase 9
        | 28..=48 | 57 | 59 | 73 | 79 | 85..=87 // sound/renderer, Phase 9
        | 58             // CG_MEMORY_REMAINING: Hunk_MemoryRemaining (cl_cgame.c:696)
        | 64..=68        // botlib PC, 8.2
        | 69 | 80 | 81   // sound, Phase 9
        | 70             // real time, platform Phase 9
        | 74..=78        // cinematics, 8.1
        | 103..=108 | 111 // math: libm sin/cos/atan2/sqrt/floor/ceil/acos (cl_cgame.c:720)
    )
}

const GLCONFIG_SIZE: usize = 1024 * 3 + 8192 + 17 * 4;
const GAMESTATE_SIZE: usize = 1024 * 4 + 16000 + 4;
const SNAPSHOT_SIZE: usize = 12 + 32 + 117 * 4 + 4 + 256 * 52 * 4 + 8;

/// Host trap dispatch sink: split borrows, ordered effects.
pub struct Dispatch<'a, S: RetainedServices> {
    pub core: &'a mut ClientCore,
    pub services: &'a mut S,
    pub effects: &'a mut Vec<Effect>,
    pub requests: &'a mut Vec<Request>,
    pub transcript: &'a mut Vec<CgameEvent>,
    pub frame: FrameArgs,
    pub screen_facts: ScreenFacts,
    /// LIFO stack of suspended `CG_UPDATESCREEN` frames: each entry
    /// carries the screen calls still owed after the nested draw
    /// plus the suspended trap, so nested re-entry and stereo eyes
    /// settle without overwriting an outer screen update.
    pub pending_screen: Vec<PendingScreen>,
    pub actions: &'a mut Vec<super::HostAction>,
    pub defer: bool,
}

impl<S: RetainedServices> Dispatch<'_, S> {
    fn record(&mut self, trap: &Trap, ret: i32) {
        self.transcript.push(CgameEvent::Trap {
            number: trap.number,
            args: trap.args,
            ret,
        });
    }
    fn answer(&mut self, trap: &Trap, ret: i32) -> Result<CgameTrapStep, Fault> {
        self.record(trap, ret);
        Ok(CgameTrapStep::Answer(ret))
    }
    fn perform_screen(&mut self, calls: &[ScreenCall]) {
        for call in calls {
            self.transcript.push(CgameEvent::Screen(*call));
            if self.defer {
                if let ScreenCall::CgameDrawActiveFrame(stereo) = *call {
                    self.actions.push(super::HostAction::DrawCgame {
                        stereo,
                        server_time_ms: self.core.server_time_ms,
                    });
                } else {
                    self.actions
                        .push(super::HostAction::Screen(*call, self.frame));
                }
                continue;
            }
            if *call == ScreenCall::UiIsFullscreen {
                self.screen_facts.ui_fullscreen = self.services.ui_is_fullscreen();
            }
            self.services.screen_call(*call, self.frame);
        }
    }
    /// Perform screen calls up to the next cgame draw. Pushes
    /// remaining calls and the suspended trap onto the pending stack
    /// when a draw is reached; finishes `ClientCore::update_screen`
    /// depth when the last segment completes.
    fn settle_screen(&mut self, calls: Vec<ScreenCall>, trap: Trap) -> Option<CgameCall> {
        let draw = calls
            .iter()
            .position(|c| matches!(c, ScreenCall::CgameDrawActiveFrame(_)));
        match draw {
            Some(index) => {
                let stereo = match calls[index] {
                    ScreenCall::CgameDrawActiveFrame(stereo) => stereo,
                    _ => StereoFrame::Center,
                };
                self.perform_screen(&calls[..index]);
                self.transcript
                    .push(CgameEvent::Screen(ScreenCall::CgameDrawActiveFrame(stereo)));
                self.pending_screen.push(PendingScreen {
                    remaining: calls[index + 1..].to_vec(),
                    trap,
                });
                Some(CgameCall::DrawActiveFrame {
                    server_time_ms: self.core.server_time_ms,
                    stereo,
                    demo_playing: self.core.demo_playing,
                })
            }
            None => {
                self.perform_screen(&calls);
                self.core.finish_update_screen();
                None
            }
        }
    }
    /// SCR_UpdateScreen performance. Returns the nested cgame call
    /// when the field order reaches the draw, with remaining calls
    /// pushed onto `pending_screen` for `nested_done`. Enforces both
    /// `ClientCore`'s recursion cap and `MAX_NESTED_DEPTH`.
    fn update_screen(&mut self, trap: Trap) -> Result<Option<CgameCall>, Fault> {
        if self.pending_screen.len() >= sdk_types::MAX_NESTED_DEPTH {
            return Err(Fault::Fatal(String::from(
                "nested cgame screen update depth exceeded",
            )));
        }
        if self.screen_facts.ui_present && !self.defer {
            self.screen_facts.ui_fullscreen = self.services.ui_is_fullscreen();
        }
        let (calls, effects) = self.core.update_screen(&self.screen_facts);
        let error = effects.effects.iter().find_map(|effect| match effect {
            Effect::Error { reason, .. } => Some(String::from_utf8_lossy(reason).into_owned()),
            _ => None,
        });
        self.effects.extend(effects.effects);
        if let Some(reason) = error {
            return Err(Fault::Fatal(reason));
        }
        if calls.is_empty() {
            return Ok(None);
        }
        if self.defer {
            self.perform_screen(&calls);
            self.core.finish_update_screen();
            return Ok(None);
        }
        Ok(self.settle_screen(calls, trap))
    }
}

impl<S: RetainedServices> CgameTrapSink for Dispatch<'_, S> {
    fn enter(&mut self, call: CgameCall, guest: &dyn GuestAccess) {
        self.transcript.push(CgameEvent::Enter(call));
        self.services.cgame_call_hook(false, call, guest, 0);
    }
    fn exit(&mut self, call: CgameCall, value: i32, guest: &dyn GuestAccess) {
        self.transcript.push(CgameEvent::Ret { call, value });
        self.services.cgame_call_hook(true, call, guest, value);
    }
    fn nested_done(
        &mut self,
        _call: CgameCall,
        answer: Result<i32, Fault>,
        guest: &mut dyn GuestAccess,
    ) -> Result<CgameTrapStep, Fault> {
        if let Err(fault) = answer {
            if self.pending_screen.pop().is_some() {
                self.core.finish_update_screen();
            }
            return Err(fault);
        }
        let Some(pending) = self.pending_screen.pop() else {
            return Err(Fault::Fatal(String::from(
                "cgame nested_done with no pending screen update",
            )));
        };
        if let Some(call) = self.settle_screen(pending.remaining, pending.trap) {
            return Ok(CgameTrapStep::Nested(call));
        }
        self.services.cgame_trap_hook(true, &pending.trap, guest, 0);
        self.answer(&pending.trap, 0)
    }
    fn dispatch(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<CgameTrapStep, Fault> {
        self.services.cgame_trap_hook(false, trap, guest, 0);
        let result = self.dispatch_inner(trap, guest);
        if let Ok(CgameTrapStep::Answer(value)) = result {
            self.services.cgame_trap_hook(true, trap, guest, value);
        }
        result
    }
}

impl<S: RetainedServices> Dispatch<'_, S> {
    fn dispatch_inner(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<CgameTrapStep, Fault> {
        let arg = |n: usize| trap.arg(n);
        let text = |guest: &dyn GuestAccess, n: usize| guest.string(arg(n) as u32);
        match trap.number {
            0 => {
                let line = text(guest, 1);
                self.effects.push(Effect::Console {
                    line,
                    developer: false,
                });
                self.answer(trap, 0)
            }
            1 => Err(Fault::Drop(
                String::from_utf8_lossy(&text(guest, 1)).into_owned(),
            )),
            7 => self.answer(trap, self.core.command_argv.len() as i32),
            8 => {
                let value = self
                    .core
                    .command_argv
                    .get(arg(1) as usize)
                    .cloned()
                    .unwrap_or_default();
                guest.write_buffer(arg(2) as u32, arg(3), &value, BufferFill::Strncpyz);
                self.answer(trap, 0)
            }
            9 => {
                let value = if self.core.command_argv.len() > 1 {
                    self.core.command_argv[1..].join(&b' ')
                } else {
                    Vec::new()
                };
                guest.write_buffer(arg(1) as u32, arg(2), &value, BufferFill::Strncpyz);
                self.answer(trap, 0)
            }
            14 => {
                // Cbuf_AddText: queued console command, 8.1 performs.
                self.requests.push(Request::RunCommand {
                    command: text(guest, 1),
                    redirect: client::RedirectTarget::None,
                    capture: false,
                    execute_now: false,
                    insert: false,
                });
                self.answer(trap, 0)
            }
            15 => {
                let name = text(guest, 1);
                self.core.add_cgame_command(&name);
                self.answer(trap, 0)
            }
            16 => {
                let cmd = text(guest, 1);
                let effects = self.core.add_reliable_command(&cmd, false);
                self.effects.extend(effects.effects);
                self.answer(trap, 0)
            }
            17 => match self.update_screen(*trap)? {
                Some(call) => Ok(CgameTrapStep::Nested(call)),
                None => self.answer(trap, 0),
            },
            49 => {
                let mut bytes = alloc::vec![0u8; GLCONFIG_SIZE];
                let n = self.core.glconfig.len().min(GLCONFIG_SIZE);
                bytes[..n].copy_from_slice(&self.core.glconfig[..n]);
                guest.write_bytes(arg(1) as u32, &bytes);
                self.answer(trap, 0)
            }
            50 => {
                guest.write_bytes(arg(1) as u32, &gamestate_bytes(self.core));
                self.answer(trap, 0)
            }
            51 => {
                let (num, time) = self.core.current_snapshot_number();
                guest.set_word(arg(1) as u32, num);
                guest.set_word(arg(2) as u32, time);
                self.answer(trap, 0)
            }
            52 => {
                let (snap, effects) = self.core.cgame_snapshot(arg(1));
                self.effects.extend(effects.effects);
                match snap {
                    Some(snap) => {
                        guest.write_bytes(arg(2) as u32, &snapshot_bytes(&snap));
                        self.answer(trap, 1)
                    }
                    None => self.answer(trap, 0),
                }
            }
            53 => {
                let (cmd, effects) = self.core.get_server_command(arg(1));
                self.effects.extend(effects.effects);
                match cmd {
                    Some(cmd) => {
                        if cmd.starts_with(b"map_restart") {
                            // Con_ClearNotify + cmds cleared (cl_cgame.c:428).
                            // C memsets cl.cmds only; cmdNumber
                            // keeps counting (cl_cgame.c:424).
                            for cmd in &mut self.core.cmds {
                                *cmd = Default::default();
                            }
                            if self.defer {
                                self.actions.push(super::HostAction::Screen(
                                    ScreenCall::ConsoleDraw,
                                    self.frame,
                                ));
                            } else {
                                self.services
                                    .screen_call(ScreenCall::ConsoleDraw, self.frame);
                            }
                        }
                        if cmd.starts_with(b"clientLevelShot") && self.core.settings.local_server {
                            self.requests.push(Request::RunCommand {
                                command: b"wait ; wait ; wait ; wait ; screenshot levelshot\n"
                                    .to_vec(),
                                redirect: client::RedirectTarget::None,
                                capture: false,
                                execute_now: false,
                                insert: false,
                            });
                        }
                        self.core.set_command_argv(tokenize(&cmd));
                        self.answer(trap, 1)
                    }
                    None => self.answer(trap, 0),
                }
            }
            54 => self.answer(trap, self.core.current_cmd_number()),
            55 => {
                let (cmd, effects) = self.core.get_usercmd(arg(1));
                self.effects.extend(effects.effects);
                match cmd {
                    Some(cmd) => {
                        guest.write_bytes(arg(2) as u32, &usercmd_bytes(&cmd));
                        self.answer(trap, 1)
                    }
                    None => self.answer(trap, 0),
                }
            }
            56 => {
                self.core
                    .set_usercmd_value(arg(1), f32::from_bits(arg(2) as u32));
                self.answer(trap, 0)
            }
            // E4.6: key readers answer from the Rust owner,
            // not the retained keys[]/keyCatchers mirror.
            60 => self.answer(trap, self.core.key_is_down(arg(1)) as i32),
            61 => self.answer(trap, self.core.input.catcher),
            63 => {
                let binding = text(guest, 1);
                self.answer(trap, self.core.key_for_binding(&binding))
            }
            62 => {
                // Don't allow the cgame module to close the console.
                let catcher = arg(1) | (self.core.input.catcher & client::KEYCATCH_CONSOLE);
                let effects = self
                    .core
                    .set_key_catcher(catcher, self.core.realtime_ms as u32);
                self.effects.extend(effects.effects);
                // Retained Key_SetCatcher leg (cl_cgame.c:702-705):
                // in defer mode it rides as an ordered action,
                // because Key_ClearStates re-enters CL_KeyEvent,
                // which re-enters the Rust host; calling it here
                // would alias this dispatch borrow. Settle performs
                // it after the trap answer returns to C.
                if self.defer {
                    self.actions
                        .push(super::HostAction::Effect(client::Effect::Lifecycle {
                            call: client::LifecycleCall::SetKeyCatcher { catcher },
                        }));
                } else {
                    self.services.cgame_trap(trap, guest)?;
                }
                self.answer(trap, 0)
            }
            71 => {
                for i in 0..3 {
                    let at = (arg(1) as u32).wrapping_add(4 * i);
                    let value = guest.float(at);
                    guest.set_float(at, floor_f32(value + 0.5));
                }
                self.answer(trap, 0)
            }
            72 => {
                let name = text(guest, 1);
                self.core.remove_cgame_command(&name);
                self.answer(trap, 0)
            }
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
                // strncpy: copy to NUL, zero-fill the rest.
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
            109 => {
                self.effects.push(Effect::Console {
                    line: format!("{}\n", arg(1)).into_bytes(),
                    developer: true,
                });
                self.answer(trap, 0)
            }
            110 => {
                self.effects.push(Effect::Console {
                    line: format!("{}\n", f32::from_bits(arg(1) as u32)).into_bytes(),
                    developer: true,
                });
                self.answer(trap, 0)
            }
            n if is_service_trap(n) => {
                let ret = self.services.cgame_trap(trap, guest)?;
                self.answer(trap, ret)
            }
            n => Err(Fault::Drop(format!("Bad cgame system trap: {n}"))),
        }
    }
}

fn tokenize(s: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        while i < s.len() && s[i] <= b' ' {
            i += 1;
        }
        if i >= s.len() {
            break;
        }
        if s[i] == b'"' {
            i += 1;
            let start = i;
            while i < s.len() && s[i] != b'"' {
                i += 1;
            }
            out.push(s[start..i].to_vec());
            if i < s.len() {
                i += 1;
            }
        } else {
            let start = i;
            while i < s.len() && s[i] > b' ' {
                i += 1;
            }
            out.push(s[start..i].to_vec());
        }
    }
    out
}

/// gameState_t guest image: offsets, packed strings (first byte
/// reserved for empty), dataCount. Rebuilt from domain
/// configstrings exactly as CL_ConfigstringModified packs it.
fn gamestate_bytes(core: &ClientCore) -> Vec<u8> {
    let mut out = alloc::vec![0u8; GAMESTATE_SIZE];
    let mut data_count = 1usize;
    for (i, value) in core.configstrings.iter().enumerate().take(1024) {
        if value.is_empty() {
            continue;
        }
        out[i * 4..i * 4 + 4].copy_from_slice(&(data_count as i32).to_le_bytes());
        let at = 4096 + data_count;
        out[at..at + value.len()].copy_from_slice(value);
        data_count += value.len() + 1;
    }
    let at = GAMESTATE_SIZE - 4;
    out[at..].copy_from_slice(&(data_count as i32).to_le_bytes());
    out
}

fn snapshot_bytes(snap: &client::Snapshot) -> Vec<u8> {
    let mut out = alloc::vec![0u8; SNAPSHOT_SIZE];
    fn put(out: &mut [u8], at: usize, value: i32) {
        out[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    put(&mut out, 0, snap.snap_flags);
    put(&mut out, 4, snap.ping);
    put(&mut out, 8, snap.summary.server_time_ms);
    out[12..44].copy_from_slice(&snap.areamask);
    for (i, word) in snap.player.iter().enumerate() {
        put(&mut out, 44 + i * 4, word.as_i32());
    }
    let entities_at = 44 + 117 * 4;
    put(&mut out, entities_at, snap.entities.len().min(256) as i32);
    for (e, entity) in snap.entities.iter().take(256).enumerate() {
        for (i, word) in entity.iter().enumerate() {
            put(&mut out, entities_at + 4 + (e * 52 + i) * 4, word.as_i32());
        }
    }
    let tail = SNAPSHOT_SIZE - 8;
    // numServerCommands is not tracked separately in C either:
    // snapshot_t carries it but CL_GetSnapshot never writes it.
    put(&mut out, tail, 0);
    put(&mut out, tail + 4, snap.server_command_num);
    out
}

fn usercmd_bytes(cmd: &client::UserCmd) -> Vec<u8> {
    let mut out = alloc::vec![0u8; 24];
    out[0..4].copy_from_slice(&cmd.server_time_ms.to_le_bytes());
    for (i, angle) in cmd.angles.iter().enumerate() {
        out[4 + i * 4..8 + i * 4].copy_from_slice(&angle.to_le_bytes());
    }
    out[16..20].copy_from_slice(&(cmd.buttons as i32).to_le_bytes());
    out[20] = cmd.weapon;
    out[21] = cmd.forward as u8;
    out[22] = cmd.right as u8;
    out[23] = cmd.up as u8;
    out
}

// Float math for the CG_SIN family lives in `rust/math`:
// deterministic across hosts, guest-visible only as float bits
// the cgame computes with.
fn floor_f32(x: f32) -> f32 {
    math::floor_f32(x)
}
/// Host-side cgame operations on ClientHost. Implemented here so
/// client_host.rs stays the session/transport composition.
impl<T, G, S, I> super::ClientHost<T, G, S, I>
where
    T: netcode::transport::Transport,
    G: CgameGuest,
    S: RetainedServices,
    I: super::InputService,
{
    fn call_cgame(&mut self, call: CgameCall) -> Result<(i32, Vec<Effect>), Fault> {
        let mut effects = Vec::new();
        let mut requests = Vec::new();
        let mut actions = Vec::new();
        let frame = FrameArgs {
            now_ms: self.core.realtime_ms,
            server_time_ms: self.core.server_time_ms,
            snapshot_num: self.core.snap.summary.message_num,
            usercmd_time_ms: self.core.cmd_at(self.core.cmd_number).server_time_ms,
        };
        let result = {
            let mut sink = Dispatch {
                core: &mut self.core,
                services: &mut self.services,
                effects: &mut effects,
                requests: &mut requests,
                transcript: &mut self.cgame_transcript,
                frame,
                screen_facts: self.screen_facts,
                pending_screen: Vec::new(),
                actions: &mut actions,
                defer: self.defer_host_actions,
            };
            let outcome = self.cgame.call(&mut sink, call);
            if outcome.is_err() {
                for _ in 0..sink.pending_screen.len() {
                    sink.core.finish_update_screen();
                }
            }
            outcome
        };
        self.requests.extend(requests);
        self.pending_actions.extend(actions);
        result.map(|value| (value, effects))
    }

    /// Trap re-entry outside a host guest call (retained
    /// CL_InitCGame runs CG_INIT through VM_Call): dispatch with
    /// the same sink call_cgame builds. Nested steps return to
    /// the caller, which performs the guest call and reports
    /// through nested_external_trap.
    pub fn dispatch_external_trap(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> ExternalTrapResult {
        let mut effects = Vec::new();
        let mut requests = Vec::new();
        let mut actions = Vec::new();
        let frame = FrameArgs {
            now_ms: self.core.realtime_ms,
            server_time_ms: self.core.server_time_ms,
            snapshot_num: self.core.snap.summary.message_num,
            usercmd_time_ms: self.core.cmd_at(self.core.cmd_number).server_time_ms,
        };
        let mut sink = Dispatch {
            core: &mut self.core,
            services: &mut self.services,
            effects: &mut effects,
            requests: &mut requests,
            transcript: &mut self.cgame_transcript,
            frame,
            screen_facts: self.screen_facts,
            pending_screen: Vec::new(),
            actions: &mut actions,
            defer: self.defer_host_actions,
        };
        let step = sink.dispatch(trap, guest)?;
        // Pending screen/trap state for a nested step rides the
        // sink; stash it on the host stack for nested_external_trap.
        // Inner traps during the nested call dispatch externally
        // too and must not clobber the outer pending state.
        if matches!(step, CgameTrapStep::Nested(_)) {
            self.pending_screen.extend(sink.pending_screen);
        }
        Ok((step, effects, requests, actions))
    }

    pub fn nested_external_trap(
        &mut self,
        call: CgameCall,
        answer: Result<i32, Fault>,
        guest: &mut dyn GuestAccess,
    ) -> ExternalTrapResult {
        let mut effects = Vec::new();
        let mut requests = Vec::new();
        let mut actions = Vec::new();
        let frame = FrameArgs {
            now_ms: self.core.realtime_ms,
            server_time_ms: self.core.server_time_ms,
            snapshot_num: self.core.snap.summary.message_num,
            usercmd_time_ms: self.core.cmd_at(self.core.cmd_number).server_time_ms,
        };
        let pending_screen = self.pending_screen.pop().into_iter().collect();
        let mut sink = Dispatch {
            core: &mut self.core,
            services: &mut self.services,
            effects: &mut effects,
            requests: &mut requests,
            transcript: &mut self.cgame_transcript,
            frame,
            screen_facts: self.screen_facts,
            pending_screen,
            actions: &mut actions,
            defer: self.defer_host_actions,
        };
        let step = sink.nested_done(call, answer, guest)?;
        if matches!(step, CgameTrapStep::Nested(_)) {
            self.pending_screen.extend(sink.pending_screen);
        }
        Ok((step, effects, requests, actions))
    }

    fn host_step(&mut self, effects: Vec<Effect>) -> super::HostStep {
        let requests = core::mem::take(&mut self.requests);
        let actions = core::mem::take(&mut self.pending_actions);
        super::HostStep {
            effects: Effects {
                effects,
                step: Some(Step::Done),
            },
            requests,
            actions,
        }
    }

    /// CL_InitCGame: load guest image, CG_INIT with C arguments,
    /// state Loading -> Primed. Load failure is the C drop wording.
    pub fn init_cgame(&mut self, image: Option<&[u8]>) -> Result<super::HostStep, Fault> {
        if let Some(image) = image {
            self.cgame.load(image)?;
            let data = self.cgame.guest_data().to_vec();
            let stack = data.len() as i32;
            self.services
                .guest_load_hook(0, &data, false, self.cgame.code_length(), stack);
        }
        let (message_num, last_command, client_num) = self.core.begin_cgame_init();
        let (_, mut effects) = self.call_cgame(CgameCall::Init {
            server_message_num: message_num,
            last_executed_server_command: last_command,
            client_num,
        })?;
        self.core.finish_cgame_init();
        // CL_DownloadsComplete host leg (cl_main.c:2159-2164):
        // cp with fresh facts, then three writes.
        if let Some(mut paks) = self.last_paks.clone() {
            // Fresh generation facts: last_paks was stamped
            // before the gamestate parse set server_id, so
            // cp would name generation 0 and read outdated.
            paks.server_id = self.core.server_id;
            paks.checksum_feed = self.core.checksum_feed;
            effects.extend(self.core.send_pure_checksums(&paks).effects);
        }
        for _ in 0..3 {
            effects.extend(self.core.write_packet().effects);
        }
        for effect in &effects {
            if let Effect::Send { to, bytes } = effect {
                let _ = self.transport.send(*to, bytes);
            }
        }
        Ok(self.host_step(effects))
    }

    /// CL_ShutdownCGame: catcher/started cleared first, CG_SHUTDOWN
    /// only when a guest is loaded, then unload. Safe unloaded.
    pub fn shutdown_cgame(&mut self) -> Result<super::HostStep, Fault> {
        self.core.shutdown_cgame_state();
        let effects = if self.cgame.loaded() {
            self.call_cgame(CgameCall::Shutdown)?.1
        } else {
            Vec::new()
        };
        if self.cgame.loaded() {
            let data = self.cgame.guest_data().to_vec();
            self.services.guest_free_hook(0, &data);
        }
        self.cgame.unload();
        Ok(self.host_step(effects))
    }

    /// CL_CGameRendering: CG_DRAW_ACTIVE_FRAME at cgame time.
    pub fn cgame_rendering(&mut self, stereo: StereoFrame) -> Result<super::HostStep, Fault> {
        let (_, effects) = self.call_cgame(CgameCall::DrawActiveFrame {
            server_time_ms: self.core.server_time_ms,
            stereo,
            demo_playing: self.core.demo_playing,
        })?;
        Ok(self.host_step(effects))
    }

    /// CL_GameCommand: cgame claims or not; no guest, no claim.
    pub fn cgame_console_command(
        &mut self,
        argv: Vec<Vec<u8>>,
    ) -> Result<(bool, super::HostStep), Fault> {
        if !self.cgame.loaded() {
            return Ok((false, self.host_step(Vec::new())));
        }
        self.core.set_command_argv(argv);
        let (value, effects) = self.call_cgame(CgameCall::ConsoleCommand)?;
        Ok((value != 0, self.host_step(effects)))
    }

    pub fn cgame_key_event(&mut self, key: i32, down: bool) -> Result<super::HostStep, Fault> {
        // Key delivery to cgame only under its catcher (cl_keys.c);
        // domain key state already recorded by key_event.
        if self.core.input.catcher & client::KEYCATCH_CGAME == 0 || !self.cgame.loaded() {
            return Ok(self.host_step(Vec::new()));
        }
        let (_, effects) = self.call_cgame(CgameCall::KeyEvent { key, down })?;
        Ok(self.host_step(effects))
    }

    pub fn cgame_mouse_event(&mut self, dx: i32, dy: i32) -> Result<super::HostStep, Fault> {
        if self.core.input.catcher & client::KEYCATCH_CGAME == 0 || !self.cgame.loaded() {
            return Ok(self.host_step(Vec::new()));
        }
        let (_, effects) = self.call_cgame(CgameCall::MouseEvent { dx, dy })?;
        Ok(self.host_step(effects))
    }

    pub fn cgame_event_handling(&mut self, kind: i32) -> Result<super::HostStep, Fault> {
        if !self.cgame.loaded() {
            return Ok(self.host_step(Vec::new()));
        }
        let (_, effects) = self.call_cgame(CgameCall::EventHandling { kind })?;
        Ok(self.host_step(effects))
    }

    /// SCR_UpdateScreen through the host: ordered screen calls,
    /// cgame draw at its field position, retained UI/console order.
    pub fn update_screen(&mut self) -> Result<super::HostStep, Fault> {
        if self.screen_suppressed {
            return Ok(super::HostStep::default());
        }
        let mut effects = Vec::new();
        let requests = Vec::new();
        // Reuse dispatch screen performance without a guest trap:
        // perform calls in order, entering the guest at the draw.
        // C queries UI fullscreen before the state switch
        // (cl_scrn.c SCR_DrawScreenField); decide with fresh fact.
        if self.screen_facts.ui_present && !self.defer_host_actions {
            self.screen_facts.ui_fullscreen = self.services.ui_is_fullscreen();
        }
        let (calls, screen_effects) = self.core.update_screen(&self.screen_facts);
        let error = screen_effects
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Error { reason, .. } => Some(String::from_utf8_lossy(reason).into_owned()),
                _ => None,
            });
        effects.extend(screen_effects.effects);
        if let Some(reason) = error {
            return Err(Fault::Fatal(reason));
        }
        if !calls.is_empty() {
            let outcome: Result<(), Fault> = (|| {
                for call in calls {
                    self.cgame_transcript.push(CgameEvent::Screen(call));
                    if self.defer_host_actions {
                        if let ScreenCall::CgameDrawActiveFrame(stereo) = call {
                            self.pending_actions.push(super::HostAction::DrawCgame {
                                stereo,
                                server_time_ms: self.core.server_time_ms,
                            });
                        } else {
                            self.pending_actions.push(super::HostAction::Screen(
                                call,
                                FrameArgs {
                                    now_ms: self.core.realtime_ms,
                                    server_time_ms: self.core.server_time_ms,
                                    ..FrameArgs::default()
                                },
                            ));
                        }
                        continue;
                    }
                    match call {
                        ScreenCall::CgameDrawActiveFrame(stereo) => {
                            let (_, draw_effects) =
                                self.call_cgame(CgameCall::DrawActiveFrame {
                                    server_time_ms: self.core.server_time_ms,
                                    stereo,
                                    demo_playing: self.core.demo_playing,
                                })?;
                            effects.extend(draw_effects);
                        }
                        ScreenCall::UiIsFullscreen => {
                            self.screen_facts.ui_fullscreen = self.services.ui_is_fullscreen();
                            self.services.screen_call(
                                call,
                                FrameArgs {
                                    now_ms: self.core.realtime_ms,
                                    ..FrameArgs::default()
                                },
                            );
                        }
                        other => {
                            self.services.screen_call(
                                other,
                                FrameArgs {
                                    now_ms: self.core.realtime_ms,
                                    server_time_ms: self.core.server_time_ms,
                                    ..FrameArgs::default()
                                },
                            );
                        }
                    }
                }
                Ok(())
            })();
            self.core.finish_update_screen();
            outcome?;
        }
        self.requests.extend(requests);
        Ok(self.host_step(effects))
    }

    /// Set cgame time then render one screen update: the M6.4
    /// frame leg (full frame order with server is M6.5).
    pub fn cgame_frame(&mut self, now_ms: i32) -> Result<super::HostStep, Fault> {
        let now_ms = self.core.observe_time(now_ms);
        let time_effects = self.core.set_cgame_time(now_ms);
        let mut step = self.update_screen()?;
        let mut effects = time_effects.effects;
        effects.extend(step.effects.effects);
        step.effects.effects = effects;
        Ok(step)
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    #[test]
    fn qvm_cgame_nested_updatescreen_activation() {
        use alloc::vec;
        use qvm::Opcode::*;
        // vmMain: trap CG_UPDATESCREEN (17), return answer + 7.
        let code: [(qvm::Opcode, i32); 8] = [
            (Enter, 64),
            (Const, 0),
            (Arg, 8),
            (Const, -18),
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
            traps: Vec<i32>,
            nested: usize,
        }
        impl CgameTrapSink for Sink {
            fn dispatch(
                &mut self,
                trap: &Trap,
                _guest: &mut dyn GuestAccess,
            ) -> Result<CgameTrapStep, Fault> {
                self.traps.push(trap.number);
                if self.traps.len() == 1 {
                    Ok(CgameTrapStep::Nested(CgameCall::DrawActiveFrame {
                        server_time_ms: 100,
                        stereo: StereoFrame::Center,
                        demo_playing: false,
                    }))
                } else {
                    Ok(CgameTrapStep::Answer(35))
                }
            }
            fn nested_done(
                &mut self,
                _call: CgameCall,
                answer: Result<i32, Fault>,
                _guest: &mut dyn GuestAccess,
            ) -> Result<CgameTrapStep, Fault> {
                self.nested += 1;
                assert_eq!(answer, Ok(42));
                Ok(CgameTrapStep::Answer(35))
            }
        }
        let mut guest = QvmCgame::load_image(&image).expect("loads");
        let mut sink = Sink::default();
        let value = guest
            .call(
                &mut sink,
                CgameCall::DrawActiveFrame {
                    server_time_ms: 100,
                    stereo: StereoFrame::Center,
                    demo_playing: false,
                },
            )
            .expect("draw");
        assert_eq!(value, 42);
        assert_eq!(sink.traps, vec![17, 17]);
        assert_eq!(sink.nested, 1);
    }

    #[test]
    fn trap_names_cover_active_table() {
        // Every active cgame trap in cg_public.h has a name; the
        // commented camera traps and CG_CM_LOADMODEL are bad traps
        // in C (no switch case) and stay unnamed.
        for n in (0..=89).chain(100..=111) {
            if matches!(n, 21 | 90..=92) {
                continue;
            }
            assert_ne!(trap_name(n), "CG_BAD_TRAP", "trap {n}");
        }
        assert_eq!(trap_name(21), "CG_BAD_TRAP");
    }

    #[derive(Default)]
    struct TestServices {
        screen: Vec<ScreenCall>,
    }
    impl RetainedServices for TestServices {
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
        fn screen_call(&mut self, call: ScreenCall, _args: FrameArgs) -> Step {
            self.screen.push(call);
            Step::Done
        }
        fn ui_is_fullscreen(&mut self) -> bool {
            false
        }
    }

    #[test]
    fn nested_updatescreen_stack_settles_depth_two_and_faults_at_depth_three() {
        let mut core = ClientCore::default();
        core.cgame.screen_initialized = true;
        core.state = client::SessionState::Active;
        let mut services = TestServices::default();
        let mut effects = Vec::new();
        let mut requests = Vec::new();
        let mut transcript = Vec::new();
        let mut actions = Vec::new();
        let mut guest = crate::server_host::GuestBytes::new(4096);
        let mut sink = Dispatch {
            core: &mut core,
            services: &mut services,
            effects: &mut effects,
            requests: &mut requests,
            transcript: &mut transcript,
            frame: FrameArgs::default(),
            screen_facts: ScreenFacts::default(),
            pending_screen: Vec::new(),
            actions: &mut actions,
            defer: false,
        };
        let CgameTrapStep::Nested(c1) = sink.dispatch(&Trap::new(17, &[]), &mut guest).unwrap()
        else {
            panic!("depth 1 must nest");
        };
        let CgameTrapStep::Nested(c2) = sink.dispatch(&Trap::new(17, &[]), &mut guest).unwrap()
        else {
            panic!("depth 2 must nest");
        };
        assert_eq!(sink.pending_screen.len(), 2);
        assert_eq!(sink.core.cgame.screen_recursive, 2);

        // Immediate domain query while nested: CG_ARGC (7).
        assert_eq!(
            sink.dispatch(&Trap::new(7, &[]), &mut guest),
            Ok(CgameTrapStep::Answer(0))
        );

        // LIFO settle of depth 2 then depth 1.
        assert_eq!(
            sink.nested_done(c2, Ok(0), &mut guest),
            Ok(CgameTrapStep::Answer(0))
        );
        assert_eq!(sink.pending_screen.len(), 1);
        assert_eq!(sink.core.cgame.screen_recursive, 1);
        assert_eq!(
            sink.nested_done(c1, Ok(0), &mut guest),
            Ok(CgameTrapStep::Answer(0))
        );
        assert!(sink.pending_screen.is_empty());
        assert_eq!(sink.core.cgame.screen_recursive, 0);

        // Depth 3 faults cleanly with C wording and resets depth.
        let _ = sink.dispatch(&Trap::new(17, &[]), &mut guest).unwrap();
        let _ = sink.dispatch(&Trap::new(17, &[]), &mut guest).unwrap();
        let fault = sink.dispatch(&Trap::new(17, &[]), &mut guest).unwrap_err();
        assert_eq!(
            fault,
            Fault::Fatal(String::from("SCR_UpdateScreen: recursively called"))
        );
        assert_eq!(sink.core.cgame.screen_recursive, 0);
    }

    #[test]
    fn stereo_updatescreen_nests_left_then_right_before_settling() {
        let mut core = ClientCore::default();
        core.cgame.screen_initialized = true;
        core.state = client::SessionState::Active;
        let mut services = TestServices::default();
        let mut effects = Vec::new();
        let mut requests = Vec::new();
        let mut transcript = Vec::new();
        let mut actions = Vec::new();
        let mut guest = crate::server_host::GuestBytes::new(4096);
        let mut sink = Dispatch {
            core: &mut core,
            services: &mut services,
            effects: &mut effects,
            requests: &mut requests,
            transcript: &mut transcript,
            frame: FrameArgs::default(),
            screen_facts: ScreenFacts {
                stereo_enabled: true,
                ..ScreenFacts::default()
            },
            pending_screen: Vec::new(),
            actions: &mut actions,
            defer: false,
        };
        let step1 = sink.dispatch(&Trap::new(17, &[]), &mut guest).unwrap();
        assert!(matches!(
            step1,
            CgameTrapStep::Nested(CgameCall::DrawActiveFrame {
                stereo: StereoFrame::Left,
                ..
            })
        ));
        let CgameTrapStep::Nested(left) = step1 else {
            unreachable!();
        };
        let step2 = sink.nested_done(left, Ok(0), &mut guest).unwrap();
        assert!(matches!(
            step2,
            CgameTrapStep::Nested(CgameCall::DrawActiveFrame {
                stereo: StereoFrame::Right,
                ..
            })
        ));
        let CgameTrapStep::Nested(right) = step2 else {
            unreachable!();
        };
        assert_eq!(
            sink.nested_done(right, Ok(0), &mut guest),
            Ok(CgameTrapStep::Answer(0))
        );
        assert_eq!(sink.core.cgame.screen_recursive, 0);
        assert_eq!(sink.services.screen.last(), Some(&ScreenCall::EndFrame));
    }

    #[test]
    fn nested_done_on_empty_stack_faults_without_panicking() {
        let mut core = ClientCore::default();
        let mut services = TestServices::default();
        let mut effects = Vec::new();
        let mut requests = Vec::new();
        let mut transcript = Vec::new();
        let mut actions = Vec::new();
        let mut guest = crate::server_host::GuestBytes::new(4096);
        let mut sink = Dispatch {
            core: &mut core,
            services: &mut services,
            effects: &mut effects,
            requests: &mut requests,
            transcript: &mut transcript,
            frame: FrameArgs::default(),
            screen_facts: ScreenFacts::default(),
            pending_screen: Vec::new(),
            actions: &mut actions,
            defer: false,
        };
        let fault = sink
            .nested_done(
                CgameCall::DrawActiveFrame {
                    server_time_ms: 0,
                    stereo: StereoFrame::Center,
                    demo_playing: false,
                },
                Ok(0),
                &mut guest,
            )
            .unwrap_err();
        assert!(matches!(fault, Fault::Fatal(_)), "got {fault:?}");
    }

    #[test]
    fn qvm_cgame_depth_limit_faults_cleanly_past_max_nested_depth() {
        use alloc::vec;
        use qvm::Opcode::*;
        let code: [(qvm::Opcode, i32); 6] = [
            (Enter, 64),
            (Const, 0),
            (Arg, 8),
            (Const, -18),
            (Call, 0),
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

        struct EndlessSink {
            traps: usize,
        }
        impl CgameTrapSink for EndlessSink {
            fn dispatch(
                &mut self,
                _trap: &Trap,
                _guest: &mut dyn GuestAccess,
            ) -> Result<CgameTrapStep, Fault> {
                self.traps += 1;
                Ok(CgameTrapStep::Nested(CgameCall::DrawActiveFrame {
                    server_time_ms: 100,
                    stereo: StereoFrame::Center,
                    demo_playing: false,
                }))
            }
            fn nested_done(
                &mut self,
                _call: CgameCall,
                _answer: Result<i32, Fault>,
                _guest: &mut dyn GuestAccess,
            ) -> Result<CgameTrapStep, Fault> {
                Ok(CgameTrapStep::Answer(0))
            }
        }
        let mut guest = QvmCgame::load_image(&image).expect("loads");
        let mut sink = EndlessSink { traps: 0 };
        let fault = guest
            .call(
                &mut sink,
                CgameCall::DrawActiveFrame {
                    server_time_ms: 100,
                    stereo: StereoFrame::Center,
                    demo_playing: false,
                },
            )
            .unwrap_err();
        assert_eq!(
            fault,
            Fault::Fatal(String::from("nested cgame call depth exceeded"))
        );
        assert_eq!(sink.traps, sdk_types::MAX_NESTED_DEPTH + 1);
    }
}
