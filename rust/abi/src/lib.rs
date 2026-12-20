//! What guest modules and the engine agree on: value types and constants
//! of the QVM ABI. No behavior and no dependencies.
#![no_std]
#![forbid(unsafe_code)]

mod entity;
mod state;
mod word;

pub use entity::{DEFAULT_ENTITY_CAPACITY, EntityNum};
pub use state::{EntityState, PlayerState, UserCmd};
pub use word::Word;

/// Words the engine passes to `vmMain`: the command and 12 arguments.
pub const VMMAIN_ARGS: usize = 13;

/// Words a trap handler may read: the trap number and 15 arguments.
pub const TRAP_ARGS: usize = 16;
