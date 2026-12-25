//! The stock wire format: how messages, game states and player input are
//! turned into bytes and back. No sockets, no sequencing, no clock.
//!
//! - [`Writer`] and [`Reader`] work on one message in the caller's buffer.
//! - [`entity`], [`player`] and [`command`] send what differs from a state
//!   both sides already have.
//! - [`channel`] numbers packets, fragments long messages and drops stale
//!   arrivals.
//! - [`info`] reads and edits the `\key\value` strings peers describe
//!   themselves with.
//! - [`packet`] compresses the one packet that is sent before a connection
//!   exists.
//! - [`transport`] is the datagram contract adapters implement; it owns no
//!   sockets and adds no reliability.
//!
//! Every bit is fixed by existing demos and peers, so limits and oddities of
//! the format are part of it. Messages come from the network: reading past
//! the end yields zeros and leaves the reader [exhausted](Reader::exhausted).
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod adaptive;
mod bits;
pub mod channel;
pub mod command;
mod delta;
pub mod entity;
pub mod info;
mod message;
pub mod packet;
pub mod player;
mod prefix_code;
pub mod transport;

pub use delta::{Coding, Field, Sent};
pub use message::{Framing, Reader, TextEnd, Writer};

/// A message that cannot have come from a working peer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// More fields than the state has, or the message ended before the count.
    FieldCount,
}
