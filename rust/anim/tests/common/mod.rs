//! Shared fixtures: three rigs of different shapes and a small clip
//! set for each, as bake descriptions. Plain data; the fill encodes
//! them with `anim::bake` and loads them back.
//!
//! None of the rigs is special to the crate: the biped's joint names
//! are this test's, and the quadruped and turret exist to prove that
//! nothing assumes legs and a torso.

#![allow(dead_code)]

use anim::bake::{BakeClip, BakeClipSet, BakeHitBox, BakeJoint, BakeMarker, BakeRig, BakeSocket};
use anim::{ClipKind, JointTransform, LayerMask};

pub fn joint(name: &str, parent: Option<u8>, translation: [f32; 3]) -> BakeJoint {
    BakeJoint {
        name: name.into(),
        parent,
        rest: JointTransform {
            translation,
            ..JointTransform::IDENTITY
        },
        // Placeholder. The fill adds a helper that sets every bind to
        // the rest pose resolved to model space (so the palette is the
        // identity at rest), plus one rig whose bind differs from rest.
        bind: JointTransform::IDENTITY,
    }
}

/// A rotation of `deg` degrees about `+z`, written from f64 so the
/// fixture does not depend on the leaf under test.
pub fn yaw_quat(deg: f64) -> [f32; 4] {
    let half = deg.to_radians() * 0.5;
    [0.0, 0.0, half.sin() as f32, half.cos() as f32]
}

pub fn mask(joints: &[u8]) -> LayerMask {
    let mut m = LayerMask::EMPTY;
    for &j in joints {
        m.0[(j / 64) as usize] |= 1u64 << (j % 64);
    }
    m
}

/// pelvis(0) -> spine(1) -> chest(2) -> head(3); chest -> hand(4);
/// pelvis -> thigh_l(5) -> shin_l(6); pelvis -> thigh_r(7) -> shin_r(8).
pub fn biped() -> BakeRig {
    BakeRig {
        joints: vec![
            joint("pelvis", None, [0.0, 0.0, 24.0]),
            joint("spine", Some(0), [0.0, 0.0, 8.0]),
            joint("chest", Some(1), [0.0, 0.0, 10.0]),
            joint("head", Some(2), [0.0, 0.0, 12.0]),
            joint("hand", Some(2), [8.0, -10.0, 0.0]),
            joint("thigh_l", Some(0), [0.0, 6.0, -2.0]),
            joint("shin_l", Some(5), [0.0, 0.0, -11.0]),
            joint("thigh_r", Some(0), [0.0, -6.0, -2.0]),
            joint("shin_r", Some(7), [0.0, 0.0, -11.0]),
        ],
        sockets: vec![BakeSocket {
            name: "weapon".into(),
            joint: 4,
            rotation: [0.0, 0.0, 0.0, 1.0],
            translation: [4.0, 0.0, 0.0],
        }],
        hit_boxes: vec![
            BakeHitBox {
                tag: 1,
                joint: 3,
                center: [0.0, 0.0, 4.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                half_extents: [5.0, 5.0, 5.0],
            },
            BakeHitBox {
                tag: 2,
                joint: 2,
                center: [0.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                half_extents: [7.0, 9.0, 8.0],
            },
            BakeHitBox {
                tag: 3,
                joint: 6,
                center: [0.0, 0.0, -5.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                half_extents: [3.0, 3.0, 6.0],
            },
            BakeHitBox {
                tag: 3,
                joint: 8,
                center: [0.0, 0.0, -5.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                half_extents: [3.0, 3.0, 6.0],
            },
        ],
    }
}

/// body(0) -> neck(1) -> jaw(2); body -> four legs(3..7); body -> tail(7).
pub fn quadruped() -> BakeRig {
    BakeRig {
        joints: vec![
            joint("body", None, [0.0, 0.0, 30.0]),
            joint("neck", Some(0), [20.0, 0.0, 6.0]),
            joint("jaw", Some(1), [10.0, 0.0, -2.0]),
            joint("leg_fl", Some(0), [15.0, 8.0, -6.0]),
            joint("leg_fr", Some(0), [15.0, -8.0, -6.0]),
            joint("leg_bl", Some(0), [-15.0, 8.0, -6.0]),
            joint("leg_br", Some(0), [-15.0, -8.0, -6.0]),
            joint("tail", Some(0), [-22.0, 0.0, 4.0]),
        ],
        sockets: vec![BakeSocket {
            name: "mouth".into(),
            joint: 2,
            rotation: [0.0, 0.0, 0.0, 1.0],
            translation: [6.0, 0.0, 0.0],
        }],
        hit_boxes: vec![
            BakeHitBox {
                tag: 10,
                joint: 0,
                center: [0.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                half_extents: [24.0, 10.0, 10.0],
            },
            BakeHitBox {
                tag: 11,
                joint: 2,
                center: [3.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                half_extents: [6.0, 4.0, 3.0],
            },
        ],
    }
}

/// base(0) -> yaw(1) -> pitch(2) -> barrel(3). No legs, no torso.
pub fn turret() -> BakeRig {
    BakeRig {
        joints: vec![
            joint("base", None, [0.0, 0.0, 0.0]),
            joint("yaw", Some(0), [0.0, 0.0, 16.0]),
            joint("pitch", Some(1), [0.0, 0.0, 6.0]),
            joint("barrel", Some(2), [12.0, 0.0, 0.0]),
        ],
        sockets: vec![BakeSocket {
            name: "muzzle".into(),
            joint: 3,
            rotation: [0.0, 0.0, 0.0, 1.0],
            translation: [14.0, 0.0, 0.0],
        }],
        hit_boxes: vec![BakeHitBox {
            tag: 20,
            joint: 1,
            center: [0.0, 0.0, 3.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            half_extents: [8.0, 8.0, 6.0],
        }],
    }
}

/// A looping clip that yaws `joints` from 0 to `deg` and back over
/// `frames` frames at `rate_hz`.
pub fn yaw_clip(
    name: &str,
    joints: &[u8],
    deg: f64,
    frames: u16,
    rate_hz: u16,
    kind: ClipKind,
) -> BakeClip {
    let frames_v = (0..frames)
        .map(|f| {
            let t = f as f64 / frames as f64;
            let angle = deg * (1.0 - (2.0 * t - 1.0).abs());
            joints
                .iter()
                .map(|_| JointTransform {
                    rotation: yaw_quat(angle),
                    ..JointTransform::IDENTITY
                })
                .collect()
        })
        .collect();
    BakeClip {
        name: name.into(),
        rate_hz,
        looping: true,
        kind,
        joints: mask(joints),
        markers: vec![
            BakeMarker { id: 1, frame: 0 },
            BakeMarker {
                id: 2,
                frame: frames / 2,
            },
        ],
        frames: frames_v,
    }
}

pub fn clip_set(rig_fingerprint: u64, clips: Vec<BakeClip>) -> BakeClipSet {
    BakeClipSet {
        rig_fingerprint,
        clips,
    }
}
