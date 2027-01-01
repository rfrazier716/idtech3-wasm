//! A loaded set of skeletal clips for one rig. Immutable after
//! [`ClipSet::load`]; shared by reference like the rig.

use alloc::vec::Vec;

use deterministic_math::{quat_conjugate, quat_mul, sub};

use crate::format::{CLIP_SET_MAGIC, MAX_CLIPS, MAX_MARKERS, MAX_RATE_HZ, Reader};
use crate::pose::position_ticks;
use crate::{AnimError, BlobFault, ClipCursor, JointId, JointTransform, LayerMask, Limit, Rig};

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
        let mut r = Reader::new(bytes);
        r.header(CLIP_SET_MAGIC)?;
        let rig_fingerprint = r.u64()?;
        let clip_count = r.u16()? as usize;
        r.reserved_u16()?;
        if rig_fingerprint != rig.fingerprint {
            return Err(AnimError::RigMismatch {
                expected: rig.fingerprint,
                found: rig_fingerprint,
            });
        }
        if clip_count > MAX_CLIPS {
            return Err(AnimError::Malformed {
                offset: 20,
                fault: BlobFault::LimitExceeded(Limit::Clips),
            });
        }
        // Minimum clip size (shortest name, header, mask) before the
        // count sizes any allocation: 2+2+2+1+1+2+32.
        r.require(clip_count as u64 * 42)?;

        let joint_count = rig.joints.len();
        let mut clips: Vec<Clip> = Vec::with_capacity(clip_count);
        for _ in 0..clip_count {
            let name_offset = r.pos;
            let name = r.name()?;
            if clips.iter().any(|c: &Clip| c.name == name) {
                return Err(AnimError::Malformed {
                    offset: name_offset,
                    fault: BlobFault::DuplicateName,
                });
            }
            let rate_offset = r.pos;
            let rate_hz = r.u16()?;
            if rate_hz == 0 || rate_hz as u32 > MAX_RATE_HZ {
                return Err(AnimError::Malformed {
                    offset: rate_offset,
                    fault: BlobFault::BadRate,
                });
            }
            let frame_offset = r.pos;
            let frame_count = r.u16()?;
            if frame_count == 0 {
                return Err(AnimError::Malformed {
                    offset: frame_offset,
                    fault: BlobFault::EmptyClip,
                });
            }
            let flags_offset = r.pos;
            let flags = r.u8()?;
            if flags & !1 != 0 {
                return Err(AnimError::Malformed {
                    offset: flags_offset,
                    fault: BlobFault::ReservedNonZero,
                });
            }
            let kind_offset = r.pos;
            let kind = match r.u8()? {
                0 => ClipKind::Override,
                1 => ClipKind::AdditiveFromRest,
                2 => ClipKind::AdditiveFromFirstFrame,
                _ => {
                    return Err(AnimError::Malformed {
                        offset: kind_offset,
                        fault: BlobFault::BadClipKind,
                    });
                }
            };
            let marker_offset = r.pos;
            let marker_count = r.u16()? as usize;
            if marker_count > MAX_MARKERS {
                return Err(AnimError::Malformed {
                    offset: marker_offset,
                    fault: BlobFault::LimitExceeded(Limit::Markers),
                });
            }
            let mask_offset = r.pos;
            let mut mask = LayerMask::EMPTY;
            for lane in &mut mask.0 {
                *lane = r.u64()?;
            }
            if (0..256).any(|j| j >= joint_count && mask.contains(JointId(j as u8))) {
                return Err(AnimError::Malformed {
                    offset: mask_offset,
                    fault: BlobFault::MaskBeyondRig,
                });
            }
            r.require(marker_count as u64 * 4)?;
            let mut markers: Vec<(u16, u16)> = Vec::with_capacity(marker_count);
            let mut last_frame: Option<u16> = None;
            for _ in 0..marker_count {
                let marker_at = r.pos;
                let id = r.u16()?;
                let frame = r.u16()?;
                if frame >= frame_count || last_frame.is_some_and(|last| frame < last) {
                    return Err(AnimError::Malformed {
                        offset: marker_at,
                        fault: BlobFault::MarkerOutOfClip,
                    });
                }
                last_frame = Some(frame);
                markers.push((id, frame));
            }
            let per_frame = mask.count() as u64;
            // Samples are 32 bytes each; the count is checked against
            // the bytes present before the Vec is sized by it.
            r.require(frame_count as u64 * per_frame * 32)?;
            let mut samples: Vec<JointTransform> =
                Vec::with_capacity(frame_count as usize * per_frame as usize);
            for _ in 0..frame_count as usize * per_frame as usize {
                samples.push(JointTransform {
                    rotation: r.quat()?,
                    translation: r.vec3()?,
                    scale: r.positive_f32()?,
                });
            }
            if kind != ClipKind::Override {
                convert_additive(&mut samples, mask, kind, rig);
            }
            clips.push(Clip {
                name,
                info: ClipInfo {
                    rate_hz,
                    frame_count,
                    looping: flags & 1 != 0,
                    kind,
                    joints: mask,
                },
                markers,
                samples,
            });
        }
        r.finish()?;
        Ok(Self {
            clips,
            rig_fingerprint,
        })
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
        self.clips
            .iter()
            .position(|c| c.name == name)
            .map(|i| ClipId(i as u16))
    }

    pub fn info(&self, clip: ClipId) -> Result<ClipInfo, AnimError> {
        self.clips
            .get(clip.0 as usize)
            .map(|c| c.info)
            .ok_or(AnimError::UnknownClip(clip))
    }

    /// Calls `on_marker(id)` for every marker the cursor's playback
    /// passes in the half-open game-time interval `(from_ms, to_ms]`, in
    /// playback order, using the same integer frame positions as pose
    /// evaluation (so a footstep marker fires on the frame the pose
    /// shows). A looping clip reports a marker once per wrap passed;
    /// reverse playback reports in reverse. A marker on the frame
    /// playback starts from (frame 0 forward, the last frame in
    /// reverse) fires when `start_ms` itself falls in the interval.
    /// What a marker means (footstep, shell eject, sound cue) is the
    /// game's. `to_ms` before `from_ms` reports nothing. Cost is
    /// proportional to the wraps the interval spans times the marker
    /// count, so callers keep the interval frame-sized, as pose
    /// evaluation does.
    pub fn markers_crossed(
        &self,
        cursor: ClipCursor,
        from_ms: i32,
        to_ms: i32,
        mut on_marker: impl FnMut(u16),
    ) -> Result<(), AnimError> {
        let clip = self
            .clips
            .get(cursor.clip.0 as usize)
            .ok_or(AnimError::UnknownClip(cursor.clip))?;
        if to_ms <= from_ms || clip.markers.is_empty() || cursor.speed_permille == 0 {
            return Ok(());
        }
        // The start frame's markers: position_ticks clamps elapsed
        // time at zero, so the start position is never crossed from
        // below and the interval test below cannot see them. They are
        // the earliest in the interval, so they report first.
        if cursor.start_ms > from_ms && cursor.start_ms <= to_ms {
            let start_frame = if cursor.speed_permille > 0 {
                0
            } else {
                clip.info.frame_count - 1
            };
            if cursor.speed_permille > 0 {
                for &(id, frame) in &clip.markers {
                    if frame == start_frame {
                        on_marker(id);
                    }
                }
            } else {
                for &(id, frame) in clip.markers.iter().rev() {
                    if frame == start_frame {
                        on_marker(id);
                    }
                }
            }
        }
        let from = position_ticks(clip, cursor, from_ms);
        let to = position_ticks(clip, cursor, to_ms);
        let frame_count = clip.info.frame_count as i128;
        if clip.info.looping {
            let total = frame_count * 1_000_000;
            if cursor.speed_permille > 0 {
                // Occurrences at marker_frame * 1e6 + k * total, in
                // (from, to], wraps ascending, markers in frame order.
                let first_k = (from - (frame_count - 1) * 1_000_000).div_euclid(total);
                let last_k = to.div_euclid(total);
                let mut k = first_k;
                while k <= last_k {
                    for &(id, frame) in &clip.markers {
                        let at = frame as i128 * 1_000_000 + k * total;
                        if at > from && at <= to {
                            on_marker(id);
                        }
                    }
                    k += 1;
                }
            } else {
                // Reverse: occurrences in [to, from), wraps descending,
                // markers in reverse frame order.
                let first_k = from.div_euclid(total);
                let last_k = (to - (frame_count - 1) * 1_000_000).div_euclid(total);
                let mut k = first_k;
                while k >= last_k {
                    for &(id, frame) in clip.markers.iter().rev() {
                        let at = frame as i128 * 1_000_000 + k * total;
                        if at >= to && at < from {
                            on_marker(id);
                        }
                    }
                    k -= 1;
                }
            }
        } else {
            let clamp_pos = |ticks: i128| ticks.clamp(0, (frame_count - 1) * 1_000_000);
            let (from, to) = (clamp_pos(from), clamp_pos(to));
            if cursor.speed_permille > 0 {
                for &(id, frame) in &clip.markers {
                    let at = frame as i128 * 1_000_000;
                    if at > from && at <= to {
                        on_marker(id);
                    }
                }
            } else {
                for &(id, frame) in clip.markers.iter().rev() {
                    let at = frame as i128 * 1_000_000;
                    if at >= to && at < from {
                        on_marker(id);
                    }
                }
            }
        }
        Ok(())
    }
}

/// Converts an additive clip's absolute samples to deltas against the
/// rig rest pose or the clip's own first frame, per joint.
fn convert_additive(samples: &mut [JointTransform], mask: LayerMask, kind: ClipKind, rig: &Rig) {
    let per_frame = mask.count() as usize;
    if per_frame == 0 {
        return;
    }
    let frames = samples.len() / per_frame;
    // Reference per animated joint, in ascending joint order.
    let mut references: Vec<JointTransform> = Vec::with_capacity(per_frame);
    for (index, rig_joint) in rig.joints.iter().enumerate() {
        let joint = JointId(index as u8);
        if mask.contains(joint) {
            references.push(match kind {
                ClipKind::AdditiveFromRest => rig_joint.rest,
                _ => samples[mask.rank(joint)],
            });
        }
    }
    for frame in 0..frames {
        for slot in 0..per_frame {
            let sample = &mut samples[frame * per_frame + slot];
            let reference = references[slot];
            *sample = JointTransform {
                rotation: quat_mul(quat_conjugate(reference.rotation), sample.rotation),
                translation: sub(sample.translation, reference.translation),
                scale: sample.scale / reference.scale,
            };
        }
    }
}
