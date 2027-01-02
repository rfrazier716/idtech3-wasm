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
//! Campaign #127 review 1 (B1): every trap in a capability family
//! (log, clock, cvars, commands, snapshots, assets, scene, draw2d,
//! sound, input, vfs) is decoded here from guest memory into a call
//! on the capability context a native game gets, around the same
//! host state; the one capability body in core answers it. The
//! legacy set keeps what no capability names: nested screen
//! refresh, client collision, file handles, the PC parser,
//! cinematics, entity tokens and the host math, served through
//! `RetainedServices::cgame_trap`; the module plumbing (memory
//! copies, the `glconfig_t` image, vector snapping, test prints)
//! is answered here. A trap no family claims drops with the C
//! bad-trap wording; nothing returns a silent zero.

use alloc::{format, string::String, vec::Vec};
use client::{Effect, ScreenCall, ScreenFacts, StereoFrame};
use contracts::{
    ClientCtx, CvarFlags, KeyCatcher, ModelHandle, SessionCtx, ShaderHandle, SoundHandle,
};
use qvm::{Activation, Exit, Module, ModuleError};

use engine::client::ClientState;
use engine::client::services::{FrameArgs, HostAction};
use engine::cvars::GuestCopy;
use engine::guest::{BufferFill, GuestAccess, Trap};
use engine::output::Fault;

use super::guestio;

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
        let mut memory = crate::GuestMemoryAccess::new(self.module.data_mut())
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
            let memory = crate::GuestMemoryAccess::new(self.module.data_mut())
                .expect("module allocation is a power of two plus guard");
            sink.enter(stack[0].call, &memory);
        }
        loop {
            let frame = stack.last_mut().expect("stack never empties mid-drive");
            let exit = {
                let (program, data) = self.module.program_and_data_mut();
                let mut memory = crate::GuestMemoryAccess::new(data)
                    .expect("module allocation is a power of two plus guard");
                frame
                    .activation
                    .run(program, &mut memory)
                    .map_err(vm_fault)?
            };
            match exit {
                Exit::Return(value) => {
                    let done = stack.pop().expect("the returning frame");
                    {
                        let memory = crate::GuestMemoryAccess::new(self.module.data_mut())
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
                        let mut memory = crate::GuestMemoryAccess::new(self.module.data_mut())
                            .expect("module allocation is a power of two plus guard");
                        sink.nested_done(done.call, Ok(value.as_i32()), &mut memory)?
                    };
                    self.settle(sink, &mut stack, trap, stack_top, step)?;
                }
                Exit::Trap { args, stack_top } => {
                    let trap = {
                        let memory = crate::GuestMemoryAccess::new(self.module.data_mut())
                            .expect("module allocation is a power of two plus guard");
                        let mut words = [0i32; abi::TRAP_ARGS];
                        for (i, word) in words.iter_mut().enumerate() {
                            *word = memory.word(args.wrapping_add(4 * i as u32));
                        }
                        Trap::new(words[0], &words[1..])
                    };
                    let step = {
                        let mut memory = crate::GuestMemoryAccess::new(self.module.data_mut())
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
                let memory = crate::GuestMemoryAccess::new(self.module.data_mut())
                    .expect("module allocation is a power of two plus guard");
                frame
                    .activation
                    .answer(&memory, abi::Word::from_i32(value))
                    .map_err(vm_fault)
            }
            CgameTrapStep::Nested(call) => {
                stack.last_mut().expect("the suspended frame").trap = Some((trap, stack_top));
                {
                    let memory = crate::GuestMemoryAccess::new(self.module.data_mut())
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

/// Legacy-set trap numbers: the families no capability names,
/// served by `RetainedServices::cgame_trap`. Every other trap is
/// decoded here, onto a capability context or the module plumbing,
/// or is a bad trap.
pub(crate) fn is_legacy_trap(number: i32) -> bool {
    matches!(
        number,
        10..=13 | 89     // file handles (FS_FOpenFileByMode and kin)
        | 18 | 27        // CG_CM_LOADMAP, CG_CM_MARKFRAGMENTS
        | 58             // CG_MEMORY_REMAINING: Hunk_MemoryRemaining (cl_cgame.c:696)
        | 64..=68        // botlib PC parser
        | 74..=78        // cinematics
        | 86             // CG_GET_ENTITY_TOKEN: the renderer's entity string
        | 103..=108 | 111 // math: the host's sin/cos/atan2/sqrt/floor/ceil/acos
    )
}

/// Host trap dispatch sink over the typed host's state. Capability
/// families decode onto the contexts a native game gets
/// ([`ClientCtx`] / [`SessionCtx`] around the same state), so the
/// one capability body serves both; the legacy set and the module
/// plumbing reach the state directly. Effects, requests and
/// actions queue on the state in trap order.
pub struct Dispatch<'a> {
    pub state: &'a mut ClientState,
    pub transcript: &'a mut engine::observe::Record<CgameEvent>,
    pub frame: FrameArgs,
    pub screen_facts: ScreenFacts,
    /// Screen calls after the nested cgame draw (CG_UPDATESCREEN).
    pub pending_screen: Vec<ScreenCall>,
    pub pending_trap: Option<Trap>,
}

impl Dispatch<'_> {
    /// The context a native game gets, around this state.
    fn ctx(&mut self) -> ClientCtx<'_> {
        ClientCtx::new(&mut *self.state)
    }
    /// The session view: the only path to `Snapshots`.
    fn session(&mut self) -> SessionCtx<'_> {
        SessionCtx::new(&mut *self.state)
    }
    fn record(&mut self, trap: &Trap, ret: i32) {
        self.transcript.record(|| CgameEvent::Trap {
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
            self.transcript.record(|| CgameEvent::Screen(*call));
            if self.state.defer_host_actions {
                if let ScreenCall::CgameDrawActiveFrame(stereo) = *call {
                    self.state.pending_actions.push(HostAction::DrawCgame {
                        stereo,
                        server_time_ms: self.state.core.server_time_ms,
                    });
                } else {
                    self.state
                        .pending_actions
                        .push(HostAction::Screen(*call, self.frame));
                }
                continue;
            }
            if *call == ScreenCall::UiIsFullscreen {
                self.screen_facts.ui_fullscreen = self.state.services.ui_is_fullscreen();
            }
            self.state.services.screen_call(*call, self.frame);
        }
    }
    /// SCR_UpdateScreen performance. Returns the nested cgame call
    /// when the field order reaches the draw, with the remaining
    /// calls pending for nested_done.
    fn update_screen(&mut self) -> Option<CgameCall> {
        let (calls, effects) = self.state.core.update_screen(&self.screen_facts);
        self.state.pending_effects.extend(effects.effects);
        if self.state.defer_host_actions {
            self.perform_screen(&calls);
            return None;
        }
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
                    .record(|| CgameEvent::Screen(ScreenCall::CgameDrawActiveFrame(stereo)));
                self.pending_screen = calls[index + 1..].to_vec();
                Some(CgameCall::DrawActiveFrame {
                    server_time_ms: self.state.core.server_time_ms,
                    stereo,
                    demo_playing: self.state.core.demo_playing,
                })
            }
            None => {
                self.perform_screen(&calls);
                None
            }
        }
    }
}

impl CgameTrapSink for Dispatch<'_> {
    fn enter(&mut self, call: CgameCall, guest: &dyn GuestAccess) {
        self.transcript.record(|| CgameEvent::Enter(call));
        self.state
            .services
            .guest_call_hook(0, false, call.export(), guest, 0);
    }
    fn exit(&mut self, call: CgameCall, value: i32, guest: &dyn GuestAccess) {
        self.transcript.record(|| CgameEvent::Ret { call, value });
        self.state
            .services
            .guest_call_hook(0, true, call.export(), guest, value);
    }
    fn nested_done(
        &mut self,
        _call: CgameCall,
        answer: Result<i32, Fault>,
        guest: &mut dyn GuestAccess,
    ) -> Result<CgameTrapStep, Fault> {
        answer?;
        let pending = core::mem::take(&mut self.pending_screen);
        self.perform_screen(&pending);
        let trap = self.pending_trap.take().expect("updatescreen trap pending");
        self.state
            .services
            .guest_trap_hook(0, true, &trap, guest, 0);
        self.answer(&trap, 0)
    }
    fn dispatch(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<CgameTrapStep, Fault> {
        self.state
            .services
            .guest_trap_hook(0, false, trap, guest, 0);
        let result = self.dispatch_inner(trap, guest);
        if let Ok(CgameTrapStep::Answer(value)) = result {
            self.state
                .services
                .guest_trap_hook(0, true, trap, guest, value);
        }
        result
    }
}

impl Dispatch<'_> {
    fn dispatch_inner(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<CgameTrapStep, Fault> {
        let arg = |n: usize| trap.arg(n);
        let text = |guest: &dyn GuestAccess, n: usize| guest.string(arg(n) as u32);
        match trap.number {
            // ---- log, clock, cvars (shared capabilities) ----
            0 => {
                let line = text(guest, 1);
                self.ctx().log().print(&line);
                self.answer(trap, 0)
            }
            1 => Err(Fault::Drop(
                String::from_utf8_lossy(&text(guest, 1)).into_owned(),
            )),
            2 => {
                let now = self.ctx().clock().milliseconds();
                self.answer(trap, now)
            }
            3 => {
                // Cvar_Register, then the first copy Cvar_Update
                // writes (cl_cgame.c:427).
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
            4 => {
                let at = arg(1) as u32;
                let (handle, count) = (guest.word(at), guest.word(at.wrapping_add(4)));
                if let Some(copy) = guestio::cvar_copy(self.ctx().cvars(), handle, count)? {
                    guestio::write_cvar_copy(guest, arg(1), &copy);
                }
                self.answer(trap, 0)
            }
            5 => {
                let name = text(guest, 1);
                let value = text(guest, 2);
                self.ctx()
                    .cvars()
                    .set(&name, Some(&value))
                    .map_err(guestio::fault)?;
                self.answer(trap, 0)
            }
            6 => {
                let name = text(guest, 1);
                let value = self.ctx().cvars().string(&name).unwrap_or(&[]).to_vec();
                guest.write_buffer(arg(2) as u32, arg(3), &value, BufferFill::Strncpyz);
                self.answer(trap, 0)
            }
            // ---- commands ----
            7 => {
                let argc = self.ctx().commands().argc() as i32;
                self.answer(trap, argc)
            }
            8 => {
                let value = self.ctx().commands().argv(arg(1) as usize).to_vec();
                guest.write_buffer(arg(2) as u32, arg(3), &value, BufferFill::Strncpyz);
                self.answer(trap, 0)
            }
            9 => {
                let value = self.ctx().commands().args();
                guest.write_buffer(arg(1) as u32, arg(2), &value, BufferFill::Strncpyz);
                self.answer(trap, 0)
            }
            14 => {
                // Cbuf_AddText: cgame has no exec mode.
                let command = text(guest, 1);
                self.ctx().commands().queue(&command);
                self.answer(trap, 0)
            }
            15 => {
                let name = text(guest, 1);
                self.ctx().commands().add(&name);
                self.answer(trap, 0)
            }
            16 => {
                let cmd = text(guest, 1);
                self.ctx().commands().send_to_server(&cmd);
                self.answer(trap, 0)
            }
            72 => {
                let name = text(guest, 1);
                self.ctx().commands().remove(&name);
                self.answer(trap, 0)
            }
            // ---- legacy set: nested screen refresh ----
            17 => match self.update_screen() {
                Some(call) => {
                    self.pending_trap = Some(*trap);
                    Ok(CgameTrapStep::Nested(call))
                }
                None => self.answer(trap, 0),
            },
            // ---- sound ----
            28 => {
                let origin = (arg(1) != 0).then(|| guestio::vec3(guest, arg(1)));
                self.ctx()
                    .sound()
                    .start_sound(origin, arg(2), arg(3), SoundHandle(arg(4)));
                self.answer(trap, 0)
            }
            29 => {
                self.ctx()
                    .sound()
                    .start_local_sound(SoundHandle(arg(1)), arg(2));
                self.answer(trap, 0)
            }
            30 => {
                self.ctx().sound().clear_looping(arg(1) != 0);
                self.answer(trap, 0)
            }
            31 | 80 => {
                let origin = guestio::vec3(guest, arg(2));
                let velocity = guestio::vec3(guest, arg(3));
                self.ctx().sound().add_looping(
                    arg(1),
                    origin,
                    velocity,
                    SoundHandle(arg(4)),
                    trap.number == 80,
                );
                self.answer(trap, 0)
            }
            32 => {
                let origin = guestio::vec3(guest, arg(2));
                self.ctx().sound().update_entity_position(arg(1), origin);
                self.answer(trap, 0)
            }
            33 => {
                // Respatialize(entity, origin, axis, inwater)
                let origin = guestio::vec3(guest, arg(2));
                let at = arg(3) as u32;
                let axis = [guest.vec3(at), guest.vec3(at + 12), guest.vec3(at + 24)];
                self.ctx().sound().respatialize(arg(1), origin, axis);
                self.answer(trap, 0)
            }
            34 => {
                let name = text(guest, 1);
                let handle = self.ctx().assets().register_sound(&name);
                self.answer(trap, handle.0)
            }
            35 => {
                let intro = text(guest, 1);
                let loop_track = text(guest, 2);
                self.ctx()
                    .sound()
                    .start_background_track(&intro, &loop_track);
                self.answer(trap, 0)
            }
            69 => {
                self.ctx().sound().stop_background_track();
                self.answer(trap, 0)
            }
            81 => {
                self.ctx().sound().stop_looping(arg(1));
                self.answer(trap, 0)
            }
            // ---- assets ----
            36 => {
                let name = text(guest, 1);
                self.ctx()
                    .assets()
                    .load_world(&name)
                    .map_err(guestio::fault)?;
                self.answer(trap, 0)
            }
            37 => {
                let name = text(guest, 1);
                let handle = self.ctx().assets().register_model(&name);
                self.answer(trap, handle.0)
            }
            38 => {
                let name = text(guest, 1);
                let handle = self.ctx().assets().register_skin(&name);
                self.answer(trap, handle.0)
            }
            39 | 57 => {
                let name = text(guest, 1);
                let handle = self
                    .ctx()
                    .assets()
                    .register_shader(&name, trap.number == 57)
                    .map_err(guestio::fault)?;
                self.answer(trap, handle.0)
            }
            47 => {
                if let Some((mins, maxs)) = self.ctx().assets().model_bounds(ModelHandle(arg(1))) {
                    guest.write_bytes(arg(2) as u32, &guestio::vec3_bytes(mins));
                    guest.write_bytes(arg(3) as u32, &guestio::vec3_bytes(maxs));
                }
                self.answer(trap, 0)
            }
            48 => {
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
            59 => {
                // RegisterFont(name, pointSize, fontInfo)
                let name = text(guest, 1);
                if let Some(font) = self.ctx().assets().register_font(&name, arg(2)) {
                    guestio::write_font(guest, arg(3) as u32, &font);
                }
                self.answer(trap, 0)
            }
            79 => {
                let old = text(guest, 1);
                let new = text(guest, 2);
                let offset = text(guest, 3);
                self.ctx()
                    .assets()
                    .remap_shader(&old, &new, &offset)
                    .map_err(guestio::fault)?;
                self.answer(trap, 0)
            }
            // ---- scene and 2D ----
            40 => {
                self.ctx().scene().clear();
                self.answer(trap, 0)
            }
            41 => {
                let entity = guestio::read_ref_entity(guest, arg(1) as u32);
                self.ctx().scene().add_entity(&entity);
                self.answer(trap, 0)
            }
            42 | 87 => {
                let num_verts = arg(2).max(0) as usize;
                let num_polys = if trap.number == 42 {
                    1
                } else {
                    arg(4).max(0) as usize
                };
                for poly in 0..num_polys {
                    let verts = guestio::read_poly(guest, arg(3) as u32, poly, num_verts);
                    self.ctx().scene().add_poly(ShaderHandle(arg(1)), &verts);
                }
                self.answer(trap, 0)
            }
            43 | 85 => {
                let origin = guestio::vec3(guest, arg(1));
                self.ctx().scene().add_light(
                    origin,
                    trap.float_arg(2),
                    [trap.float_arg(3), trap.float_arg(4), trap.float_arg(5)],
                    trap.number == 85,
                );
                self.answer(trap, 0)
            }
            44 => {
                let view = guestio::read_ref_def(guest, arg(1) as u32);
                self.ctx().scene().render(&view).map_err(guestio::fault)?;
                self.answer(trap, 0)
            }
            73 => {
                let point = guestio::vec3(guest, arg(1));
                match self.ctx().scene().light_for_point(point) {
                    Some(light) => {
                        guestio::write_light(guest, [arg(2), arg(3), arg(4)], &light);
                        self.answer(trap, 1)
                    }
                    None => self.answer(trap, 0),
                }
            }
            88 => {
                let a = guestio::vec3(guest, arg(1));
                let b = guestio::vec3(guest, arg(2));
                let visible = self.ctx().scene().in_pvs(a, b);
                self.answer(trap, visible as i32)
            }
            45 => {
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
            46 => {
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
            // ---- module plumbing: the glconfig_t image ----
            49 => {
                let mut bytes = alloc::vec![0u8; guestio::GLCONFIG_SIZE];
                let n = self.state.core.glconfig.len().min(guestio::GLCONFIG_SIZE);
                bytes[..n].copy_from_slice(&self.state.core.glconfig[..n]);
                guest.write_bytes(arg(1) as u32, &bytes);
                self.answer(trap, 0)
            }
            // ---- snapshots ----
            50 => {
                let mut session = self.session();
                let snapshots = session.snapshots();
                let bytes = guestio::gamestate_bytes(|i| snapshots.configstring(i).to_vec());
                guest.write_bytes(arg(1) as u32, &bytes);
                self.answer(trap, 0)
            }
            51 => {
                let cursor = self.session().snapshots().cursor();
                guest.set_word(arg(1) as u32, cursor.number);
                guest.set_word(arg(2) as u32, cursor.server_time_ms);
                self.answer(trap, 0)
            }
            52 => {
                let bytes = self
                    .session()
                    .snapshots()
                    .get(arg(1))
                    .map(|view| guestio::snapshot_bytes(&view));
                match bytes {
                    Some(bytes) => {
                        guest.write_bytes(arg(2) as u32, &bytes);
                        self.answer(trap, 1)
                    }
                    None => self.answer(trap, 0),
                }
            }
            53 => {
                let cmd = self.session().snapshots().server_command(arg(1));
                self.answer(trap, cmd.is_some() as i32)
            }
            54 => {
                let number = self.session().snapshots().current_cmd_number();
                self.answer(trap, number)
            }
            55 => match self.session().snapshots().usercmd(arg(1)) {
                Some(cmd) => {
                    guest.write_bytes(arg(2) as u32, &guestio::usercmd_bytes(&cmd));
                    self.answer(trap, 1)
                }
                None => self.answer(trap, 0),
            },
            // ---- input ----
            56 => {
                self.ctx()
                    .input()
                    .set_usercmd_value(arg(1), f32::from_bits(arg(2) as u32));
                self.answer(trap, 0)
            }
            60 => {
                let down = self.ctx().input().is_down(arg(1));
                self.answer(trap, down as i32)
            }
            61 => {
                let catcher = self.ctx().input().catcher();
                self.answer(trap, catcher.0)
            }
            62 => {
                // Don't allow the cgame module to close the console
                // (cl_cgame.c:702).
                let console = self.ctx().input().catcher().0 & client::KEYCATCH_CONSOLE;
                self.ctx().input().set_catcher(KeyCatcher(arg(1) | console));
                self.answer(trap, 0)
            }
            63 => {
                let binding = text(guest, 1);
                let key = self.ctx().input().key_for_binding(&binding).unwrap_or(-1);
                self.answer(trap, key)
            }
            70 => {
                let time = self.ctx().clock().real_time();
                let seconds = guestio::write_real_time(guest, arg(1), &time);
                self.answer(trap, seconds)
            }
            // ---- module plumbing: vector snap, memory, prints ----
            71 => {
                for i in 0..3 {
                    let at = (arg(1) as u32).wrapping_add(4 * i);
                    let value = guest.float(at);
                    guest.set_float(at, floor_f32(value + 0.5));
                }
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
                self.state.pending_effects.push(Effect::Console {
                    line: format!("{}\n", arg(1)).into_bytes(),
                    developer: true,
                });
                self.answer(trap, 0)
            }
            110 => {
                self.state.pending_effects.push(Effect::Console {
                    line: format!("{}\n", f32::from_bits(arg(1) as u32)).into_bytes(),
                    developer: true,
                });
                self.answer(trap, 0)
            }
            // ---- client collision ----
            19 | 20 | 22..=26 | 82..=84 => {
                let ret = super::clip::trap(self.state, trap, guest)?;
                self.answer(trap, ret)
            }
            // ---- legacy set ----
            n if is_legacy_trap(n) => {
                let ret = self.state.services.cgame_trap(trap, guest)?;
                self.answer(trap, ret)
            }
            n => Err(Fault::Drop(format!("Bad cgame system trap: {n}"))),
        }
    }
}

// no_std float math for the CG_SIN family. Range-reduced Taylor /
// Newton forms; deterministic across hosts, guest-visible only as
// float bits the cgame computes with.
fn floor_f32(x: f32) -> f32 {
    let i = x as i64;
    if x < 0.0 && x != i as f32 {
        (i - 1) as f32
    } else {
        i as f32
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
}
