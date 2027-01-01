//! Layer 2 evaluation: each rule in the `anim::pose` docs over the
//! fixture rigs.

mod common;

use anim::bake::BakeClip;
use anim::{
    AnimError, ClipCursor, ClipId, ClipKind, JointId, JointTransform, LayerMask, LayerPlay, Pose,
    evaluate_local, evaluate_pose, resolve_model,
};
use common::*;

fn cursor(clip: u16, start_ms: i32, speed_permille: i32) -> ClipCursor {
    ClipCursor {
        clip: ClipId(clip),
        start_ms,
        speed_permille,
    }
}

fn layer(current: ClipCursor, mask: LayerMask) -> LayerPlay {
    LayerPlay {
        current,
        prev: None,
        blend_ms: 0,
        mask,
        weight: 1.0,
    }
}

fn close(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

fn transform_close(a: &JointTransform, b: &JointTransform, tol: f32) -> bool {
    a.rotation
        .iter()
        .zip(b.rotation.iter())
        .all(|(x, y)| close(*x, *y, tol))
        && a.translation
            .iter()
            .zip(b.translation.iter())
            .all(|(x, y)| close(*x, *y, tol))
        && close(a.scale, b.scale, tol)
}

/// A one-joint clip with explicit frames, for exact frame checks.
fn explicit_clip(
    name: &str,
    joint: u8,
    frames: Vec<JointTransform>,
    rate_hz: u16,
    looping: bool,
    kind: ClipKind,
) -> BakeClip {
    BakeClip {
        name: name.into(),
        rate_hz,
        looping,
        kind,
        joints: mask(&[joint]),
        markers: vec![],
        frames: frames.into_iter().map(|t| vec![t]).collect(),
    }
}

fn yaw(deg: f64, translation: [f32; 3], scale: f32) -> JointTransform {
    JointTransform {
        rotation: yaw_quat(deg),
        translation,
        scale,
    }
}

// ---- Basics ----

#[test]
fn no_layers_is_rest_pose() {
    let (rig, clips) = biped_world();
    let mut pose = Pose::for_rig(&rig);
    let rest_local: Vec<JointTransform> = pose.local().to_vec();
    let rest_model: Vec<JointTransform> = pose.model().to_vec();
    // Model space resolved: head is pelvis+spine+chest+head heights.
    assert_eq!(pose.model()[3].translation, [0.0, 0.0, 54.0]);
    evaluate_pose(&rig, &clips, &[], 12345, &mut pose).unwrap();
    assert_eq!(pose.local(), rest_local.as_slice());
    assert_eq!(pose.model(), rest_model.as_slice());
}

#[test]
fn single_layer_reproduces_frames() {
    let (_, rig) = load_rig(biped());
    let frames: Vec<JointTransform> = (0..4)
        .map(|f| yaw(f as f64 * 20.0, [f as f32, 0.0, 10.0], 1.0 + f as f32 * 0.1))
        .collect();
    let (_, clips) = load_clips(
        &rig,
        vec![explicit_clip(
            "chest",
            2,
            frames.clone(),
            10,
            true,
            ClipKind::Override,
        )],
    );
    let mut pose = Pose::for_rig(&rig);
    for (f, want) in frames.iter().enumerate() {
        let play = layer(cursor(0, 0, 1000), rig.all_joints());
        evaluate_pose(&rig, &clips, &[play], f as i32 * 100, &mut pose).unwrap();
        assert_eq!(pose.local()[2], *want, "frame {f} bitwise");
        // Unanimated joints stay at rest.
        assert_eq!(pose.local()[0], rig.rest(JointId(0)).unwrap());
    }
}

#[test]
fn interpolates_between_frames() {
    let (_, rig) = load_rig(biped());
    let frames = vec![
        yaw(0.0, [0.0, 0.0, 10.0], 1.0),
        yaw(90.0, [10.0, 0.0, 10.0], 2.0),
    ];
    let (_, clips) = load_clips(
        &rig,
        vec![explicit_clip(
            "chest",
            2,
            frames,
            10,
            false,
            ClipKind::Override,
        )],
    );
    let mut pose = Pose::for_rig(&rig);
    let play = layer(cursor(0, 0, 1000), rig.all_joints());
    // Halfway between frames at 50 ms (10 Hz): 45 degrees, x=5, s=1.5.
    evaluate_pose(&rig, &clips, &[play], 50, &mut pose).unwrap();
    let want = yaw(45.0, [5.0, 0.0, 10.0], 1.5);
    assert!(
        transform_close(&pose.local()[2], &want, 1e-6),
        "{:?} vs {want:?}",
        pose.local()[2]
    );
    // Shorter arc: interpolating 350 -> 10 degrees passes through 0,
    // not 180.
    let frames = vec![yaw(350.0, [0.0; 3], 1.0), yaw(10.0, [0.0; 3], 1.0)];
    let (_, clips) = load_clips(
        &rig,
        vec![explicit_clip(
            "chest",
            2,
            frames,
            10,
            false,
            ClipKind::Override,
        )],
    );
    evaluate_pose(&rig, &clips, &[play], 50, &mut pose).unwrap();
    assert!(transform_close(
        &pose.local()[2],
        &yaw(360.0, [0.0; 3], 1.0),
        1e-6
    ));
}

// ---- Time ----

#[test]
fn looping_and_clamping() {
    let (_, rig) = load_rig(biped());
    let frames: Vec<JointTransform> = (0..4)
        .map(|f| yaw(f as f64 * 30.0, [0.0; 3], 1.0))
        .collect();
    let mut pose = Pose::for_rig(&rig);
    let play = layer(cursor(0, 0, 1000), rig.all_joints());
    // Looping: at 350 ms, halfway from frame 3 (90 deg) into frame 0.
    let (_, clips) = load_clips(
        &rig,
        vec![explicit_clip(
            "c",
            2,
            frames.clone(),
            10,
            true,
            ClipKind::Override,
        )],
    );
    evaluate_pose(&rig, &clips, &[play], 350, &mut pose).unwrap();
    assert!(transform_close(
        &pose.local()[2],
        &yaw(45.0, [0.0; 3], 1.0),
        1e-6
    ));
    // At 400 ms it wraps to frame 0 exactly.
    evaluate_pose(&rig, &clips, &[play], 400, &mut pose).unwrap();
    assert_eq!(pose.local()[2], frames[0]);
    // Non-looping clamps at the last frame forever.
    let (_, clips) = load_clips(
        &rig,
        vec![explicit_clip(
            "c",
            2,
            frames.clone(),
            10,
            false,
            ClipKind::Override,
        )],
    );
    for t in [300, 350, 10_000] {
        evaluate_pose(&rig, &clips, &[play], t, &mut pose).unwrap();
        assert_eq!(pose.local()[2], frames[3], "t={t}");
    }
}

#[test]
fn before_start_holds() {
    let (_, rig) = load_rig(biped());
    let frames: Vec<JointTransform> = (0..4)
        .map(|f| yaw(f as f64 * 30.0, [0.0; 3], 1.0))
        .collect();
    let (_, clips) = load_clips(
        &rig,
        vec![explicit_clip(
            "c",
            2,
            frames.clone(),
            10,
            true,
            ClipKind::Override,
        )],
    );
    let mut pose = Pose::for_rig(&rig);
    let play = layer(cursor(0, 1000, 1000), rig.all_joints());
    evaluate_pose(&rig, &clips, &[play], 500, &mut pose).unwrap();
    assert_eq!(pose.local()[2], frames[0]);
    let reverse = layer(cursor(0, 1000, -1000), rig.all_joints());
    evaluate_pose(&rig, &clips, &[reverse], 500, &mut pose).unwrap();
    assert_eq!(pose.local()[2], frames[3]);
}

#[test]
fn speed_permille() {
    let (_, rig) = load_rig(biped());
    let frames: Vec<JointTransform> = (0..10)
        .map(|f| yaw(f as f64 * 10.0, [0.0; 3], 1.0))
        .collect();
    let (_, clips) = load_clips(
        &rig,
        vec![explicit_clip(
            "c",
            2,
            frames.clone(),
            10,
            true,
            ClipKind::Override,
        )],
    );
    let mut pose = Pose::for_rig(&rig);
    // 1500 permille at 200 ms is frame 3, like 1000 at 300 ms.
    let fast = layer(cursor(0, 0, 1500), rig.all_joints());
    evaluate_pose(&rig, &clips, &[fast], 200, &mut pose).unwrap();
    assert_eq!(pose.local()[2], frames[3]);
    // Speed 0 holds frame 0.
    let held = layer(cursor(0, 0, 0), rig.all_joints());
    evaluate_pose(&rig, &clips, &[held], 9999, &mut pose).unwrap();
    assert_eq!(pose.local()[2], frames[0]);
    // Negative plays backward from the last frame.
    let reverse = layer(cursor(0, 0, -1000), rig.all_joints());
    evaluate_pose(&rig, &clips, &[reverse], 0, &mut pose).unwrap();
    assert_eq!(pose.local()[2], frames[9]);
    evaluate_pose(&rig, &clips, &[reverse], 200, &mut pose).unwrap();
    assert_eq!(pose.local()[2], frames[7]);
}

#[test]
fn wrapping_game_time() {
    let (rig, clips) = biped_world();
    let mut pose = Pose::for_rig(&rig);
    let start = i32::MAX - 100;
    let play = layer(cursor(0, start, 1000), rig.all_joints());
    evaluate_pose(&rig, &clips, &[play], start.wrapping_add(250), &mut pose).unwrap();
    let wrapped = pose.local().to_vec();
    let play = layer(cursor(0, 0, 1000), rig.all_joints());
    evaluate_pose(&rig, &clips, &[play], 250, &mut pose).unwrap();
    assert_eq!(pose.local(), wrapped.as_slice());
}

#[test]
fn long_uptime_positions_exact() {
    // Twenty days at the maximum rate and speed: the tick product is
    // near the i64 bound the limits were chosen for, and the reduced
    // position equals the same position reached in one loop period.
    let (_, rig) = load_rig(biped());
    let frames: Vec<JointTransform> = (0..7)
        .map(|f| yaw(f as f64 * 15.0, [0.0; 3], 1.0))
        .collect();
    let (_, clips) = load_clips(
        &rig,
        vec![explicit_clip(
            "c",
            2,
            frames,
            anim::format::MAX_RATE_HZ as u16,
            true,
            ClipKind::Override,
        )],
    );
    let mut pose = Pose::for_rig(&rig);
    let play = layer(cursor(0, 0, anim::MAX_SPEED_PERMILLE), rig.all_joints());
    let twenty_days_ms: i64 = 20 * 24 * 3600 * 1000;
    evaluate_pose(&rig, &clips, &[play], twenty_days_ms as i32, &mut pose).unwrap();
    let long = pose.local().to_vec();
    // Loop period in ms: 7 frames at 1000 Hz and 100x speed is
    // 7 / (1000 * 100) seconds = 0.07 ms; positions repeat every
    // 7 ms of game time at this rate/speed (7000 ticks... in tick
    // units the period divides 7_000_000 and one ms is 100_000_000
    // ticks, so 7 ms is a whole number of periods).
    evaluate_pose(
        &rig,
        &clips,
        &[play],
        (twenty_days_ms % 7) as i32,
        &mut pose,
    )
    .unwrap();
    assert_eq!(pose.local(), long.as_slice());
}

// ---- Crossfades ----

#[test]
fn crossfade_alpha_in_game_time() {
    let (_, rig) = load_rig(biped());
    let a = vec![yaw(0.0, [0.0; 3], 1.0); 4];
    let b = vec![yaw(90.0, [0.0; 3], 1.0); 4];
    let (_, clips) = load_clips(
        &rig,
        vec![
            explicit_clip("a", 2, a, 10, true, ClipKind::Override),
            explicit_clip("b", 2, b, 10, true, ClipKind::Override),
        ],
    );
    let mut pose = Pose::for_rig(&rig);
    let fading = LayerPlay {
        current: cursor(1, 1000, 1000),
        prev: Some(cursor(0, 0, 1000)),
        blend_ms: 200,
        mask: rig.all_joints(),
        weight: 1.0,
    };
    // Alpha 0 at fade start, 0.5 halfway, prev ignored after.
    evaluate_pose(&rig, &clips, &[fading], 1000, &mut pose).unwrap();
    assert!(transform_close(
        &pose.local()[2],
        &yaw(0.0, [0.0; 3], 1.0),
        1e-6
    ));
    evaluate_pose(&rig, &clips, &[fading], 1100, &mut pose).unwrap();
    assert!(transform_close(
        &pose.local()[2],
        &yaw(45.0, [0.0; 3], 1.0),
        1e-6
    ));
    evaluate_pose(&rig, &clips, &[fading], 1200, &mut pose).unwrap();
    assert!(transform_close(
        &pose.local()[2],
        &yaw(90.0, [0.0; 3], 1.0),
        1e-6
    ));
    // blend_ms 0 is no fade even with prev set.
    let no_fade = LayerPlay {
        blend_ms: 0,
        ..fading
    };
    evaluate_pose(&rig, &clips, &[no_fade], 1000, &mut pose).unwrap();
    assert!(transform_close(
        &pose.local()[2],
        &yaw(90.0, [0.0; 3], 1.0),
        1e-6
    ));
}

#[test]
fn crossfade_unanimated_joint_uses_pose_below() {
    let (_, rig) = load_rig(biped());
    // Prev animates chest only, current animates head only; during the
    // fade each joint blends toward/from the pose below (rest).
    let (_, clips) = load_clips(
        &rig,
        vec![
            explicit_clip(
                "a",
                2,
                vec![yaw(90.0, [0.0; 3], 1.0); 4],
                10,
                true,
                ClipKind::Override,
            ),
            explicit_clip(
                "b",
                3,
                vec![yaw(90.0, [0.0; 3], 1.0); 4],
                10,
                true,
                ClipKind::Override,
            ),
        ],
    );
    let mut pose = Pose::for_rig(&rig);
    let fading = LayerPlay {
        current: cursor(1, 1000, 1000),
        prev: Some(cursor(0, 0, 1000)),
        blend_ms: 200,
        mask: rig.all_joints(),
        weight: 1.0,
    };
    evaluate_pose(&rig, &clips, &[fading], 1100, &mut pose).unwrap();
    // Chest: halfway from prev's sample (90 degrees, zero
    // translation) back to the pose below (rest).
    let chest = pose.local()[2];
    assert!(transform_close(
        &chest,
        &yaw(45.0, [0.0, 0.0, 5.0], 1.0),
        1e-6
    ));
    // Head: halfway from rest to current's 90.
    let head = pose.local()[3];
    assert!(transform_close(
        &head,
        &yaw(45.0, [0.0, 0.0, 6.0], 1.0),
        1e-6
    ));
}

#[test]
fn mixed_crossfade_is_error() {
    let (rig, clips) = biped_world();
    let mut pose = Pose::for_rig(&rig);
    let before = pose.local().to_vec();
    // Clip 0 is override, clip 2 is additive.
    let mixed = LayerPlay {
        current: cursor(2, 1000, 1000),
        prev: Some(cursor(0, 0, 1000)),
        blend_ms: 200,
        mask: rig.all_joints(),
        weight: 1.0,
    };
    assert_eq!(
        evaluate_pose(&rig, &clips, &[mixed], 1100, &mut pose),
        Err(AnimError::MixedCrossfade { layer: 0 })
    );
    assert_eq!(pose.local(), before.as_slice());
}

// ---- Layers ----

#[test]
fn mask_limits_layer() {
    let (rig, clips) = biped_world();
    let mut pose = Pose::for_rig(&rig);
    let chest_subtree = rig.subtree_mask(JointId(2)).unwrap();
    let play = layer(cursor(1, 0, 1000), chest_subtree);
    evaluate_pose(&rig, &clips, &[play], 250, &mut pose).unwrap();
    // Legs untouched, torso moved.
    assert_eq!(pose.local()[5], rig.rest(JointId(5)).unwrap());
    assert_ne!(pose.local()[2], rig.rest(JointId(2)).unwrap());
}

#[test]
fn layer_order_bottom_to_top() {
    let (_, rig) = load_rig(biped());
    let (_, clips) = load_clips(
        &rig,
        vec![
            explicit_clip(
                "a",
                2,
                vec![yaw(30.0, [0.0; 3], 1.0); 2],
                10,
                true,
                ClipKind::Override,
            ),
            explicit_clip(
                "b",
                2,
                vec![yaw(60.0, [0.0; 3], 1.0); 2],
                10,
                true,
                ClipKind::Override,
            ),
        ],
    );
    let mut pose = Pose::for_rig(&rig);
    let a = layer(cursor(0, 0, 1000), rig.all_joints());
    let b = layer(cursor(1, 0, 1000), rig.all_joints());
    evaluate_pose(&rig, &clips, &[a, b], 0, &mut pose).unwrap();
    assert!(transform_close(
        &pose.local()[2],
        &yaw(60.0, [0.0; 3], 1.0),
        1e-6
    ));
    evaluate_pose(&rig, &clips, &[b, a], 0, &mut pose).unwrap();
    assert!(transform_close(
        &pose.local()[2],
        &yaw(30.0, [0.0; 3], 1.0),
        1e-6
    ));
}

#[test]
fn layer_weight() {
    let (_, rig) = load_rig(biped());
    let (_, clips) = load_clips(
        &rig,
        vec![explicit_clip(
            "a",
            2,
            vec![yaw(90.0, [10.0, 0.0, 10.0], 2.0); 2],
            10,
            true,
            ClipKind::Override,
        )],
    );
    let mut pose = Pose::for_rig(&rig);
    let rest = pose.local().to_vec();
    let zero = LayerPlay {
        weight: 0.0,
        ..layer(cursor(0, 0, 1000), rig.all_joints())
    };
    evaluate_pose(&rig, &clips, &[zero], 0, &mut pose).unwrap();
    assert_eq!(pose.local(), rest.as_slice(), "weight 0 bitwise");
    let half = LayerPlay {
        weight: 0.5,
        ..zero
    };
    evaluate_pose(&rig, &clips, &[half], 0, &mut pose).unwrap();
    // Halfway from rest (identity, [0,0,10], 1) to the sample.
    assert!(transform_close(
        &pose.local()[2],
        &yaw(45.0, [5.0, 0.0, 10.0], 1.5),
        1e-6
    ));
}

#[test]
fn additive_from_rest() {
    let (rig, clips) = quadruped_world();
    let mut pose = Pose::for_rig(&rig);
    let gallop = layer(cursor(0, 0, 1000), rig.all_joints());
    evaluate_pose(&rig, &clips, &[gallop], 250, &mut pose).unwrap();
    let base = pose.local().to_vec();
    // Breath (additive from rest, body only) at weight 0 is identity.
    let breath_zero = LayerPlay {
        weight: 0.0,
        ..layer(cursor(2, 0, 1000), rig.all_joints())
    };
    evaluate_pose(&rig, &clips, &[gallop, breath_zero], 250, &mut pose).unwrap();
    assert_eq!(pose.local(), base.as_slice());
    // At full weight the body gains the breath delta; legs unchanged
    // from the gallop-only pose.
    let breath = layer(cursor(2, 0, 1000), rig.all_joints());
    evaluate_pose(&rig, &clips, &[gallop, breath], 250, &mut pose).unwrap();
    assert_ne!(pose.local()[0].rotation, base[0].rotation);
    assert_eq!(pose.local()[3], base[3]);
}

#[test]
fn additive_from_first_frame() {
    let (rig, clips) = biped_world();
    let mut pose = Pose::for_rig(&rig);
    let aim = layer(cursor(2, 0, 1000), rig.all_joints());
    // Frame 0 is the reference: identity delta, rest pose bitwise-ish
    // (rotation composed with a near-identity delta).
    evaluate_pose(&rig, &clips, &[aim], 0, &mut pose).unwrap();
    assert!(transform_close(
        &pose.local()[2],
        &rig.rest(JointId(2)).unwrap(),
        1e-6
    ));
    // Later frames add the motion.
    evaluate_pose(&rig, &clips, &[aim], 133, &mut pose).unwrap();
    assert_ne!(
        pose.local()[2].rotation,
        rig.rest(JointId(2)).unwrap().rotation
    );
}

#[test]
fn non_humanoid_rigs() {
    // Quadruped: full-body gallop plus a head layer on top.
    let (rig, clips) = quadruped_world();
    let mut pose = Pose::for_rig(&rig);
    let gallop = layer(cursor(0, 0, 1000), rig.all_joints());
    let look = layer(cursor(1, 0, 1000), rig.subtree_mask(JointId(1)).unwrap());
    evaluate_pose(&rig, &clips, &[gallop, look], 300, &mut pose).unwrap();
    assert_ne!(pose.local()[2], rig.rest(JointId(2)).unwrap());
    assert_ne!(pose.local()[3], rig.rest(JointId(3)).unwrap());
    // Turret: yaw override plus pitch additive.
    let (rig, clips) = turret_world();
    let mut pose = Pose::for_rig(&rig);
    let scan = layer(cursor(0, 0, 1000), rig.all_joints());
    let nod = layer(cursor(1, 0, 1000), rig.all_joints());
    evaluate_pose(&rig, &clips, &[scan, nod], 300, &mut pose).unwrap();
    assert_ne!(
        pose.local()[1].rotation,
        rig.rest(JointId(1)).unwrap().rotation
    );
    assert_ne!(
        pose.local()[2].rotation,
        rig.rest(JointId(2)).unwrap().rotation
    );
    // The barrel follows the pitch joint in model space.
    assert_ne!(pose.model()[3].translation, [12.0, 0.0, 22.0]);
}

// ---- Errors and allocation ----

#[test]
fn invalid_layers_leave_pose_untouched() {
    let (rig, clips) = biped_world();
    let mut pose = Pose::for_rig(&rig);
    let good = layer(cursor(0, 0, 1000), rig.all_joints());
    evaluate_pose(&rig, &clips, &[good], 100, &mut pose).unwrap();
    let before_local = pose.local().to_vec();
    let before_model = pose.model().to_vec();
    for (bad, want) in [
        (
            LayerPlay {
                weight: f32::NAN,
                ..good
            },
            AnimError::InvalidWeight { layer: 1 },
        ),
        (
            LayerPlay {
                weight: 1.5,
                ..good
            },
            AnimError::InvalidWeight { layer: 1 },
        ),
        (
            LayerPlay {
                weight: -0.1,
                ..good
            },
            AnimError::InvalidWeight { layer: 1 },
        ),
        (
            layer(cursor(0, 0, anim::MAX_SPEED_PERMILLE + 1), rig.all_joints()),
            AnimError::InvalidSpeed { layer: 1 },
        ),
        (
            layer(cursor(99, 0, 1000), rig.all_joints()),
            AnimError::UnknownClip(ClipId(99)),
        ),
    ] {
        assert_eq!(
            evaluate_pose(&rig, &clips, &[good, bad], 200, &mut pose),
            Err(want)
        );
        assert_eq!(pose.local(), before_local.as_slice());
        assert_eq!(pose.model(), before_model.as_slice());
    }
}

#[test]
fn rig_mismatches_are_errors() {
    let (rig, clips) = biped_world();
    let (quad_rig, quad_clips) = quadruped_world();
    let mut pose = Pose::for_rig(&rig);
    assert_eq!(
        evaluate_pose(&quad_rig, &quad_clips, &[], 0, &mut pose),
        Err(AnimError::PoseRigMismatch)
    );
    assert_eq!(
        evaluate_pose(&rig, &quad_clips, &[], 0, &mut pose),
        Err(AnimError::RigMismatch {
            expected: rig.fingerprint(),
            found: quad_rig.fingerprint(),
        })
    );
    assert_eq!(
        resolve_model(&quad_rig, &mut pose),
        Err(AnimError::PoseRigMismatch)
    );
    let _ = clips;
}

#[test]
fn evaluation_does_not_allocate() {
    let (rig, clips) = biped_world();
    let mut pose = Pose::for_rig(&rig);
    let layers = [
        layer(cursor(0, 0, 1000), rig.all_joints()),
        layer(cursor(2, 0, 1000), rig.all_joints()),
    ];
    evaluate_pose(&rig, &clips, &layers, 100, &mut pose).unwrap();
    let local_ptr = pose.local().as_ptr();
    let model_ptr = pose.model().as_ptr();
    for t in [200, 300, 400] {
        evaluate_pose(&rig, &clips, &layers, t, &mut pose).unwrap();
        assert_eq!(pose.local().as_ptr(), local_ptr);
        assert_eq!(pose.model().as_ptr(), model_ptr);
    }
}

// ---- Composition with procedural motion ----

#[test]
fn local_edits_propagate_to_children() {
    let (rig, clips) = biped_world();
    let mut pose = Pose::for_rig(&rig);
    evaluate_local(&rig, &clips, &[], 250, &mut pose).unwrap();
    resolve_model(&rig, &mut pose).unwrap();
    let hand_before = pose.model()[4].translation;
    let pelvis_before = pose.model()[0].translation;
    // Procedural swing-damped yaw on the spine between the stages.
    let swing = anim::SwingAngle {
        angle_deg: 40.0,
        swinging: false,
    };
    pose.local_mut()[1].rotation = deterministic_math::quat_from_axis_angle(
        [0.0, 0.0, 1.0],
        deterministic_math::deg_to_rad(swing.angle_deg),
    );
    resolve_model(&rig, &mut pose).unwrap();
    assert_ne!(pose.model()[4].translation, hand_before);
    assert_eq!(pose.model()[0].translation, pelvis_before);
}

#[test]
fn then_matches_matrix_composition() {
    let mut state = 0x1234_5678_9abc_def0u64;
    let mut rand = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 11) % 20001) as f32 / 1000.0 - 10.0
    };
    for _ in 0..1000 {
        let axis = deterministic_math::normalize([rand(), rand(), rand()]).0;
        let parent = JointTransform {
            rotation: deterministic_math::quat_from_axis_angle(axis, rand() * 0.3),
            translation: [rand(), rand(), rand()],
            scale: 0.5 + (rand() + 10.0) / 10.0,
        };
        let axis = deterministic_math::normalize([rand(), rand(), rand()]).0;
        let child = JointTransform {
            rotation: deterministic_math::quat_from_axis_angle(axis, rand() * 0.3),
            translation: [rand(), rand(), rand()],
            scale: 0.5 + (rand() + 10.0) / 10.0,
        };
        let composed = child.then(&parent);
        let via_matrix = deterministic_math::mat3x4_mul(parent.to_matrix(), child.to_matrix());
        let point = [rand(), rand(), rand()];
        let a = deterministic_math::mat3x4_transform_point(composed.to_matrix(), point);
        let b = deterministic_math::mat3x4_transform_point(via_matrix, point);
        for lane in 0..3 {
            assert!(
                (a[lane] - b[lane]).abs() < 1e-4,
                "{a:?} vs {b:?} parent {parent:?} child {child:?}"
            );
        }
    }
    // Identity composition is exact.
    let t = yaw(33.0, [1.0, 2.0, 3.0], 2.0);
    assert_eq!(t.then(&JointTransform::IDENTITY), t);
    assert_eq!(JointTransform::IDENTITY.then(&t), t);
}
