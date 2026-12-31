//! Sockets, palettes and hit boxes from resolved poses, and the
//! model-space and relative-space definitions in `anim::output`.
//!
//! Scaffold: every case is a fill point.

mod common;

#[test]
#[ignore = "fill: with bind = rest resolved, the palette at the rest pose is the identity per joint within bound"]
fn palette_identity_at_bind_pose() {}

#[test]
#[ignore = "fill: palette maps a bind-pose vertex on a joint to that joint's posed position"]
fn palette_skins_vertices() {}

#[test]
#[ignore = "fill: compute_palette clears and refills, reusing capacity; Err leaves out untouched"]
fn palette_reuses_out() {}

#[test]
#[ignore = "fill: socket is model[joint] * offset and follows its joint through a pose change"]
fn socket_follows_joint() {}

#[test]
#[ignore = "fill: unknown socket id and mismatched pose are Err"]
fn socket_errors() {}

#[test]
#[ignore = "fill: mat3x4_axis_origin of a socket gives SceneEntity axis and origin for an attached model"]
fn socket_feeds_scene_entity() {}

#[test]
#[ignore = "fill: hit boxes are relative space: identity placement equals model space, and no entity origin appears"]
fn hit_boxes_relative_space() {}

#[test]
#[ignore = "fill: placement axis rotates centers and axes; placement scale scales centers and half extents"]
fn hit_boxes_follow_placement() {}

#[test]
#[ignore = "fill: joint model scale scales half extents; box axes orthonormal within bound"]
fn hit_box_scale_and_orthonormal_axes() {}

#[test]
#[ignore = "fill: hit boxes follow the pose (head box moves with a head yaw layer); one box per descriptor, rig order, contents stamped"]
fn hit_boxes_follow_pose() {}

#[test]
#[ignore = "fill: non-finite or non-positive placement scale is Err(InvalidPlacement), out untouched"]
fn hit_boxes_reject_bad_placement() {}
