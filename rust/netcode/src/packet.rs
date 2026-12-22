//! Compression of a whole packet. Only the client's `connect` packet uses it:
//! user info is text, and no connection exists yet.
//!
//! Format: the unpacked length in two bytes, high byte first, then code words
//! of an adaptive [`Tree`]. A byte that occurs for the first time is sent as
//! the escape's code word and its 8 bits, highest first.
use alloc::{vec, vec::Vec};

use crate::adaptive::{Content, Tree};
use crate::bits;

const HEADER_BITS: usize = 16;

/// Empty input stays empty.
///
/// The format has no way to say "not compressed". Output that would be longer
/// than the input is cut off, and the receiver gets a shortened packet.
pub fn pack(data: &[u8]) -> Vec<u8> {
    if data.is_empty() {
        return Vec::new();
    }
    let limit = data.len() * 8;
    let mut out = vec![0; data.len() + 4];
    out[..2].copy_from_slice(&(data.len() as u16).to_be_bytes());
    let mut at = HEADER_BITS;
    let mut tree = Tree::new();
    for &byte in data {
        if let Some(known) = tree.code(Some(byte)) {
            at = bits::store_within(&mut out, at, limit, known);
        } else {
            if let Some(escape) = tree.code(None) {
                at = bits::store_within(&mut out, at, limit, escape);
            }
            // The limit does not apply to these.
            bits::store(&mut out, at, byte.reverse_bits().into(), 8);
            at += 8;
        }
        tree.count(byte);
    }
    out.truncate(at / 8 + 1);
    out
}

/// At most `capacity` bytes. Input that ends early gives what it contains.
pub fn unpack(packed: &[u8], capacity: usize) -> Vec<u8> {
    let Some((&length, body)) = packed.split_first_chunk() else {
        return Vec::new();
    };
    let length = capacity.min(u16::from_be_bytes(length).into());
    let mut bits = body
        .iter()
        .flat_map(|&byte| (0..8).map(move |i| byte >> i & 1 != 0));
    let mut tree = Tree::new();
    let mut out = Vec::new();
    while out.len() < length {
        let byte = match tree.find(&mut bits) {
            Some(Content::Byte(byte)) => byte,
            Some(Content::Escape) => {
                let literal =
                    (0..8).try_fold(0, |byte, _| Some(byte << 1 | u8::from(bits.next()?)));
                match literal {
                    Some(byte) => byte,
                    None => break,
                }
            }
            _ => break,
        };
        out.push(byte);
        tree.count(byte);
    }
    out
}
