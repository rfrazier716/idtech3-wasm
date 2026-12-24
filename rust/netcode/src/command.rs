//! Player input, as the client sends it in every packet.
//!
//! Values are combined with a key that both sides derive from the connection,
//! so that a proxy cannot easily rewrite them.
use abi::UserCmd;

use crate::message::portable;
use crate::{Reader, Writer};

/// `MSG_HashKey` over exactly these bytes (msg.c:558-570):
/// the caller applies `maxlen`, as msg_rust.c does before the
/// binder seam. No length cap lives here; the generic C
/// interface hashes up to whatever `maxlen` it was given, and
/// the snapshot-codec check drives it past 32.
/// Characters that the format replaces in transit count as
/// their replacement.
pub fn hash_key(text: &[u8]) -> i32 {
    let sum = (119..).zip(text).fold(0i32, |sum, (factor, &byte)| {
        sum.wrapping_add(i32::from(portable(byte)).wrapping_mul(factor))
    });
    sum ^ (sum >> 10) ^ (sum >> 20)
}

/// Key material from the last server command both sides know.
///
/// Only the first 32 bytes count (MSG_HashKey maxlen at both
/// call sites, cl_input.c:870 and sv_client.c:2232); hashing the
/// whole command made every changed usercmd field decode as
/// garbage once the acknowledged command ran long (M3.12 corpus).
/// The cap belongs to this caller-side derivation, not to
/// [`hash_key`]: capping the shared hash broke the generic
/// `MSG_HashKey(string, maxlen)` contract for maxlen past 32
/// (M4.1 snapshot-codec, 294 text differences).
pub fn text_key(text: &[u8]) -> i32 {
    hash_key(&text[..text.len().min(32)])
}

/// Sends `to` to a receiver that has `from`.
pub fn write(out: &mut Writer, key: i32, from: &UserCmd, to: &UserCmd) {
    // A step back in time also takes the short form, and arrives wrong.
    let elapsed = to.server_time.wrapping_sub(from.server_time);
    out.flag(elapsed < 256);
    if elapsed < 256 {
        out.put(elapsed as u32, 8);
    } else {
        out.put(to.server_time as u32, 32);
    }

    let changed = *to
        != UserCmd {
            server_time: to.server_time,
            ..*from
        };
    out.flag(changed);
    if !changed {
        return;
    }
    let key = key ^ to.server_time;
    let mut value = |old: i32, new: i32, bits| {
        out.flag(old != new);
        if old != new {
            out.put((new ^ key) as u32, bits);
        }
    };
    for (old, new) in from.angles.into_iter().zip(to.angles) {
        value(old, new, 16);
    }
    value(from.forward.into(), to.forward.into(), 8);
    value(from.right.into(), to.right.into(), 8);
    value(from.up.into(), to.up.into(), 8);
    value(from.buttons, to.buttons, 16);
    value(from.weapon.into(), to.weapon.into(), 8);
}

/// Reads the input that follows `from`.
pub fn read(input: &mut Reader, key: i32, from: &UserCmd) -> UserCmd {
    let server_time = if input.flag() {
        from.server_time.wrapping_add(input.take(8) as i32)
    } else {
        input.take(32) as i32
    };
    if !input.flag() {
        return UserCmd {
            server_time,
            ..*from
        };
    }
    let key = (key ^ server_time) as u32;
    let mut value = |old: i32, bits: usize| {
        if input.flag() {
            (input.take(bits) ^ (key & ((1 << bits) - 1))) as i32
        } else {
            old
        }
    };
    // -128 has no positive counterpart, so movement never uses it.
    let movement = |value: i32| (value as i8).max(-127);
    UserCmd {
        server_time,
        angles: from.angles.map(|angle| value(angle, 16)),
        forward: movement(value(from.forward.into(), 8)),
        right: movement(value(from.right.into(), 8)),
        up: movement(value(from.up.into(), 8)),
        buttons: value(from.buttons, 16),
        weapon: value(from.weapon.into(), 8) as u8,
    }
}

#[cfg(test)]
mod tests {
    use super::{hash_key, text_key};

    #[test]
    fn text_key_counts_only_the_first_32_bytes() {
        let long = b"cs 0 serverinfo a very long command text here";
        assert!(long.len() > 32);
        assert_eq!(text_key(long), text_key(&long[..32]));
        assert_ne!(text_key(long), text_key(&long[..31]));
    }

    #[test]
    fn hash_key_counts_every_byte_it_is_given() {
        // The generic MSG_HashKey contract: maxlen is the
        // caller's truncation, so bytes past 32 still count
        // here even though text_key caps its own input.
        let long = b"cs 0 serverinfo a very long command text here";
        assert_ne!(hash_key(long), hash_key(&long[..32]));
        assert_eq!(hash_key(&long[..32]), text_key(long));
    }
}
