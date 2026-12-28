//! Target-neutral engine composition: render, audio,
//! client, server, vfs, and bots composed behind the host
//! contract values, with no browser or operating system
//! surface of its own.
//!
//! This crate is where the composed engine lives so both
//! hosts drive the same value: `host-web` is the wasm
//! shim (exports, GL imports, heap), `host-native` is the
//! UDP and headless shim, and neither owns composition.
//! Frame input and host requests are plain values
//! ([`contract`]), so a native test, a dedicated server,
//! and the browser page settle the same frame order.
//!
//! Module slots are type-erased ([`modules`]): a game
//! author registers `Box<dyn GameModule>` and siblings
//! through a `ModuleSpec`, and the QVM adapters implement
//! the same traits, so native and legacy modules mix per
//! slot without recompiling the engine when a game crate
//! changes.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod composition;
pub mod contract;
pub mod engine_adapter;
pub mod guests;
pub mod harness;
pub mod modules;
pub mod transcript;
pub mod transcript_table;
pub mod transport;
pub mod wire;

pub use composition::{AssetConfig, BotlibSelection, CompositionConfig, EngineComposition};
pub use transport::{CallbackTransport, MAX_INBOX, SendCallback};
