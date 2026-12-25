//! The composition root. So far the console: cvars, the command list, the
//! command buffer and the console's own commands. The server host's frame
//! order and trap routing come here with the server cutover.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod buffer;
#[cfg(feature = "cbot")]
pub mod cbot_host;
pub mod commands;
pub mod console;
pub mod cvars;
pub mod number;
pub mod output;
pub mod server_host;
pub mod tokens;

pub use buffer::Reading;
#[cfg(feature = "cbot")]
pub use cbot_host::CbotHost;
pub use commands::{Builtin, Handler};
pub use console::{Console, Outcome};
pub use cvars::{Cvars, GuestCopy, Range, flag};
pub use output::{Fault, Output};
pub use server_host::ServerHost;
