//! A loaded set of skeletal clips for one rig. Immutable after
//! [`ClipSet::load`]; shared by reference like the rig.

use alloc::vec::Vec;

use crate::{AnimError, ClipCursor, JointTransform, LayerMask, Rig};

/// A clip index: into a [`ClipSet`] for skeletal layers, into the
/// game's `&[ClipDesc]` table for [`crate::step_lerp_frame`]. Plain
/// `u16`, so a game can replicate it in its own wire words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClipId(pub u16);

/// How a clip's samples combine with the pose below its layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipKind {
    /// Replaces the pose below, by layer weight.
    Override,
    /// Adds its difference from the rig's rest pose on top of the pose
    /// below (a breathing or recoil overlay authored on the rest pose).
    AdditiveFromRest,
    /// Adds its difference from its own first frame (an aim offset or
    /// lean authored as a motion from a neutral frame 0).
    AdditiveFromFirstFrame,
}

/// What a game may ask about a clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipInfo {
    pub rate_hz: u16,
    pub frame_count: u16,
    pub looping: bool,
    pub kind: ClipKind,
    /// Joints the clip animates.
    pub joints: LayerMask,
}

/// One clip as loaded. Additive kinds hold deltas, computed at load.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Clip {
    pub(crate) name: Vec<u8>,
    pub(crate) info: ClipInfo,
    /// `(id, frame)`, frames non-decreasing.
    pub(crate) markers: Vec<(u16, u16)>,
    /// Frame-major, `popcount(joints)` transforms per frame, joints
    /// ascending.
    pub(crate) samples: Vec<JointTransform>,
}

/// A loaded clip set.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipSet {
    pub(crate) clips: Vec<Clip>,
    pub(crate) rig_fingerprint: u64,
}

impl ClipSet {
    /// Decodes and validates a clip-set blob baked for `rig`.
    /// `Err(RigMismatch)` when it was baked for another rig;
    /// `Err(Malformed)` for any layout rule. Additive clips become
    /// deltas against their reference here (rotation
    /// `conjugate(ref) * q`, translation `t - ref_t`, scale
    /// `s / ref_s`), so evaluation applies them directly.
    pub fn load(bytes: &[u8], rig: &Rig) -> Result<Self, AnimError> {
        let _ = (bytes, rig);
        todo!(
            "fill: validate and decode the clip-set layout; check fingerprint; convert additive clips to deltas"
        )
    }

    /// The fingerprint of the rig this set was baked for.
    pub fn rig_fingerprint(&self) -> u64 {
        self.rig_fingerprint
    }

    pub fn len(&self) -> usize {
        self.clips.len()
    }

    pub fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }

    /// The clip with this exact name.
    pub fn clip_by_name(&self, name: &[u8]) -> Option<ClipId> {
        let _ = name;
        todo!("fill: linear search")
    }

    pub fn info(&self, clip: ClipId) -> Result<ClipInfo, AnimError> {
        let _ = clip;
        todo!("fill: bounds check, info")
    }

    /// Calls `on_marker(id)` for every marker the cursor's playback
    /// passes in the half-open game-time interval `(from_ms, to_ms]`, in
    /// playback order, using the same integer frame positions as pose
    /// evaluation (so a footstep marker fires on the frame the pose
    /// shows). A looping clip reports a marker once per wrap passed;
    /// reverse playback reports in reverse. What a marker means
    /// (footstep, shell eject, sound cue) is the game's. `to_ms` before
    /// `from_ms` reports nothing.
    pub fn markers_crossed(
        &self,
        cursor: ClipCursor,
        from_ms: i32,
        to_ms: i32,
        on_marker: impl FnMut(u16),
    ) -> Result<(), AnimError> {
        let _ = (cursor, from_ms, to_ms, on_marker);
        todo!(
            "fill: integer frame positions at both ends; walk markers across wraps in playback order"
        )
    }
}
