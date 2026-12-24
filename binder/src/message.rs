//! The message codec, called by `engine/code/qcommon/msg_rust.c`.
//!
//! C keeps `msg_t` and its buffer. Each call borrows them, and nothing here
//! can fail in a way that C does not see as a return value. Types and codes
//! mirror `msg_rust.h`.
use core::ffi::c_char;
use core::mem::offset_of;

use abi::{EntityNum, EntityState, PlayerState, UserCmd, Word};
use netcode::{Coding, Framing, Reader, Sent, TextEnd, Writer, command, entity, packet, player};

/// `msg_t`
#[repr(C)]
pub struct Message {
    allow_overflow: i32,
    overflowed: i32,
    plain: i32,
    data: *mut u8,
    capacity: i32,
    size: i32,
    position: i32,
    bit: i32,
}

/// `idt3_msg_update_t`
#[repr(C)]
pub struct Update {
    values: u64,
    full_floats: u64,
    tables: u32,
    /// The message's read count before the first field; entities only.
    start: i32,
}

/// `idt3_msg_field_t`
#[repr(C)]
pub struct FieldInfo {
    name: *const c_char,
    word: u32,
    is_float: u32,
}

// Asserted in msg_rust.h as well.
const _: () = assert!(size_of::<Message>() == 32 && offset_of!(Message, data) == 12);
const _: () = assert!(size_of::<Update>() == 24 && offset_of!(Update, start) == 20);
const _: () = assert!(size_of::<FieldInfo>() == 12);
const _: () = assert!(size_of::<EntityState>() == 208 && size_of::<PlayerState>() == 468);

// `IDT3_MSG_*` in msg_rust.h
const REFUSED: i32 = 0;
const CHANGED: i32 = 1;
const UNCHANGED: i32 = 2;
const REMOVED: i32 = 3;

impl Message {
    fn framing(&self) -> Framing {
        if self.plain != 0 {
            Framing::Plain
        } else {
            Framing::Compressed
        }
    }

    /// # Safety
    /// `data` is valid for `capacity` bytes and not otherwise borrowed.
    pub(crate) unsafe fn write(&mut self, write: impl FnOnce(&mut Writer)) {
        let capacity = self.capacity.max(0) as usize;
        let mut out = Writer {
            data: unsafe { core::slice::from_raw_parts_mut(self.data, capacity) },
            framing: self.framing(),
            bit: self.bit as usize,
            size: (self.size as usize).min(capacity),
            overflowed: self.overflowed != 0,
        };
        write(&mut out);
        let (bit, size, overflowed) = (out.bit, out.size, out.overflowed);
        self.bit = bit as i32;
        self.size = size as i32;
        self.overflowed = overflowed.into();
    }

    /// # Safety
    /// `data` is valid for `size` bytes.
    unsafe fn read<T>(&mut self, read: impl FnOnce(&mut Reader) -> T) -> T {
        let mut input = Reader {
            data: unsafe { core::slice::from_raw_parts(self.data, self.size.max(0) as usize) },
            framing: self.framing(),
            bit: self.bit as usize,
            position: self.position as usize,
        };
        let result = read(&mut input);
        self.bit = input.bit as i32;
        self.position = input.position as i32;
        result
    }
}

impl Update {
    fn new(start: i32, sent: Sent, tables: u8) -> Self {
        Self {
            values: sent.values,
            full_floats: sent.full_floats,
            tables: tables.into(),
            start,
        }
    }
}

/// # Safety
/// `msg` is a valid message. `bits` is 1 to 32, and 8, 16 or 32 if it is
/// out of band.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_write_bits(msg: *mut Message, value: u32, bits: u32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_WRITE_BITS);
    unsafe { (*msg).write(|out| out.put(value, bits as usize)) }
}

/// # Safety
/// As `idt3_rs_msg_write_bits`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_read_bits(msg: *mut Message, bits: u32, signed: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_READ_BITS);
    let bits = bits as usize;
    unsafe {
        (*msg).read(|input| {
            if signed != 0 {
                input.take_signed(bits)
            } else {
                input.take(bits) as i32
            }
        })
    }
}

/// # Safety
/// `msg` is a valid message and `data` readable for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_write_data(msg: *mut Message, data: *const u8, len: usize) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_WRITE_DATA);
    unsafe { (*msg).write(|out| out.bytes(core::slice::from_raw_parts(data, len))) }
}

/// Bytes past the end of the message read as 255.
///
/// # Safety
/// `msg` is a valid message and `data` writable for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_read_data(msg: *mut Message, data: *mut u8, len: usize) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_READ_DATA);
    unsafe {
        let data = core::slice::from_raw_parts_mut(data, len);
        (*msg).read(|input| data.fill_with(|| input.byte().unwrap_or(u8::MAX)));
    }
}

/// # Safety
/// `msg` is a valid message and `text` readable for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_write_text(msg: *mut Message, text: *const u8, len: usize) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_WRITE_TEXT);
    unsafe { (*msg).write(|out| out.text(core::slice::from_raw_parts(text, len))) }
}

/// Reads a text and terminates it. Of one that is too long, one character is
/// lost and the rest stays in the message.
///
/// # Safety
/// `msg` is a valid message and `text` writable for `capacity` > 0 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_read_text(
    msg: *mut Message,
    text: *mut u8,
    capacity: usize,
    line: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_READ_TEXT);
    let text = unsafe { core::slice::from_raw_parts_mut(text, capacity) };
    let end = if line != 0 {
        TextEnd::Newline
    } else {
        TextEnd::Terminator
    };
    let len = unsafe {
        (*msg).read(|input| {
            let mut len = 0;
            for byte in input.text(end) {
                if len == capacity - 1 {
                    break;
                }
                text[len] = byte;
                len += 1;
            }
            len
        })
    };
    text[len] = 0;
}

/// # Safety
/// `text` is readable for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_text_key(text: *const u8, len: usize) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_TEXT_KEY);
    // msg_rust.c already applied MSG_HashKey's maxlen; the
    // generic hash counts every byte it is handed.
    command::hash_key(unsafe { core::slice::from_raw_parts(text, len) })
}

/// # Safety
/// All pointers are valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_write_command(
    msg: *mut Message,
    key: i32,
    from: *const UserCmd,
    to: *const UserCmd,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_WRITE_COMMAND);
    unsafe { (*msg).write(|out| command::write(out, key, &*from, &*to)) }
}

/// # Safety
/// All pointers are valid; `from` and `to` may be the same.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_read_command(
    msg: *mut Message,
    key: i32,
    from: *const UserCmd,
    to: *mut UserCmd,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_READ_COMMAND);
    unsafe { *to = (*msg).read(|input| command::read(input, key, &*from)) }
}

/// Without `to`, writes a removal. `REFUSED` if the entity number is
/// impossible.
///
/// # Safety
/// `msg` and `from` are valid, `to` is valid or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_write_entity(
    msg: *mut Message,
    from: *const EntityState,
    to: *const EntityState,
    always: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_WRITE_ENTITY);
    let (msg, from) = unsafe { (&mut *msg, &*from) };
    let Some(to) = (unsafe { to.as_ref() }) else {
        unsafe { msg.write(|out| entity::send_removal(out, from[0].as_u32())) };
        return REMOVED;
    };
    let Some(number) = entity_number(to[0].as_i32()) else {
        return REFUSED;
    };
    unsafe { msg.write(|out| entity::write(out, number, from, to, always != 0)) };
    CHANGED
}

fn entity_number(raw: i32) -> Option<EntityNum> {
    EntityNum::new(raw, 1 << entity::NUMBER_BITS)
}

/// Returns what happened to the entity. `update` is set if it `CHANGED`.
///
/// # Safety
/// All pointers are valid; `from` and `to` may be the same.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_read_entity(
    msg: *mut Message,
    from: *const EntityState,
    to: *mut EntityState,
    number: u32,
    update: *mut Update,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_READ_ENTITY);
    let Some(number) = entity_number(number as i32) else {
        return REFUSED;
    };
    unsafe {
        to.copy_from(from, 1);
        match (*msg).read(|input| entity::read(input, number, &mut *to)) {
            Ok(entity::Update::Removed) => REMOVED,
            Ok(entity::Update::Unchanged) => UNCHANGED,
            Ok(entity::Update::Changed { start, sent }) => {
                update.write(Update::new(start as i32, sent, 0));
                CHANGED
            }
            Err(_) => REFUSED,
        }
    }
}

const NOBODY: PlayerState = [Word::from_u32(0); _];

/// # Safety
/// `msg` and `to` are valid, `from` is valid or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_write_player(
    msg: *mut Message,
    from: *const PlayerState,
    to: *const PlayerState,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_WRITE_PLAYER);
    unsafe { (*msg).write(|out| player::write(out, from.as_ref().unwrap_or(&NOBODY), &*to)) }
}

/// `REFUSED` or `CHANGED`.
///
/// # Safety
/// `msg`, `to` and `update` are valid, `from` is valid or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_read_player(
    msg: *mut Message,
    from: *const PlayerState,
    to: *mut PlayerState,
    update: *mut Update,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_READ_PLAYER);
    unsafe {
        to.copy_from(from.as_ref().unwrap_or(&NOBODY), 1);
        match (*msg).read(|input| player::read(input, &mut *to)) {
            Ok(player::Update { fields, tables }) => {
                update.write(Update::new(0, fields, tables));
                CHANGED
            }
            Err(_) => REFUSED,
        }
    }
}

/// Describes the field that bit `n` of an update stands for.
///
/// # Safety
/// `n` is the number of such a bit and `info` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_msg_field(of_player: i32, n: u32, info: *mut FieldInfo) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MSG_FIELD);
    let fields = if of_player != 0 {
        &player::FIELDS[..]
    } else {
        &entity::FIELDS[..]
    };
    let field = &fields[n as usize];
    let is_float = field.coding == Coding::Float;
    let (name, word) = (field.name.as_ptr(), field.word.into());
    unsafe {
        info.write(FieldInfo {
            name,
            word,
            is_float: is_float.into(),
        })
    };
}

/// Replaces `size` bytes of a packet with their compressed or unpacked form.
/// Returns the new size, at most `capacity`.
///
/// # Safety
/// `data` is readable for `size` and writable for `capacity` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_packet_recode(
    data: *mut u8,
    size: usize,
    capacity: usize,
    compress: i32,
) -> usize {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PACKET_RECODE);
    let packet = unsafe { core::slice::from_raw_parts(data, size) };
    let new = match compress {
        0 => packet::unpack(packet, capacity),
        _ => packet::pack(packet),
    };
    let size = new.len().min(capacity);
    unsafe { data.copy_from_nonoverlapping(new.as_ptr(), size) };
    size
}
