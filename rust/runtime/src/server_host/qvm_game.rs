//! The real game module behind [`Game`]: owns the loaded QVM
//! ([`qvm::Module`]) and drives activations, suspending on
//! every trap into [`TrapSink`] dispatch.
//!
//! Activation stack: one [`Activation`] per nested game call,
//! kept in a local stack inside [`Game::call`]. The outer
//! activation suspends at `Exit::Trap { args, stack_top }`;
//! trap words are read from guest memory at `args` (number
//! first, then arguments, as the C switch reads `args[0..]`).
//! A [`TrapStep::Nested`] enters a fresh activation with
//! `stack_top` from the suspended trap, so the nested call's
//! program stack sits below the outer frame, exactly as
//! `VM_Call` recursion lays it out; its traps dispatch to the
//! same sink. On nested return, [`TrapSink::nested_done`]
//! finishes the suspended trap and its answer resumes the
//! outer activation (`Activation::answer`). A fault at any
//! depth drops the whole stack: no cleanup, guest memory
//! keeps whatever the game wrote, as C's longjmp left it.
//!
//! `GAME_CLIENT_CONNECT`'s answer is a guest string pointer or
//! NULL (g_public.h:405): nonzero reads the denial text from
//! guest memory before returning [`GameAnswer::Refused`].
//! `GAME_CONSOLE_COMMAND`'s answer is its claimed verdict.
//! Every other call answers [`GameAnswer::Done`].

use alloc::vec::Vec;

use qvm::{Activation, Exit, GuestMemory, Module, ModuleError, PerfTotals};

use super::game::{Game, GameAnswer, GameCall, GuestAccess, Trap, TrapSink, TrapStep};
use crate::output::Fault;

/// The game QVM, owned by the host from spawn (M3.10) to
/// shutdown. Loading is separate from construction so spawn
/// sequencing decides when the image is read.
pub struct QvmGame {
    module: Module,
    /// The image `load` read, kept for the in-place
    /// restart (`VM_Restart` re-reads the module file;
    /// the host holds the bytes instead, M3.10).
    image: Vec<u8>,
    /// Whether a module is loaded (`gvm != NULL`).
    /// Unload clears it; the allocation stays, as
    /// nothing may call into it until the next load
    /// replaces it.
    loaded: bool,
    /// Gated VM perf series state (stress-rail S4): gate,
    /// monotonic-ms clock supplied by the binder, and totals
    /// accumulated since the last drain.
    perf_on: bool,
    perf_clock: Option<fn() -> f64>,
    perf: PerfTotals,
}

/// One suspended or running activation on the call stack.
/// `trap` is the suspended trap awaiting a nested call, with
/// the stack top the nested activation entered below; it is
/// set only while a nested frame sits above this one.
struct Frame {
    activation: Activation,
    call: GameCall,
    trap: Option<(Trap, u32)>,
}

impl QvmGame {
    /// The unloaded game the host starts with; `load` at
    /// spawn replaces the module (M3.11).
    pub fn empty() -> Self {
        QvmGame {
            module: Module::empty(),
            image: Vec::new(),
            loaded: false,
            perf_on: false,
            perf_clock: None,
            perf: PerfTotals::default(),
        }
    }

    /// Loads a game module image (`vm/qagame.qvm` bytes, read
    /// by the caller through the FS services at spawn).
    pub fn load(image: &[u8]) -> Result<Self, ModuleError> {
        Ok(QvmGame {
            module: Module::load(image)?,
            image: image.to_vec(),
            loaded: true,
            perf_on: false,
            perf_clock: None,
            perf: PerfTotals::default(),
        })
    }

    /// Map-restart reload (`VM_Restart`): data re-initialized
    /// in the same allocation, or refused.
    pub fn restart(&mut self, image: &[u8]) -> Result<(), ModuleError> {
        self.module.restart(image)?;
        self.image = image.to_vec();
        self.loaded = true;
        Ok(())
    }

    /// Guest allocation bytes, for the harness guest hash and
    /// the dry run's sector assertion.
    pub fn guest_data(&self) -> &[u8] {
        self.module.data()
    }

    pub fn memory_size(&self) -> u32 {
        self.module.memory_size()
    }

    /// vmMain argument words for a call, in C's order
    /// (`VM_Call(gvm, GAME_INIT, sv.time, Com_Milliseconds(),
    /// restart)`, sv_game.c:904, and siblings). Word 0 is the
    /// `gameExport_t` command (g_public.h:398-428); the rest
    /// are the call's arguments, zero past them, as `VM_Call`'s
    /// varargs block is.
    fn words(call: GameCall) -> [abi::Word; abi::VMMAIN_ARGS] {
        let mut words = [abi::Word::default(); abi::VMMAIN_ARGS];
        let mut put = |index: usize, value: i32| words[index] = abi::Word::from_i32(value);
        match call {
            GameCall::Init {
                level_time,
                random_seed,
                restart,
            } => {
                put(0, 0); // GAME_INIT
                put(1, level_time);
                put(2, random_seed);
                put(3, restart as i32);
            }
            GameCall::Shutdown { restart } => {
                put(0, 1); // GAME_SHUTDOWN
                put(1, restart as i32);
            }
            GameCall::ClientConnect {
                seat,
                first_time,
                is_bot,
            } => {
                put(0, 2); // GAME_CLIENT_CONNECT
                put(1, seat as i32);
                put(2, first_time as i32);
                put(3, is_bot as i32);
            }
            GameCall::ClientBegin { seat } => {
                put(0, 3); // GAME_CLIENT_BEGIN
                put(1, seat as i32);
            }
            GameCall::ClientUserinfoChanged { seat } => {
                put(0, 4); // GAME_CLIENT_USERINFO_CHANGED
                put(1, seat as i32);
            }
            GameCall::ClientDisconnect { seat } => {
                put(0, 5); // GAME_CLIENT_DISCONNECT
                put(1, seat as i32);
            }
            GameCall::ClientCommand { seat } => {
                put(0, 6); // GAME_CLIENT_COMMAND
                put(1, seat as i32);
            }
            GameCall::ClientThink { seat } => {
                put(0, 7); // GAME_CLIENT_THINK
                put(1, seat as i32);
            }
            GameCall::RunFrame { time } => {
                put(0, 8); // GAME_RUN_FRAME
                put(1, time);
            }
            GameCall::ConsoleCommand => put(0, 9), // GAME_CONSOLE_COMMAND
            GameCall::BotAiStartFrame { time } => {
                put(0, 10); // BOTAI_START_FRAME
                put(1, time);
            }
        }
        words
    }

    /// Enters one activation below `stack_top`.
    fn enter(&mut self, call: GameCall, stack_top: u32) -> Result<Frame, Fault> {
        let mut memory = GuestMemory::new(self.module.data_mut())
            .expect("module allocation is a power of two plus guard");
        let activation =
            Activation::enter(&mut memory, stack_top, &Self::words(call)).map_err(vm_fault)?;
        Ok(Frame {
            activation,
            call,
            trap: None,
        })
    }

    /// Drives the activation stack until the outermost call
    /// returns or faults. The loop's one invariant: only the
    /// top frame runs; a frame below the top is suspended on
    /// the trap that asked for the frame above it, and that
    /// trap is answered (or faults) exactly once, through
    /// `nested_done`, when the frame above returns.
    fn drive(&mut self, sink: &mut dyn TrapSink, first: Frame) -> Result<GameAnswer, Fault> {
        let mut stack = alloc::vec![first];
        loop {
            let frame = stack.last_mut().expect("stack never empties mid-drive");
            let before = frame.activation.counters();
            let guest_start = self.perf_now();
            let exit = {
                let (program, data) = self.module.program_and_data_mut();
                let mut memory =
                    GuestMemory::new(data).expect("module allocation is a power of two plus guard");
                if self.perf_on {
                    frame.activation.run_counted(program, &mut memory)
                } else {
                    frame.activation.run(program, &mut memory)
                }
                .map_err(vm_fault)?
            };
            if self.perf_on {
                let after = frame.activation.counters();
                self.perf.instructions += after.0 - before.0;
                self.perf.traps += after.1 - before.1;
                if let (Some(start), Some(end)) = (guest_start, self.perf_now()) {
                    self.perf.guest_ms += (end - start).max(0.0);
                }
            }
            match exit {
                Exit::Return(value) => {
                    let done = stack.pop().expect("the returning frame");
                    {
                        let memory = GuestMemory::new(self.module.data_mut())
                            .expect("module allocation is a power of two plus guard");
                        if stack.is_empty() {
                            sink.top_exit(done.call, value.as_i32(), &memory);
                        } else {
                            sink.nested_exit(done.call, value.as_i32(), stack.len() + 1, &memory);
                        }
                    }
                    let answer = self.answer(done.call, value.as_i32());
                    let Some(parent) = stack.last_mut() else {
                        return Ok(answer);
                    };
                    // The nested call finished; the suspended
                    // trap settles through the sink, which may
                    // answer it or ask for another nested call
                    // below the same stack top.
                    let (trap, stack_top) = parent
                        .trap
                        .take()
                        .expect("a frame below the top is suspended on a trap");
                    let trap_start = self.perf_now();
                    let step = {
                        let mut memory = GuestMemory::new(self.module.data_mut())
                            .expect("module allocation is a power of two plus guard");
                        sink.nested_done(done.call, Ok(answer), &mut memory)?
                    };
                    self.perf_add_trap(trap_start);
                    self.settle(sink, &mut stack, trap, stack_top, step)?;
                }
                Exit::Trap { args, stack_top } => {
                    // Trap words: number first, then arguments,
                    // as the C switch reads `args[0..]`. The
                    // argument block sits on the guest stack;
                    // words past the allocation read zero, as
                    // `GuestAccess` masks them.
                    let trap = {
                        let memory = GuestMemory::new(self.module.data_mut())
                            .expect("module allocation is a power of two plus guard");
                        let mut words = [0i32; abi::TRAP_ARGS];
                        for (i, word) in words.iter_mut().enumerate() {
                            *word = memory.word(args.wrapping_add(4 * i as u32));
                        }
                        Trap::new(words[0], &words[1..])
                    };
                    let trap_start = self.perf_now();
                    let step = {
                        let mut memory = GuestMemory::new(self.module.data_mut())
                            .expect("module allocation is a power of two plus guard");
                        sink.dispatch(&trap, &mut memory)?
                    };
                    self.perf_add_trap(trap_start);
                    self.settle(sink, &mut stack, trap, stack_top, step)?;
                }
            }
        }
    }

    /// Applies one dispatch verdict to the top frame: answer
    /// its trap and resume it, or suspend it and enter the
    /// nested call below its trap's stack top.
    fn settle(
        &mut self,
        _sink: &mut dyn TrapSink,
        stack: &mut Vec<Frame>,
        trap: Trap,
        stack_top: u32,
        step: TrapStep,
    ) -> Result<(), Fault> {
        match step {
            TrapStep::Answer(value) => {
                let frame = stack.last_mut().expect("the suspended frame");
                let memory = GuestMemory::new(self.module.data_mut())
                    .expect("module allocation is a power of two plus guard");
                frame
                    .activation
                    .answer(&memory, abi::Word::from_i32(value))
                    .map_err(vm_fault)
            }
            TrapStep::Nested(call) => {
                stack.last_mut().expect("the suspended frame").trap = Some((trap, stack_top));
                {
                    let memory = GuestMemory::new(self.module.data_mut())
                        .expect("module allocation is a power of two plus guard");
                    _sink.nested_enter(call, stack.len() + 1, &memory);
                }
                let nested = self.enter(call, stack_top)?;
                stack.push(nested);
                Ok(())
            }
        }
    }

    fn perf_now(&self) -> Option<f64> {
        if self.perf_on {
            self.perf_clock.map(|clock| clock())
        } else {
            None
        }
    }

    fn perf_add_trap(&mut self, start: Option<f64>) {
        if let (Some(start), Some(end)) = (start, self.perf_now()) {
            self.perf.trap_ms += (end - start).max(0.0);
        }
    }

    /// Maps a vmMain return word to the call's answer. A
    /// connect refusal is a guest string pointer; the denial
    /// text is read now, before any other call can overwrite
    /// it, capped as [`DENIAL_LIMIT`] names.
    fn answer(&mut self, call: GameCall, value: i32) -> GameAnswer {
        match call {
            GameCall::ClientConnect { .. } if value != 0 => {
                let memory = GuestMemory::new(self.module.data_mut())
                    .expect("module allocation is a power of two plus guard");
                let mut text = memory.string(value as u32);
                text.truncate(DENIAL_LIMIT);
                GameAnswer::Refused(text)
            }
            GameCall::ConsoleCommand => GameAnswer::Claimed(value != 0),
            _ => GameAnswer::Done,
        }
    }
}

impl Game for QvmGame {
    fn call(&mut self, sink: &mut dyn TrapSink, call: GameCall) -> Result<GameAnswer, Fault> {
        // `vm->programStack = dataMask + 1` (vm.c:683): the
        // outermost activation enters at the memory size.
        let first = self.enter(call, self.module.memory_size())?;
        self.drive(sink, first)
    }

    fn guest_mut(&mut self) -> Option<&mut dyn GuestAccess> {
        if self.loaded { Some(self) } else { None }
    }

    fn load(&mut self, image: &[u8]) -> Result<(), Fault> {
        // `VM_Create` failure is ERR_FATAL with this
        // text (sv_game.c:953), whatever the image's
        // defect was.
        self.module = Module::load(image)
            .map_err(|_| Fault::Fatal(alloc::string::String::from("VM_Create on game failed")))?;
        self.image = image.to_vec();
        self.loaded = true;
        Ok(())
    }

    fn restart(&mut self) -> Result<(), Fault> {
        if !self.loaded {
            return Err(Fault::Fatal(alloc::string::String::from(
                "VM_Restart on game failed",
            )));
        }
        let image = self.image.clone();
        self.module
            .restart(&image)
            .map_err(|_| Fault::Fatal(alloc::string::String::from("VM_Restart on game failed")))
    }

    fn unload(&mut self) {
        self.loaded = false;
        self.image.clear();
    }

    fn set_perf(&mut self, on: bool, clock: fn() -> f64) {
        self.perf_on = on;
        self.perf_clock = Some(clock);
        if !on {
            self.perf = PerfTotals::default();
        }
    }

    fn take_perf(&mut self) -> PerfTotals {
        self.perf.take()
    }
}

/// The module's guest memory between calls, masked as `VMA`
/// masks. During a call dispatch receives the same memory
/// through `qvm::GuestMemory`; this impl is for the host's
/// between-calls marks and hashes.
impl GuestAccess for QvmGame {
    fn size(&self) -> u32 {
        self.module.memory_size()
    }

    fn byte(&self, address: u32) -> u8 {
        let at = (address & (self.size() - 1)) as usize;
        self.module.data().get(at).copied().unwrap_or(0)
    }

    fn set_byte(&mut self, address: u32, value: u8) {
        let at = (address & (self.size() - 1)) as usize;
        if let Some(slot) = self.module.data_mut().get_mut(at) {
            *slot = value;
        }
    }

    fn data_mut(&mut self) -> &mut [u8] {
        let size = self.size() as usize;
        &mut self.module.data_mut()[..size]
    }
    fn data(&self) -> &[u8] {
        if self.loaded {
            &self.guest_data()[..self.size() as usize]
        } else {
            &[]
        }
    }
}

/// A guest fault as the host fault C raised for it: the
/// interpreter's `Com_Error(ERR_DROP, ...)` texts (vm.c), so a
/// faulting game drops the server with the same words. The
/// exact C wording per fault kind is recorded with the
/// conversion; where C's text names a value the fault does
/// not carry, the value is omitted rather than invented.
fn vm_fault(fault: qvm::Fault) -> Fault {
    // The product arm's texts (vm_rust.c VM_Fault), so a
    // faulting game drops with the same words either way.
    use alloc::format;
    use alloc::string::String;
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

/// Denial text buffer bound: C reads the guest string as-is;
/// the copy is capped by guest size in `GuestAccess::string`.
pub const DENIAL_LIMIT: usize = 1024;

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;
    use alloc::vec;
    use qvm::Opcode;

    /// Assembles a module image from `(opcode, operand)` pairs
    /// and literal bytes (strings the guest names by offset).
    /// Data size rounds to 64K so the stack has room.
    fn image(code: &[(Opcode, i32)], lit: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for &(op, operand) in code {
            bytes.push(op as u8);
            bytes.extend(&operand.to_le_bytes()[..op.operand().encoded_len()]);
        }
        let mut out = vec![0u8; 64];
        let put = |out: &mut Vec<u8>, index: usize, value: i32| {
            out[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        };
        put(&mut out, 0, 0x1272_1444);
        put(&mut out, 1, code.len() as i32);
        put(&mut out, 2, 64);
        put(&mut out, 3, bytes.len() as i32);
        put(&mut out, 4, 64 + bytes.len() as i32);
        put(&mut out, 5, 0);
        put(&mut out, 6, lit.len() as i32);
        put(&mut out, 7, 1 << 16);
        out.extend_from_slice(&bytes);
        out.extend_from_slice(lit);
        out
    }

    /// A sink that records traps and answers from a script:
    /// each dispatch pops the next step; `nested_done` records
    /// and answers the suspended trap with the scripted value.
    #[derive(Default)]
    struct ScriptSink {
        traps: Vec<Trap>,
        steps: Vec<TrapStep>,
        nested: Vec<(GameCall, Result<GameAnswer, Fault>)>,
        nested_answer: i32,
        exits: Vec<(GameCall, i32)>,
    }

    impl TrapSink for ScriptSink {
        fn dispatch(
            &mut self,
            trap: &Trap,
            _guest: &mut dyn GuestAccess,
        ) -> Result<TrapStep, Fault> {
            self.traps.push(*trap);
            Ok(self.steps.remove(0))
        }

        fn nested_done(
            &mut self,
            call: GameCall,
            answer: Result<GameAnswer, Fault>,
            _guest: &mut dyn GuestAccess,
        ) -> Result<TrapStep, Fault> {
            self.nested.push((call, answer));
            Ok(TrapStep::Answer(self.nested_answer))
        }

        fn top_exit(&mut self, call: GameCall, value: i32, _guest: &dyn GuestAccess) {
            self.exits.push((call, value));
        }
    }

    use Opcode::*;

    /// vmMain: trap 16 (G_DROP_CLIENT) with args (0, 0), then
    /// return the trap answer plus one. The nested disconnect
    /// call (command 5) traps G_PRINT and returns 0. Branch on
    /// the command word: `LOCAL FRAME+8` is arg0.
    fn drop_module() -> Vec<u8> {
        let code = [
            (Enter, 64),     // 0
            (Local, 64 + 8), // 1
            (Load4, 0),      // 2
            (Const, 5),      // 3
            (Eq, 14),        // 4 -> disconnect body
            (Const, 0),      // 5
            (Arg, 8),        // 6
            (Const, 0),      // 7
            (Arg, 12),       // 8
            (Const, -17),    // 9 trap 16
            (Call, 0),       // 10
            (Const, 1),      // 11
            (Add, 0),        // 12
            (Leave, 64),     // 13
            (Const, 0),      // 14 disconnect: arg1 = 0
            (Arg, 8),        // 15
            (Const, -1),     // 16 trap 0 (G_PRINT)
            (Call, 0),       // 17
            (Pop, 0),        // 18
            (Const, 0),      // 19
            (Leave, 64),     // 20
        ];
        image(&code, b"")
    }

    #[test]
    fn nested_activation_runs_below_suspended_trap() {
        let mut game = QvmGame::load(&drop_module()).expect("loads");
        let mut sink = ScriptSink {
            steps: vec![
                TrapStep::Nested(GameCall::ClientDisconnect { seat: 0 }),
                TrapStep::Answer(0),
            ],
            nested_answer: 41,
            ..Default::default()
        };
        let answer = game
            .call(&mut sink, GameCall::RunFrame { time: 100 })
            .expect("frame");
        assert_eq!(answer, GameAnswer::Done);
        // Outer trap 16, nested trap 0, nested_done for the
        // disconnect, outer resumed with 41 and returned 42
        // (Done hides the word; the trap order is the proof).
        assert_eq!(
            sink.traps.iter().map(|t| t.number).collect::<Vec<_>>(),
            vec![16, 0]
        );
        assert_eq!(
            sink.nested,
            vec![(GameCall::ClientDisconnect { seat: 0 }, Ok(GameAnswer::Done))]
        );
        // The transcript ret is the raw vmMain word (42), not
        // the mapped answer flattened to 0 (M4.1 qvm-runtime).
        assert_eq!(sink.exits, vec![(GameCall::RunFrame { time: 100 }, 42)]);
    }

    #[test]
    fn error_at_any_depth_unwinds_every_activation() {
        // vmMain traps G_ERROR (1) with a string pointer when
        // the command is 5, else traps drop and nests into the
        // disconnect, whose G_ERROR faults the whole call.
        let lit = b"boom\0";
        let code = [
            (Enter, 64),     // 0
            (Local, 64 + 8), // 1
            (Load4, 0),      // 2
            (Const, 5),      // 3
            (Eq, 12),        // 4 -> error body
            (Const, 0),      // 5
            (Arg, 8),        // 6
            (Const, -17),    // 7 trap 16
            (Call, 0),       // 8
            (Pop, 0),        // 9
            (Const, 0),      // 10
            (Leave, 64),     // 11
            (Const, 0),      // 12 error: arg1 = 0 (string at 0)
            (Arg, 8),        // 13
            (Const, -2),     // 14 trap 1 (G_ERROR)
            (Call, 0),       // 15
            (Const, 0),      // 16
            (Leave, 64),     // 17
        ];
        let mut game = QvmGame::load(&image(&code, lit)).expect("loads");
        // A sink that faults G_ERROR as dispatch does and nests
        // the drop.
        struct ErrorSink;
        impl TrapSink for ErrorSink {
            fn dispatch(
                &mut self,
                trap: &Trap,
                guest: &mut dyn GuestAccess,
            ) -> Result<TrapStep, Fault> {
                match trap.number {
                    1 => Err(Fault::Drop(
                        String::from_utf8_lossy(&guest.string(trap.arg(1) as u32)).into_owned(),
                    )),
                    16 => Ok(TrapStep::Nested(GameCall::ClientDisconnect { seat: 0 })),
                    _ => Ok(TrapStep::Answer(0)),
                }
            }
            fn nested_done(
                &mut self,
                _call: GameCall,
                answer: Result<GameAnswer, Fault>,
                _guest: &mut dyn GuestAccess,
            ) -> Result<TrapStep, Fault> {
                answer.map(|_| TrapStep::Answer(0))
            }
        }
        let fault = game
            .call(&mut ErrorSink, GameCall::RunFrame { time: 0 })
            .expect_err("G_ERROR faults");
        assert_eq!(fault, Fault::Drop(String::from("boom")));
        // Guest reusable after the fault: a fresh call enters
        // cleanly (and faults the same way, by construction).
        let fault = game
            .call(&mut ErrorSink, GameCall::ClientDisconnect { seat: 0 })
            .expect_err("still faults");
        assert_eq!(fault, Fault::Drop(String::from("boom")));
    }

    #[test]
    fn connect_refusal_reads_guest_denial_text() {
        // vmMain returns 0 (the denial string's offset is 5,
        // after "boom\0" padding is avoided by placing the
        // text at 0 and returning 0 would read as accept, so
        // the text sits at offset 4).
        let lit = b"\0\0\0\0nope\0";
        let code = [(Enter, 64), (Const, 4), (Leave, 64)];
        let mut game = QvmGame::load(&image(&code, lit)).expect("loads");
        let mut sink = ScriptSink::default();
        let answer = game
            .call(
                &mut sink,
                GameCall::ClientConnect {
                    seat: 0,
                    first_time: true,
                    is_bot: false,
                },
            )
            .expect("connect");
        assert_eq!(answer, GameAnswer::Refused(b"nope".to_vec()));
        // The refusal's raw word is the denial pointer (4),
        // recorded verbatim for the transcript.
        assert_eq!(sink.exits.len(), 1);
        assert_eq!(sink.exits[0].1, 4);
        // Console command verdict is the return word's truth.
        let code = [(Enter, 64), (Const, 1), (Leave, 64)];
        let mut game = QvmGame::load(&image(&code, b"")).expect("loads");
        assert_eq!(
            game.call(&mut sink, GameCall::ConsoleCommand).unwrap(),
            GameAnswer::Claimed(true)
        );
    }
}
