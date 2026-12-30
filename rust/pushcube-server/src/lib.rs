//! Push-cube, server side: the native proof game of the SDK layer
//! campaign (#127, slice S4 #203), written fresh against
//! `contracts` only. Behavior reference is the QVM example
//! (`examples/push-cube`, `guest/pushcube-game`): one room, one
//! brush-model cube, walk into it to push it. This crate is not a
//! template or a tutorial and must not grow past exercising each
//! server capability context the contracts mark `Caller: proof`:
//!
//! - `world`: spawn the cube from the map entity lump
//!   (`map_entities`, `set_brush_model`), publish entities and
//!   player states (`set_entity_count`, `set_entity`, `set_player`),
//!   `link`/`unlink` as the cube and players move, and `trace` /
//!   `point_contents` for player movement and the push slide.
//! - `net`: `set_configstring` for the world message, `usercmd`
//!   for authoritative movement in `client_think`.
//! - `cvars`: `integer` for the seat count the host configured.
//! - `log`: `print` for spawn and connect lines.
//!
//! `commands`, `vfs` and `clock` have no proof caller; the fill
//! does not call them just to touch them.
//!
//! Plain struct and loop, no ECS and no SDK extraction: seats are
//! a dense `Vec` indexed by `Seat::index`, the cube is one field.
//! This crate cannot name the client side (`pushcube-client`):
//! guardrails `game sides` enforces it, so the wire layout in
//! `contracts` is the only thing the two sides share.
//!
//! Scaffold (#203): entry points compile and keep the state shape,
//! but simulate nothing yet. Every stub is marked `S4 fill:` with
//! what lands there; nothing here is gameplay.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::vec::Vec;

use contracts::{
    Admission, ConnectInfo, FrameStep, GameFault, InitInfo, Seat, ServerCtx, ServerGame, Vec3,
};

/// One seat's authoritative state. Dense by seat index; a seat
/// that never connected is `connected: false`, not absent.
#[derive(Clone, Copy, Debug, Default)]
struct Player {
    connected: bool,
    /// In the world (`client_begin` ran), not only admitted.
    begun: bool,
    origin: Vec3,
    velocity: Vec3,
    /// View angles in degrees, as the usercmd reports them.
    angles: Vec3,
}

/// The cube: one brush-model entity the players push. Scaffold
/// state: written at spawn, read by the fill's slide.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default)]
struct Cube {
    /// Spawned from a `func_pushcube` map entity.
    spawned: bool,
    /// Displacement from the brush model's authored position, the
    /// origin the snapshot publishes (the QVM game's convention).
    displacement: Vec3,
    velocity: Vec3,
}

/// The server game. Constructed once per server spawn through
/// [`new`], the non-capturing constructor composition registers.
#[derive(Debug, Default)]
pub struct PushCubeServer {
    level_time: i32,
    /// Spawn point from the map's `info_player_start`.
    spawn_origin: Vec3,
    spawn_yaw: f32,
    cube: Cube,
    players: Vec<Player>,
}

/// The constructor `pushcube-app` registers as
/// `contracts::ServerConstructor`.
pub fn new() -> Box<dyn ServerGame> {
    Box::new(PushCubeServer::default())
}

impl PushCubeServer {
    fn player(&mut self, seat: Seat) -> &mut Player {
        if self.players.len() <= seat.index() {
            self.players.resize(seat.index() + 1, Player::default());
        }
        &mut self.players[seat.index()]
    }
}

impl ServerGame for PushCubeServer {
    fn init(&mut self, ctx: &mut ServerCtx<'_>, info: InitInfo) -> Result<(), GameFault> {
        self.level_time = info.level_time;
        self.cube = Cube::default();
        self.players.clear();
        // S4 fill: tokenize ctx.world().map_entities(), record the
        // spawn point, spawn the cube (set_brush_model + link),
        // set_entity_count, publish the world configstring, print.
        ctx.log().print(b"pushcube server: init (scaffold)\n");
        Ok(())
    }

    fn frame(&mut self, _ctx: &mut ServerCtx<'_>, step: FrameStep) -> Result<(), GameFault> {
        if let FrameStep::Tick { time } = step {
            self.level_time = time;
        }
        // S4 fill: cube gravity and slide on ticks (trace against
        // the world, relink on move); FrameStep::Begin is unused,
        // there are no bots to think.
        Ok(())
    }

    fn client_connect(
        &mut self,
        _ctx: &mut ServerCtx<'_>,
        seat: Seat,
        _info: ConnectInfo,
    ) -> Result<Admission, GameFault> {
        self.player(seat).connected = true;
        // S4 fill: refuse when the seat count from cvars is full;
        // the scaffold admits everyone the host seats.
        Ok(Admission::Admit)
    }

    fn client_begin(&mut self, _ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        let spawn = self.spawn_origin;
        let yaw = self.spawn_yaw;
        let player = self.player(seat);
        player.begun = true;
        player.origin = spawn;
        player.velocity = [0.0; 3];
        player.angles = [0.0, yaw, 0.0];
        // S4 fill: publish the player entity and player state
        // (set_entity, set_player, link).
        Ok(())
    }

    fn client_command(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        // No client commands of its own; userinfo changes land here
        // too and need no reaction.
        Ok(())
    }

    fn client_think(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        // S4 fill: read net().usercmd(seat), move the player with
        // world().trace, push the cube on contact (the slide hook
        // is game policy), publish entity and player state.
        Ok(())
    }

    fn client_disconnect(&mut self, _ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        *self.player(seat) = Player::default();
        // S4 fill: unlink the seat's entity and publish the empty
        // slot so snapshots stop carrying it.
        Ok(())
    }

    fn console_command(&mut self, _ctx: &mut ServerCtx<'_>) -> Result<bool, GameFault> {
        Ok(false)
    }

    fn shutdown(&mut self, _ctx: &mut ServerCtx<'_>, _restart: bool) -> Result<(), GameFault> {
        self.cube = Cube::default();
        self.players.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructor_builds_a_fresh_game() {
        let _game = new();
    }

    #[test]
    fn seats_are_dense_by_index() {
        let mut server = PushCubeServer::default();
        server.player(Seat::new(2, 8).unwrap()).connected = true;
        assert_eq!(server.players.len(), 3);
        assert!(!server.players[0].connected);
        assert!(server.players[2].connected);
    }
}
