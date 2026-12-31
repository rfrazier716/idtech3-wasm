//! Push-cube, server side: the native proof game of the SDK layer
//! campaign (#127, slice S4 #203), written fresh against
//! `contracts` plus this game's shared side. Behavior reference
//! is the QVM example (`examples/push-cube`, `guest/pushcube-*`):
//! one room, one brush-model cube, walk into it to push it. This
//! crate is not a template or a tutorial and must not grow past
//! exercising each server capability context the contracts mark
//! `Caller: proof`:
//!
//! - `world`: spawn the cube from the map entity lump
//!   (`map_entities`, `set_brush_model`), publish entities and
//!   player states (`set_entity_count`, `set_entity`,
//!   `set_player`), `link`/`unlink` as the cube and players move,
//!   and `trace` / `point_contents` for player movement, the
//!   push slide and probing the cube's bounds.
//! - `net`: `set_configstring` for the world message and model,
//!   `usercmd` for authoritative movement in `client_think`.
//! - `cvars`: `integer` for the seat count the host configured.
//! - `log`: `print` for spawn and connect lines.
//!
//! `commands`, `vfs` and `clock` have no proof caller; this fill
//! does not call them just to touch them.
//!
//! Plain struct and loop, no ECS and no SDK extraction: seats are
//! a dense `Vec` indexed by `Seat::index`, the cube is one field.
//! This crate cannot name the client side (`pushcube-client`):
//! guardrails `game sides` enforces it. The sides share only
//! `pushcube-shared` (movement, wire schema) and the contracts.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use contracts::{
    Admission, ConnectInfo, Entity, EntityShared, EntityWords, FrameStep, GameFault, InitInfo,
    PlayerWords, Seat, ServerCtx, ServerGame, TraceRequest, Vec3, Word,
};
use pushcube_shared as shared;
use shared::{entity_word as ew, player_word as pw};

/// Entity slots reserved for seats, as the QVM game laid them
/// out: the cube takes the first slot past them, so its entity
/// number does not move with `sv_maxclients`.
const MAX_SEATS: usize = 64;
/// `SVF_USE_CURRENT_ORIGIN` (g_public.h): link and clip at
/// `current_origin` (the cube's displacement), not `s.origin`.
const SVF_USE_CURRENT_ORIGIN: i32 = 0x80;
/// `SOLID_BMODEL` (q_shared.h).
const SOLID_BMODEL: i32 = 0xffffff;

/// One seat's authoritative state. Dense by seat index; a seat
/// that never connected is `connected: false`, not absent.
#[derive(Clone, Copy, Debug, Default)]
struct Player {
    connected: bool,
    begun: bool,
    origin: Vec3,
    velocity: Vec3,
    angles: Vec3,
    delta_angles: [i32; 3],
    command_time: i32,
    ground_entity: i32,
    need_spawn_angles: bool,
    spawn_yaw: f32,
}

/// The cube: one brush-model entity the players push.
#[derive(Clone, Copy, Debug)]
struct Cube {
    spawned: bool,
    /// Inline model name from the map entity (`*1`).
    model_index: i32,
    /// Displacement from the brush model's authored position, the
    /// origin the snapshot publishes (the QVM game's convention).
    displacement: Vec3,
    /// Authored center from the map entity's `origin` key.
    center: Vec3,
    /// Bounds relative to the center, probed at spawn (below).
    mins: Vec3,
    maxs: Vec3,
    fall_velocity: f32,
}

impl Default for Cube {
    fn default() -> Self {
        Cube {
            spawned: false,
            model_index: 0,
            displacement: [0.0; 3],
            center: [0.0; 3],
            mins: [0.0; 3],
            maxs: [0.0; 3],
            fall_velocity: 0.0,
        }
    }
}

/// The server game. Constructed once per server spawn through
/// [`new`], the non-capturing constructor composition registers.
#[derive(Debug, Default)]
pub struct PushCubeServer {
    level_time: i32,
    last_frame_time: i32,
    max_clients: i32,
    spawn_origin: Vec3,
    spawn_yaw: f32,
    have_spawn: bool,
    world_message: String,
    cube: Cube,
    players: Vec<Player>,
}

/// The constructor `pushcube-app` registers as
/// `contracts::ServerConstructor`.
pub fn new() -> Box<dyn ServerGame> {
    Box::new(PushCubeServer::default())
}

fn set_i32(words: &mut EntityWords, index: usize, value: i32) {
    words.set_word(index, Word::from_i32(value));
}
fn set_f32(words: &mut EntityWords, index: usize, value: f32) {
    words.set_word(index, Word::from_f32(value));
}
fn set_vec3(words: &mut EntityWords, index: usize, value: Vec3) {
    for (i, component) in value.iter().enumerate() {
        set_f32(words, index + i, *component);
    }
}
fn player_i32(words: &mut PlayerWords, index: usize, value: i32) {
    words.set_word(index, Word::from_i32(value));
}
fn player_vec3(words: &mut PlayerWords, index: usize, value: Vec3) {
    for (i, component) in value.iter().enumerate() {
        words.set_word(index + i, Word::from_f32(*component));
    }
}

fn entity_num(raw: i32) -> contracts::EntityNum {
    contracts::EntityNum::new(raw, 1024).expect("entity number in stock range")
}

impl PushCubeServer {
    fn player(&mut self, seat: Seat) -> &mut Player {
        if self.players.len() <= seat.index() {
            self.players.resize(seat.index() + 1, Player::default());
        }
        &mut self.players[seat.index()]
    }

    fn cube_num(&self) -> i32 {
        MAX_SEATS as i32
    }

    /// Publish the cube entity at its displacement and link it.
    fn publish_cube(&self, ctx: &mut ServerCtx<'_>) -> Result<(), GameFault> {
        self.publish_cube_bounds(ctx, self.cube.mins, self.cube.maxs)
    }

    fn publish_cube_bounds(
        &self,
        ctx: &mut ServerCtx<'_>,
        mins: Vec3,
        maxs: Vec3,
    ) -> Result<(), GameFault> {
        if !self.cube.spawned {
            return Ok(());
        }
        let mut state = EntityWords::zeroed();
        set_i32(&mut state, ew::NUMBER, self.cube_num());
        set_i32(&mut state, ew::E_TYPE, shared::ET_MOVER);
        set_vec3(&mut state, ew::ORIGIN, self.cube.displacement);
        set_i32(&mut state, ew::POS_TR_TYPE, shared::TR_INTERPOLATE);
        set_i32(&mut state, ew::POS_TR_TIME, self.level_time);
        set_vec3(&mut state, ew::POS_TR_BASE, self.cube.displacement);
        set_i32(&mut state, ew::APOS_TR_TYPE, shared::TR_STATIONARY);
        set_i32(&mut state, ew::MODEL_INDEX, self.cube.model_index);
        set_i32(&mut state, ew::SOLID, SOLID_BMODEL);
        set_i32(&mut state, ew::GROUND_ENTITY_NUM, shared::ENTITYNUM_NONE);
        let entity = Entity {
            state,
            shared: EntityShared {
                sv_flags: SVF_USE_CURRENT_ORIGIN,
                bmodel: true,
                mins,
                maxs,
                contents: -1,
                current_origin: self.cube.displacement,
                owner: shared::ENTITYNUM_NONE,
                ..EntityShared::default()
            },
        };
        ctx.world()
            .set_entity(entity_num(self.cube_num()), &entity)?;
        ctx.world().link(entity_num(self.cube_num()))
    }

    /// Probe the cube bounds along each axis from its center.
    /// set_brush_model writes the bounds into the host store but
    /// the contract returns nothing, and republishing the entity
    /// would clobber them with zeros, so the game measures them:
    /// a thin slab at a distance from the displacement (the
    /// brush geometry is centered there; the origin key is the
    /// trace center) along the axis contacts the cube
    /// entity alone while it still overlaps the brush, and binary
    /// search finds each face. Flagged on #203 as a contract gap
    /// worth a look at review.
    fn probe_cube_bounds(&mut self, ctx: &mut ServerCtx<'_>) -> Result<(), GameFault> {
        for axis in 0..3 {
            for sign in [-1.0f32, 1.0] {
                let mut lo = 0.0f32;
                let mut hi = 512.0f32;
                for _ in 0..24 {
                    let mid = 0.5 * (lo + hi);
                    let mut mins = self.cube.displacement;
                    let mut maxs = self.cube.displacement;
                    for i in 0..3 {
                        mins[i] -= 1.0;
                        maxs[i] += 1.0;
                    }
                    if sign > 0.0 {
                        mins[axis] = self.cube.displacement[axis] + mid;
                        maxs[axis] = self.cube.displacement[axis] + mid + 2.0;
                    } else {
                        mins[axis] = self.cube.displacement[axis] - mid - 2.0;
                        maxs[axis] = self.cube.displacement[axis] - mid;
                    }
                    let contact = ctx.world().entity_contact(
                        mins,
                        maxs,
                        entity_num(self.cube_num()),
                        false,
                    )?;
                    if contact {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                if sign < 0.0 {
                    self.cube.mins[axis] = -lo;
                } else {
                    self.cube.maxs[axis] = lo;
                }
            }
        }
        Ok(())
    }

    /// Trace the cube's shrunk box by `delta` from its center.
    fn cube_trace(
        &self,
        ctx: &mut ServerCtx<'_>,
        delta: Vec3,
    ) -> Result<contracts::TraceResult, GameFault> {
        let start = shared::add(self.cube.displacement, self.cube.center);
        let mut mins = [0.0; 3];
        let mut maxs = [0.0; 3];
        for i in 0..3 {
            mins[i] = self.cube.mins[i] + 1.5;
            maxs[i] = self.cube.maxs[i] - 1.5;
        }
        ctx.world().trace(&TraceRequest {
            start,
            end: shared::add(start, delta),
            mins,
            maxs,
            pass_entity: self.cube_num(),
            content_mask: shared::CONTENTS_SOLID | shared::CONTENTS_PLAYERCLIP,
            capsule: false,
        })
    }

    /// Shove the cube by `delta`; answers the fraction it moved.
    fn try_push_cube(
        &mut self,
        ctx: &mut ServerCtx<'_>,
        delta: Vec3,
    ) -> Result<Option<f32>, GameFault> {
        let trace = self.cube_trace(ctx, delta)?;
        if trace.start_solid || trace.all_solid || trace.fraction <= 0.0 {
            return Ok(None);
        }
        self.cube.displacement = shared::ma(self.cube.displacement, trace.fraction, delta);
        self.publish_cube(ctx)?;
        Ok(Some(trace.fraction))
    }

    fn cube_gravity(&mut self, ctx: &mut ServerCtx<'_>, dt: f32) -> Result<(), GameFault> {
        if !self.cube.spawned || dt <= 0.0 {
            return Ok(());
        }
        let probe = self.cube_trace(ctx, [0.0, 0.0, -1.0])?;
        if probe.fraction < 1.0 {
            self.cube.fall_velocity = 0.0;
            return Ok(());
        }
        self.cube.fall_velocity = (self.cube.fall_velocity - shared::GRAVITY * dt).max(-1000.0);
        let delta = [0.0, 0.0, self.cube.fall_velocity * dt];
        let trace = self.cube_trace(ctx, delta)?;
        if trace.start_solid || trace.all_solid {
            self.cube.fall_velocity = 0.0;
            return Ok(());
        }
        self.cube.displacement = shared::ma(self.cube.displacement, trace.fraction, delta);
        if trace.fraction < 1.0 {
            self.cube.fall_velocity = 0.0;
        }
        self.publish_cube(ctx)
    }

    /// Publish a seat's entity and player state, linked.
    fn publish_player(&self, ctx: &mut ServerCtx<'_>, seat_index: usize) -> Result<(), GameFault> {
        let Some(player) = self.players.get(seat_index).copied() else {
            return Ok(());
        };
        if !player.begun {
            return Ok(());
        }
        let mut state = EntityWords::zeroed();
        set_i32(&mut state, ew::NUMBER, seat_index as i32);
        set_i32(&mut state, ew::E_TYPE, shared::ET_PLAYER);
        set_i32(&mut state, ew::CLIENT_NUM, seat_index as i32);
        set_vec3(&mut state, ew::ORIGIN, player.origin);
        set_i32(&mut state, ew::POS_TR_TYPE, shared::TR_INTERPOLATE);
        set_i32(&mut state, ew::POS_TR_TIME, self.level_time);
        set_vec3(&mut state, ew::POS_TR_BASE, player.origin);
        set_vec3(&mut state, ew::POS_TR_DELTA, player.velocity);
        let angles = [0.0, player.angles[1], 0.0];
        set_vec3(&mut state, ew::ANGLES, angles);
        set_i32(&mut state, ew::APOS_TR_TYPE, shared::TR_INTERPOLATE);
        set_vec3(&mut state, ew::APOS_TR_BASE, angles);
        set_i32(&mut state, ew::GROUND_ENTITY_NUM, player.ground_entity);
        let entity = Entity {
            state,
            shared: EntityShared {
                mins: shared::PLAYER_MINS,
                maxs: shared::PLAYER_MAXS,
                contents: shared::CONTENTS_BODY,
                current_origin: player.origin,
                current_angles: angles,
                owner: shared::ENTITYNUM_NONE,
                ..EntityShared::default()
            },
        };
        ctx.world()
            .set_entity(entity_num(seat_index as i32), &entity)?;

        let mut ps = PlayerWords::zeroed();
        player_i32(&mut ps, pw::COMMAND_TIME, player.command_time);
        player_vec3(&mut ps, pw::ORIGIN, player.origin);
        player_vec3(&mut ps, pw::VELOCITY, player.velocity);
        player_i32(&mut ps, pw::GRAVITY, shared::GRAVITY as i32);
        player_i32(&mut ps, pw::SPEED, shared::SPEED as i32);
        for (i, angle) in player.delta_angles.iter().enumerate() {
            player_i32(&mut ps, pw::DELTA_ANGLES + i, *angle);
        }
        player_i32(&mut ps, pw::GROUND_ENTITY_NUM, player.ground_entity);
        player_i32(&mut ps, pw::CLIENT_NUM, seat_index as i32);
        player_vec3(&mut ps, pw::VIEW_ANGLES, player.angles);
        player_i32(&mut ps, pw::VIEW_HEIGHT, shared::VIEW_HEIGHT);
        player_i32(&mut ps, pw::STATS, 100);
        player_i32(&mut ps, pw::STATS + 7, 100);
        let seat = Seat::new(seat_index as i32, MAX_SEATS as u32).expect("seat in range");
        ctx.world().set_player(seat, &ps)?;
        ctx.world().link(entity_num(seat_index as i32))
    }

    fn spawn_player(&mut self, seat_index: usize) {
        let spawn = self.spawn_origin;
        let yaw = self.spawn_yaw;
        let player = &mut self.players[seat_index];
        *player = Player {
            connected: true,
            begun: true,
            origin: [spawn[0], spawn[1], spawn[2] + 9.0],
            velocity: [0.0; 3],
            angles: [0.0, yaw, 0.0],
            delta_angles: [0; 3],
            command_time: 0,
            ground_entity: shared::ENTITYNUM_NONE,
            need_spawn_angles: true,
            spawn_yaw: yaw,
        };
    }

    /// One movement step: shared velocity, gravity/jump, then the
    /// slide against the world with the cube-push hook.
    fn move_step(
        &mut self,
        ctx: &mut ServerCtx<'_>,
        seat_index: usize,
        cmd: contracts::UserCmd,
        dt: f32,
    ) -> Result<(), GameFault> {
        let mut player = self.players[seat_index];
        let on_ground = player.ground_entity != shared::ENTITYNUM_NONE;
        player.velocity = shared::accelerate(
            player.velocity,
            on_ground,
            player.angles[1],
            i32::from(cmd.forward),
            i32::from(cmd.right),
            dt,
        );
        if on_ground && i32::from(cmd.up) > 10 {
            player.velocity[2] = shared::JUMP_VELOCITY;
            player.ground_entity = shared::ENTITYNUM_NONE;
        } else {
            player.velocity[2] = (player.velocity[2] - shared::GRAVITY * dt).max(-1000.0);
        }

        let mut remaining = shared::scale(player.velocity, dt);
        for _ in 0..4 {
            if shared::length(remaining) < 0.001 {
                break;
            }
            let end = shared::add(player.origin, remaining);
            let trace = ctx.world().trace(&TraceRequest {
                start: player.origin,
                end,
                mins: shared::PLAYER_MINS,
                maxs: shared::PLAYER_MAXS,
                pass_entity: seat_index as i32,
                content_mask: shared::MASK_PLAYERSOLID,
                capsule: false,
            })?;
            if trace.start_solid || trace.all_solid {
                player.origin = end;
                break;
            }
            player.origin = trace.end_pos;
            if trace.fraction >= 1.0 {
                break;
            }
            remaining = shared::scale(remaining, 1.0 - trace.fraction);

            // The push hook: game policy, not physics. Shove the
            // cube by the remaining horizontal motion and follow
            // by however far it actually moved.
            if self.cube.spawned && trace.entity_num == self.cube_num() {
                let push = [remaining[0], remaining[1], 0.0];
                if shared::length(push) > 0.001 {
                    // The cube move publishes through ctx; the
                    // player copy is written back after.
                    self.players[seat_index] = player;
                    let moved = self.try_push_cube(ctx, push)?;
                    player = self.players[seat_index];
                    if let Some(moved) = moved {
                        if moved < 1.0 {
                            remaining = shared::scale(remaining, moved);
                        }
                        continue;
                    }
                }
            }

            let into = shared::dot(remaining, trace.plane.normal);
            if into < 0.0 {
                remaining = shared::ma(remaining, -into, trace.plane.normal);
            }
            let into = shared::dot(player.velocity, trace.plane.normal);
            if into < 0.0 {
                player.velocity = shared::ma(player.velocity, -into, trace.plane.normal);
            }
            if trace.plane.normal[2] > 0.7 {
                player.ground_entity = trace.entity_num;
            }
        }

        if player.velocity[2] <= 0.0 {
            let mut end = player.origin;
            end[2] -= 1.0;
            let trace = ctx.world().trace(&TraceRequest {
                start: player.origin,
                end,
                mins: shared::PLAYER_MINS,
                maxs: shared::PLAYER_MAXS,
                pass_entity: seat_index as i32,
                content_mask: shared::MASK_PLAYERSOLID,
                capsule: false,
            })?;
            player.ground_entity = if trace.fraction < 1.0 && trace.plane.normal[2] > 0.7 {
                trace.entity_num
            } else {
                shared::ENTITYNUM_NONE
            };
            if player.ground_entity != shared::ENTITYNUM_NONE && player.velocity[2] < 0.0 {
                player.velocity[2] = 0.0;
            }
        } else {
            player.ground_entity = shared::ENTITYNUM_NONE;
        }
        self.players[seat_index] = player;
        Ok(())
    }
}

/// Tokenize the map entity lump: `{ "key" "value" ... }` blocks.
/// Quoted strings and bare words, as the stock parser reads them.
fn entity_blocks(text: &[u8]) -> Vec<Vec<(String, String)>> {
    let mut tokens: Vec<String> = Vec::new();
    let mut i = 0;
    while i < text.len() {
        match text[i] {
            b' ' | b'\t' | b'\r' | b'\n' | 0 => i += 1,
            b'"' => {
                let start = i + 1;
                let mut end = start;
                while end < text.len() && text[end] != b'"' {
                    end += 1;
                }
                tokens.push(String::from_utf8_lossy(&text[start..end]).into_owned());
                i = end + 1;
            }
            _ => {
                let start = i;
                while i < text.len() && !matches!(text[i], b' ' | b'\t' | b'\r' | b'\n' | 0) {
                    i += 1;
                }
                tokens.push(String::from_utf8_lossy(&text[start..i]).into_owned());
            }
        }
    }
    let mut blocks = Vec::new();
    let mut pos = 0;
    while pos < tokens.len() {
        if tokens[pos] != "{" {
            break;
        }
        pos += 1;
        let mut block = Vec::new();
        while pos < tokens.len() && tokens[pos] != "}" {
            if pos + 1 >= tokens.len() {
                break;
            }
            block.push((tokens[pos].clone(), tokens[pos + 1].clone()));
            pos += 2;
        }
        pos += 1;
        blocks.push(block);
    }
    blocks
}

fn parse_vec3(text: &str) -> Vec3 {
    let mut out = [0.0; 3];
    for (slot, part) in out.iter_mut().zip(text.split_whitespace()) {
        *slot = part.parse().unwrap_or(0.0);
    }
    out
}

impl ServerGame for PushCubeServer {
    fn init(&mut self, ctx: &mut ServerCtx<'_>, info: InitInfo) -> Result<(), GameFault> {
        self.level_time = info.level_time;
        self.last_frame_time = info.level_time;
        self.cube = Cube::default();
        self.players.clear();
        self.have_spawn = false;
        self.world_message.clear();
        self.spawn_origin = [0.0, 0.0, 64.0];
        self.spawn_yaw = 0.0;

        let max_clients = ctx.cvars().integer(b"sv_maxclients");
        self.max_clients = if (1..=MAX_SEATS as i32).contains(&max_clients) {
            max_clients
        } else {
            MAX_SEATS as i32
        };

        let mut cube_model = String::new();
        let mut cube_origin: Vec3 = [0.0; 3];
        let blocks = entity_blocks(ctx.world().map_entities());
        for block in &blocks {
            let get = |key: &str| {
                block
                    .iter()
                    .find(|(k, _)| k == key)
                    .map(|(_, v)| v.as_str())
                    .unwrap_or("")
            };
            match get("classname") {
                "worldspawn" => self.world_message = String::from(get("message")),
                "func_pushcube" => {
                    cube_model = String::from(get("model"));
                    if cube_model.is_empty() {
                        cube_model = String::from("*1");
                    }
                    cube_origin = parse_vec3(get("origin"));
                }
                "info_player_deathmatch" | "info_player_start" if !self.have_spawn => {
                    self.spawn_origin = parse_vec3(get("origin"));
                    self.spawn_yaw = get("angle").parse().unwrap_or(0.0);
                    self.have_spawn = true;
                }
                _ => {}
            }
        }

        let count = if cube_model.is_empty() {
            MAX_SEATS as u32
        } else {
            MAX_SEATS as u32 + 1
        };
        ctx.world().set_entity_count(count)?;
        // Seat slots start invisible and unlinked.
        for seat in 0..MAX_SEATS {
            let mut state = EntityWords::zeroed();
            set_i32(&mut state, ew::NUMBER, seat as i32);
            set_i32(&mut state, ew::E_TYPE, shared::ET_INVISIBLE);
            set_i32(&mut state, ew::GROUND_ENTITY_NUM, shared::ENTITYNUM_NONE);
            let entity = Entity {
                state,
                shared: EntityShared {
                    owner: shared::ENTITYNUM_NONE,
                    ..EntityShared::default()
                },
            };
            ctx.world().set_entity(entity_num(seat as i32), &entity)?;
        }

        if !self.have_spawn {
            ctx.log()
                .print(b"pushcube: WARNING no info_player_deathmatch, spawning at 0 0 64\n");
        }

        if !cube_model.is_empty() {
            self.cube.spawned = true;
            self.cube.center = cube_origin;
            self.cube.model_index = cube_model[1..].parse().unwrap_or(1);
            // Publish first, then let the brush model write its
            // bounds into the store and link; probe the bounds
            // before republishing with them.
            self.publish_cube(ctx)?;
            ctx.world()
                .set_brush_model(entity_num(self.cube_num()), cube_model.as_bytes())?;
            self.probe_cube_bounds(ctx)?;
            self.publish_cube(ctx)?;
            ctx.log().print(
                format!(
                    "pushcube: cube entity {} model {} bounds ({:.0} {:.0} {:.0})..({:.0} {:.0} {:.0})\n",
                    self.cube_num(),
                    cube_model,
                    self.cube.mins[0],
                    self.cube.mins[1],
                    self.cube.mins[2],
                    self.cube.maxs[0],
                    self.cube.maxs[1],
                    self.cube.maxs[2]
                )
                .as_bytes(),
            );
            ctx.net()
                .set_configstring(shared::CS_MODELS + 1, cube_model.as_bytes())?;
        } else {
            ctx.log()
                .print(b"pushcube: WARNING no func_pushcube in this map\n");
        }

        ctx.net()
            .set_configstring(shared::CS_GAME_VERSION, b"pushcube-1")?;
        ctx.net().set_configstring(
            shared::CS_LEVEL_START_TIME,
            format!("{}", self.level_time).as_bytes(),
        )?;
        let message = self.world_message.clone();
        ctx.net()
            .set_configstring(shared::CS_MESSAGE, message.as_bytes())?;
        ctx.log().print(b"pushcube: game initialized\n");
        Ok(())
    }

    fn frame(&mut self, ctx: &mut ServerCtx<'_>, step: FrameStep) -> Result<(), GameFault> {
        let FrameStep::Tick { time } = step else {
            return Ok(());
        };
        let dt = ((time - self.last_frame_time) as f32 / 1000.0).clamp(0.0, 0.1);
        self.level_time = time;
        self.last_frame_time = time;
        self.cube_gravity(ctx, dt)?;
        for seat in 0..self.players.len() {
            if self.players[seat].begun {
                self.publish_player(ctx, seat)?;
            }
        }
        Ok(())
    }

    fn client_connect(
        &mut self,
        _ctx: &mut ServerCtx<'_>,
        seat: Seat,
        _info: ConnectInfo,
    ) -> Result<Admission, GameFault> {
        if seat.index() as i32 >= self.max_clients {
            return Ok(Admission::Refuse(b"Server is full".to_vec()));
        }
        self.player(seat).connected = true;
        Ok(Admission::Admit)
    }

    fn client_begin(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        if seat.index() as i32 >= self.max_clients {
            return Ok(());
        }
        self.player(seat).connected = true;
        self.spawn_player(seat.index());
        self.publish_player(ctx, seat.index())?;
        let origin = self.players[seat.index()].origin;
        ctx.log().print(
            format!(
                "pushcube: client {} spawned at {:.0} {:.0} {:.0}\n",
                seat.index(),
                origin[0],
                origin[1],
                origin[2]
            )
            .as_bytes(),
        );
        Ok(())
    }

    fn client_command(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        Ok(())
    }

    fn client_think(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        let index = seat.index();
        if index as i32 >= self.max_clients {
            return Ok(());
        }
        if !self.player(seat).connected {
            return Ok(());
        }
        if !self.players[index].begun {
            self.spawn_player(index);
        }
        let cmd = ctx.net().usercmd(seat);
        let player = &mut self.players[index];
        if player.need_spawn_angles {
            player.delta_angles = [
                -cmd.angles[0],
                shared::angle2short(player.spawn_yaw) - cmd.angles[1],
                -cmd.angles[2],
            ];
            player.need_spawn_angles = false;
            player.command_time = cmd.server_time;
        }
        for i in 0..3 {
            player.angles[i] = shared::short2angle(cmd.angles[i] + player.delta_angles[i]);
        }
        let mut msec = cmd.server_time - player.command_time;
        if msec < 1 {
            return self.publish_player(ctx, index);
        }
        if msec > 100 {
            msec = 100;
        }
        player.command_time = cmd.server_time;
        let steps = (msec + 19) / 20;
        let dt = (msec as f32 / 1000.0) / steps as f32;
        for _ in 0..steps {
            self.move_step(ctx, index, cmd, dt)?;
        }
        self.publish_player(ctx, index)
    }

    fn client_disconnect(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        let index = seat.index();
        ctx.world().unlink(entity_num(index as i32))?;
        let mut state = EntityWords::zeroed();
        set_i32(&mut state, ew::NUMBER, index as i32);
        set_i32(&mut state, ew::E_TYPE, shared::ET_INVISIBLE);
        set_i32(&mut state, ew::GROUND_ENTITY_NUM, shared::ENTITYNUM_NONE);
        let entity = Entity {
            state,
            shared: EntityShared {
                owner: shared::ENTITYNUM_NONE,
                ..EntityShared::default()
            },
        };
        ctx.world().set_entity(entity_num(index as i32), &entity)?;
        *self.player(seat) = Player::default();
        Ok(())
    }

    fn console_command(&mut self, _ctx: &mut ServerCtx<'_>) -> Result<bool, GameFault> {
        Ok(false)
    }

    fn shutdown(&mut self, ctx: &mut ServerCtx<'_>, _restart: bool) -> Result<(), GameFault> {
        ctx.log().print(b"pushcube: shutdown\n");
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

    #[test]
    fn entity_blocks_parse_quoted_pairs() {
        let blocks = entity_blocks(
            b"{\n\"classname\" \"worldspawn\"\n\"message\" \"hi there\"\n}\n{\n\"classname\" \"func_pushcube\"\n\"origin\" \"0 0 32\"\n}\n",
        );
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[1][0].1, "func_pushcube");
        assert_eq!(parse_vec3(&blocks[1][1].1), [0.0, 0.0, 32.0]);
    }
}
