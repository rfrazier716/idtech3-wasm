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
//! Scaffold: every case is a fill point, so the fakes are unused until
//! the fill. The fill deletes this allow.
#![allow(dead_code)]

mod common;

use contracts::{
    GameFault, PointLight, Scene, SceneEntity, SceneVertex, SceneView, ShaderHandle, Vec3,
};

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

#[test]
#[ignore = "fill: MD3-style player over frames: legs, torso, head entities carry stepped frame/old_frame/back_lerp and swing-damped yaw axes"]
fn md3_player_client_frame() {}

#[test]
#[ignore = "fill: first-person weapon and a single-part buildable reuse step_lerp_frame with their own clip tables"]
fn viewmodel_and_buildable_share_the_runner() {}

#[test]
#[ignore = "fill: shell preview and session frame produce identical entities for the same clip ids and times"]
fn shell_preview_matches_session() {}

#[test]
#[ignore = "fill: server hit boxes and client palette/socket from replicated cursor words agree bitwise across a match timeline"]
fn skeletal_server_client_round_trip() {}

#[test]
#[ignore = "fill: socket-attached weapon submitted as a SceneEntity sits at the hand socket"]
fn socket_attachment_submitted() {}

#[test]
#[ignore = "fill: quadruped with three layers and a turret with yaw plus pitch additive run the same server/client path"]
fn non_humanoid_entities() {}
