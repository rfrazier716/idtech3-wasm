//! Push-cube game module in Rust: the M3 proof guest.
//!
//! This is a behavior port of `examples/push-cube/code/game/
//! pushcube_game.c`. Same entity logic, same trap usage, same print
//! strings, same `func_pushcube` brush entity. It compiles to an
//! ordinary `qagame.qvm` through the guest pipeline (rustc to wasm32
//! as an invisible intermediate, `tools/wasm2qvm` translation, q3asm
//! with the generated game syscall table) and runs beside the C
//! cgame in the same pk3 overlay as the C example.
//!
//! Trap declarations come from the M1 generated bindings and shared
//! struct layouts from the M4 generated shared types, both included
//! by path; `types.rs` carries the include and the hand-defined
//! constants.
//! One deliberate difference from the C source: the stray fragment at
//! pushcube_game.c:909 (the tail of a debug print that q3lcc rejects
//! and recovers from) is not reproduced. It was meant to print the
//! player velocity and ground entity after each ClientThink; the
//! intended behavior is no print, which is what the recovered C
//! module does and what this port does.
//!
//! State shape note: the runtime dispatch moves the state value out
//! of its cell per activation, so a state holding 1024 entities
//! cannot live in the cell by value. The cell holds a `Box<Game>`;
//! the entity and client arrays are heap allocations at stable
//! addresses, which `trap_LocateGameData` requires. A runtime
//! in-place dispatch would remove the box; flagged for M4.

#![no_std]

extern crate alloc;

mod types;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_char;
use qvm_runtime::math;
use types::*;

#[path = "../../../harness/checks/qvm-traps/generated/game_traps.rs"]
mod traps;

// The entity and client arrays plus formatting headroom. BSS cost,
// not file size; see guest/README.md memory layout.
qvm_runtime::arena_allocator!(768 * 1024);
qvm_runtime::panic_handler!();
qvm_runtime::guest_state!(Box<Game>);

const PLAYER_MINS_X: f32 = -15.0;
const PLAYER_MAXS_X: f32 = 15.0;
const PLAYER_MINS_Z: f32 = -24.0;
const PLAYER_MAXS_Z: f32 = 32.0;

const MOVE_SPEED: f32 = 320.0;
const MOVE_ACCEL: f32 = 10.0;
const MOVE_AIR_ACCEL: f32 = 1.0;
const MOVE_FRICTION: f32 = 6.0;
const MOVE_GRAVITY: f32 = 800.0;
const JUMP_VELOCITY: f32 = 270.0;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    None,
    Player,
    Cube,
}

/// gentity_t: published prefix (s, r) then module-private fields.
#[repr(C)]
#[derive(Clone, Copy)]
struct Gentity {
    s: EntityState,
    r: EntityShared,
    inuse: i32,
    kind: i32,
    fall_vel: f32,
    cube_center: Vec3,
}

impl Default for Gentity {
    fn default() -> Self {
        Gentity {
            s: EntityState::default(),
            r: EntityShared::default(),
            inuse: 0,
            kind: 0,
            fall_vel: 0.0,
            cube_center: [0.0; 3],
        }
    }
}

/// gclient_t: playerState first, then private fields.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Gclient {
    ps: PlayerState,
    connected: i32,
    spawned: i32,
    need_spawn_angles: i32,
    spawn_yaw: f32,
}

struct Game {
    entities: Vec<Gentity>,
    clients: Vec<Gclient>,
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

impl Game {
    fn new() -> Box<Game> {
        Box::new(Game {
            entities: alloc::vec![Gentity::default(); MAX_GENTITIES],
            clients: alloc::vec![Gclient::default(); MAX_CLIENTS],
            num_entities: 0,
            max_clients: MAX_CLIENTS as i32,
            level_time: 0,
            last_frame_time: 0,
            spawn_origin: [0.0; 3],
            spawn_yaw: 0.0,
            have_spawn: false,
            world_message: String::new(),
            cube_model_name: String::new(),
        })
    }

    fn ent_ptr(&mut self, i: usize) -> *mut Gentity {
        &mut self.entities[i] as *mut Gentity
    }

    fn locate_game_data(&mut self) {
        unsafe {
            traps::trap_LocateGameData(
                self.entities.as_mut_ptr() as *mut traps::Gentity,
                self.num_entities as i32,
                core::mem::size_of::<Gentity>() as i32,
                &mut self.clients[0].ps as *mut PlayerState as *mut traps::PlayerState,
                core::mem::size_of::<Gclient>() as i32,
            );
        }
    }

    fn alloc_entity(&mut self) -> usize {
        for i in MAX_CLIENTS..self.num_entities {
            if self.entities[i].inuse == 0 {
                self.entities[i] = Gentity::default();
                self.entities[i].inuse = 1;
                self.entities[i].s.number = i as i32;
                self.entities[i].r.owner_num = ENTITYNUM_NONE;
                return i;
            }
        }
        if self.num_entities >= ENTITYNUM_MAX_NORMAL {
            fatal(b"pushcube: out of entities\0");
        }
        let i = self.num_entities;
        self.entities[i] = Gentity::default();
        self.entities[i].inuse = 1;
        self.entities[i].s.number = i as i32;
        self.entities[i].r.owner_num = ENTITYNUM_NONE;
        self.num_entities += 1;
        self.locate_game_data();
        i
    }

    fn set_cube_displacement(&mut self, idx: usize, displacement: Vec3) {
        let level_time = self.level_time;
        let ent = &mut self.entities[idx];
        ent.s.origin = displacement;
        ent.s.pos.tr_base = displacement;
        ent.s.pos.tr_type = TR_INTERPOLATE;
        ent.s.pos.tr_time = level_time;
        ent.s.pos.tr_duration = 0;
        ent.s.pos.tr_delta = [0.0; 3];
        ent.r.current_origin = displacement;
        ent.s.angles = [0.0; 3];
        ent.s.apos.tr_base = [0.0; 3];
        ent.s.apos.tr_type = TR_STATIONARY;
        ent.r.current_angles = [0.0; 3];
        let ptr = self.ent_ptr(idx);
        unsafe { traps::trap_LinkEntity(ptr as *mut traps::Gentity) };
    }

    fn spawn_cube(&mut self, model: &str, origin_key: Vec3) {
        let idx = self.alloc_entity();
        self.entities[idx].kind = Kind::Cube as i32;
        self.entities[idx].s.e_type = ET_MOVER;
        self.entities[idx].r.sv_flags = SVF_USE_CURRENT_ORIGIN;

        let model_z = nul(model);
        let ptr = self.ent_ptr(idx);
        unsafe {
            traps::trap_SetBrushModel(
                ptr as *mut traps::Gentity,
                model_z.as_ptr() as *const c_char,
            )
        };
        self.entities[idx].s.solid = SOLID_BMODEL;

        let ent = &self.entities[idx];
        let origin_inside_brush = (0..3).all(|i| {
            origin_key[i] >= ent.r.mins[i] && origin_key[i] <= ent.r.maxs[i]
        });
        let displacement = if origin_inside_brush {
            self.entities[idx].cube_center = origin_key;
            [0.0; 3]
        } else {
            self.entities[idx].cube_center = [0.0; 3];
            origin_key
        };
        self.set_cube_displacement(idx, displacement);

        self.cube_model_name = truncate(model, 16);
        let ent = &self.entities[idx];
        let mut line = String::from("pushcube: cube entity ");
        push_i32(&mut line, ent.s.number);
        line.push_str(" model ");
        line.push_str(model);
        line.push_str(" bounds (");
        push_f32_0(&mut line, ent.r.mins[0]);
        line.push(' ');
        push_f32_0(&mut line, ent.r.mins[1]);
        line.push(' ');
        push_f32_0(&mut line, ent.r.mins[2]);
        line.push_str(")..(");
        push_f32_0(&mut line, ent.r.maxs[0]);
        line.push(' ');
        push_f32_0(&mut line, ent.r.maxs[1]);
        line.push(' ');
        push_f32_0(&mut line, ent.r.maxs[2]);
        line.push_str(")\n");
        print(&line);
    }

    /// Parse one { ... } block. Returns false when exhausted.
    fn parse_entity(&mut self) -> bool {
        let mut classname = String::new();
        let mut model = String::new();
        let mut message = String::new();
        let mut origin: Vec3 = [0.0; 3];
        let mut angle = 0.0f32;

        let token = match entity_token() {
            Some(t) => t,
            None => return false,
        };
        if token != "{" {
            fatal(b"pushcube: entity string does not start with {\0");
        }
        loop {
            let key = match entity_token() {
                Some(k) => k,
                None => fatal(b"pushcube: unterminated entity in entity string\0"),
            };
            if key == "}" {
                break;
            }
            let value = match entity_token() {
                Some(v) => v,
                None => fatal(b"pushcube: entity key without a value\0"),
            };
            match key.as_str() {
                "classname" => classname = truncate(&value, 64),
                "model" => model = truncate(&value, 64),
                "origin" => {
                    let mut parts = value.split_whitespace();
                    for slot in origin.iter_mut() {
                        *slot = parts
                            .next()
                            .map(parse_f32)
                            .unwrap_or(0.0);
                    }
                }
                "angle" => angle = parse_f32(&value),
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
                self.spawn_cube(&model, origin);
            }
            "info_player_deathmatch" | "info_player_start" => {
                if !self.have_spawn {
                    self.spawn_origin = origin;
                    self.spawn_yaw = angle;
                    self.have_spawn = true;
                }
            }
            _ => {}
        }
        true
    }

    fn game_init(&mut self, init_level_time: i32) {
        self.level_time = init_level_time;
        self.last_frame_time = init_level_time;
        for ent in self.entities.iter_mut() {
            *ent = Gentity::default();
        }
        for client in self.clients.iter_mut() {
            *client = Gclient::default();
        }
        self.have_spawn = false;
        self.world_message.clear();
        self.cube_model_name.clear();
        self.spawn_origin = [0.0, 0.0, 64.0];
        self.spawn_yaw = 0.0;

        let name = nul("sv_maxclients");
        let mut max_clients =
            unsafe { traps::trap_Cvar_VariableIntegerValue(name.as_ptr() as *const c_char) };
        if !(1..=MAX_CLIENTS as i32).contains(&max_clients) {
            max_clients = MAX_CLIENTS as i32;
        }
        self.max_clients = max_clients;

        self.num_entities = MAX_CLIENTS;
        for i in 0..MAX_CLIENTS {
            self.entities[i].s.number = i as i32;
            self.entities[i].s.e_type = ET_INVISIBLE;
            self.entities[i].r.owner_num = ENTITYNUM_NONE;
            self.entities[i].kind = Kind::Player as i32;
        }
        self.locate_game_data();

        while self.parse_entity() {}

        if !self.have_spawn {
            print("pushcube: WARNING no info_player_deathmatch, spawning at 0 0 64\n");
        }
        if self.cube_model_name.is_empty() {
            print("pushcube: WARNING no func_pushcube in this map\n");
        }

        set_configstring(CS_GAME_VERSION, "pushcube-1");
        let mut start = String::new();
        push_i32(&mut start, self.level_time);
        set_configstring(CS_LEVEL_START_TIME, &start);
        let message = self.world_message.clone();
        set_configstring(CS_MESSAGE, &message);
        if !self.cube_model_name.is_empty() {
            let name = self.cube_model_name.clone();
            set_configstring(CS_MODELS + 1, &name);
        }

        print("pushcube: game initialized\n");
    }

    fn sync_player_entity(&mut self, client_num: usize) {
        let level_time = self.level_time;
        let ps = self.clients[client_num].ps;
        let ent = &mut self.entities[client_num];
        ent.s.e_type = ET_PLAYER;
        ent.s.client_num = client_num as i32;
        ent.s.origin = ps.origin;
        ent.s.pos.tr_base = ps.origin;
        ent.s.pos.tr_type = TR_INTERPOLATE;
        ent.s.pos.tr_time = level_time;
        ent.s.pos.tr_duration = 0;
        ent.s.pos.tr_delta = ps.velocity;
        ent.s.angles = [0.0, ps.viewangles[YAW], 0.0];
        ent.s.apos.tr_base = ent.s.angles;
        ent.s.apos.tr_type = TR_INTERPOLATE;
        ent.s.ground_entity_num = ps.ground_entity_num;
        ent.s.weapon = WP_NONE;
        ent.r.current_origin = ps.origin;
        ent.r.current_angles = ent.s.angles;
        ent.r.mins = [PLAYER_MINS_X, PLAYER_MINS_X, PLAYER_MINS_Z];
        ent.r.maxs = [PLAYER_MAXS_X, PLAYER_MAXS_X, PLAYER_MAXS_Z];
        ent.r.contents = CONTENTS_BODY;
        let ptr = self.ent_ptr(client_num);
        unsafe { traps::trap_LinkEntity(ptr as *mut traps::Gentity) };
    }

    fn spawn_player(&mut self, client_num: usize) {
        let spawn_origin = self.spawn_origin;
        let spawn_yaw = self.spawn_yaw;
        let client = &mut self.clients[client_num];
        client.ps = PlayerState::default();
        client.ps.origin = spawn_origin;
        client.ps.origin[2] += 9.0;
        client.ps.velocity = [0.0; 3];
        client.ps.viewangles = [0.0, spawn_yaw, 0.0];
        client.ps.pm_type = PM_NORMAL;
        client.ps.gravity = MOVE_GRAVITY as i32;
        client.ps.speed = MOVE_SPEED as i32;
        client.ps.viewheight = DEFAULT_VIEWHEIGHT;
        client.ps.ground_entity_num = ENTITYNUM_NONE;
        client.ps.client_num = client_num as i32;
        client.ps.weapon = WP_NONE;
        client.ps.stats[STAT_HEALTH] = 100;
        client.ps.stats[STAT_MAX_HEALTH] = 100;
        client.spawned = 1;
        client.need_spawn_angles = 1;
        client.spawn_yaw = spawn_yaw;

        self.entities[client_num].inuse = 1;
        self.sync_player_entity(client_num);
        let origin = self.clients[client_num].ps.origin;
        let mut line = String::from("pushcube: client ");
        push_i32(&mut line, client_num as i32);
        line.push_str(" spawned at ");
        push_f32_0(&mut line, origin[0]);
        line.push(' ');
        push_f32_0(&mut line, origin[1]);
        line.push(' ');
        push_f32_0(&mut line, origin[2]);
        line.push('\n');
        print(&line);
    }

    fn client_connect(&mut self, client_num: i32) -> i32 {
        if client_num < 0 || client_num >= self.max_clients {
            return b"Server is full\0".as_ptr() as i32;
        }
        self.clients[client_num as usize].connected = 1;
        self.clients[client_num as usize].spawned = 0;
        0
    }

    fn client_begin(&mut self, client_num: i32) {
        if client_num < 0 || client_num >= self.max_clients {
            return;
        }
        self.clients[client_num as usize].connected = 1;
        self.spawn_player(client_num as usize);
    }

    fn client_disconnect(&mut self, client_num: i32) {
        if client_num < 0 || client_num >= MAX_CLIENTS as i32 {
            return;
        }
        let idx = client_num as usize;
        let ptr = self.ent_ptr(idx);
        unsafe { traps::trap_UnlinkEntity(ptr as *mut traps::Gentity) };
        self.entities[idx].inuse = 0;
        self.entities[idx].s.e_type = ET_INVISIBLE;
        self.entities[idx].s.solid = 0;
        self.entities[idx].r.contents = 0;
        self.clients[idx].connected = 0;
        self.clients[idx].spawned = 0;
    }

    fn cube_trace(&self, cube: usize, delta: Vec3) -> Trace {
        let ent = &self.entities[cube];
        let start = add(ent.r.current_origin, ent.cube_center);
        let end = add(start, delta);
        let mut mins = [0.0; 3];
        let mut maxs = [0.0; 3];
        for i in 0..3 {
            mins[i] = ent.r.mins[i] + 1.5;
            maxs[i] = ent.r.maxs[i] - 1.5;
        }
        trace(
            start,
            mins,
            maxs,
            end,
            ent.s.number,
            CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
        )
    }

    fn try_push_cube(&mut self, cube: usize, delta: Vec3) -> Option<f32> {
        let start = self.entities[cube].r.current_origin;
        let tr = self.cube_trace(cube, delta);
        if tr.startsolid != 0 || tr.allsolid != 0 || tr.fraction <= 0.0 {
            return None;
        }
        let displacement = ma(start, tr.fraction, delta);
        self.set_cube_displacement(cube, displacement);
        Some(tr.fraction)
    }

    fn ground_check(&self, client_num: usize, origin: Vec3) -> i32 {
        let mins = [PLAYER_MINS_X, PLAYER_MINS_X, PLAYER_MINS_Z];
        let maxs = [PLAYER_MAXS_X, PLAYER_MAXS_X, PLAYER_MAXS_Z];
        let mut end = origin;
        end[2] -= 1.0;
        let tr = trace(origin, mins, maxs, end, client_num as i32, MASK_PLAYERSOLID);
        if tr.fraction < 1.0 && tr.plane.normal[2] > 0.7 {
            tr.entity_num
        } else {
            ENTITYNUM_NONE
        }
    }

    fn slide_move(&mut self, client_num: usize, dt: f32) {
        let mins = [PLAYER_MINS_X, PLAYER_MINS_X, PLAYER_MINS_Z];
        let maxs = [PLAYER_MAXS_X, PLAYER_MAXS_X, PLAYER_MAXS_Z];
        let ps = &mut self.clients[client_num].ps;
        let mut remaining = scale(ps.velocity, dt);

        for _ in 0..4 {
            if length(remaining) < 0.001 {
                break;
            }
            let origin = self.clients[client_num].ps.origin;
            let end = add(origin, remaining);
            let tr = trace(origin, mins, maxs, end, client_num as i32, MASK_PLAYERSOLID);

            if tr.startsolid != 0 || tr.allsolid != 0 {
                self.clients[client_num].ps.origin = end;
                break;
            }

            self.clients[client_num].ps.origin = tr.endpos;
            if tr.fraction >= 1.0 {
                break;
            }
            remaining = scale(remaining, 1.0 - tr.fraction);

            let hit = tr.entity_num;
            if hit >= MAX_CLIENTS as i32
                && (hit as usize) < self.num_entities
                && self.entities[hit as usize].kind == Kind::Cube as i32
            {
                let push_delta = [remaining[0], remaining[1], 0.0];
                if length(push_delta) > 0.001 {
                    if let Some(moved) = self.try_push_cube(hit as usize, push_delta) {
                        if moved < 1.0 {
                            remaining = scale(remaining, moved);
                        }
                        continue;
                    }
                }
            }

            let into = dot(remaining, tr.plane.normal);
            if into < 0.0 {
                remaining = ma(remaining, -into, tr.plane.normal);
            }
            let ps = &mut self.clients[client_num].ps;
            let into = dot(ps.velocity, tr.plane.normal);
            if into < 0.0 {
                ps.velocity = ma(ps.velocity, -into, tr.plane.normal);
            }
            if tr.plane.normal[2] > 0.7 {
                ps.ground_entity_num = tr.entity_num;
            }
        }
    }

    fn move_step(&mut self, client_num: usize, cmd: &UserCmd, dt: f32) {
        let mut on_ground =
            self.clients[client_num].ps.ground_entity_num != ENTITYNUM_NONE;

        if on_ground {
            let ps = &mut self.clients[client_num].ps;
            let speed =
                math::sqrtf(ps.velocity[0] * ps.velocity[0] + ps.velocity[1] * ps.velocity[1]);
            if speed > 0.0 {
                let drop = speed * MOVE_FRICTION * dt;
                let scale = if speed - drop > 0.0 {
                    (speed - drop) / speed
                } else {
                    0.0
                };
                ps.velocity[0] *= scale;
                ps.velocity[1] *= scale;
            }
        }

        let yaw = self.clients[client_num].ps.viewangles[YAW];
        let (forward, right) = angle_vectors_yaw(yaw);
        let mut wish_dir = [
            forward[0] * cmd.forwardmove as f32 + right[0] * cmd.rightmove as f32,
            forward[1] * cmd.forwardmove as f32 + right[1] * cmd.rightmove as f32,
            0.0,
        ];
        let mut wish_speed = normalize(&mut wish_dir) * (MOVE_SPEED / 127.0);
        if wish_speed > MOVE_SPEED {
            wish_speed = MOVE_SPEED;
        }

        let accel = if on_ground { MOVE_ACCEL } else { MOVE_AIR_ACCEL };
        let ps = &mut self.clients[client_num].ps;
        let current_speed = dot(ps.velocity, wish_dir);
        let add_speed = wish_speed - current_speed;
        if add_speed > 0.0 {
            let mut accel_speed = accel * dt * wish_speed;
            if accel_speed > add_speed {
                accel_speed = add_speed;
            }
            ps.velocity = ma(ps.velocity, accel_speed, wish_dir);
        }

        if on_ground && cmd.upmove > 10 {
            ps.velocity[2] = JUMP_VELOCITY;
            ps.ground_entity_num = ENTITYNUM_NONE;
            on_ground = false;
        } else {
            ps.velocity[2] -= MOVE_GRAVITY * dt;
            if ps.velocity[2] < -1000.0 {
                ps.velocity[2] = -1000.0;
            }
        }
        let _ = on_ground;

        self.slide_move(client_num, dt);

        if self.clients[client_num].ps.velocity[2] <= 0.0 {
            let origin = self.clients[client_num].ps.origin;
            let ground = self.ground_check(client_num, origin);
            let ps = &mut self.clients[client_num].ps;
            ps.ground_entity_num = ground;
            if ps.ground_entity_num != ENTITYNUM_NONE && ps.velocity[2] < 0.0 {
                ps.velocity[2] = 0.0;
            }
        } else {
            self.clients[client_num].ps.ground_entity_num = ENTITYNUM_NONE;
        }
    }

    fn client_think(&mut self, client_num: i32) {
        if client_num < 0 || client_num >= self.max_clients {
            return;
        }
        let idx = client_num as usize;
        if self.clients[idx].connected == 0 {
            return;
        }
        if self.clients[idx].spawned == 0 {
            self.spawn_player(idx);
        }

        let mut cmd = UserCmd::default();
        unsafe {
            traps::trap_GetUsercmd(
                client_num,
                &mut cmd as *mut UserCmd as *mut traps::Usercmd,
            )
        };

        if self.clients[idx].need_spawn_angles != 0 {
            let spawn_yaw = self.clients[idx].spawn_yaw;
            let ps = &mut self.clients[idx].ps;
            ps.delta_angles[PITCH] = -cmd.angles[PITCH];
            ps.delta_angles[YAW] = angle2short(spawn_yaw) - cmd.angles[YAW];
            ps.delta_angles[ROLL] = -cmd.angles[ROLL];
            self.clients[idx].need_spawn_angles = 0;
            self.clients[idx].ps.command_time = cmd.server_time;
        }
        for i in 0..3 {
            let delta = self.clients[idx].ps.delta_angles[i];
            self.clients[idx].ps.viewangles[i] = short2angle(cmd.angles[i] + delta);
        }

        let mut msec = cmd.server_time - self.clients[idx].ps.command_time;
        if msec < 1 {
            return;
        }
        if msec > 100 {
            msec = 100;
        }
        self.clients[idx].ps.command_time = cmd.server_time;

        let steps = (msec + 19) / 20;
        let dt = (msec as f32 / 1000.0) / steps as f32;
        for _ in 0..steps {
            self.move_step(idx, &cmd, dt);
        }
        self.sync_player_entity(idx);
    }

    fn cube_gravity(&mut self, cube: usize, dt: f32) {
        let start = self.entities[cube].r.current_origin;
        let probe = self.cube_trace(cube, [0.0, 0.0, -1.0]);
        if probe.fraction < 1.0 {
            self.entities[cube].fall_vel = 0.0;
            return;
        }

        let mut fall_vel = self.entities[cube].fall_vel - MOVE_GRAVITY * dt;
        if fall_vel < -1000.0 {
            fall_vel = -1000.0;
        }
        self.entities[cube].fall_vel = fall_vel;
        let fall_delta = [0.0, 0.0, fall_vel * dt];
        let tr = self.cube_trace(cube, fall_delta);
        if tr.startsolid != 0 || tr.allsolid != 0 {
            self.entities[cube].fall_vel = 0.0;
            return;
        }
        let displacement = ma(start, tr.fraction, fall_delta);
        self.set_cube_displacement(cube, displacement);
        if tr.fraction < 1.0 {
            self.entities[cube].fall_vel = 0.0;
        }
    }

    fn run_frame(&mut self, new_level_time: i32) {
        let dt = math::clampf(
            (new_level_time - self.last_frame_time) as f32 / 1000.0,
            0.0,
            0.1,
        );
        self.level_time = new_level_time;
        self.last_frame_time = new_level_time;

        for i in MAX_CLIENTS..self.num_entities {
            if self.entities[i].inuse != 0
                && self.entities[i].kind == Kind::Cube as i32
                && dt > 0.0
            {
                self.cube_gravity(i, dt);
            }
        }
        for i in 0..self.max_clients.max(0) as usize {
            if self.clients[i].connected != 0 && self.clients[i].spawned != 0 {
                self.sync_player_entity(i);
            }
        }
    }

    fn handle(&mut self, args: &[i32; 13]) -> i32 {
        match args[0] {
            GAME_INIT => {
                self.game_init(args[1]);
                0
            }
            GAME_SHUTDOWN => {
                print("pushcube: shutdown\n");
                0
            }
            GAME_CLIENT_CONNECT => self.client_connect(args[1]),
            GAME_CLIENT_BEGIN => {
                self.client_begin(args[1]);
                0
            }
            GAME_CLIENT_USERINFO_CHANGED => 0,
            GAME_CLIENT_DISCONNECT => {
                self.client_disconnect(args[1]);
                0
            }
            GAME_CLIENT_COMMAND => 0,
            GAME_CLIENT_THINK => {
                self.client_think(args[1]);
                0
            }
            GAME_RUN_FRAME => {
                self.run_frame(args[1]);
                0
            }
            GAME_CONSOLE_COMMAND => 0,
            BOTAI_START_FRAME => 0,
            command => {
                let mut line = String::from("pushcube: unknown vmMain command ");
                push_i32(&mut line, command);
                line.push('\n');
                print(&line);
                -1
            }
        }
    }
}

qvm_runtime::vm_main!(|args: &[i32; 13]| {
    qvm_runtime::dispatch(
        args,
        &STATE,
        |_| Game::new(),
        |game: &mut Box<Game>, args| game.handle(args),
        |_| -1,
    )
});

// ------------------------------------------------------------- helpers

fn nul(text: &str) -> Vec<u8> {
    let mut buf = Vec::from(text.as_bytes());
    buf.push(0);
    buf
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

fn print(text: &str) {
    let buf = nul(text);
    unsafe { traps::trap_Print(buf.as_ptr() as *const c_char) };
}

fn fatal(message: &'static [u8]) -> ! {
    unsafe { traps::trap_Error(message.as_ptr() as *const c_char) };
    // trap_Error drops the activation in every host; if a host ever
    // returned, looping is the only honest option left.
    loop {
        core::hint::spin_loop();
    }
}

fn set_configstring(num: i32, value: &str) {
    let buf = nul(value);
    unsafe { traps::trap_SetConfigstring(num, buf.as_ptr() as *const c_char) };
}

fn entity_token() -> Option<String> {
    let mut buffer = [0u8; MAX_TOKEN_CHARS];
    let ok = unsafe {
        traps::trap_GetEntityToken(
            buffer.as_mut_ptr() as *mut c_char,
            MAX_TOKEN_CHARS as i32,
        )
    };
    if ok == 0 {
        return None;
    }
    let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
    Some(String::from_utf8_lossy(&buffer[..end]).into_owned())
}

fn trace(
    start: Vec3,
    mins: Vec3,
    maxs: Vec3,
    end: Vec3,
    pass_entity_num: i32,
    contentmask: i32,
) -> Trace {
    let mut result = Trace::default();
    unsafe {
        traps::trap_Trace(
            &mut result as *mut Trace as *mut traps::Trace,
            start.as_ptr(),
            mins.as_ptr(),
            maxs.as_ptr(),
            end.as_ptr(),
            pass_entity_num,
            contentmask,
        )
    };
    result
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn ma(a: Vec3, s: f32, b: Vec3) -> Vec3 {
    [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: Vec3) -> f32 {
    math::sqrtf(dot(a, a))
}

/// VectorNormalize: returns the original length.
fn normalize(v: &mut Vec3) -> f32 {
    let mut len = dot(*v, *v);
    if len != 0.0 {
        let ilength = 1.0 / math::sqrtf(len);
        len *= ilength;
        *v = scale(*v, ilength);
    }
    len
}

/// AngleVectors for pitch=roll=0, as MoveStep uses it. The C guest
/// gets sin/cos from the bg_lib table; the runtime polynomials differ
/// by about 2e-6, which is the open trig decision (see guest/README).
fn angle_vectors_yaw(yaw_degrees: f32) -> (Vec3, Vec3) {
    let angle = yaw_degrees * (core::f32::consts::TAU / 360.0);
    let sy = math::sinf(angle);
    let cy = math::cosf(angle);
    ([cy, sy, 0.0], [sy, -cy, 0.0])
}

fn angle2short(x: f32) -> i32 {
    ((x * 65536.0 / 360.0) as i32) & 65535
}

fn short2angle(x: i32) -> f32 {
    x as f32 * (360.0 / 65536.0)
}

/// Integer formatting without core::fmt. Float formatting through
/// format! pulls in f32.convert_i64_u (Grisu), which the translator
/// rejects; the C module's va("%.0f") needs only round-to-nearest
/// integer rendering, so both helpers are hand-rolled. This is a
/// real author-facing constraint until the translator grows i64
/// float conversion: guests format numbers themselves.
fn push_i32(out: &mut String, value: i32) {
    let mut buf = [0u8; 12];
    let mut n = (value as i64).unsigned_abs();
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if value < 0 {
        out.push('-');
    }
    out.push_str(core::str::from_utf8(&buf[i..]).unwrap_or("0"));
}

/// %.0f: round half to even, as C printf does.
fn push_f32_0(out: &mut String, value: f32) {
    let floor = math::floorf(value);
    let frac = value - floor;
    let rounded = if frac > 0.5 || (frac == 0.5 && (floor as i32) % 2 != 0) {
        floor + 1.0
    } else {
        floor
    };
    if rounded == 0.0 && value.is_sign_negative() {
        out.push('-');
    }
    push_i32(out, rounded as i32);
}

/// atof/sscanf %f for the decimal shapes map entity strings carry.
/// Invalid input yields 0, matching sscanf leaving the slot at its
/// cleared value in the C module for the cases that occur.
fn parse_f32(text: &str) -> f32 {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut sign = 1.0f32;
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
        if bytes[i] == b'-' {
            sign = -1.0;
        }
        i += 1;
    }
    let mut value = 0.0f32;
    let mut seen_digit = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        value = value * 10.0 + (bytes[i] - b'0') as f32;
        seen_digit = true;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let mut scale = 0.1f32;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            value += (bytes[i] - b'0') as f32 * scale;
            scale *= 0.1;
            seen_digit = true;
            i += 1;
        }
    }
    if !seen_digit {
        return 0.0;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        let mut exp_sign = 1i32;
        if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
            if bytes[i] == b'-' {
                exp_sign = -1;
            }
            i += 1;
        }
        let mut exp = 0i32;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            exp = exp * 10 + (bytes[i] - b'0') as i32;
            i += 1;
        }
        let mut factor = 1.0f32;
        for _ in 0..exp.abs() {
            factor *= 10.0;
        }
        if exp_sign > 0 {
            value *= factor;
        } else {
            value /= factor;
        }
    }
    sign * value
}
