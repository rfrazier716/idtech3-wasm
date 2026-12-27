//! QVM guest execution: verifies bytecode at load, runs it inside the
//! guest's own memory, and hands control back to the host at every trap.
//!
//! What the instructions do, including the edge cases, is specified in
//! `docs/qvm-opcodes.md`.
//!
//! - [`Program`]: verified code, immutable and shared by all activations.
//! - [`GuestMemory`]: a borrow of the guest's data, held only while it runs.
//! - [`Activation`]: one `vmMain` call in progress. It suspends on each trap
//!   and is resumed with the result, so the host can re-enter the guest with
//!   a second activation, or drop this one and never return.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod activation;
mod fault;
mod memory;
mod module;
mod opcode;
mod program;

pub use activation::{Activation, Exit, PerfTotals};
pub use fault::{Fault, LoadError};
pub use memory::GuestMemory;
pub use module::{Module, ModuleError};
pub use opcode::{Opcode, OperandKind};
pub use program::Program;
