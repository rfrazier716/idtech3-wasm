use crate::Opcode;

/// Why bytecode was refused at load. `at` is an instruction index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// The code ends before the number of instructions the header promises.
    Truncated { at: u32 },
    /// A byte that is not an instruction.
    UnknownOpcode { at: u32, byte: u8 },
    /// A branch to an instruction that does not exist.
    BranchTarget { at: u32, target: u32 },
}

/// Why a running guest had to be stopped. The activation is finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// `DivI`, `DivU`, `ModI` or `ModU` with a zero divisor.
    DivideByZero(Opcode),
    /// `Call` or `Jump` to an instruction that does not exist, or `Leave`
    /// to a return address outside the code.
    Target(Opcode),
    /// Execution ran past the last instruction or into an operand.
    NotAnInstruction,
    BlockCopy,
    /// The program stack left guest memory.
    ProgramStack,
    /// `vmMain` returned without leaving exactly one value.
    Unbalanced {
        bottom: u32,
        height: u8,
    },
}
