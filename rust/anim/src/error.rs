//! The one error type. Every fallible function returns it, never
//! panics on any input, and leaves every value it was handed unchanged
//! when it returns `Err` (the per-function docs say so where it
//! matters).

/// What went wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimError {
    /// A rig or clip-set blob failed validation at `offset` bytes in.
    /// Nothing was loaded.
    Malformed { offset: usize, fault: BlobFault },
    /// A clip set was baked against a different rig: its stored
    /// fingerprint is not the rig's.
    RigMismatch { expected: u64, found: u64 },
    /// A clip id is not in the table or clip set it indexes.
    UnknownClip(crate::ClipId),
    /// A socket id is not in the rig.
    UnknownSocket(crate::SocketId),
    /// A joint id is not in the rig.
    UnknownJoint(crate::JointId),
    /// A [`crate::Pose`] was sized for a rig with a different joint
    /// count (or fingerprint) than the one passed.
    PoseRigMismatch,
    /// A layer crossfades between an additive and an override clip.
    MixedCrossfade { layer: usize },
    /// A layer weight is not finite or not in `[0, 1]`.
    InvalidWeight { layer: usize },
    /// A layer speed is outside `[-MAX_SPEED_PERMILLE, MAX_SPEED_PERMILLE]`.
    InvalidSpeed { layer: usize },
    /// A placement scale is not finite and positive.
    InvalidPlacement,
}

/// Why a blob was rejected. Each names one validation rule in
/// [`crate::format`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlobFault {
    /// Ended before a field the layout requires.
    Truncated,
    /// Wrong four magic bytes for this blob kind.
    BadMagic,
    /// A version this build does not read. There is no compatibility
    /// promise across versions: rebake.
    UnsupportedVersion(u32),
    /// A flags or reserved field is not zero.
    ReservedNonZero,
    /// Bytes after the last section.
    TrailingBytes,
    /// A count exceeds its [`crate::format`] limit.
    LimitExceeded(Limit),
    /// A joint's parent does not precede it (or a root is not marked
    /// as one), so the hierarchy is not a forward-ordered tree.
    ParentOrder,
    /// A joint, socket or hit-box index is out of range.
    BadIndex,
    /// A float is NaN or infinite.
    NonFinite,
    /// A rotation quaternion is not unit length within
    /// [`crate::format::UNIT_TOLERANCE`].
    NonUnitRotation,
    /// A scale or half extent is not positive.
    NonPositive,
    /// A name is empty, too long, or not printable ASCII.
    BadName,
    /// Two names in one namespace (joints, sockets, clips) are equal.
    DuplicateName,
    /// A clip's sample rate is 0 or above [`crate::format::MAX_RATE_HZ`].
    BadRate,
    /// A clip has no frames.
    EmptyClip,
    /// A clip kind byte is not a defined [`crate::ClipKind`].
    BadClipKind,
    /// A clip's joint mask names a joint the rig does not have.
    MaskBeyondRig,
    /// A marker frame is not inside its clip.
    MarkerOutOfClip,
}

/// Which limit a blob exceeded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    Joints,
    Sockets,
    HitBoxes,
    Clips,
    Frames,
    Markers,
}
