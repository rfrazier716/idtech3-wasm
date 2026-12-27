use abi::{VMMAIN_ARGS, Word};

use crate::{Fault, GuestMemory, Opcode, Program};

/// Return address that ends the activation.
const TO_HOST: u32 = u32::MAX;
/// Bottom operand slot. Overwriting it means the guest underflowed.
const SENTINEL: u32 = 0xDEAD_BEEF;
/// Return address and one spare word, below the arguments of every call.
const FRAME_HEADER: u32 = 8;

/// Why the guest stopped running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    /// The guest wants something from the host. Its number and arguments
    /// are the words at this guest address; the host answers by resuming.
    /// Memory from `stack_top` up is in use: a nested activation has to
    /// start below.
    Trap { args: u32, stack_top: u32 },
    /// `vmMain` returned.
    Return(Word),
}

/// The operand stack: 256 slots addressed by a byte, so it wraps rather
/// than overflows.
#[repr(C)]
struct Operands {
    slots: [u32; 256],
    height: u8,
}

impl Operands {
    #[inline(always)]
    fn top(&self) -> u32 {
        self.slots[usize::from(self.height)]
    }

    #[inline(always)]
    fn set_top(&mut self, value: u32) {
        self.slots[usize::from(self.height)] = value;
    }

    #[inline(always)]
    fn push(&mut self, value: u32) {
        self.height = self.height.wrapping_add(1);
        self.set_top(value);
    }

    #[inline(always)]
    fn pop(&mut self) -> u32 {
        let value = self.top();
        self.height = self.height.wrapping_sub(1);
        value
    }

    /// Replaces the top two, `a` below `b`, with `f(a, b)`.
    #[inline(always)]
    fn int(&mut self, f: impl FnOnce(u32, u32) -> u32) {
        let b = self.pop();
        self.set_top(f(self.top(), b));
    }

    #[inline(always)]
    fn float(&mut self, f: impl FnOnce(f32, f32) -> f32) {
        self.int(|a, b| f(f32::from_bits(a), f32::from_bits(b)).to_bits());
    }
}

/// Guest work one module did, for the gated VM perf series
/// (stress-rail S4): instructions and trap dispatches counted by
/// the interpreter, guest and trap-servicing milliseconds timed
/// by the host around the run and dispatch segments. Hosts
/// accumulate these per module and drain them per frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PerfTotals {
    pub instructions: u64,
    pub traps: u64,
    pub guest_ms: f64,
    pub trap_ms: f64,
}

impl PerfTotals {
    pub fn add(&mut self, other: PerfTotals) {
        self.instructions += other.instructions;
        self.traps += other.traps;
        self.guest_ms += other.guest_ms;
        self.trap_ms += other.trap_ms;
    }

    /// Drains the totals, leaving zero behind.
    pub fn take(&mut self) -> PerfTotals {
        core::mem::take(self)
    }
}

/// One `vmMain` call in progress. Plain data owned by whoever made the
/// call: nested calls are separate values, and abandoning one after an error
/// takes no cleanup.
#[repr(C)]
pub struct Activation {
    position: u32,
    program_stack: u32,
    operands: Operands,
    /// Counted-mode totals for this activation (see
    /// [`run_counted`](Self::run_counted)); zero unless counted.
    instructions: u64,
    traps: u64,
}

impl Activation {
    /// Prepares a call of `vmMain`. The program stack grows down from
    /// `stack_top`: the size of guest memory, or, for a nested call, what
    /// the pending [`Exit::Trap`] said.
    pub fn enter(
        memory: &mut GuestMemory,
        stack_top: u32,
        args: &[Word; VMMAIN_ARGS],
    ) -> Result<Self, Fault> {
        let program_stack = stack_top.wrapping_sub(FRAME_HEADER + 4 * VMMAIN_ARGS as u32);
        memory.set_stack_word(program_stack, TO_HOST)?;
        memory.set_stack_word(program_stack.wrapping_add(4), 0)?;
        let mut address = program_stack.wrapping_add(FRAME_HEADER);
        for arg in args {
            memory.set_stack_word(address, arg.as_u32())?;
            address = address.wrapping_add(4);
        }
        let mut operands = Operands {
            slots: [0; 256],
            height: 0,
        };
        operands.set_top(SENTINEL);
        Ok(Self {
            position: 0,
            program_stack,
            operands,
            instructions: 0,
            traps: 0,
        })
    }

    /// Answers the pending trap. [`run`](Self::run) then continues.
    #[inline(always)]
    pub fn answer(&mut self, memory: &GuestMemory, result: Word) -> Result<(), Fault> {
        self.operands.push(result.as_u32());
        self.position = memory.stack_word(self.program_stack)?;
        Ok(())
    }

    /// Counted-mode totals so far: instructions dispatched and
    /// traps exited with. Zero unless [`run_counted`] ran.
    ///
    /// [`run_counted`]: Self::run_counted
    pub fn counters(&self) -> (u64, u64) {
        (self.instructions, self.traps)
    }

    /// Runs until the guest traps, returns, or faults.
    #[inline(always)]
    pub fn run(&mut self, program: &Program, memory: &mut GuestMemory) -> Result<Exit, Fault> {
        self.run_inner::<false>(program, memory)
    }

    /// [`run`](Self::run), counting dispatched instructions and
    /// trap exits into [`counters`](Self::counters). A separate
    /// monomorphization, so the uncounted loop carries no counter
    /// increment or branch: the perf gate's off state costs the
    /// host one bool check per activation, nothing per instruction.
    #[inline(always)]
    pub fn run_counted(
        &mut self,
        program: &Program,
        memory: &mut GuestMemory,
    ) -> Result<Exit, Fault> {
        self.run_inner::<true>(program, memory)
    }

    #[inline(always)]
    fn run_inner<const COUNT: bool>(
        &mut self,
        program: &Program,
        memory: &mut GuestMemory,
    ) -> Result<Exit, Fault> {
        let ops = &mut self.operands;
        let mut stack = self.program_stack;
        let mut next = self.position;

        macro_rules! operand {
            () => {{
                let word = program.word(next).ok_or(Fault::NotAnInstruction)?;
                next += 1;
                word
            }};
        }
        macro_rules! branch_if {
            (|$a:ident, $b:ident| $taken:expr) => {{
                let $b = ops.pop();
                let $a = ops.pop();
                let target = operand!();
                if $taken {
                    next = target;
                }
            }};
        }
        macro_rules! branch_if_float {
            (|$a:ident, $b:ident| $taken:expr) => {
                branch_if!(|$a, $b| {
                    let ($a, $b) = (f32::from_bits($a), f32::from_bits($b));
                    $taken
                })
            };
        }

        loop {
            if COUNT {
                self.instructions += 1;
            }
            let op = u8::try_from(operand!()).ok().and_then(Opcode::from_byte);
            let op = op.ok_or(Fault::NotAnInstruction)?;
            match op {
                Opcode::Undef | Opcode::Ignore | Opcode::Break => {}

                Opcode::Enter => stack = stack.wrapping_sub(operand!()),
                Opcode::Leave => {
                    let frame = program.word(next).ok_or(Fault::NotAnInstruction)?;
                    stack = stack.wrapping_add(frame);
                    next = memory.stack_word(stack)?;
                    if next == TO_HOST {
                        return match *ops {
                            Operands {
                                slots: [SENTINEL, result, ..],
                                height: 1,
                            } => Ok(Exit::Return(Word::from_u32(result))),
                            _ => Err(Fault::Unbalanced {
                                bottom: ops.slots[0],
                                height: ops.height,
                            }),
                        };
                    }
                    if program.word(next).is_none() {
                        return Err(Fault::Target(op));
                    }
                }
                Opcode::Call => {
                    memory.set_stack_word(stack, next)?;
                    let callee = ops.pop();
                    if callee as i32 >= 0 {
                        next = program.start_of(callee).ok_or(Fault::Target(op))?;
                    } else {
                        // Negative numbers are traps: -1 is trap 0.
                        let args = stack.wrapping_add(4);
                        memory.set_stack_word(args, !callee)?;
                        if COUNT {
                            self.traps += 1;
                        }
                        self.program_stack = stack;
                        return Ok(Exit::Trap {
                            args,
                            stack_top: stack.wrapping_sub(4),
                        });
                    }
                }
                Opcode::Jump => next = program.start_of(ops.pop()).ok_or(Fault::Target(op))?,

                Opcode::Push => ops.height = ops.height.wrapping_add(1),
                Opcode::Pop => ops.height = ops.height.wrapping_sub(1),
                Opcode::Const => ops.push(operand!()),
                Opcode::Local => ops.push(stack.wrapping_add(operand!())),

                Opcode::Eq => branch_if!(|a, b| a == b),
                Opcode::Ne => branch_if!(|a, b| a != b),
                Opcode::LtI => branch_if!(|a, b| (a as i32) < b as i32),
                Opcode::LeI => branch_if!(|a, b| a as i32 <= b as i32),
                Opcode::GtI => branch_if!(|a, b| a as i32 > b as i32),
                Opcode::GeI => branch_if!(|a, b| a as i32 >= b as i32),
                Opcode::LtU => branch_if!(|a, b| a < b),
                Opcode::LeU => branch_if!(|a, b| a <= b),
                Opcode::GtU => branch_if!(|a, b| a > b),
                Opcode::GeU => branch_if!(|a, b| a >= b),
                Opcode::EqF => branch_if_float!(|a, b| a == b),
                Opcode::NeF => branch_if_float!(|a, b| a != b),
                Opcode::LtF => branch_if_float!(|a, b| a < b),
                Opcode::LeF => branch_if_float!(|a, b| a <= b),
                Opcode::GtF => branch_if_float!(|a, b| a > b),
                Opcode::GeF => branch_if_float!(|a, b| a >= b),

                Opcode::Load1 => ops.set_top(memory.read::<1>(ops.top())[0].into()),
                Opcode::Load2 => ops.set_top(u16::from_le_bytes(memory.read(ops.top())).into()),
                Opcode::Load4 => ops.set_top(u32::from_le_bytes(memory.read(ops.top()))),
                Opcode::Store1 => {
                    let value = ops.pop();
                    memory.write(ops.pop(), [value as u8]);
                }
                Opcode::Store2 => {
                    let value = ops.pop();
                    memory.write(ops.pop(), (value as u16).to_le_bytes());
                }
                Opcode::Store4 => {
                    let value = ops.pop();
                    memory.write(ops.pop(), value.to_le_bytes());
                }
                Opcode::Arg => {
                    let address = stack.wrapping_add(operand!());
                    memory.write(address, ops.pop().to_le_bytes());
                }
                Opcode::BlockCopy => {
                    let from = ops.pop();
                    let to = ops.pop();
                    memory.copy(to, from, operand!())?;
                }

                Opcode::Sex8 => ops.set_top(ops.top() as i8 as u32),
                Opcode::Sex16 => ops.set_top(ops.top() as i16 as u32),
                Opcode::NegI => ops.set_top(ops.top().wrapping_neg()),
                Opcode::Add => ops.int(u32::wrapping_add),
                Opcode::Sub => ops.int(u32::wrapping_sub),
                Opcode::MulI | Opcode::MulU => ops.int(u32::wrapping_mul),
                Opcode::DivI | Opcode::DivU | Opcode::ModI | Opcode::ModU => {
                    let b = ops.pop();
                    let a = ops.top();
                    if b == 0 {
                        return Err(Fault::DivideByZero(op));
                    }
                    ops.set_top(match op {
                        Opcode::DivI => (a as i32).wrapping_div(b as i32) as u32,
                        Opcode::DivU => a / b,
                        Opcode::ModI => (a as i32).wrapping_rem(b as i32) as u32,
                        _ => a % b,
                    });
                }
                Opcode::BAnd => ops.int(|a, b| a & b),
                Opcode::BOr => ops.int(|a, b| a | b),
                Opcode::BXor => ops.int(|a, b| a ^ b),
                Opcode::BCom => ops.set_top(!ops.top()),
                Opcode::Lsh => ops.int(u32::wrapping_shl),
                Opcode::RshI => ops.int(|a, b| (a as i32).wrapping_shr(b) as u32),
                Opcode::RshU => ops.int(u32::wrapping_shr),

                Opcode::NegF => ops.set_top((-f32::from_bits(ops.top())).to_bits()),
                Opcode::AddF => ops.float(|a, b| a + b),
                Opcode::SubF => ops.float(|a, b| a - b),
                Opcode::DivF => ops.float(|a, b| a / b),
                Opcode::MulF => ops.float(|a, b| a * b),
                Opcode::CvIF => ops.set_top((ops.top() as i32 as f32).to_bits()),
                Opcode::CvFI => ops.set_top(round(f32::from_bits(ops.top())) as i32 as u32),
            }
        }
    }
}

/// To the nearest integer, ties to even. The quirk kept from the Wasm build
/// of the C engine: desktop Quake 3 truncates.
#[inline(always)]
fn round(x: f32) -> f32 {
    // `f32::round_ties_even` is not in `core`. From 2^23 on, every f32 is an
    // integer. Below, adding 2^23 leaves no room for a fraction, so the
    // addition itself rounds, and it rounds ties to even.
    const NO_FRACTION: f32 = 8_388_608.0;
    if x.abs() < NO_FRACTION {
        let shift = NO_FRACTION.copysign(x);
        (x + shift) - shift
    } else {
        x
    }
}
