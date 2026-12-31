//! The baked blob format: round trips through `anim::bake`, every
//! validation rule in `anim::format` as a rejected case with its
//! offset, and robustness against arbitrary bytes (never a panic,
//! never an allocation a forged count asks for).
//!
//! Scaffold: every case is a fill point.

mod common;

// ---- Round trips ----

#[test]
#[ignore = "fill: biped, quadruped and turret rigs encode, load, and expose the same joints, parents, sockets and boxes"]
fn rig_round_trip() {}

#[test]
#[ignore = "fill: clip sets of every kind encode and load; info and markers match the description"]
fn clip_set_round_trip() {}

#[test]
#[ignore = "fill: encoding the same description twice gives identical bytes; fingerprint is FNV-1a 64 of the rig bytes"]
fn encoding_and_fingerprint_deterministic() {}

#[test]
#[ignore = "fill: encoder rejects every description the loader would, with the same fault"]
fn encoder_and_loader_agree_on_rules() {}

// ---- Header rules ----

#[test]
#[ignore = "fill: wrong magic (including a rig blob given to ClipSet::load and vice versa) is BadMagic at offset 0"]
fn rejects_bad_magic() {}

#[test]
#[ignore = "fill: versions 0, 2 and u32::MAX are UnsupportedVersion(v) at offset 4"]
fn rejects_other_versions() {}

#[test]
#[ignore = "fill: any non-zero flags or reserved field is ReservedNonZero at that field"]
fn rejects_nonzero_reserved() {}

#[test]
#[ignore = "fill: one extra byte is TrailingBytes at the old length"]
fn rejects_trailing_bytes() {}

// ---- Structure rules ----

#[test]
#[ignore = "fill: a parent at or after its child, and a root not marked NO_PARENT, are ParentOrder"]
fn rejects_parent_order() {}

#[test]
#[ignore = "fill: socket or hit-box joint out of range is BadIndex"]
fn rejects_bad_indices() {}

#[test]
#[ignore = "fill: counts above MAX_JOINTS, MAX_SOCKETS, MAX_HIT_BOXES, MAX_CLIPS, MAX_MARKERS are LimitExceeded"]
fn rejects_limits() {}

#[test]
#[ignore = "fill: NaN and infinity in every float field kind are NonFinite"]
fn rejects_non_finite() {}

#[test]
#[ignore = "fill: rotations outside UNIT_TOLERANCE are NonUnitRotation; inside it bits are kept as baked"]
fn rejects_non_unit_rotation_keeps_bits() {}

#[test]
#[ignore = "fill: zero or negative scale and half extents are NonPositive"]
fn rejects_non_positive() {}

#[test]
#[ignore = "fill: empty, 64-byte, space and non-ASCII names are BadName; equal names in a namespace are DuplicateName"]
fn rejects_bad_and_duplicate_names() {}

#[test]
#[ignore = "fill: rate 0 or above MAX_RATE_HZ is BadRate; 0 frames is EmptyClip; kind 3 is BadClipKind"]
fn rejects_bad_clip_headers() {}

#[test]
#[ignore = "fill: mask bit at or above the rig's joint count is MaskBeyondRig"]
fn rejects_mask_beyond_rig() {}

#[test]
#[ignore = "fill: marker frame >= frame_count or decreasing frames is MarkerOutOfClip"]
fn rejects_marker_out_of_clip() {}

#[test]
#[ignore = "fill: a clip set loaded against another rig is RigMismatch with both fingerprints"]
fn rejects_clip_set_for_other_rig() {}

// ---- Robustness ----

#[test]
#[ignore = "fill: every strict prefix of valid rig and clip-set blobs is Err(Truncated), never a panic"]
fn every_truncation_is_an_error() {}

#[test]
#[ignore = "fill: flipping each byte of valid blobs (several values each) gives Ok or Err, never a panic"]
fn byte_flips_never_panic() {}

#[test]
#[ignore = "fill: a header claiming u16::MAX joints or frames in a short blob is rejected before allocating (Truncated or LimitExceeded)"]
fn forged_counts_do_not_allocate() {}

#[test]
#[ignore = "fill: additive clips load as deltas: re-applying a delta to its reference reproduces the baked frame within bound"]
fn additive_clips_load_as_deltas() {}
