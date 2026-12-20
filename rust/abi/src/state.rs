use crate::Word;

/// `entityState_t`: 32-bit fields only, so it is kept as words. Which word
/// means what is in the tables of `netcode`.
pub type EntityState = [Word; 52];

/// `playerState_t`, likewise.
pub type PlayerState = [Word; 117];

/// `usercmd_t`: one frame of a player's input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct UserCmd {
    pub server_time: i32,
    pub angles: [i32; 3],
    pub buttons: i32,
    pub weapon: u8,
    pub forward: i8,
    pub right: i8,
    pub up: i8,
}

const _: () = assert!(size_of::<UserCmd>() == 24 && align_of::<UserCmd>() == 4);
