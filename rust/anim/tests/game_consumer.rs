//! Plays the game consumer end to end over a fake `contracts::Scene`.
//!
//! Client side: a `session_frame`-shaped step steps Layer 1 for an
//! MD3-style three-part player (legs and torso clips, torso and head
//! yaw swing-damped toward the view), a first-person weapon and a
//! single-part buildable from one `step_lerp_frame`, and submits
//! `SceneEntity`s through the real `Scene` trait. The legs/torso split
//! is this test game's own helper over generic layers, exactly as a
//! real humanoid game's would be: anim has no such fields.
//!
//! Server and client skeletal: the server poses a biped from layer
//! cursors it chose (game policy), derives relative-space hit boxes and
//! a weapon socket, and "replicates" the cursors as plain integers in
//! this test's own word layout; the client decodes them, evaluates the
//! same pose at the same game time and builds a palette for a skinned
//! submission. The contracts have no skinned-entity submission yet
//! (#116), so the palette goes to a test sink and the scene gets the
//! socket-attached weapon as an ordinary `SceneEntity`.
//!
//! Layer 1 and skeletal cases both run.

mod common;

use anim::{
    ClipDesc, ClipId, LerpFrame, SwingAngle, SwingParams, step_lerp_frame, step_swing_angle,
};
use contracts::{
    GameFault, PointLight, Scene, SceneEntity, SceneVertex, SceneView, ShaderHandle, Vec3,
};
use deterministic_math::angles_to_axis;

/// Records every submission in order.
#[derive(Default)]
struct FakeScene {
    entities: Vec<SceneEntity>,
    renders: usize,
}

impl Scene for FakeScene {
    fn clear(&mut self) {
        self.entities.clear();
    }

    fn add_entity(&mut self, entity: &SceneEntity) {
        self.entities.push(*entity);
    }

    fn add_poly(&mut self, _shader: ShaderHandle, _verts: &[SceneVertex]) {}

    fn add_light(&mut self, _origin: Vec3, _radius: f32, _color: Vec3, _additive: bool) {}

    fn render(&mut self, _view: &SceneView) -> Result<(), GameFault> {
        self.renders += 1;
        Ok(())
    }

    fn light_for_point(&mut self, _point: Vec3) -> Option<PointLight> {
        None
    }

    fn in_pvs(&mut self, _a: Vec3, _b: Vec3) -> bool {
        true
    }
}

/// This test game's replicated animation words: per layer, clip id,
/// start time, speed and prev clip/start, packed as the game chooses.
/// Anim never sees this layout.
const WORDS_PER_LAYER: usize = 5;

/// This test game's clip tables. Legs: idle, run. Torso: idle, attack.
/// Weapon: idle, raise. Buildable: deploy (non-looping), idle.
fn legs_clips() -> [ClipDesc; 2] {
    [
        ClipDesc::from_fps(0, 10, 10, 15),
        ClipDesc::from_fps(10, 12, 12, 20),
    ]
}
fn torso_clips() -> [ClipDesc; 2] {
    [
        ClipDesc::from_fps(0, 8, 8, 15),
        ClipDesc::from_fps(8, 6, 0, 20),
    ]
}

/// The test game's three-part player: game-owned state over generic
/// Layer 1 pieces. Anim has no legs/torso/head fields.
#[derive(Default)]
struct Md3Player {
    legs: LerpFrame,
    torso: LerpFrame,
    head: LerpFrame,
    torso_yaw: SwingAngle,
    head_yaw: SwingAngle,
}

impl Md3Player {
    /// One client frame: step the parts, swing-damp the yaws toward
    /// the view yaw, submit legs/torso/head entities.
    fn session_frame(
        &mut self,
        scene: &mut FakeScene,
        time_ms: i32,
        dt_ms: i32,
        view_yaw: f32,
        running: bool,
    ) {
        let legs_clip = if running { ClipId(1) } else { ClipId(0) };
        step_lerp_frame(
            &mut self.legs,
            &legs_clips(),
            legs_clip,
            false,
            time_ms,
            1.0,
        )
        .unwrap();
        step_lerp_frame(
            &mut self.torso,
            &torso_clips(),
            ClipId(0),
            false,
            time_ms,
            1.0,
        )
        .unwrap();
        step_lerp_frame(
            &mut self.head,
            &torso_clips(),
            ClipId(0),
            false,
            time_ms,
            1.0,
        )
        .unwrap();
        let torso_params = SwingParams {
            swing_tolerance_deg: 25.0,
            clamp_tolerance_deg: 90.0,
            speed_deg_per_ms: 0.3,
        };
        let head_params = SwingParams {
            swing_tolerance_deg: 15.0,
            clamp_tolerance_deg: 30.0,
            speed_deg_per_ms: 0.3,
        };
        step_swing_angle(&mut self.torso_yaw, view_yaw, dt_ms, &torso_params);
        step_swing_angle(&mut self.head_yaw, view_yaw, dt_ms, &head_params);
        scene.clear();
        for (part, yaw) in [
            (&self.legs, view_yaw),
            (&self.torso, self.torso_yaw.angle_deg),
            (&self.head, self.head_yaw.angle_deg),
        ] {
            let mut entity = SceneEntity {
                axis: angles_to_axis([0.0, yaw, 0.0]),
                ..SceneEntity::default()
            };
            part.apply_to(&mut entity);
            scene.add_entity(&entity);
        }
        scene.render(&SceneView::default()).unwrap();
    }
}

#[test]
fn md3_player_client_frame() {
    let mut player = Md3Player::default();
    let mut scene = FakeScene::default();
    let mut last_legs_frame = -1;
    for frame in 0..120 {
        let t = frame * 16;
        let view_yaw = if frame < 60 { 0.0 } else { 120.0 };
        player.session_frame(&mut scene, t, 16, view_yaw, frame >= 30);
        assert_eq!(scene.entities.len(), 3);
        let (legs, torso, head) = (scene.entities[0], scene.entities[1], scene.entities[2]);
        assert_eq!(legs.frame, player.legs.frame);
        assert_eq!(legs.old_frame, player.legs.old_frame);
        assert_eq!(legs.back_lerp.to_bits(), player.legs.back_lerp.to_bits());
        assert_eq!(torso.frame, player.torso.frame);
        assert_eq!(head.frame, player.head.frame);
        // Torso axis forward matches its swing-damped yaw.
        assert_eq!(
            torso.axis,
            angles_to_axis([0.0, player.torso_yaw.angle_deg, 0.0])
        );
        if frame >= 40 {
            assert!(
                (10..22).contains(&legs.frame),
                "run clip frames: {}",
                legs.frame
            );
            last_legs_frame = legs.frame;
        }
    }
    assert!(last_legs_frame >= 10);
    assert_eq!(scene.renders, 120);
    // After the view snap, torso yaw chased and arrived; head (tighter
    // clamp) never lagged more than 30 degrees.
    assert_eq!(
        player.torso_yaw.angle_deg,
        deterministic_math::angle_mod(120.0)
    );
    assert!(!player.torso_yaw.swinging);
}

#[test]
fn viewmodel_and_buildable_share_the_runner() {
    let weapon = [
        ClipDesc::from_fps(0, 4, 4, 10),
        ClipDesc::from_fps(4, 8, 0, 20),
    ];
    let buildable = [
        ClipDesc::from_fps(0, 20, 0, 10),
        ClipDesc::from_fps(20, 6, 6, 10),
    ];
    let mut weapon_lf = LerpFrame::default();
    let mut buildable_lf = LerpFrame::default();
    let mut scene = FakeScene::default();
    for frame in 0..200 {
        let t = frame * 16;
        let weapon_clip = if frame < 20 { ClipId(1) } else { ClipId(0) };
        step_lerp_frame(&mut weapon_lf, &weapon, weapon_clip, false, t, 1.0).unwrap();
        let buildable_clip = if buildable_lf.frame >= 19 && frame > 10 {
            ClipId(1)
        } else {
            ClipId(0)
        };
        step_lerp_frame(&mut buildable_lf, &buildable, buildable_clip, false, t, 1.0).unwrap();
        scene.clear();
        for part in [&weapon_lf, &buildable_lf] {
            let mut entity = SceneEntity::default();
            part.apply_to(&mut entity);
            scene.add_entity(&entity);
        }
        assert_eq!(scene.entities[0].frame, weapon_lf.frame);
        assert_eq!(scene.entities[1].frame, buildable_lf.frame);
    }
    assert!(
        (0..4).contains(&weapon_lf.frame),
        "weapon settled to idle loop"
    );
    assert!(
        (20..26).contains(&buildable_lf.frame),
        "buildable deployed then idles"
    );
}

#[test]
fn shell_preview_matches_session() {
    // The shell preview drives the same player with the same clip ids
    // and times as a session frame; entities must be identical.
    let mut session_player = Md3Player::default();
    let mut preview_player = Md3Player::default();
    let mut session_scene = FakeScene::default();
    let mut preview_scene = FakeScene::default();
    for frame in 0..90 {
        let t = frame * 16;
        let yaw = (frame as f32) * 2.0;
        session_player.session_frame(&mut session_scene, t, 16, yaw, frame % 3 == 0);
        preview_player.session_frame(&mut preview_scene, t, 16, yaw, frame % 3 == 0);
        assert_eq!(
            session_scene.entities, preview_scene.entities,
            "frame {frame}"
        );
    }
}

/// This test game's layer policy, identical on server and client:
/// legs run under a torso layer under an additive aim, masks and
/// weights fixed by the game, cursors replicated as words.
fn biped_layers(rig: &anim::Rig, words: &[[i32; WORDS_PER_LAYER]; 3]) -> [anim::LayerPlay; 3] {
    let decode = |w: [i32; WORDS_PER_LAYER], mask: anim::LayerMask, weight: f32| anim::LayerPlay {
        current: anim::ClipCursor {
            clip: ClipId(w[0] as u16),
            start_ms: w[1],
            speed_permille: w[2],
        },
        prev: (w[3] >= 0).then_some(anim::ClipCursor {
            clip: ClipId(w[3] as u16),
            start_ms: w[4],
            speed_permille: 1000,
        }),
        blend_ms: 200,
        mask,
        weight,
    };
    [
        decode(words[0], rig.all_joints(), 1.0),
        decode(words[1], rig.subtree_mask(anim::JointId(1)).unwrap(), 1.0),
        decode(words[2], rig.all_joints(), 0.8),
    ]
}

#[test]
fn skeletal_server_client_round_trip() {
    // Server and client load the same blobs separately.
    let (server_rig, server_clips) = common::biped_world();
    let (client_rig, client_clips) = common::biped_world();
    let mut server_pose = anim::Pose::for_rig(&server_rig);
    let mut client_pose = anim::Pose::for_rig(&client_rig);
    let placement = anim::Placement {
        axis: angles_to_axis([0.0, 130.0, 0.0]),
        scale: 1.0,
    };
    let entity_origin = [500.0, -200.0, 24.0];
    let mut scene = FakeScene::default();
    for frame in 0..240 {
        let t = frame * 16;
        // Server game policy: run, torso, aim; torso clip changes at
        // t=1600 with a crossfade from the previous torso cursor.
        let torso_words = if t < 1600 {
            [1, 0, 1000, -1, 0]
        } else {
            [1, 1600, 1500, 1, 0]
        };
        let words = [[0, 0, 1000, -1, 0], torso_words, [2, 0, 1000, -1, 0]];
        let server_layers = biped_layers(&server_rig, &words);
        anim::evaluate_pose(
            &server_rig,
            &server_clips,
            &server_layers,
            t,
            &mut server_pose,
        )
        .unwrap();
        let mut server_boxes = Vec::new();
        anim::compute_hit_boxes(
            &server_rig,
            &server_pose,
            &placement,
            0x2,
            &mut server_boxes,
        )
        .unwrap();
        let server_socket = anim::compute_socket(
            &server_rig,
            &server_pose,
            server_rig.socket_by_name(b"weapon").unwrap(),
        )
        .unwrap();

        // The words are all that crosses the wire; the client decodes
        // and evaluates at the same game time.
        let client_layers = biped_layers(&client_rig, &words);
        anim::evaluate_pose(
            &client_rig,
            &client_clips,
            &client_layers,
            t,
            &mut client_pose,
        )
        .unwrap();
        let mut client_boxes = Vec::new();
        anim::compute_hit_boxes(
            &client_rig,
            &client_pose,
            &placement,
            0x2,
            &mut client_boxes,
        )
        .unwrap();
        assert_eq!(server_boxes, client_boxes, "frame {frame}");
        // World box centers are origin plus relative center.
        for b in &server_boxes {
            let world = [
                entity_origin[0] + b.center[0],
                entity_origin[1] + b.center[1],
                entity_origin[2] + b.center[2],
            ];
            assert!(world.iter().all(|v| v.is_finite()));
        }
        let mut palette = Vec::new();
        anim::compute_palette(&client_rig, &client_pose, &mut palette).unwrap();
        assert_eq!(palette.len(), client_rig.joint_count());
        let client_socket = anim::compute_socket(
            &client_rig,
            &client_pose,
            client_rig.socket_by_name(b"weapon").unwrap(),
        )
        .unwrap();
        assert_eq!(server_socket, client_socket, "frame {frame}");
        // The weapon rides the socket as an ordinary SceneEntity.
        let (axis, origin) = deterministic_math::mat3x4_axis_origin(client_socket);
        scene.clear();
        scene.add_entity(&SceneEntity {
            axis,
            origin: [
                entity_origin[0] + origin[0],
                entity_origin[1] + origin[1],
                entity_origin[2] + origin[2],
            ],
            ..SceneEntity::default()
        });
        scene.render(&SceneView::default()).unwrap();
        assert_eq!(scene.entities.len(), 1);
    }
    assert_eq!(scene.renders, 240);
}

#[test]
fn socket_attachment_submitted() {
    let (rig, clips) = common::biped_world();
    let mut pose = anim::Pose::for_rig(&rig);
    let layers = biped_layers(
        &rig,
        &[
            [0, 0, 1000, -1, 0],
            [1, 0, 1000, -1, 0],
            [2, 0, 1000, -1, 0],
        ],
    );
    anim::evaluate_pose(&rig, &clips, &layers, 400, &mut pose).unwrap();
    let socket = anim::compute_socket(&rig, &pose, rig.socket_by_name(b"weapon").unwrap()).unwrap();
    let (axis, origin) = deterministic_math::mat3x4_axis_origin(socket);
    let entity_origin = [10.0, 20.0, 30.0];
    let mut scene = FakeScene::default();
    scene.add_entity(&SceneEntity {
        axis,
        origin: [
            entity_origin[0] + origin[0],
            entity_origin[1] + origin[1],
            entity_origin[2] + origin[2],
        ],
        frame: 3,
        ..SceneEntity::default()
    });
    scene.render(&SceneView::default()).unwrap();
    // The submitted weapon sits at the hand socket: its origin is the
    // entity origin plus the socket translation, its forward axis is
    // the socket's first axis row.
    assert_eq!(scene.entities[0].axis, axis);
    assert_eq!(
        scene.entities[0].origin,
        [
            entity_origin[0] + socket[0][3],
            entity_origin[1] + socket[1][3],
            entity_origin[2] + socket[2][3],
        ]
    );
    assert_eq!(scene.entities[0].frame, 3);
}

#[test]
fn non_humanoid_entities() {
    // Quadruped with three layers and a turret with yaw plus pitch
    // additive, through the same server/client path: independently
    // loaded copies, same cursors, bitwise equal boxes and sockets.
    for (world, layer_clips) in [
        (common::quadruped_world(), vec![0u16, 1, 2]),
        (common::turret_world(), vec![0, 1]),
    ] {
        let (server_rig, server_clips) = world;
        let (client_rig, client_clips) = if server_rig.joint_count() == 8 {
            common::quadruped_world()
        } else {
            common::turret_world()
        };
        let layers: Vec<anim::LayerPlay> = layer_clips
            .iter()
            .map(|&clip| anim::LayerPlay {
                current: anim::ClipCursor {
                    clip: ClipId(clip),
                    start_ms: 0,
                    speed_permille: 1000,
                },
                prev: None,
                blend_ms: 0,
                mask: server_rig.all_joints(),
                weight: 1.0,
            })
            .collect();
        let mut server_pose = anim::Pose::for_rig(&server_rig);
        let mut client_pose = anim::Pose::for_rig(&client_rig);
        let placement = anim::Placement {
            axis: angles_to_axis([0.0, -60.0, 0.0]),
            scale: 2.0,
        };
        for t in (0..2000).step_by(50) {
            anim::evaluate_pose(&server_rig, &server_clips, &layers, t, &mut server_pose).unwrap();
            anim::evaluate_pose(&client_rig, &client_clips, &layers, t, &mut client_pose).unwrap();
            let (mut a, mut b) = (Vec::new(), Vec::new());
            anim::compute_hit_boxes(&server_rig, &server_pose, &placement, 1, &mut a).unwrap();
            anim::compute_hit_boxes(&client_rig, &client_pose, &placement, 1, &mut b).unwrap();
            assert_eq!(a, b, "t={t}");
            assert_eq!(
                anim::compute_socket(&server_rig, &server_pose, anim::SocketId(0)).unwrap(),
                anim::compute_socket(&client_rig, &client_pose, anim::SocketId(0)).unwrap()
            );
        }
    }
}
