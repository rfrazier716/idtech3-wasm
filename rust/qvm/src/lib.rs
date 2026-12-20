//! QVM bytecode. So far only the instruction set, as data; the loader and
//! interpreter arrive with fix-plan 4.1. What the instructions do,
//! including the edge cases, is specified in `docs/qvm-opcodes.md`.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod opcode;

pub use opcode::{Opcode, OperandKind};
