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
/// Unit-length tolerance on `dot(q, q)` for baked rotations. Tight
/// (1e-5, about ten times the error of an f32-normalized or
/// trig-built quaternion) because bits are kept as baked and the
/// math bounds assume near-exact unit rotations; a looser tolerance
/// would let a baked rotation skew transforms by its own error.
pub const UNIT_TOLERANCE: f32 = 1.0e-5;

/// The rig fingerprint: 64-bit FNV-1a over every byte of the rig blob,
/// offset basis `0xcbf29ce484222325`, prime `0x100000001b3`. An
/// identity check for "server and client loaded the same rig" (the
/// game can publish it in a configstring), not a security hash.
pub fn fingerprint(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// A bounds-checked little-endian cursor over a blob. Every read that
/// runs past the end is `Truncated` at the offset the field started;
/// nothing here indexes unchecked, so arbitrary bytes cannot panic.
pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    pub(crate) pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    fn fault(&self, offset: usize, fault: crate::BlobFault) -> crate::AnimError {
        crate::AnimError::Malformed { offset, fault }
    }

    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], crate::AnimError> {
        if self.remaining() < n {
            return Err(self.fault(self.pos, crate::BlobFault::Truncated));
        }
        let out = &self.bytes[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    /// Fails `Truncated` unless at least `n` bytes remain, without
    /// consuming them. Loaders call this with a section's minimum size
    /// before allocating for its count, so a forged count in a short
    /// blob is rejected before it can size an allocation.
    pub(crate) fn require(&self, n: u64) -> Result<(), crate::AnimError> {
        if (self.remaining() as u64) < n {
            return Err(self.fault(self.pos, crate::BlobFault::Truncated));
        }
        Ok(())
    }

    pub(crate) fn u8(&mut self) -> Result<u8, crate::AnimError> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn u16(&mut self) -> Result<u16, crate::AnimError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub(crate) fn u32(&mut self) -> Result<u32, crate::AnimError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(crate) fn u64(&mut self) -> Result<u64, crate::AnimError> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    pub(crate) fn f32(&mut self) -> Result<f32, crate::AnimError> {
        Ok(f32::from_bits(self.u32()?))
    }

    /// A finite `f32`; NaN and infinities are `NonFinite` at the field.
    pub(crate) fn finite_f32(&mut self) -> Result<f32, crate::AnimError> {
        let offset = self.pos;
        let v = self.f32()?;
        if !v.is_finite() {
            return Err(self.fault(offset, crate::BlobFault::NonFinite));
        }
        Ok(v)
    }

    pub(crate) fn vec3(&mut self) -> Result<deterministic_math::Vec3, crate::AnimError> {
        Ok([self.finite_f32()?, self.finite_f32()?, self.finite_f32()?])
    }

    /// A finite, unit-within-tolerance rotation; bits kept as baked.
    pub(crate) fn quat(&mut self) -> Result<deterministic_math::Quat, crate::AnimError> {
        let offset = self.pos;
        let q = [
            self.finite_f32()?,
            self.finite_f32()?,
            self.finite_f32()?,
            self.finite_f32()?,
        ];
        check_unit(q).map_err(|fault| self.fault(offset, fault))?;
        Ok(q)
    }

    /// A finite, positive scale or half extent.
    pub(crate) fn positive_f32(&mut self) -> Result<f32, crate::AnimError> {
        let offset = self.pos;
        let v = self.finite_f32()?;
        if v <= 0.0 {
            return Err(self.fault(offset, crate::BlobFault::NonPositive));
        }
        Ok(v)
    }

    /// A `name`: length byte then printable ASCII, no spaces.
    pub(crate) fn name(&mut self) -> Result<alloc::vec::Vec<u8>, crate::AnimError> {
        let offset = self.pos;
        let len = self.u8()? as usize;
        if len == 0 || len > MAX_NAME_LEN {
            return Err(self.fault(offset, crate::BlobFault::BadName));
        }
        let bytes = self.take(len)?;
        if bytes.iter().any(|&b| !(0x21..=0x7e).contains(&b)) {
            return Err(self.fault(offset, crate::BlobFault::BadName));
        }
        Ok(bytes.to_vec())
    }

    /// The shared header: magic, version, zero flags. Returns after
    /// the flags field.
    pub(crate) fn header(&mut self, magic: [u8; 4]) -> Result<(), crate::AnimError> {
        let got = self.take(4)?;
        if got != magic {
            return Err(self.fault(0, crate::BlobFault::BadMagic));
        }
        let version = self.u32()?;
        if version != FORMAT_VERSION {
            return Err(self.fault(4, crate::BlobFault::UnsupportedVersion(version)));
        }
        let flags = self.u32()?;
        if flags != 0 {
            return Err(self.fault(8, crate::BlobFault::ReservedNonZero));
        }
        Ok(())
    }

    pub(crate) fn reserved_u16(&mut self) -> Result<(), crate::AnimError> {
        let offset = self.pos;
        if self.u16()? != 0 {
            return Err(self.fault(offset, crate::BlobFault::ReservedNonZero));
        }
        Ok(())
    }

    pub(crate) fn finish(&self) -> Result<(), crate::AnimError> {
        if self.pos != self.bytes.len() {
            return Err(self.fault(self.pos, crate::BlobFault::TrailingBytes));
        }
        Ok(())
    }
}

/// The unit-rotation rule, shared by loaders and the encoder.
pub(crate) fn check_unit(q: deterministic_math::Quat) -> Result<(), crate::BlobFault> {
    let d = deterministic_math::quat_dot(q, q);
    if (d - 1.0).abs() <= UNIT_TOLERANCE {
        Ok(())
    } else {
        Err(crate::BlobFault::NonUnitRotation)
    }
}

/// The name rule over an encoder description's name.
pub(crate) fn check_name(name: &[u8]) -> Result<(), crate::BlobFault> {
    if name.is_empty()
        || name.len() > MAX_NAME_LEN
        || name.iter().any(|&b| !(0x21..=0x7e).contains(&b))
    {
        Err(crate::BlobFault::BadName)
    } else {
        Ok(())
    }
}

/// Finite lanes, for encoder descriptions.
pub(crate) fn check_finite(v: &[f32]) -> Result<(), crate::BlobFault> {
    if v.iter().all(|x| x.is_finite()) {
        Ok(())
    } else {
        Err(crate::BlobFault::NonFinite)
    }
}
