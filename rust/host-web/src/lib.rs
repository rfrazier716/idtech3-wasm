//! Browser host shim: wasm exports, GL imports, and the
//! heap. Engine composition itself is target-neutral and
//! lives in the `engine` crate; this crate only binds it
//! to the browser. The composition modules are re-exported
//! under their old paths so embedder code naming
//! `host_web::composition` and siblings keeps working.

#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

pub use engine::{
    CallbackTransport, MAX_INBOX, SendCallback, composition, contract, engine_adapter, guests,
    harness, modules, transcript, transcript_table, transport, wire,
};

#[cfg(target_arch = "wasm32")]
pub mod gl_imports;
#[cfg(target_arch = "wasm32")]
mod heap;
#[cfg(target_arch = "wasm32")]
pub mod wasm;
