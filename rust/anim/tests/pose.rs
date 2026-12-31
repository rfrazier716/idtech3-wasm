//! Layer 2 evaluation: each rule in the `anim::pose` docs over the
//! fixture rigs.
//!
//! Scaffold: every case is a fill point.

mod common;

// ---- Basics ----

#[test]
#[ignore = "fill: Pose::for_rig and evaluation with no layers give the rest pose, model space resolved"]
fn no_layers_is_rest_pose() {}

#[test]
#[ignore = "fill: one full-weight override layer on frame boundaries reproduces baked frames bitwise"]
fn single_layer_reproduces_frames() {}

#[test]
#[ignore = "fill: between frames rotation is quat_nlerp (shorter arc), translation and scale lerp, fraction from integer ticks"]
fn interpolates_between_frames() {}

// ---- Time ----

#[test]
#[ignore = "fill: looping clip's last frame interpolates into frame 0; non-looping clamps at the last frame"]
fn looping_and_clamping() {}

#[test]
#[ignore = "fill: time before start_ms holds frame 0 (last frame for negative speed)"]
fn before_start_holds() {}

#[test]
#[ignore = "fill: speed 1500 reaches frames 1.5x sooner; 0 holds frame 0; negative plays backward"]
fn speed_permille() {}

#[test]
#[ignore = "fill: start_ms near i32::MAX with time wrapped past it evaluates as the small elapsed time"]
fn wrapping_game_time() {}

#[test]
#[ignore = "fill: elapsed of days at MAX_RATE_HZ and MAX_SPEED_PERMILLE does not overflow and equals the reduced position"]
fn long_uptime_positions_exact() {}

// ---- Crossfades ----

#[test]
#[ignore = "fill: crossfade alpha is linear in game time over blend_ms; blend_ms 0 is no fade; after blend prev is ignored"]
fn crossfade_alpha_in_game_time() {}

#[test]
#[ignore = "fill: a joint only one clip animates takes the pose below on the other side during the fade"]
fn crossfade_unanimated_joint_uses_pose_below() {}

#[test]
#[ignore = "fill: crossfading additive with override is Err(MixedCrossfade) naming the layer"]
fn mixed_crossfade_is_error() {}

// ---- Layers ----

#[test]
#[ignore = "fill: a mask limits the layer to its joints (subtree_mask of the biped chest)"]
fn mask_limits_layer() {}

#[test]
#[ignore = "fill: layers apply bottom to top: swapping two overlapping override layers changes the result"]
fn layer_order_bottom_to_top() {}

#[test]
#[ignore = "fill: weight 0 leaves the pose below bitwise; weight 0.5 blends halfway"]
fn layer_weight() {}

#[test]
#[ignore = "fill: additive from rest on top of a base layer adds its delta; weight 0 is identity bitwise"]
fn additive_from_rest() {}

#[test]
#[ignore = "fill: additive from first frame is identity at frame 0 and adds the frame's motion later"]
fn additive_from_first_frame() {}

#[test]
#[ignore = "fill: quadruped full-body plus head layer and turret yaw plus pitch additive evaluate with no humanoid assumptions"]
fn non_humanoid_rigs() {}

// ---- Errors and allocation ----

#[test]
#[ignore = "fill: weight NaN or outside [0,1], speed beyond MAX_SPEED_PERMILLE, unknown clip: Err with layer index, pose untouched bitwise"]
fn invalid_layers_leave_pose_untouched() {}

#[test]
#[ignore = "fill: a pose sized for another rig, or a clip set for another rig, is Err"]
fn rig_mismatches_are_errors() {}

#[test]
#[ignore = "fill: evaluating into a sized pose leaves its Vec capacities and pointers unchanged (no allocation)"]
fn evaluation_does_not_allocate() {}

// ---- Composition with procedural motion ----

#[test]
#[ignore = "fill: a local edit between evaluate_local and resolve_model (swing-damped yaw on the biped spine) moves every descendant"]
fn local_edits_propagate_to_children() {}

#[test]
#[ignore = "fill: JointTransform::then matches to_matrix composition via mat3x4_mul within bound"]
fn then_matches_matrix_composition() {}
