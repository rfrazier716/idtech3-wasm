//! Sockets, palettes and hit boxes from resolved poses, and the
//! model-space and relative-space definitions in `anim::output`.

mod common;

use anim::{
    AnimError, ClipCursor, ClipId, LayerPlay, Placement, Pose, SocketId, compute_hit_boxes,
    compute_palette, compute_socket, evaluate_pose,
};
use common::*;
use deterministic_math::{
    MAT3_IDENTITY, MAT3X4_IDENTITY, angles_to_axis, mat3x4_axis_origin, mat3x4_mul,
    mat3x4_transform_point,
};

fn close(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

fn vec_close(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| close(*x, *y, tol))
}

fn mat_close(a: &[[f32; 4]; 3], b: &[[f32; 4]; 3], tol: f32) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(ra, rb)| ra.iter().zip(rb.iter()).all(|(x, y)| close(*x, *y, tol)))
}

fn torso_layer(rig: &anim::Rig) -> LayerPlay {
    LayerPlay {
        current: ClipCursor {
            clip: ClipId(1),
            start_ms: 0,
            speed_permille: 1000,
        },
        prev: None,
        blend_ms: 0,
        mask: rig.all_joints(),
        weight: 1.0,
    }
}

#[test]
fn palette_identity_at_bind_pose() {
    // Fixture binds are the rest pose resolved, so at rest the palette
    // is the identity per joint.
    for (rig, _clips) in [biped_world(), quadruped_world(), turret_world()] {
        let pose = Pose::for_rig(&rig);
        let mut palette = Vec::new();
        compute_palette(&rig, &pose, &mut palette).unwrap();
        assert_eq!(palette.len(), rig.joint_count());
        for (j, m) in palette.iter().enumerate() {
            assert!(mat_close(m, &MAT3X4_IDENTITY, 1e-5), "joint {j}: {m:?}");
        }
    }
    // A rig whose bind differs from rest: palette at rest is
    // rest_model * inverse_bind, not identity, and at the bind pose
    // (locals edited to reach bind) it is identity again. Here the
    // bind is rest shifted +10 z on the pelvis only.
    let mut bake = biped();
    bind_is_rest_model(&mut bake);
    bake.joints[0].bind.translation[2] += 10.0;
    let bytes = bake.encode().unwrap();
    let rig = anim::Rig::load(&bytes).unwrap();
    let pose = Pose::for_rig(&rig);
    let mut palette = Vec::new();
    compute_palette(&rig, &pose, &mut palette).unwrap();
    assert!(close(palette[0][2][3], -10.0, 1e-5), "{:?}", palette[0]);
}

#[test]
fn palette_skins_vertices() {
    let (rig, clips) = biped_world();
    let mut pose = Pose::for_rig(&rig);
    // A bind-pose vertex at the head joint origin skins to the head's
    // posed model position; a vertex offset from it rotates with the
    // head.
    let head_bind = pose.model()[3].translation;
    evaluate_pose(&rig, &clips, &[torso_layer(&rig)], 250, &mut pose).unwrap();
    let mut palette = Vec::new();
    compute_palette(&rig, &pose, &mut palette).unwrap();
    let skinned = mat3x4_transform_point(palette[3], head_bind);
    assert!(
        vec_close(skinned, pose.model()[3].translation, 1e-4),
        "{skinned:?} vs {:?}",
        pose.model()[3].translation
    );
}

#[test]
fn palette_reuses_out() {
    let (rig, clips) = biped_world();
    let mut pose = Pose::for_rig(&rig);
    let mut palette = Vec::with_capacity(64);
    compute_palette(&rig, &pose, &mut palette).unwrap();
    let ptr = palette.as_ptr();
    let cap = palette.capacity();
    evaluate_pose(&rig, &clips, &[torso_layer(&rig)], 250, &mut pose).unwrap();
    compute_palette(&rig, &pose, &mut palette).unwrap();
    assert_eq!(palette.as_ptr(), ptr);
    assert_eq!(palette.capacity(), cap);
    // Err leaves out untouched.
    let (quad_rig, _) = quadruped_world();
    let before = palette.clone();
    assert_eq!(
        compute_palette(&quad_rig, &pose, &mut palette),
        Err(AnimError::PoseRigMismatch)
    );
    assert_eq!(palette, before);
}

#[test]
fn socket_follows_joint() {
    let (rig, clips) = biped_world();
    let mut pose = Pose::for_rig(&rig);
    let weapon = rig.socket_by_name(b"weapon").unwrap();
    let at_rest = compute_socket(&rig, &pose, weapon).unwrap();
    // Hand model position plus the socket's +4 x offset.
    let hand = pose.model()[4].translation;
    assert!(vec_close(
        [at_rest[0][3], at_rest[1][3], at_rest[2][3]],
        [hand[0] + 4.0, hand[1], hand[2]],
        1e-5
    ));
    evaluate_pose(&rig, &clips, &[torso_layer(&rig)], 250, &mut pose).unwrap();
    let posed = compute_socket(&rig, &pose, weapon).unwrap();
    assert_ne!(posed, at_rest);
    // Socket frame is model[joint] * offset, checked against a manual
    // composition from the pose.
    let manual = mat3x4_mul(
        pose.model()[4].to_matrix(),
        deterministic_math::mat3x4_from_rotation_translation_scale(
            [0.0, 0.0, 0.0, 1.0],
            [4.0, 0.0, 0.0],
            1.0,
        ),
    );
    assert!(mat_close(&posed, &manual, 1e-6));
}

#[test]
fn socket_errors() {
    let (rig, _) = biped_world();
    let (quad_rig, _) = quadruped_world();
    let pose = Pose::for_rig(&rig);
    assert_eq!(
        compute_socket(&rig, &pose, SocketId(99)),
        Err(AnimError::UnknownSocket(SocketId(99)))
    );
    assert_eq!(
        compute_socket(&quad_rig, &pose, SocketId(0)),
        Err(AnimError::PoseRigMismatch)
    );
}

#[test]
fn socket_feeds_scene_entity() {
    let (rig, clips) = biped_world();
    let mut pose = Pose::for_rig(&rig);
    evaluate_pose(&rig, &clips, &[torso_layer(&rig)], 250, &mut pose).unwrap();
    let socket = compute_socket(&rig, &pose, rig.socket_by_name(b"weapon").unwrap()).unwrap();
    let (axis, origin) = mat3x4_axis_origin(socket);
    let entity_origin = [100.0, 200.0, 10.0];
    let entity = contracts::SceneEntity {
        axis,
        origin: [
            entity_origin[0] + origin[0],
            entity_origin[1] + origin[1],
            entity_origin[2] + origin[2],
        ],
        ..contracts::SceneEntity::default()
    };
    // The attached model's local +x point lands where the socket
    // matrix, translated by the entity origin, puts it.
    let via_entity = [
        entity.origin[0] + entity.axis[0][0],
        entity.origin[1] + entity.axis[0][1],
        entity.origin[2] + entity.axis[0][2],
    ];
    let via_socket = mat3x4_transform_point(socket, [1.0, 0.0, 0.0]);
    assert!(vec_close(
        via_entity,
        [
            entity_origin[0] + via_socket[0],
            entity_origin[1] + via_socket[1],
            entity_origin[2] + via_socket[2],
        ],
        1e-4
    ));
}

#[test]
fn hit_boxes_relative_space() {
    let (rig, _) = biped_world();
    let pose = Pose::for_rig(&rig);
    let mut boxes = Vec::new();
    let identity = Placement {
        axis: MAT3_IDENTITY,
        scale: 1.0,
    };
    compute_hit_boxes(&rig, &pose, &identity, 42, &mut boxes).unwrap();
    assert_eq!(boxes.len(), rig.hit_box_count());
    // Head box: head model [0,0,54] plus center [0,0,4].
    assert!(vec_close(boxes[0].center, [0.0, 0.0, 58.0], 1e-5));
    assert_eq!(boxes[0].tag, 1);
    assert_eq!(boxes[0].contents, 42);
    assert_eq!(boxes[0].half_extents, [5.0, 5.0, 5.0]);
    // No entity origin anywhere: relative space is origin-free, so
    // the same pose always gives the same boxes.
    let mut again = Vec::new();
    compute_hit_boxes(&rig, &pose, &identity, 42, &mut again).unwrap();
    assert_eq!(boxes, again);
}

#[test]
fn hit_boxes_follow_placement() {
    let (rig, _) = biped_world();
    let pose = Pose::for_rig(&rig);
    let mut boxes = Vec::new();
    // Yaw 90 degrees and scale 2: head center [0,0,58] -> [0,0,116],
    // chest center [0,0,42] -> [0,0,84]; axes rotate, extents double.
    let placement = Placement {
        axis: angles_to_axis([0.0, 90.0, 0.0]),
        scale: 2.0,
    };
    compute_hit_boxes(&rig, &pose, &placement, 0, &mut boxes).unwrap();
    assert!(vec_close(boxes[0].center, [0.0, 0.0, 116.0], 1e-4));
    assert_eq!(boxes[0].half_extents, [10.0, 10.0, 10.0]);
    // Box x axis now points along world +y.
    assert!(vec_close(boxes[0].axis[0], [0.0, 1.0, 0.0], 1e-5));
    assert!(vec_close(boxes[0].axis[1], [-1.0, 0.0, 0.0], 1e-5));
    // Shin box center model [0,6,6]; yaw90 maps (x,y) -> (-y,x), so
    // [-6,0,6], scaled by 2.
    assert!(vec_close(boxes[2].center, [-12.0, 0.0, 12.0], 1e-4));
}

#[test]
fn hit_box_scale_and_orthonormal_axes() {
    // A rig with a scaled joint: half extents scale by the joint's
    // model scale, axes stay orthonormal.
    let mut bake = turret();
    bake.joints[1].rest.scale = 2.0;
    let (_, rig) = load_rig(bake);
    let pose = Pose::for_rig(&rig);
    let mut boxes = Vec::new();
    let placement = Placement {
        axis: angles_to_axis([10.0, 30.0, -20.0]),
        scale: 1.5,
    };
    compute_hit_boxes(&rig, &pose, &placement, 0, &mut boxes).unwrap();
    // Joint model scale 2, placement 1.5: extents * 3.
    assert!(vec_close(boxes[0].half_extents, [24.0, 24.0, 18.0], 1e-4));
    for row in boxes[0].axis {
        let len = deterministic_math::length(row);
        assert!(close(len, 1.0, 1e-5), "axis row {row:?} len {len}");
    }
    for (a, b) in [(0, 1), (0, 2), (1, 2)] {
        let d = deterministic_math::dot(boxes[0].axis[a], boxes[0].axis[b]);
        assert!(close(d, 0.0, 1e-5), "dot {a} {b} = {d}");
    }
}

#[test]
fn hit_boxes_follow_pose() {
    let (rig, clips) = biped_world();
    let mut pose = Pose::for_rig(&rig);
    let identity = Placement {
        axis: MAT3_IDENTITY,
        scale: 1.0,
    };
    let mut rest_boxes = Vec::new();
    compute_hit_boxes(&rig, &pose, &identity, 7, &mut rest_boxes).unwrap();
    evaluate_pose(&rig, &clips, &[torso_layer(&rig)], 250, &mut pose).unwrap();
    let mut posed_boxes = Vec::new();
    compute_hit_boxes(&rig, &pose, &identity, 7, &mut posed_boxes).unwrap();
    assert_eq!(posed_boxes.len(), rest_boxes.len());
    for (rest, posed) in rest_boxes.iter().zip(posed_boxes.iter()) {
        assert_eq!(rest.tag, posed.tag);
        assert_eq!(rest.joint, posed.joint);
        assert_eq!(posed.contents, 7);
    }
    // Head box moved with the torso yaw; leg boxes did not.
    assert_ne!(posed_boxes[0].center, rest_boxes[0].center);
    assert_eq!(posed_boxes[2].center, rest_boxes[2].center);
}

#[test]
fn hit_boxes_reject_bad_placement() {
    let (rig, _) = biped_world();
    let pose = Pose::for_rig(&rig);
    let mut boxes = vec![anim::HitBox {
        tag: 9,
        joint: anim::JointId(0),
        center: [0.0; 3],
        axis: MAT3_IDENTITY,
        half_extents: [1.0; 3],
        contents: 0,
    }];
    let before = boxes.clone();
    for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        let placement = Placement {
            axis: MAT3_IDENTITY,
            scale,
        };
        assert_eq!(
            compute_hit_boxes(&rig, &pose, &placement, 0, &mut boxes),
            Err(AnimError::InvalidPlacement)
        );
        assert_eq!(boxes, before);
    }
}
