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

/// A rotation of `deg` degrees about `+z`, through the leaf's
/// deterministic trig so the fixture bits are the same on native and
/// wasm (the wasm digest check includes this file; leaf trig accuracy
/// is swept in deterministic-math's own tests).
pub fn yaw_quat(deg: f64) -> [f32; 4] {
    let half = deterministic_math::deg_to_rad(deg as f32) * 0.5;
    let (sin, cos) = deterministic_math::sin_cos(half);
    [0.0, 0.0, sin, cos]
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

/// Sets every bind to the rest pose resolved to model space, so the
/// palette is the identity at rest.
pub fn bind_is_rest_model(rig: &mut BakeRig) {
    let mut model: Vec<JointTransform> = Vec::new();
    for joint in &rig.joints {
        let m = match joint.parent {
            None => joint.rest,
            Some(parent) => joint.rest.then(&model[parent as usize]),
        };
        model.push(m);
    }
    for (joint, m) in rig.joints.iter_mut().zip(model) {
        joint.bind = m;
    }
}

pub fn load_rig(mut bake: BakeRig) -> (Vec<u8>, anim::Rig) {
    bind_is_rest_model(&mut bake);
    let bytes = bake.encode().expect("fixture rig encodes");
    let rig = anim::Rig::load(&bytes).expect("fixture rig loads");
    (bytes, rig)
}

pub fn load_clips(rig: &anim::Rig, clips: Vec<BakeClip>) -> (Vec<u8>, anim::ClipSet) {
    let bytes = clip_set(rig.fingerprint(), clips)
        .encode(rig.joint_count())
        .expect("fixture clips encode");
    let set = anim::ClipSet::load(&bytes, rig).expect("fixture clips load");
    (bytes, set)
}

/// The biped with a run clip (legs), a torso clip, and an additive
/// aim clip, as the determinism and consumer cases share them.
pub fn biped_world() -> (anim::Rig, anim::ClipSet) {
    let (_, rig) = load_rig(biped());
    let (_, clips) = load_clips(
        &rig,
        vec![
            yaw_clip("run", &[5, 6, 7, 8], 40.0, 12, 20, ClipKind::Override),
            yaw_clip("torso", &[1, 2, 3, 4], -30.0, 10, 15, ClipKind::Override),
            yaw_clip(
                "aim",
                &[2, 3],
                15.0,
                8,
                30,
                ClipKind::AdditiveFromFirstFrame,
            ),
        ],
    );
    (rig, clips)
}

pub fn quadruped_world() -> (anim::Rig, anim::ClipSet) {
    let (_, rig) = load_rig(quadruped());
    let (_, clips) = load_clips(
        &rig,
        vec![
            yaw_clip("gallop", &[3, 4, 5, 6, 7], 25.0, 10, 20, ClipKind::Override),
            yaw_clip("look", &[1, 2], 35.0, 8, 15, ClipKind::Override),
            yaw_clip("breath", &[0], 4.0, 16, 10, ClipKind::AdditiveFromRest),
        ],
    );
    (rig, clips)
}

pub fn turret_world() -> (anim::Rig, anim::ClipSet) {
    let (_, rig) = load_rig(turret());
    let (_, clips) = load_clips(
        &rig,
        vec![
            yaw_clip("scan", &[1], 80.0, 16, 10, ClipKind::Override),
            yaw_clip("nod", &[2, 3], 12.0, 8, 20, ClipKind::AdditiveFromRest),
        ],
    );
    (rig, clips)
}

/// FNV-1a over output bits, the leaf's digest shape.
pub struct Digest(pub u64);

impl Digest {
    pub fn new() -> Self {
        Digest(0xcbf2_9ce4_8422_2325)
    }
    pub fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    pub fn f32(&mut self, v: f32) {
        self.bytes(&v.to_bits().to_le_bytes());
    }
    pub fn u16(&mut self, v: u16) {
        self.bytes(&v.to_le_bytes());
    }
    pub fn transform(&mut self, t: &JointTransform) {
        for lane in t.rotation {
            self.f32(lane);
        }
        for lane in t.translation {
            self.f32(lane);
        }
        self.f32(t.scale);
    }
}

/// Layers and times the digest cases evaluate for each fixture rig:
/// every clip as a full-weight layer, then all clips stacked with a
/// crossfade, at irregular times.
pub fn digest_layers(clips: &anim::ClipSet, rig: &anim::Rig) -> Vec<Vec<anim::LayerPlay>> {
    let cursor = |clip: u16, start_ms: i32, speed_permille: i32| anim::ClipCursor {
        clip: anim::ClipId(clip),
        start_ms,
        speed_permille,
    };
    let mut sets: Vec<Vec<anim::LayerPlay>> = (0..clips.len())
        .map(|c| {
            vec![anim::LayerPlay {
                current: cursor(c as u16, 100, 1000),
                prev: None,
                blend_ms: 0,
                mask: rig.all_joints(),
                weight: 1.0,
            }]
        })
        .collect();
    sets.push(
        (0..clips.len())
            .map(|c| anim::LayerPlay {
                current: cursor(c as u16, 500, 1500),
                prev: Some(cursor(c as u16, 0, 1000)),
                blend_ms: 400,
                mask: rig.all_joints(),
                weight: 0.75,
            })
            .collect(),
    );
    sets
}

pub const DIGEST_TIMES: [i32; 8] = [0, 16, 100, 333, 500, 700, 1234, 60_000];

/// Digest of pose locals and model transforms over the fixture table.
pub fn pose_digest() -> u64 {
    let mut d = Digest::new();
    for (rig, clips) in [biped_world(), quadruped_world(), turret_world()] {
        let mut pose = anim::Pose::for_rig(&rig);
        for layers in digest_layers(&clips, &rig) {
            for time in DIGEST_TIMES {
                anim::evaluate_pose(&rig, &clips, &layers, time, &mut pose).unwrap();
                for t in pose.local() {
                    d.transform(t);
                }
                for t in pose.model() {
                    d.transform(t);
                }
            }
        }
    }
    d.0
}

/// Digest of palettes, sockets and hit boxes over the same table.
pub fn outputs_digest() -> u64 {
    let mut d = Digest::new();
    for (rig, clips) in [biped_world(), quadruped_world(), turret_world()] {
        let mut pose = anim::Pose::for_rig(&rig);
        let mut palette = Vec::new();
        let mut boxes = Vec::new();
        for layers in digest_layers(&clips, &rig) {
            for time in DIGEST_TIMES {
                anim::evaluate_pose(&rig, &clips, &layers, time, &mut pose).unwrap();
                anim::compute_palette(&rig, &pose, &mut palette).unwrap();
                for m in &palette {
                    for row in m {
                        for lane in row {
                            d.f32(*lane);
                        }
                    }
                }
                for s in 0..rig.socket_count() {
                    let m = anim::compute_socket(&rig, &pose, anim::SocketId(s as u16)).unwrap();
                    for row in m {
                        for lane in row {
                            d.f32(lane);
                        }
                    }
                }
                let placement = anim::Placement {
                    axis: deterministic_math::angles_to_axis([5.0, 40.0, -10.0]),
                    scale: 1.5,
                };
                anim::compute_hit_boxes(&rig, &pose, &placement, 7, &mut boxes).unwrap();
                for b in &boxes {
                    d.u16(b.tag);
                    for lane in b.center {
                        d.f32(lane);
                    }
                    for row in b.axis {
                        for lane in row {
                            d.f32(lane);
                        }
                    }
                    for lane in b.half_extents {
                        d.f32(lane);
                    }
                }
            }
        }
    }
    d.0
}
