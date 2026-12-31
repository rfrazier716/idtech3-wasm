//! The baked rig and clip-set blob format, version 1.
//!
//! This is anim's own SDK format. It has no contract status: the
//! engine never reads it, nothing outside anim and the game's offline
//! bake tool depends on it, and a version bump may change anything
//! (there is no compatibility promise across versions; rebake). When
//! the hit-box and skinning contracts of #116 land, the output types
//! in [`crate::output`] follow them, not this layout.
//!
//! The game reads the bytes itself (through `contracts::Vfs` or any
//! other source) and hands them to [`crate::Rig::load`] and
//! [`crate::ClipSet::load`]. Runtime glTF parsing is out of scope: a
//! bake tool turns authoring files into these blobs offline, through
//! [`crate::bake`], which is the one writer and is tested to round
//! trip with the loaders.
//!
//! # Encoding
//!
//! Little-endian throughout, read with explicit `from_le_bytes`, so a
//! big-endian host decodes the same values. No padding, no alignment:
//! fields are packed in the order listed. `f32` is IEEE 754 binary32.
//! A `name` is a `u8` length `1..=MAX_NAME_LEN` followed by that many
//! bytes of printable ASCII (`0x21..=0x7e`, no spaces). A `quat` is
//! four `f32` `[x, y, z, w]`; a `vec3` is three `f32`.
//!
//! ## Rig (`RIG_MAGIC`)
//!
//! ```text
//! magic        [u8; 4] = "ANRG"
//! version      u32     = FORMAT_VERSION
//! flags        u32     = 0
//! joint_count  u16     1..=MAX_JOINTS
//! socket_count u16     0..=MAX_SOCKETS
//! hit_box_count u16    0..=MAX_HIT_BOXES
//! reserved     u16     = 0
//! joints[joint_count]:
//!   name
//!   parent     u16     NO_PARENT for a root, else < this joint's index
//!   rest       quat, vec3 translation, f32 scale   (parent-relative)
//!   bind       quat, vec3 translation, f32 scale   (model space)
//! sockets[socket_count]:
//!   name
//!   joint      u16     < joint_count
//!   offset     quat, vec3 translation              (joint-relative, no scale)
//! hit_boxes[hit_box_count]:
//!   tag        u16     the game's own meaning (head, torso, ...)
//!   joint      u16     < joint_count
//!   center     vec3                                (joint-relative)
//!   rotation   quat                                (joint-relative)
//!   half_extents vec3  each > 0
//! ```
//!
//! ## Clip set (`CLIP_SET_MAGIC`)
//!
//! ```text
//! magic          [u8; 4] = "ANCS"
//! version        u32     = FORMAT_VERSION
//! flags          u32     = 0
//! rig_fingerprint u64    the Rig::fingerprint it was baked against
//! clip_count     u16     0..=MAX_CLIPS
//! reserved       u16     = 0
//! clips[clip_count]:
//!   name
//!   rate_hz      u16     1..=MAX_RATE_HZ, samples per second
//!   frame_count  u16     1..=MAX_FRAMES
//!   flags        u8      bit 0 loops; other bits 0
//!   kind         u8      0 override, 1 additive from rest, 2 additive from first frame
//!   marker_count u16     0..=MAX_MARKERS
//!   joint_mask   [u64; 4] joints the clip animates; no bit at or above joint_count
//!   markers[marker_count]: id u16, frame u16 < frame_count; frames non-decreasing
//!   samples[frame_count][popcount(joint_mask)]:
//!     quat, vec3 translation, f32 scale   (parent-relative, joints ascending)
//! ```
//!
//! # Validation and faults
//!
//! A loader either returns a complete value or
//! `Err(AnimError::Malformed { offset, fault })` naming the first rule
//! broken and where; it never panics, never returns a partial value,
//! and never allocates from a count it has not first checked against
//! the bytes remaining (a forged count cannot make it allocate more
//! than the blob's own size justifies). Rules, each a [`BlobFault`]:
//! magic, version, zero flags and reserved fields, every count within
//! its limit, every index in range, parents before children, every
//! float finite, every rotation unit within [`UNIT_TOLERANCE`]
//! (`abs(dot(q, q) - 1) <= UNIT_TOLERANCE`; bits are kept as baked,
//! never renormalized), scales and half extents positive, names valid
//! and unique per namespace, rates and frame counts in range, kinds
//! defined, masks inside the rig, markers inside their clip, and no
//! bytes after the last section. A clip set whose stored fingerprint is
//! not the rig's is `AnimError::RigMismatch`.
//!
//! [`BlobFault`]: crate::BlobFault
//!
//! # Allocation shape
//!
//! Owned, decoded once. [`crate::Rig`] and [`crate::ClipSet`] copy the
//! blob into aligned `Vec`s of typed values at load; they do not borrow
//! the bytes. Evaluation then reads plain `f32` without re-decoding
//! unaligned little-endian fields every frame, and the game can drop
//! the file buffer after loading. Additive clips are converted to
//! deltas against their reference pose at load, so evaluation never
//! recomputes them. Load is the only allocation; evaluation allocates
//! nothing when the caller's [`crate::Pose`] and output `Vec`s have
//! their capacity.

/// Rig blob magic.
pub const RIG_MAGIC: [u8; 4] = *b"ANRG";
/// Clip-set blob magic.
pub const CLIP_SET_MAGIC: [u8; 4] = *b"ANCS";
/// The only version this build reads and writes.
pub const FORMAT_VERSION: u32 = 1;

/// Joint parent value for a root. A rig may have several roots.
pub const NO_PARENT: u16 = u16::MAX;

/// Joints per rig. 256 keeps a [`crate::JointId`] in a `u8` and a
/// [`crate::LayerMask`] a fixed 32-byte `Copy` bitset; corpus rigs
/// (humanoids around 70 joints, quadrupeds and vehicles fewer) fit with
/// room. Raising it is a version bump.
pub const MAX_JOINTS: usize = 256;
pub const MAX_SOCKETS: usize = 256;
pub const MAX_HIT_BOXES: usize = 256;
pub const MAX_CLIPS: usize = 4096;
pub const MAX_FRAMES: usize = u16::MAX as usize;
pub const MAX_MARKERS: usize = 256;
pub const MAX_NAME_LEN: usize = 63;
/// Samples per second. Bounded so the integer frame-position product in
/// [`crate::pose`] cannot overflow `i64` (see `MAX_SPEED_PERMILLE`).
pub const MAX_RATE_HZ: u32 = 1000;
/// Unit-length tolerance on `dot(q, q)` for baked rotations.
pub const UNIT_TOLERANCE: f32 = 1.0e-3;

/// The rig fingerprint: 64-bit FNV-1a over every byte of the rig blob,
/// offset basis `0xcbf29ce484222325`, prime `0x100000001b3`. An
/// identity check for "server and client loaded the same rig" (the
/// game can publish it in a configstring), not a security hash.
pub fn fingerprint(bytes: &[u8]) -> u64 {
    let _ = bytes;
    todo!("fill: FNV-1a 64 over bytes")
}
