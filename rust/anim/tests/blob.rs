//! The baked blob format: round trips through `anim::bake`, every
//! validation rule in `anim::format` as a rejected case with its
//! offset, and robustness against arbitrary bytes (never a panic,
//! never an allocation a forged count asks for).

mod common;

use anim::bake::{BakeClip, BakeMarker};
use anim::format::{MAX_CLIPS, MAX_HIT_BOXES, MAX_JOINTS, MAX_MARKERS, MAX_RATE_HZ, MAX_SOCKETS};
use anim::{AnimError, BlobFault, ClipKind, ClipSet, JointId, JointTransform, Limit, Rig};
use common::*;

fn fault(err: AnimError) -> (usize, BlobFault) {
    match err {
        AnimError::Malformed { offset, fault } => (offset, fault),
        other => panic!("expected Malformed, got {other:?}"),
    }
}

fn rig_bytes() -> Vec<u8> {
    load_rig(biped()).0
}

fn clip_bytes() -> (Rig, Vec<u8>) {
    let (_, rig) = load_rig(biped());
    let (bytes, _) = load_clips(
        &rig,
        vec![
            yaw_clip("run", &[5, 6, 7, 8], 40.0, 4, 20, ClipKind::Override),
            yaw_clip("aim", &[2, 3], 15.0, 4, 30, ClipKind::AdditiveFromRest),
        ],
    );
    (rig, bytes)
}

/// Offset of joint `index`'s name length byte in a rig blob, walking
/// the documented layout.
fn joint_offset(bytes: &[u8], index: usize) -> usize {
    let mut pos = 20;
    for _ in 0..index {
        pos += 1 + bytes[pos] as usize + 2 + 64;
    }
    pos
}

/// Offset of the first socket's name length byte.
fn socket_offset(bytes: &[u8]) -> usize {
    let joints = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
    joint_offset(bytes, joints)
}

/// Offset of the first hit box's tag.
fn hit_box_offset(bytes: &[u8]) -> usize {
    let mut pos = socket_offset(bytes);
    let sockets = u16::from_le_bytes([bytes[14], bytes[15]]) as usize;
    for _ in 0..sockets {
        pos += 1 + bytes[pos] as usize + 2 + 28;
    }
    pos
}

/// Offset of clip `index`'s name length byte in a clip-set blob.
fn clip_offset(bytes: &[u8], index: usize) -> usize {
    let mut pos = 24;
    for _ in 0..index {
        pos += 1 + bytes[pos] as usize;
        let frame_count = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
        let marker_count = u16::from_le_bytes([bytes[pos + 6], bytes[pos + 7]]) as usize;
        let mut popcount = 0usize;
        for lane in 0..4 {
            let word = u64::from_le_bytes(
                bytes[pos + 8 + lane * 8..pos + 16 + lane * 8]
                    .try_into()
                    .unwrap(),
            );
            popcount += word.count_ones() as usize;
        }
        pos += 40 + marker_count * 4 + frame_count * popcount * 32;
    }
    pos
}

fn put_u16(bytes: &mut [u8], offset: usize, v: u16) {
    bytes[offset..offset + 2].copy_from_slice(&v.to_le_bytes());
}
fn put_u32(bytes: &mut [u8], offset: usize, v: u32) {
    bytes[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
}
fn put_f32(bytes: &mut [u8], offset: usize, v: f32) {
    put_u32(bytes, offset, v.to_bits());
}

// ---- Round trips ----

#[test]
fn rig_round_trip() {
    for (bake, joints, sockets, boxes) in [
        (biped(), 9, 1, 4),
        (quadruped(), 8, 1, 2),
        (turret(), 4, 1, 1),
    ] {
        let names: Vec<String> = bake.joints.iter().map(|j| j.name.clone()).collect();
        let parents: Vec<Option<u8>> = bake.joints.iter().map(|j| j.parent).collect();
        let (_, rig) = load_rig(bake);
        assert_eq!(rig.joint_count(), joints);
        assert_eq!(rig.socket_count(), sockets);
        assert_eq!(rig.hit_box_count(), boxes);
        for (i, name) in names.iter().enumerate() {
            assert_eq!(rig.joint_by_name(name.as_bytes()), Some(JointId(i as u8)));
            assert_eq!(
                rig.parent(JointId(i as u8)).unwrap(),
                parents[i].map(JointId)
            );
        }
        assert_eq!(rig.joint_by_name(b"nope"), None);
        assert_eq!(rig.all_joints().count() as usize, joints);
    }
    let (_, rig) = load_rig(biped());
    assert_eq!(rig.socket_by_name(b"weapon"), Some(anim::SocketId(0)));
    assert_eq!(rig.socket_by_name(b"mouth"), None);
    // Subtree of chest (2) is chest, head, hand.
    let mask = rig.subtree_mask(JointId(2)).unwrap();
    assert_eq!(mask, common::mask(&[2, 3, 4]));
    assert_eq!(
        rig.parent(JointId(200)),
        Err(AnimError::UnknownJoint(JointId(200)))
    );
}

#[test]
fn clip_set_round_trip() {
    let (rig, clips) = biped_world();
    assert_eq!(clips.len(), 3);
    assert!(!clips.is_empty());
    assert_eq!(clips.rig_fingerprint(), rig.fingerprint());
    let run = clips.clip_by_name(b"run").unwrap();
    let info = clips.info(run).unwrap();
    assert_eq!(info.rate_hz, 20);
    assert_eq!(info.frame_count, 12);
    assert!(info.looping);
    assert_eq!(info.kind, ClipKind::Override);
    assert_eq!(info.joints, common::mask(&[5, 6, 7, 8]));
    let aim = clips.info(clips.clip_by_name(b"aim").unwrap()).unwrap();
    assert_eq!(aim.kind, ClipKind::AdditiveFromFirstFrame);
    assert_eq!(clips.clip_by_name(b"nope"), None);
    assert_eq!(
        clips.info(anim::ClipId(99)),
        Err(AnimError::UnknownClip(anim::ClipId(99)))
    );
    // Markers: run has id 1 at frame 0 and id 2 at frame 6, 20 Hz.
    // Playback from t=0: frame 6 at 300 ms, wrap (frame 0 again) at
    // 600 ms. Half-open (from, to]: the start marker does not fire.
    let cursor = anim::ClipCursor {
        clip: run,
        start_ms: 0,
        speed_permille: 1000,
    };
    let mut seen = Vec::new();
    clips
        .markers_crossed(cursor, 0, 600, |id| seen.push(id))
        .unwrap();
    assert_eq!(seen, vec![2, 1]);
    seen.clear();
    clips
        .markers_crossed(cursor, 0, 1800, |id| seen.push(id))
        .unwrap();
    assert_eq!(seen, vec![2, 1, 2, 1, 2, 1]);
    // Reverse playback reports in reverse order.
    let reverse = anim::ClipCursor {
        speed_permille: -1000,
        ..cursor
    };
    seen.clear();
    clips
        .markers_crossed(reverse, 0, 600, |id| seen.push(id))
        .unwrap();
    assert_eq!(seen, vec![2, 1]);
    // No interval, no markers.
    seen.clear();
    clips
        .markers_crossed(cursor, 600, 600, |id| seen.push(id))
        .unwrap();
    clips
        .markers_crossed(cursor, 600, 0, |id| seen.push(id))
        .unwrap();
    assert!(seen.is_empty());
    assert_eq!(
        clips.markers_crossed(
            anim::ClipCursor {
                clip: anim::ClipId(99),
                start_ms: 0,
                speed_permille: 1000
            },
            0,
            100,
            |_| {}
        ),
        Err(AnimError::UnknownClip(anim::ClipId(99)))
    );
}

#[test]
fn encoding_and_fingerprint_deterministic() {
    let mut bake = biped();
    bind_is_rest_model(&mut bake);
    let a = bake.encode().unwrap();
    let b = bake.encode().unwrap();
    assert_eq!(a, b);
    let rig = Rig::load(&a).unwrap();
    assert_eq!(rig.fingerprint(), anim::format::fingerprint(&a));
    // FNV-1a 64 reference values.
    assert_eq!(anim::format::fingerprint(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(anim::format::fingerprint(b"a"), 0xaf63_dc4c_8601_ec8c);
}

#[test]
fn encoder_and_loader_agree_on_rules() {
    // Each invalid description: the encoder's fault is the fault the
    // loader gives the correspondingly mutated blob.
    type RigCase = (Box<dyn Fn(&mut anim::bake::BakeRig)>, BlobFault);
    let cases: Vec<RigCase> = vec![
        (
            Box::new(|r| r.joints[1].parent = Some(1)),
            BlobFault::ParentOrder,
        ),
        (
            Box::new(|r| r.joints[1].name = r.joints[0].name.clone()),
            BlobFault::DuplicateName,
        ),
        (
            Box::new(|r| r.joints[0].name = "has space".into()),
            BlobFault::BadName,
        ),
        (
            Box::new(|r| r.joints[0].rest.rotation = [0.0, 0.0, 0.0, 2.0]),
            BlobFault::NonUnitRotation,
        ),
        (
            Box::new(|r| r.joints[0].rest.scale = 0.0),
            BlobFault::NonPositive,
        ),
        (
            Box::new(|r| r.joints[0].rest.translation[0] = f32::NAN),
            BlobFault::NonFinite,
        ),
        (Box::new(|r| r.sockets[0].joint = 200), BlobFault::BadIndex),
        (
            Box::new(|r| r.hit_boxes[0].half_extents[1] = -1.0),
            BlobFault::NonPositive,
        ),
    ];
    for (mutate, want) in cases {
        let mut bake = biped();
        bind_is_rest_model(&mut bake);
        mutate(&mut bake);
        assert_eq!(fault(bake.encode().unwrap_err()).1, want);
    }
    // Clip descriptions.
    let (_, rig) = load_rig(biped());
    type ClipCase = (Box<dyn Fn(&mut BakeClip)>, BlobFault);
    let clip_cases: Vec<ClipCase> = vec![
        (Box::new(|c| c.rate_hz = 0), BlobFault::BadRate),
        (Box::new(|c| c.frames.clear()), BlobFault::EmptyClip),
        (
            Box::new(|c| c.joints = common::mask(&[200])),
            BlobFault::MaskBeyondRig,
        ),
        (
            Box::new(|c| c.markers.push(BakeMarker { id: 9, frame: 99 })),
            BlobFault::MarkerOutOfClip,
        ),
        (
            Box::new(|c| {
                c.markers = vec![
                    BakeMarker { id: 1, frame: 3 },
                    BakeMarker { id: 2, frame: 1 },
                ]
            }),
            BlobFault::MarkerOutOfClip,
        ),
    ];
    for (mutate, want) in clip_cases {
        let mut clip = yaw_clip("run", &[5], 10.0, 4, 20, ClipKind::Override);
        mutate(&mut clip);
        let set = clip_set(rig.fingerprint(), vec![clip]);
        assert_eq!(fault(set.encode(rig.joint_count()).unwrap_err()).1, want);
    }
}

// ---- Header rules ----

#[test]
fn rejects_bad_magic() {
    let mut bytes = rig_bytes();
    bytes[0] = b'X';
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()),
        (0, BlobFault::BadMagic)
    );
    // A rig blob given to ClipSet::load and vice versa.
    let (rig, clips) = clip_bytes();
    assert_eq!(
        fault(ClipSet::load(&rig_bytes(), &rig).unwrap_err()).1,
        BlobFault::BadMagic
    );
    assert_eq!(fault(Rig::load(&clips).unwrap_err()).1, BlobFault::BadMagic);
}

#[test]
fn rejects_other_versions() {
    for v in [0, 2, u32::MAX] {
        let mut bytes = rig_bytes();
        put_u32(&mut bytes, 4, v);
        assert_eq!(
            fault(Rig::load(&bytes).unwrap_err()),
            (4, BlobFault::UnsupportedVersion(v))
        );
    }
}

#[test]
fn rejects_nonzero_reserved() {
    let mut bytes = rig_bytes();
    put_u32(&mut bytes, 8, 1);
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()),
        (8, BlobFault::ReservedNonZero)
    );
    let mut bytes = rig_bytes();
    put_u16(&mut bytes, 18, 1);
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()),
        (18, BlobFault::ReservedNonZero)
    );
    let (rig, mut clips) = clip_bytes();
    put_u16(&mut clips, 22, 1);
    assert_eq!(
        fault(ClipSet::load(&clips, &rig).unwrap_err()),
        (22, BlobFault::ReservedNonZero)
    );
    // Clip flags: only bit 0 (loops) is defined.
    let (rig, mut clips) = clip_bytes();
    let at = clip_offset(&clips, 0) + 1 + clips[clip_offset(&clips, 0)] as usize + 4;
    clips[at] = 0b10;
    assert_eq!(
        fault(ClipSet::load(&clips, &rig).unwrap_err()),
        (at, BlobFault::ReservedNonZero)
    );
}

#[test]
fn rejects_trailing_bytes() {
    let mut bytes = rig_bytes();
    let len = bytes.len();
    bytes.push(0);
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()),
        (len, BlobFault::TrailingBytes)
    );
}

// ---- Structure rules ----

#[test]
fn rejects_parent_order() {
    let mut bytes = rig_bytes();
    // Joint 1's parent field: name, then parent.
    let at = joint_offset(&bytes, 1) + 1 + bytes[joint_offset(&bytes, 1)] as usize;
    put_u16(&mut bytes, at, 1); // parent at itself
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()),
        (at, BlobFault::ParentOrder)
    );
    let mut bytes = rig_bytes();
    put_u16(&mut bytes, at, 7); // parent after child
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()).1,
        BlobFault::ParentOrder
    );
}

#[test]
fn rejects_bad_indices() {
    let mut bytes = rig_bytes();
    let at = socket_offset(&bytes) + 1 + bytes[socket_offset(&bytes)] as usize;
    put_u16(&mut bytes, at, 9);
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()),
        (at, BlobFault::BadIndex)
    );
    let mut bytes = rig_bytes();
    let at = hit_box_offset(&bytes) + 2;
    put_u16(&mut bytes, at, 200);
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()),
        (at, BlobFault::BadIndex)
    );
}

#[test]
fn rejects_limits() {
    for (offset, count, limit) in [
        (12, (MAX_JOINTS + 1) as u16, Limit::Joints),
        (14, (MAX_SOCKETS + 1) as u16, Limit::Sockets),
        (16, (MAX_HIT_BOXES + 1) as u16, Limit::HitBoxes),
    ] {
        let mut bytes = rig_bytes();
        put_u16(&mut bytes, offset, count);
        assert_eq!(
            fault(Rig::load(&bytes).unwrap_err()),
            (offset, BlobFault::LimitExceeded(limit))
        );
    }
    let mut bytes = rig_bytes();
    put_u16(&mut bytes, 12, 0);
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()).1,
        BlobFault::LimitExceeded(Limit::Joints)
    );
    let (rig, mut clips) = clip_bytes();
    put_u16(&mut clips, 20, (MAX_CLIPS + 1) as u16);
    assert_eq!(
        fault(ClipSet::load(&clips, &rig).unwrap_err()),
        (20, BlobFault::LimitExceeded(Limit::Clips))
    );
    let (rig, mut clips) = clip_bytes();
    let at = clip_offset(&clips, 0) + 1 + clips[clip_offset(&clips, 0)] as usize + 6;
    put_u16(&mut clips, at, (MAX_MARKERS + 1) as u16);
    assert_eq!(
        fault(ClipSet::load(&clips, &rig).unwrap_err()),
        (at, BlobFault::LimitExceeded(Limit::Markers))
    );
}

#[test]
fn rejects_non_finite() {
    // Rest rotation lane, rest translation, bind scale, socket
    // translation, hit-box center, clip sample.
    let base = rig_bytes();
    let j0 = joint_offset(&base, 0) + 1 + base[joint_offset(&base, 0)] as usize + 2;
    for (at, v) in [
        (j0, f32::NAN),
        (j0 + 16, f32::INFINITY),
        (j0 + 32 + 28, f32::NAN),
    ] {
        let mut bytes = base.clone();
        put_f32(&mut bytes, at, v);
        assert_eq!(
            fault(Rig::load(&bytes).unwrap_err()).1,
            BlobFault::NonFinite
        );
    }
    let mut bytes = base.clone();
    let at = socket_offset(&bytes) + 1 + bytes[socket_offset(&bytes)] as usize + 2 + 16;
    put_f32(&mut bytes, at, f32::NEG_INFINITY);
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()).1,
        BlobFault::NonFinite
    );
    let mut bytes = base;
    let at = hit_box_offset(&bytes) + 4;
    put_f32(&mut bytes, at, f32::NAN);
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()).1,
        BlobFault::NonFinite
    );
    let (rig, mut clips) = clip_bytes();
    let at = clip_offset(&clips, 0) + 1 + clips[clip_offset(&clips, 0)] as usize + 40 + 8;
    put_f32(&mut clips, at, f32::INFINITY);
    assert_eq!(
        fault(ClipSet::load(&clips, &rig).unwrap_err()).1,
        BlobFault::NonFinite
    );
}

#[test]
fn rejects_non_unit_rotation_keeps_bits() {
    let mut bake = biped();
    bind_is_rest_model(&mut bake);
    bake.joints[0].rest.rotation = [0.0, 0.0, 0.0, 1.01];
    assert_eq!(
        fault(bake.encode().unwrap_err()).1,
        BlobFault::NonUnitRotation
    );
    // Inside tolerance: bits kept exactly as baked, never renormalized.
    let mut bake = biped();
    bind_is_rest_model(&mut bake);
    // 1.0004 is outside the tightened 1e-5 tolerance.
    bake.joints[0].rest.rotation = [0.0, 0.0, 0.0, 1.0004];
    assert_eq!(
        fault(bake.encode().unwrap_err()).1,
        BlobFault::NonUnitRotation
    );
    let mut bake = biped();
    bind_is_rest_model(&mut bake);
    bake.joints[0].rest.rotation = [0.0, 0.0, 0.0, 1.000004];
    let bytes = bake.encode().unwrap();
    let rig = Rig::load(&bytes).unwrap();
    assert_eq!(
        rig.rest(JointId(0)).unwrap().rotation[3].to_bits(),
        1.000004f32.to_bits()
    );
}

#[test]
fn rejects_non_positive() {
    let base = rig_bytes();
    let j0 = joint_offset(&base, 0) + 1 + base[joint_offset(&base, 0)] as usize + 2;
    for (at, v) in [(j0 + 28, 0.0), (j0 + 28, -2.0)] {
        let mut bytes = base.clone();
        put_f32(&mut bytes, at, v);
        assert_eq!(
            fault(Rig::load(&bytes).unwrap_err()).1,
            BlobFault::NonPositive
        );
    }
    let mut bytes = base;
    let at = hit_box_offset(&bytes) + 4 + 12 + 16;
    put_f32(&mut bytes, at, 0.0);
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()).1,
        BlobFault::NonPositive
    );
}

#[test]
fn rejects_bad_and_duplicate_names() {
    for name in ["", "has space", "tab\tname"] {
        let mut bake = biped();
        bake.joints[0].name = name.into();
        assert_eq!(fault(bake.encode().unwrap_err()).1, BlobFault::BadName);
    }
    let mut bake = biped();
    bake.joints[0].name = "x".repeat(64);
    assert_eq!(fault(bake.encode().unwrap_err()).1, BlobFault::BadName);
    let mut bake = biped();
    bake.joints[0].name = "x".repeat(63);
    bind_is_rest_model(&mut bake);
    assert!(bake.encode().is_ok());
    // Non-ASCII byte in a loaded blob.
    let mut bytes = rig_bytes();
    let at = joint_offset(&bytes, 0) + 1;
    bytes[at] = 0x80;
    assert_eq!(fault(Rig::load(&bytes).unwrap_err()).1, BlobFault::BadName);
    // Duplicate joint name in a loaded blob: rename joint 1 to joint 0's
    // name is length-changing, so use equal-length names via bake.
    let mut bake = biped();
    bake.joints[0].name = "aaaa".into();
    bake.joints[1].name = "aaaa".into();
    bind_is_rest_model(&mut bake);
    assert_eq!(
        fault(bake.encode().unwrap_err()).1,
        BlobFault::DuplicateName
    );
}

#[test]
fn rejects_bad_clip_headers() {
    let (rig, base) = clip_bytes();
    let name_len = base[clip_offset(&base, 0)] as usize;
    let header = clip_offset(&base, 0) + 1 + name_len;
    for (at, v, want) in [
        (header, 0u16, BlobFault::BadRate),
        (header, (MAX_RATE_HZ + 1) as u16, BlobFault::BadRate),
        (header + 2, 0, BlobFault::EmptyClip),
    ] {
        let mut clips = base.clone();
        put_u16(&mut clips, at, v);
        assert_eq!(fault(ClipSet::load(&clips, &rig).unwrap_err()), (at, want));
    }
    let mut clips = base;
    clips[header + 5] = 3;
    assert_eq!(
        fault(ClipSet::load(&clips, &rig).unwrap_err()),
        (header + 5, BlobFault::BadClipKind)
    );
}

#[test]
fn rejects_mask_beyond_rig() {
    let (rig, mut clips) = clip_bytes();
    let at = clip_offset(&clips, 0) + 1 + clips[clip_offset(&clips, 0)] as usize + 8;
    // Set bit 9 (the biped has joints 0..9).
    let word = u64::from_le_bytes(clips[at..at + 8].try_into().unwrap()) | (1 << 9);
    clips[at..at + 8].copy_from_slice(&word.to_le_bytes());
    assert_eq!(
        fault(ClipSet::load(&clips, &rig).unwrap_err()),
        (at, BlobFault::MaskBeyondRig)
    );
}

#[test]
fn rejects_marker_out_of_clip() {
    let (rig, base) = clip_bytes();
    let header = clip_offset(&base, 0) + 1 + base[clip_offset(&base, 0)] as usize;
    let markers = header + 40;
    let mut clips = base.clone();
    put_u16(&mut clips, markers + 2, 4); // frame_count is 4
    assert_eq!(
        fault(ClipSet::load(&clips, &rig).unwrap_err()).1,
        BlobFault::MarkerOutOfClip
    );
    // Decreasing frames: markers are (1, 0), (2, 2); make the second 0
    // is fine (non-decreasing), so make the first 3.
    let mut clips = base;
    put_u16(&mut clips, markers + 2, 3);
    assert_eq!(
        fault(ClipSet::load(&clips, &rig).unwrap_err()).1,
        BlobFault::MarkerOutOfClip
    );
}

#[test]
fn rejects_clip_set_for_other_rig() {
    let (_, biped_rig) = load_rig(biped());
    let (_, quad_rig) = load_rig(quadruped());
    let (bytes, _) = load_clips(
        &biped_rig,
        vec![yaw_clip("run", &[5], 10.0, 4, 20, ClipKind::Override)],
    );
    assert_eq!(
        ClipSet::load(&bytes, &quad_rig).unwrap_err(),
        AnimError::RigMismatch {
            expected: quad_rig.fingerprint(),
            found: biped_rig.fingerprint(),
        }
    );
}

// ---- Robustness ----

#[test]
fn every_truncation_is_an_error() {
    let bytes = rig_bytes();
    for len in 0..bytes.len() {
        assert_eq!(
            fault(Rig::load(&bytes[..len]).unwrap_err()).1,
            BlobFault::Truncated,
            "rig prefix {len}"
        );
    }
    let (rig, clips) = clip_bytes();
    for len in 0..clips.len() {
        assert_eq!(
            fault(ClipSet::load(&clips[..len], &rig).unwrap_err()).1,
            BlobFault::Truncated,
            "clip prefix {len}"
        );
    }
}

#[test]
fn byte_flips_never_panic() {
    let bytes = rig_bytes();
    for at in 0..bytes.len() {
        for v in [0x00, 0xff, bytes[at] ^ 0xff] {
            let mut mutated = bytes.clone();
            mutated[at] = v;
            let _ = Rig::load(&mutated);
        }
    }
    let (rig, clips) = clip_bytes();
    for at in 0..clips.len() {
        for v in [0x00, 0xff, clips[at] ^ 0xff] {
            let mut mutated = clips.clone();
            mutated[at] = v;
            let _ = ClipSet::load(&mutated, &rig);
        }
    }
}

#[test]
fn forged_counts_do_not_allocate() {
    // Header claiming the maximum joints in a short blob.
    let mut bytes = rig_bytes()[..20].to_vec();
    put_u16(&mut bytes, 12, MAX_JOINTS as u16);
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()).1,
        BlobFault::Truncated
    );
    put_u16(&mut bytes, 12, u16::MAX);
    assert_eq!(
        fault(Rig::load(&bytes).unwrap_err()).1,
        BlobFault::LimitExceeded(Limit::Joints)
    );
    // A clip claiming u16::MAX frames over every joint, short blob.
    let (rig, mut clips) = clip_bytes();
    let header = clip_offset(&clips, 0) + 1 + clips[clip_offset(&clips, 0)] as usize;
    put_u16(&mut clips, header + 2, u16::MAX);
    assert_eq!(
        fault(ClipSet::load(&clips, &rig).unwrap_err()).1,
        BlobFault::Truncated
    );
}

#[test]
fn additive_clips_load_as_deltas() {
    // An additive-from-rest clip whose frames yaw the chest: applied
    // at full weight over the rest pose, the chest local reproduces
    // the baked frame (rest rotation is identity in the fixture, so
    // this also pins the delta direction with a rotated rest below).
    let mut bake = biped();
    bake.joints[2].rest.rotation = yaw_quat(30.0);
    let (_, rig) = load_rig(bake);
    let baked: Vec<JointTransform> = (0..4)
        .map(|f| JointTransform {
            rotation: yaw_quat(30.0 + f as f64 * 10.0),
            translation: [0.0, 0.0, 10.0 + f as f32],
            scale: 1.0,
        })
        .collect();
    let clip = BakeClip {
        name: "lean".into(),
        rate_hz: 10,
        looping: false,
        kind: ClipKind::AdditiveFromRest,
        joints: common::mask(&[2]),
        markers: vec![],
        frames: baked.iter().map(|t| vec![*t]).collect(),
    };
    let (_, clips) = load_clips(&rig, vec![clip]);
    let mut pose = anim::Pose::for_rig(&rig);
    for (f, want) in baked.iter().enumerate() {
        let layer = anim::LayerPlay {
            current: anim::ClipCursor {
                clip: anim::ClipId(0),
                start_ms: 0,
                speed_permille: 1000,
            },
            prev: None,
            blend_ms: 0,
            mask: rig.all_joints(),
            weight: 1.0,
        };
        anim::evaluate_pose(&rig, &clips, &[layer], f as i32 * 100, &mut pose).unwrap();
        let got = pose.local()[2];
        for lane in 0..4 {
            assert!(
                (got.rotation[lane] - want.rotation[lane]).abs() < 1e-6,
                "frame {f} rotation lane {lane}: {got:?} vs {want:?}"
            );
        }
        for lane in 0..3 {
            assert!((got.translation[lane] - want.translation[lane]).abs() < 1e-6);
        }
    }
}

#[test]
fn start_marker_fires_when_start_inside_interval() {
    // One clip shape in looping and non-looping form: 12 frames at
    // 20 Hz, markers id 1 at frame 0, id 2 at frame 6 (+300 ms),
    // id 3 at frame 11 (the reverse start frame). Start at 100 ms.
    let (_, rig) = load_rig(biped());
    let mut looping = yaw_clip("loop", &[5], 10.0, 12, 20, ClipKind::Override);
    looping.markers.push(BakeMarker { id: 3, frame: 11 });
    let mut once = looping.clone();
    once.name = "once".into();
    once.looping = false;
    let (_, clips) = load_clips(&rig, vec![looping, once]);
    let seen = |clip: anim::ClipId, speed: i32, from: i32, to: i32| {
        let cursor = anim::ClipCursor {
            clip,
            start_ms: 100,
            speed_permille: speed,
        };
        let mut v = Vec::new();
        clips
            .markers_crossed(cursor, from, to, |id| v.push(id))
            .unwrap();
        v
    };
    for clip in [anim::ClipId(0), anim::ClipId(1)] {
        // Forward: frame-0 marker at the start, then frame 6.
        assert_eq!(seen(clip, 1000, 0, 350), vec![1], "{clip:?} forward");
        assert_eq!(seen(clip, 1000, 0, 450), vec![1, 2], "{clip:?} forward");
        assert_eq!(seen(clip, 1000, 0, 100), vec![1], "start at interval end");
        assert_eq!(
            seen(clip, 1000, 100, 450),
            vec![2],
            "start at interval open"
        );
        // Reverse: last-frame marker at the start, then frame 6
        // (250 ms of reverse playback, at t=350), then frame 0
        // (t=650); the looping clip wraps to frame 11 again at 700.
        assert_eq!(seen(clip, -1000, 0, 349), vec![3], "{clip:?} reverse");
        assert_eq!(seen(clip, -1000, 0, 350), vec![3, 2], "{clip:?} reverse");
        let want: &[u16] = if clip.0 == 0 {
            &[3, 2, 1, 3]
        } else {
            &[3, 2, 1]
        };
        assert_eq!(seen(clip, -1000, 0, 750), want, "{clip:?} reverse");
        assert_eq!(
            seen(clip, -1000, 100, 450),
            vec![2],
            "start at interval open"
        );
    }
}
