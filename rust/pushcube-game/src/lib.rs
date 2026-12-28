//! Push-cube game module as a safe Rust SDK crate.
//!
//! The same game as `guest/pushcube-game` (itself a port of
//! `examples/push-cube/code/game/pushcube_game.c`): one
//! room, one brush-model cube, walk into it to push it.
//! Same entity logic, same print strings, same
//! configstrings, same `func_pushcube` brush entity. What
//! changed is the boundary. There is no guest memory, no
//! `LocateGameData`, and no trap word frames: the shared
//! entity and player state lives in a [`NativeWorld`]
//! split from the private game state, host calls are typed
//! trait methods, and a fatal error is a [`ModuleFault`]
//! value instead of a `trap_Error` longjmp. Movement is
//! the shared movement crate, with this module supplying
//! the host-trace world adapter plus the cube-push slide
//! hook, which is game policy.
//!
//! One deliberate difference from the C source, carried
//! from the guest port: the stray fragment at
//! pushcube_game.c:909 (the tail of a debug print q3lcc
//! rejects and recovers from) is not reproduced. The
//! intended behavior is no print, which is what the
//! recovered C module does and what this module does.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use game_api::sdk_types::{Word, entity_state, player_state};
use game_api::{
    GameAnswer, GameCall, GameHost, GameModule, ModuleFault, NativeWorld, Seat, SharedEntity,
    Trace, Vec3, WorldEntities,
};
use movement::{MoveConfig, MoveState, Pmove, SlideHit, World};
use pushcube_shared::{
    CS_GAME_VERSION, CS_LEVEL_START_TIME, CS_MESSAGE, CS_MODELS, DEFAULT_VIEWHEIGHT,
    ENTITYNUM_MAX_NORMAL, ENTITYNUM_NONE, ET_INVISIBLE, ET_MOVER, ET_PLAYER, GAME_VERSION,
    MAX_CLIENTS, MAX_STRING_CHARS, PM_NORMAL, STAT_HEALTH, STAT_MAX_HEALTH, SVF_USE_CURRENT_ORIGIN,
    TR_INTERPOLATE, TR_STATIONARY, WP_NONE,
};

const PLAYER_MINS: Vec3 = [-15.0, -15.0, -24.0];
const PLAYER_MAXS: Vec3 = [15.0, 15.0, 32.0];
const CONTENTS_BODY: i32 = movement::CONTENTS_BODY;
const CONTENTS_SOLID: i32 = movement::CONTENTS_SOLID;
const CONTENTS_PLAYERCLIP: i32 = movement::CONTENTS_PLAYERCLIP;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    None,
    Player,
    Cube,
}

#[derive(Clone, Copy, Default)]
struct ClientPrivate {
    connected: bool,
    spawned: bool,
    need_spawn_angles: bool,
    spawn_yaw: f32,
}

/// Private game state: everything the engine does not
/// read. The shared half lives in the [`NativeWorld`]
/// beside it, which is the split that lets a host query
/// borrow the world while the game holds this.
struct Private {
    kinds: Vec<Kind>,
    in_use: Vec<bool>,
    fall_vel: Vec<f32>,
    cube_center: Vec<Vec3>,
    clients: Vec<ClientPrivate>,
    num_entities: usize,
    max_clients: i32,
    level_time: i32,
    last_frame_time: i32,
    spawn_origin: Vec3,
    spawn_yaw: f32,
    have_spawn: bool,
    world_message: String,
    cube_model_name: String,
}

impl Private {
    fn new() -> Self {
        Self {
            kinds: Vec::new(),
            in_use: Vec::new(),
            fall_vel: Vec::new(),
            cube_center: Vec::new(),
            clients: alloc::vec![ClientPrivate::default(); MAX_CLIENTS],
            num_entities: 0,
            max_clients: MAX_CLIENTS as i32,
            level_time: 0,
            last_frame_time: 0,
            spawn_origin: [0.0, 0.0, 64.0],
            spawn_yaw: 0.0,
            have_spawn: false,
            world_message: String::new(),
            cube_model_name: String::new(),
        }
    }

    fn grow_to(&mut self, world: &mut NativeWorld, count: usize) {
        if world.entities.len() < count {
            world.entities.resize(count, SharedEntity::default());
        }
        if self.kinds.len() < count {
            self.kinds.resize(count, Kind::None);
            self.in_use.resize(count, false);
            self.fall_vel.resize(count, 0.0);
            self.cube_center.resize(count, [0.0; 3]);
        }
    }

    fn alloc_entity(&mut self, world: &mut NativeWorld) -> Result<usize, ModuleFault> {
        for i in MAX_CLIENTS..self.num_entities {
            if !self.in_use[i] {
                self.reset_entity(world, i);
                return Ok(i);
            }
        }
        if self.num_entities >= ENTITYNUM_MAX_NORMAL {
            return Err(ModuleFault::fatal("pushcube: out of entities"));
        }
        let i = self.num_entities;
        self.num_entities += 1;
        self.grow_to(world, self.num_entities);
        self.reset_entity(world, i);
        Ok(i)
    }

    fn reset_entity(&mut self, world: &mut NativeWorld, i: usize) {
        world.entities[i] = SharedEntity::default();
        entity_state::set_number(&mut world.entities[i].state, i as i32);
        world.entities[i].owner = ENTITYNUM_NONE;
        self.in_use[i] = true;
        self.kinds[i] = Kind::None;
        self.fall_vel[i] = 0.0;
        self.cube_center[i] = [0.0; 3];
    }

    fn set_cube_displacement(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
        idx: usize,
        displacement: Vec3,
    ) {
        let level_time = self.level_time;
        let ent = &mut world.entities[idx];
        entity_state::set_origin(&mut ent.state, displacement);
        entity_state::set_pos_tr_base(&mut ent.state, displacement);
        entity_state::set_pos_tr_type(&mut ent.state, TR_INTERPOLATE);
        entity_state::set_pos_tr_time(&mut ent.state, level_time);
        entity_state::set_pos_tr_duration(&mut ent.state, 0);
        entity_state::set_pos_tr_delta(&mut ent.state, [0.0; 3]);
        ent.origin = displacement;
        entity_state::set_angles(&mut ent.state, [0.0; 3]);
        entity_state::set_apos_tr_base(&mut ent.state, [0.0; 3]);
        entity_state::set_apos_tr_type(&mut ent.state, TR_STATIONARY);
        ent.angles = [0.0; 3];
        host.link_entity(world, idx);
    }

    fn spawn_cube(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
        model: &str,
        origin_key: Vec3,
    ) -> Result<(), ModuleFault> {
        let idx = self.alloc_entity(world)?;
        self.kinds[idx] = Kind::Cube;
        entity_state::set_e_type(&mut world.entities[idx].state, ET_MOVER);
        world.entities[idx].sv_flags = SVF_USE_CURRENT_ORIGIN;

        host.set_brush_model(world, idx, model);
        entity_state::set_solid(&mut world.entities[idx].state, movement::SOLID_BMODEL);

        let ent = &world.entities[idx];
        let origin_inside_brush =
            (0..3).all(|i| origin_key[i] >= ent.mins[i] && origin_key[i] <= ent.maxs[i]);
        let displacement = if origin_inside_brush {
            self.cube_center[idx] = origin_key;
            [0.0; 3]
        } else {
            self.cube_center[idx] = [0.0; 3];
            origin_key
        };
        self.set_cube_displacement(world, host, idx, displacement);

        self.cube_model_name = truncate(model, 16);
        let ent = &world.entities[idx];
        host.print(&alloc::format!(
            "pushcube: cube entity {} model {} bounds ({:.0} {:.0} {:.0})..({:.0} {:.0} {:.0})\n",
            entity_state::number(&ent.state),
            model,
            ent.mins[0],
            ent.mins[1],
            ent.mins[2],
            ent.maxs[0],
            ent.maxs[1],
            ent.maxs[2]
        ));
        Ok(())
    }

    /// Parse one { ... } block. Returns false when
    /// exhausted.
    fn parse_entity(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
    ) -> Result<bool, ModuleFault> {
        let mut classname = String::new();
        let mut model = String::new();
        let mut message = String::new();
        let mut origin: Vec3 = [0.0; 3];
        let mut angle = 0.0f32;

        let Some(token) = host.entity_token() else {
            return Ok(false);
        };
        if token != "{" {
            return Err(ModuleFault::fatal(
                "pushcube: entity string does not start with {",
            ));
        }
        loop {
            let Some(key) = host.entity_token() else {
                return Err(ModuleFault::fatal(
                    "pushcube: unterminated entity in entity string",
                ));
            };
            if key == "}" {
                break;
            }
            let Some(value) = host.entity_token() else {
                return Err(ModuleFault::fatal("pushcube: entity key without a value"));
            };
            match key.as_str() {
                "classname" => classname = truncate(&value, 64),
                "model" => model = truncate(&value, 64),
                "origin" => {
                    let mut parts = value.split_whitespace();
                    for slot in origin.iter_mut() {
                        *slot = parts
                            .next()
                            .map(|part| part.parse::<f32>().unwrap_or(0.0))
                            .unwrap_or(0.0);
                    }
                }
                "angle" => angle = value.parse::<f32>().unwrap_or(0.0),
                "message" => message = truncate(&value, MAX_STRING_CHARS),
                _ => {}
            }
        }

        match classname.as_str() {
            "worldspawn" => {
                self.world_message = truncate(&message, MAX_STRING_CHARS);
            }
            "func_pushcube" => {
                let model = if model.is_empty() {
                    String::from("*1")
                } else {
                    model
                };
                self.spawn_cube(world, host, &model, origin)?;
            }
            "info_player_deathmatch" | "info_player_start" if !self.have_spawn => {
                self.spawn_origin = origin;
                self.spawn_yaw = angle;
                self.have_spawn = true;
            }
            _ => {}
        }
        Ok(true)
    }

    fn game_init(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
        init_level_time: i32,
    ) -> Result<(), ModuleFault> {
        self.level_time = init_level_time;
        self.last_frame_time = init_level_time;
        *world = NativeWorld::new(MAX_CLIENTS, MAX_CLIENTS);
        self.kinds.clear();
        self.in_use.clear();
        self.fall_vel.clear();
        self.cube_center.clear();
        self.grow_to(world, MAX_CLIENTS);
        for client in self.clients.iter_mut() {
            *client = ClientPrivate::default();
        }
        self.have_spawn = false;
        self.world_message.clear();
        self.cube_model_name.clear();
        self.spawn_origin = [0.0, 0.0, 64.0];
        self.spawn_yaw = 0.0;

        let mut max_clients = host.cvar_value("sv_maxclients").integer;
        if !(1..=MAX_CLIENTS as i32).contains(&max_clients) {
            max_clients = MAX_CLIENTS as i32;
        }
        self.max_clients = max_clients;

        self.num_entities = MAX_CLIENTS;
        for i in 0..MAX_CLIENTS {
            entity_state::set_number(&mut world.entities[i].state, i as i32);
            entity_state::set_e_type(&mut world.entities[i].state, ET_INVISIBLE);
            world.entities[i].owner = ENTITYNUM_NONE;
            self.kinds[i] = Kind::Player;
        }

        while self.parse_entity(world, host)? {}

        if !self.have_spawn {
            host.print("pushcube: WARNING no info_player_deathmatch, spawning at 0 0 64\n");
        }
        if self.cube_model_name.is_empty() {
            host.print("pushcube: WARNING no func_pushcube in this map\n");
        }

        host.set_configstring(CS_GAME_VERSION, GAME_VERSION);
        host.set_configstring(CS_LEVEL_START_TIME, &alloc::format!("{}", self.level_time));
        let message = self.world_message.clone();
        host.set_configstring(CS_MESSAGE, &message);
        if !self.cube_model_name.is_empty() {
            let name = self.cube_model_name.clone();
            host.set_configstring(CS_MODELS + 1, &name);
        }

        host.print("pushcube: game initialized\n");
        Ok(())
    }

    fn sync_player_entity(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
        client_num: usize,
    ) {
        let level_time = self.level_time;
        let ps = world.players[client_num];
        let origin = player_state::origin(&ps);
        let velocity = player_state::velocity(&ps);
        let yaw = player_state::viewangles(&ps)[movement::YAW];
        let ent = &mut world.entities[client_num];
        entity_state::set_e_type(&mut ent.state, ET_PLAYER);
        entity_state::set_client_num(&mut ent.state, client_num as i32);
        entity_state::set_origin(&mut ent.state, origin);
        entity_state::set_pos_tr_base(&mut ent.state, origin);
        entity_state::set_pos_tr_type(&mut ent.state, TR_INTERPOLATE);
        entity_state::set_pos_tr_time(&mut ent.state, level_time);
        entity_state::set_pos_tr_duration(&mut ent.state, 0);
        entity_state::set_pos_tr_delta(&mut ent.state, velocity);
        entity_state::set_angles(&mut ent.state, [0.0, yaw, 0.0]);
        entity_state::set_apos_tr_base(&mut ent.state, [0.0, yaw, 0.0]);
        entity_state::set_apos_tr_type(&mut ent.state, TR_INTERPOLATE);
        entity_state::set_ground_entity_num(&mut ent.state, player_state::ground_entity_num(&ps));
        entity_state::set_weapon(&mut ent.state, WP_NONE);
        ent.origin = origin;
        ent.angles = [0.0, yaw, 0.0];
        ent.mins = PLAYER_MINS;
        ent.maxs = PLAYER_MAXS;
        ent.contents = CONTENTS_BODY;
        host.link_entity(world, client_num);
    }

    fn spawn_player(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
        client_num: usize,
    ) {
        let spawn_origin = self.spawn_origin;
        let spawn_yaw = self.spawn_yaw;
        let ps = &mut world.players[client_num];
        *ps = [Word::default(); 117];
        let mut origin = spawn_origin;
        origin[2] += 9.0;
        player_state::set_origin(ps, origin);
        player_state::set_velocity(ps, [0.0; 3]);
        player_state::set_viewangles(ps, [0.0, spawn_yaw, 0.0]);
        player_state::set_pm_type(ps, PM_NORMAL);
        player_state::set_gravity(ps, MoveConfig::PUSHCUBE.gravity as i32);
        player_state::set_speed(ps, MoveConfig::PUSHCUBE.speed as i32);
        player_state::set_viewheight(ps, DEFAULT_VIEWHEIGHT);
        player_state::set_ground_entity_num(ps, ENTITYNUM_NONE);
        player_state::set_client_num(ps, client_num as i32);
        player_state::set_weapon(ps, WP_NONE);
        player_state::set_stat(ps, STAT_HEALTH, 100);
        player_state::set_stat(ps, STAT_MAX_HEALTH, 100);
        self.clients[client_num].spawned = true;
        self.clients[client_num].need_spawn_angles = true;
        self.clients[client_num].spawn_yaw = spawn_yaw;

        self.in_use[client_num] = true;
        self.sync_player_entity(world, host, client_num);
        host.print(&alloc::format!(
            "pushcube: client {} spawned at {:.0} {:.0} {:.0}\n",
            client_num,
            origin[0],
            origin[1],
            origin[2]
        ));
    }

    fn cube_trace(
        &self,
        world: &NativeWorld,
        host: &mut dyn GameHost,
        cube: usize,
        delta: Vec3,
    ) -> Trace {
        let ent = &world.entities[cube];
        let start = movement::vec::add(ent.origin, self.cube_center[cube]);
        let end = movement::vec::add(start, delta);
        let mut mins = [0.0; 3];
        let mut maxs = [0.0; 3];
        for i in 0..3 {
            mins[i] = ent.mins[i] + 1.5;
            maxs[i] = ent.maxs[i] - 1.5;
        }
        host.trace(
            world,
            start,
            mins,
            maxs,
            end,
            entity_state::number(&ent.state),
            CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
        )
    }

    fn try_push_cube(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
        cube: usize,
        delta: Vec3,
    ) -> Option<f32> {
        let start = world.entities[cube].origin;
        let tr = self.cube_trace(world, host, cube, delta);
        if tr.start_solid || tr.all_solid || tr.fraction <= 0.0 {
            return None;
        }
        let displacement = movement::vec::ma(start, tr.fraction, delta);
        self.set_cube_displacement(world, host, cube, displacement);
        Some(tr.fraction)
    }

    fn cube_gravity(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
        cube: usize,
        dt: f32,
    ) {
        let start = world.entities[cube].origin;
        let probe = self.cube_trace(world, host, cube, [0.0, 0.0, -1.0]);
        if probe.fraction < 1.0 {
            self.fall_vel[cube] = 0.0;
            return;
        }

        let mut fall_vel = self.fall_vel[cube] - MoveConfig::PUSHCUBE.gravity * dt;
        if fall_vel < -1000.0 {
            fall_vel = -1000.0;
        }
        self.fall_vel[cube] = fall_vel;
        let fall_delta = [0.0, 0.0, fall_vel * dt];
        let tr = self.cube_trace(world, host, cube, fall_delta);
        if tr.start_solid || tr.all_solid {
            self.fall_vel[cube] = 0.0;
            return;
        }
        let displacement = movement::vec::ma(start, tr.fraction, fall_delta);
        self.set_cube_displacement(world, host, cube, displacement);
        if tr.fraction < 1.0 {
            self.fall_vel[cube] = 0.0;
        }
    }
}

/// The game-side world for shared movement: host traces
/// over the split world, plus the cube-push slide hook.
/// The hook is the one piece of movement that is game
/// policy rather than physics: when a slide hits a cube,
/// shove it by the remaining horizontal motion first and
/// let the player follow by however far the cube actually
/// moved. A predicting cgame has no such hook and clips
/// instead; that divergence is inherent to pushing.
struct PushWorld<'a> {
    host: &'a mut dyn GameHost,
    world: &'a mut NativeWorld,
    private: &'a mut Private,
}

impl World for PushWorld<'_> {
    fn trace(
        &mut self,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        pass_entity_num: i32,
        content_mask: i32,
    ) -> Trace {
        self.host.trace(
            self.world,
            start,
            mins,
            maxs,
            end,
            pass_entity_num,
            content_mask,
        )
    }

    fn point_contents(&mut self, point: Vec3, pass_entity_num: i32) -> i32 {
        self.host.point_contents(self.world, point, pass_entity_num)
    }

    fn slide_hit(&mut self, entity_num: i32, remaining: &mut Vec3) -> SlideHit {
        if entity_num >= MAX_CLIENTS as i32
            && (entity_num as usize) < self.private.num_entities
            && self.private.kinds[entity_num as usize] == Kind::Cube
        {
            let push_delta = [remaining[0], remaining[1], 0.0];
            if movement::vec::length(push_delta) > 0.001
                && let Some(moved) = self.private.try_push_cube(
                    self.world,
                    self.host,
                    entity_num as usize,
                    push_delta,
                )
            {
                if moved < 1.0 {
                    *remaining = movement::vec::scale(*remaining, moved);
                }
                return SlideHit::Consumed;
            }
        }
        SlideHit::Clip
    }
}

/// The push-cube game module. Construct one per map load
/// through the app `ModuleSpec`; nothing carries over
/// between instances except what the engine keeps.
pub struct PushcubeGame {
    world: NativeWorld,
    private: Private,
}

impl Default for PushcubeGame {
    fn default() -> Self {
        Self::new()
    }
}

impl PushcubeGame {
    pub fn new() -> Self {
        Self {
            world: NativeWorld::default(),
            private: Private::new(),
        }
    }
}

/// Constructor for the app `ModuleSpec` game slot.
pub fn module() -> Box<dyn GameModule> {
    Box::new(PushcubeGame::new())
}

impl GameModule for PushcubeGame {
    fn dispatch(
        &mut self,
        host: &mut dyn GameHost,
        call: GameCall,
    ) -> Result<GameAnswer, ModuleFault> {
        let Self { world, private } = self;
        match call {
            GameCall::Init { level_time_ms, .. } => {
                private.game_init(world, host, level_time_ms)?;
                Ok(GameAnswer::Done)
            }
            GameCall::Shutdown { .. } => {
                host.print("pushcube: shutdown\n");
                Ok(GameAnswer::Done)
            }
            GameCall::ClientConnect { seat, .. } => {
                let client_num = seat.get() as i32;
                if client_num < 0 || client_num >= private.max_clients {
                    return Ok(GameAnswer::ClientConnect {
                        allow: false,
                        deny_reason: String::from("Server is full"),
                    });
                }
                private.clients[seat.index()].connected = true;
                private.clients[seat.index()].spawned = false;
                Ok(GameAnswer::ClientConnect {
                    allow: true,
                    deny_reason: String::new(),
                })
            }
            GameCall::ClientBegin { seat } => {
                // Before Init the world is empty; indexing it
                // would panic, and a panic aborts the instance.
                if (seat.get() as i32) < private.max_clients
                    && seat.index() < world.players.len()
                    && seat.index() < world.entities.len()
                    && seat.index() < private.in_use.len()
                {
                    private.clients[seat.index()].connected = true;
                    private.spawn_player(world, host, seat.index());
                }
                Ok(GameAnswer::Done)
            }
            GameCall::ClientUserInfoChanged { .. } | GameCall::ClientCommand { .. } => {
                Ok(GameAnswer::Done)
            }
            GameCall::ClientDisconnect { seat } => {
                if seat.index() < MAX_CLIENTS
                    && seat.index() < world.entities.len()
                    && seat.index() < private.in_use.len()
                {
                    let idx = seat.index();
                    host.unlink_entity(world, idx);
                    private.in_use[idx] = false;
                    entity_state::set_e_type(&mut world.entities[idx].state, ET_INVISIBLE);
                    entity_state::set_solid(&mut world.entities[idx].state, 0);
                    world.entities[idx].contents = 0;
                    private.clients[idx].connected = false;
                    private.clients[idx].spawned = false;
                }
                Ok(GameAnswer::Done)
            }
            GameCall::ClientThink { seat } => {
                client_think(private, world, host, seat);
                Ok(GameAnswer::Done)
            }
            GameCall::RunFrame { level_time_ms } => {
                run_frame(private, world, host, level_time_ms);
                Ok(GameAnswer::Done)
            }
            GameCall::ConsoleCommand => Ok(GameAnswer::ConsoleCommand { handled: false }),
            GameCall::BotAiStartFrame { .. } => Ok(GameAnswer::Done),
        }
    }

    fn with_world_entities(&mut self, f: &mut dyn FnMut(&mut dyn WorldEntities)) {
        f(&mut self.world);
    }
}

fn client_think(
    private: &mut Private,
    world: &mut NativeWorld,
    host: &mut dyn GameHost,
    seat: Seat,
) {
    let idx = seat.index();
    if (seat.get() as i32) >= private.max_clients || idx >= MAX_CLIENTS {
        return;
    }
    if !private.clients[idx].connected {
        return;
    }
    if !private.clients[idx].spawned {
        private.spawn_player(world, host, idx);
    }

    let Some(cmd) = host.user_cmd(seat) else {
        return;
    };

    // Movement runs on a typed copy of the player state:
    // the world adapter borrows the private state for the
    // cube-push hook, so it cannot also borrow the client
    // slot. The copy is written back whether or not the
    // command carried time, matching the guest module.
    let mut state = MoveState::from_player_state(&world.players[idx]);
    if private.clients[idx].need_spawn_angles {
        let spawn_yaw = private.clients[idx].spawn_yaw;
        state.delta_angles[movement::PITCH] = -cmd.angles[movement::PITCH];
        state.delta_angles[movement::YAW] =
            movement::angle2short(spawn_yaw) - cmd.angles[movement::YAW];
        state.delta_angles[movement::ROLL] = -cmd.angles[movement::ROLL];
        private.clients[idx].need_spawn_angles = false;
        state.command_time = cmd.server_time;
    }
    movement::update_view_angles(&mut state, &cmd);

    let moved = {
        let mut push_world = PushWorld {
            host,
            world,
            private,
        };
        let mut pm = Pmove {
            state: &mut state,
            cmd,
            tracemask: movement::MASK_PLAYERSOLID,
            pass_entity_num: seat.get() as i32,
            config: MoveConfig::PUSHCUBE,
            world: &mut push_world,
        };
        movement::pmove(&mut pm)
    };
    state.write_to(&mut world.players[idx]);
    if !moved {
        return;
    }
    private.sync_player_entity(world, host, idx);
}

fn run_frame(
    private: &mut Private,
    world: &mut NativeWorld,
    host: &mut dyn GameHost,
    new_level_time: i32,
) {
    let dt = ((new_level_time - private.last_frame_time) as f32 / 1000.0).clamp(0.0, 0.1);
    private.level_time = new_level_time;
    private.last_frame_time = new_level_time;

    for i in MAX_CLIENTS..private.num_entities {
        if private.in_use[i] && private.kinds[i] == Kind::Cube && dt > 0.0 {
            private.cube_gravity(world, host, i, dt);
        }
    }
    for i in 0..private.max_clients.max(0) as usize {
        if private.clients[i].connected && private.clients[i].spawned {
            private.sync_player_entity(world, host, i);
        }
    }
}

/// Q_strncpyz: copy at most size-1 chars.
fn truncate(text: &str, size: usize) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if out.len() + ch.len_utf8() >= size {
            break;
        }
        out.push(ch);
    }
    out
}
