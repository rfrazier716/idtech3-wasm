//! Shared fixtures for the world-entities tests.
//!
//! `STOCK_LUMP` is a hand-written entity lump in the shape q3map2
//! writes (one key/value pair per line, quoted, no comments), covering
//! every mover the crate models plus a jump pad and its apex. The fill
//! adds `BoxWorld`, the fake `PushWorld` the push and consumer tests
//! share (dense `Vec` of axis-aligned boxes indexed by `EntityNum`, a
//! box-overlap start-solid test, and a call log for order checks).
#![allow(dead_code)]

/// A stock-shaped map: worldspawn, a two-part door team, a plat, a
/// button targeting the door, a train on a three-corner loop, a
/// bobber, a pendulum, a rotator, a jump pad aimed at a
/// target_position, and a spawn point.
pub const STOCK_LUMP: &[u8] = br#"{
"classname" "worldspawn"
"message" "world-entities fixture"
"gravity" "800"
}
{
"classname" "func_door"
"model" "*1"
"angle" "90"
"speed" "200"
"wait" "2"
"lip" "8"
"team" "gate"
"targetname" "gate_doors"
"origin" "0 0 0"
}
{
"classname" "func_door"
"model" "*2"
"angle" "-90"
"speed" "200"
"wait" "2"
"lip" "8"
"team" "gate"
}
{
"classname" "func_plat"
"model" "*3"
"height" "128"
"speed" "150"
}
{
"classname" "func_button"
"model" "*4"
"angle" "-2"
"target" "gate_doors"
"wait" "1"
}
{
"classname" "func_train"
"model" "*5"
"target" "corner_a"
"speed" "120"
"origin" "256 0 64"
}
{
"classname" "path_corner"
"targetname" "corner_a"
"target" "corner_b"
"origin" "256 0 64"
}
{
"classname" "path_corner"
"targetname" "corner_b"
"target" "corner_c"
"origin" "512 0 64"
"speed" "240"
}
{
"classname" "path_corner"
"targetname" "corner_c"
"target" "corner_a"
"origin" "512 256 64"
"wait" "1.5"
}
{
"classname" "func_bobbing"
"model" "*6"
"height" "24"
"speed" "3"
"phase" "0.25"
"spawnflags" "1"
}
{
"classname" "func_pendulum"
"model" "*7"
"speed" "40"
"origin" "-256 0 256"
}
{
"classname" "func_rotating"
"model" "*8"
"speed" "90"
"spawnflags" "1"
"origin" "-512 0 32"
}
{
"classname" "trigger_push"
"model" "*9"
"target" "pad_apex"
}
{
"classname" "target_position"
"targetname" "pad_apex"
"origin" "0 512 384"
}
{
"classname" "info_player_deathmatch"
"origin" "64 64 24"
"angle" "45"
}
"#;

/// The 64-bit LCG every seeded test uses (Knuth's MMIX constants).
pub fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state >> 33
}

/// FNV-1a 64, for digests.
pub fn fnv(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= b as u64;
        *hash = hash.wrapping_mul(0x100000001b3);
    }
}

/// FNV-1a 64 offset basis.
pub const FNV_START: u64 = 0xcbf29ce484222325;
