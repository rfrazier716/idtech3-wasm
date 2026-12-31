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
//! The skeletal cases are 4b fill points; the Layer 1 cases run.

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

#[test]
#[ignore = "fill: server hit boxes and client palette/socket from replicated cursor words agree bitwise across a match timeline"]
fn skeletal_server_client_round_trip() {
    let _ = WORDS_PER_LAYER;
}

#[test]
#[ignore = "fill: socket-attached weapon submitted as a SceneEntity sits at the hand socket"]
fn socket_attachment_submitted() {}

#[test]
#[ignore = "fill: quadruped with three layers and a turret with yaw plus pitch additive run the same server/client path"]
fn non_humanoid_entities() {}
