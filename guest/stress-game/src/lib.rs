//! Stress-rail game module in Rust (S3: turrets/stress room).
//!
//! Written against `examples/stress-rail/spec.md` and the generated
//! spec constants. Scope so far: full dispatch, cvar registration,
//! entity allocation in spec order, initial pool state, rail rider,
//! zone gating, xorshift32 RNG, checkpoint checksums, and zone
//! 0-4 think logic; all zone think logic is implemented.
//!
//! State shape: entity/client arrays are heap allocations at stable
//! addresses for `trap_LocateGameData`, as in pushcube-game.

#![no_std]

extern crate alloc;

mod types;

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_char;
use types::spec::*;
use types::*;

#[path = "../../../harness/checks/qvm-traps/generated/game_traps.rs"]
mod traps;

// 1024 entities at ~580 bytes plus clients and formatting headroom.
qvm_runtime::arena_allocator!(1024 * 1024);
qvm_runtime::panic_handler!();
qvm_runtime::guest_state!(Game);

#[repr(C)]
#[derive(Clone, Copy)]
struct Gentity {
    s: EntityState,
    r: EntityShared,
    inuse: i32,
    class_tag: i32,
    zone: i32,
    pool_index: i32,
    origin: Vec3,
    velocity: Vec3,
    phase: f32,
    life: i32,
    trace_q: i32,
    thinker_state: u32,
    accumulator: f32,
    linked: i32,
    respawn_pending: i32,
}

impl Default for Gentity {
    fn default() -> Self {
        Gentity {
            s: EntityState::default(),
            r: EntityShared::default(),
            inuse: 0,
            class_tag: 0,
            zone: -1,
            pool_index: 0,
            origin: [0.0; 3],
            velocity: [0.0; 3],
            phase: 0.0,
            life: 0,
            trace_q: 0,
            thinker_state: 0,
            accumulator: 0.0,
            linked: 0,
            respawn_pending: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Gclient {
    ps: PlayerState,
    connected: i32,
    spawned: i32,
}

struct Game {
    entities: Vec<Gentity>,
    client: Gclient,
    num_entities: usize,
    level_time: i32,
    init_level_time: i32,
    tick: i32,
    active_zone: i32,
    rng_state: u32,
    dropped_events: i32,
    temp_cursor: usize,
    temp_live: Vec<usize>,
    rail_speed: f32,
    counts: [i32; 6],
    pool_start: [usize; 6],
    temp_start: usize,
    all_zones_think: i32,
    zone_center_x: [f32; 5],
    zone_center_y: [f32; 5],
    zones_seen: i32,
}

fn tri(p: f32) -> f32 {
    if p < 0.5 {
        4.0 * p - 1.0
    } else {
        3.0 - 4.0 * p
    }
}

/// S5 local frame: zone directions E/N/E/N/E; u along the rail,
/// v left of the rail (CCW). Even zones identity-plus-center,
/// odd zones rotate 90 degrees: world = (cx - v, cy + u).
fn local_to_world(cx: f32, cy: f32, zone: i32, u: f32, v: f32, z: f32) -> Vec3 {
    if zone % 2 == 0 {
        [cx + u, cy + v, z]
    } else {
        [cx - v, cy + u, z]
    }
}

fn local_vel_to_world(zone: i32, vu: f32, vv: f32, vz: f32) -> Vec3 {
    if zone % 2 == 0 {
        [vu, vv, vz]
    } else {
        [-vv, vu, vz]
    }
}

impl Game {
    fn zone_local(&self, zone: i32, u: f32, v: f32, z: f32) -> Vec3 {
        local_to_world(
            self.zone_center_x[zone as usize],
            self.zone_center_y[zone as usize],
            zone,
            u,
            v,
            z,
        )
    }

    fn new() -> Game {
        Game {
            entities: alloc::vec![Gentity::default(); MAX_GENTITIES],
            client: Gclient::default(),
            num_entities: 0,
            level_time: 0,
            init_level_time: 0,
            tick: 0,
            active_zone: 0,
            rng_state: STRESS_SEED_DEFAULT as u32,
            dropped_events: 0,
            temp_cursor: 0,
            temp_live: Vec::new(),
            rail_speed: STRESS_RAIL_SPEED_DEFAULT,
            counts: [0; 6],
            pool_start: [0; 6],
            temp_start: 0,
            all_zones_think: 0,
            zone_center_x: [0.0; 5],
            zone_center_y: [0.0; 5],
            zones_seen: 0,
        }
    }

    fn rng_next(&mut self) -> u32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng_state = x;
        x
    }

    fn rng_f32(&mut self) -> f32 {
        (self.rng_next() >> 8) as f32 * (1.0 / 16777216.0)
    }

    fn locate_game_data(&mut self) {
        unsafe {
            traps::trap_LocateGameData(
                self.entities.as_mut_ptr() as *mut traps::Gentity,
                self.num_entities as i32,
                core::mem::size_of::<Gentity>() as i32,
                &mut self.client.ps as *mut PlayerState as *mut traps::PlayerState,
                core::mem::size_of::<Gclient>() as i32,
            );
        }
    }

    fn sync_entity_state(&mut self, idx: usize) {
        let level_time = self.level_time;
        let ent = &mut self.entities[idx];
        ent.s.origin = ent.origin;
        ent.s.pos.tr_base = ent.origin;
        ent.r.current_origin = ent.origin;
        ent.s.pos.tr_delta = ent.velocity;
        ent.s.pos.tr_type = TR_INTERPOLATE;
        ent.s.pos.tr_time = level_time;
        ent.s.pos.tr_duration = 0;
        ent.s.apos.tr_type = TR_STATIONARY;
        ent.s.apos.tr_base = ent.s.angles;
        ent.r.current_angles = ent.s.angles;
    }

    fn link_ent(&mut self, idx: usize) {
        self.sync_entity_state(idx);
        let ptr = &mut self.entities[idx] as *mut Gentity;
        unsafe { traps::trap_LinkEntity(ptr as *mut traps::Gentity) };
        self.entities[idx].linked = 1;
    }

    fn unlink_ent(&mut self, idx: usize) {
        let ptr = &mut self.entities[idx] as *mut Gentity;
        unsafe { traps::trap_UnlinkEntity(ptr as *mut traps::Gentity) };
        self.entities[idx].linked = 0;
    }

    fn alloc_entity(&mut self, class_tag: i32, zone: i32, pool_index: i32) -> usize {
        if self.num_entities >= ENTITYNUM_MAX_NORMAL {
            qvm_runtime::fatal(b"stressrail: out of entities\n\0");
        }
        let idx = self.num_entities;
        self.entities[idx] = Gentity::default();
        let ent = &mut self.entities[idx];
        ent.inuse = 1;
        ent.class_tag = class_tag;
        ent.zone = zone;
        ent.pool_index = pool_index;
        ent.s.number = idx as i32;
        ent.s.e_type = ET_GENERAL;
        ent.s.generic1 = class_tag;
        ent.s.ground_entity_num = ENTITYNUM_NONE;
        ent.r.owner_num = ENTITYNUM_NONE;
        self.num_entities += 1;
        self.locate_game_data();
        idx
    }

    fn set_mins_maxs(&mut self, idx: usize, x: f32, y: f32, z0: f32, z1: f32) {
        let ent = &mut self.entities[idx];
        ent.r.mins = [-x, -y, z0];
        ent.r.maxs = [x, y, z1];
        ent.s.solid = 0;
        ent.r.contents = 0;
    }
}

fn entity_token() -> Option<String> {
    let mut buf = [0u8; 1024];
    let ok = unsafe { traps::trap_GetEntityToken(buf.as_mut_ptr() as *mut c_char, 1024) };
    if ok == 0 {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    Some(String::from_utf8_lossy(&buf[..end]).into_owned())
}

fn parse_int(s: &str) -> i32 {
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut sign = 1i32;
    let mut value = 0i32;
    if i < bytes.len() && bytes[i] == b'-' {
        sign = -1;
        i += 1;
    }
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        value = value * 10 + (bytes[i] - b'0') as i32;
        i += 1;
    }
    sign * value
}

fn parse_float(s: &str) -> f32 {
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut sign = 1.0f32;
    let mut value = 0.0f32;
    let mut frac = 0.1f32;
    if i < bytes.len() && bytes[i] == b'-' {
        sign = -1.0;
        i += 1;
    }
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        value = value * 10.0 + (bytes[i] - b'0') as f32;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            value += (bytes[i] - b'0') as f32 * frac;
            frac *= 0.1;
            i += 1;
        }
    }
    sign * value
}

fn parse_vec3(s: &str) -> Vec3 {
    let mut origin = [0.0f32; 3];
    let mut axis = 0;
    for part in s.split(' ') {
        if part.is_empty() || axis >= 3 {
            continue;
        }
        origin[axis] = parse_float(part);
        axis += 1;
    }
    origin
}

impl Game {
    fn parse_entity(&mut self) -> bool {
        let token = match entity_token() {
            Some(t) => t,
            None => return false,
        };
        if token != "{" {
            qvm_runtime::fatal(b"stressrail: entity string does not start with {\n\0");
        }
        let mut classname = String::new();
        let mut zone_key = String::new();
        let mut origin = [0.0f32; 3];
        loop {
            let key = entity_token()
                .unwrap_or_else(|| qvm_runtime::fatal(b"stressrail: unterminated entity\n\0"));
            if key == "}" {
                break;
            }
            let value = entity_token()
                .unwrap_or_else(|| qvm_runtime::fatal(b"stressrail: entity key without value\n\0"));
            match key.as_str() {
                "classname" => classname = value,
                "origin" => origin = parse_vec3(&value),
                "zone" => zone_key = value,
                _ => {}
            }
        }
        if classname == "info_stress_zone" {
            let zone = parse_int(&zone_key);
            if (0..STRESS_ZONE_COUNT).contains(&zone) {
                self.zone_center_x[zone as usize] = origin[0];
                self.zone_center_y[zone as usize] = origin[1];
                self.zones_seen |= 1 << zone;
            }
        }
        true
    }

    fn init_pools(&mut self) {
        // Zone 0: movers
        self.pool_start[0] = self.num_entities;
        for i in 0..self.counts[0] {
            let idx = self.alloc_entity(STRESS_CLASS_MOVER, 0, i);
            self.entities[idx].s.modelindex = 1;
            self.set_mins_maxs(idx, 16.0, 16.0, -16.0, 16.0);
            let phase = self.rng_f32();
            let origin = self.zone_local(
                0,
                -448.0 + (i % 16) as f32 * 64.0,
                320.0 * tri(phase),
                64.0 + (i / 16) as f32 * 64.0,
            );
            let ent = &mut self.entities[idx];
            ent.phase = phase;
            ent.origin = origin;
            ent.s.angles[1] = if phase < 0.5 { 90.0 } else { 270.0 };
            self.sync_entity_state(idx);
        }
        // Zone 1: grenades
        self.pool_start[1] = self.num_entities;
        for i in 0..self.counts[1] {
            let idx = self.alloc_entity(STRESS_CLASS_GRENADE, 1, i);
            self.entities[idx].s.modelindex = 2;
            self.set_mins_maxs(idx, 8.0, 8.0, -8.0, 8.0);
            let life = STRESS_GRENADE_LIFE_TICKS - (i % STRESS_GRENADE_LIFE_TICKS);
            self.spawn_grenade(i, life);
            self.sync_entity_state(idx);
        }
        // Zone 2: rockets
        self.pool_start[2] = self.num_entities;
        for i in 0..self.counts[2] {
            let idx = self.alloc_entity(STRESS_CLASS_ROCKET, 2, i);
            self.entities[idx].s.modelindex = 3;
            self.set_mins_maxs(idx, 8.0, 8.0, -8.0, 8.0);
            let life = STRESS_ROCKET_LIFE_TICKS - (i % STRESS_ROCKET_LIFE_TICKS);
            self.spawn_rocket(i, life);
            self.sync_entity_state(idx);
        }
        // Zone 3: turrets
        self.pool_start[3] = self.num_entities;
        for i in 0..self.counts[3] {
            let idx = self.alloc_entity(STRESS_CLASS_TURRET, 3, i);
            self.entities[idx].s.modelindex = 3;
            self.set_mins_maxs(idx, 16.0, 16.0, 0.0, 32.0);
            self.entities[idx].origin = self.zone_local(
                3,
                -448.0 + (i % 8) as f32 * 128.0,
                if (i / 8) % 2 == 0 { -320.0 } else { 320.0 },
                32.0 + (i / 16) as f32 * 128.0,
            );
            self.sync_entity_state(idx);
        }
        // Zone 4: visible
        self.pool_start[4] = self.num_entities;
        for i in 0..self.counts[4] {
            let idx = self.alloc_entity(STRESS_CLASS_VISIBLE, 4, i);
            self.entities[idx].s.modelindex = 3;
            self.set_mins_maxs(idx, 16.0, 16.0, 0.0, 32.0);
            let g = i % 240;
            let p = ((i * 7) % 80) as f32 / 80.0;
            let origin = self.zone_local(
                4,
                -440.0 + (g % 12) as f32 * 80.0,
                -330.0 + ((g / 12) % 5) as f32 * 165.0 + if (g / 12) % 5 == 2 { 96.0 } else { 0.0 },
                48.0 + (g / 60) as f32 * 80.0 + 16.0 * (i / 240) as f32 + 24.0 * tri(p),
            );
            let ent = &mut self.entities[idx];
            ent.origin = origin;
            ent.s.angles[1] = ((i * 15) % 360) as f32;
            self.sync_entity_state(idx);
        }
        // Zone 4: thinkers, never linked
        self.pool_start[5] = self.num_entities;
        for i in 0..self.counts[5] {
            let idx = self.alloc_entity(0, 4, i);
            self.entities[idx].r.sv_flags = SVF_NOCLIENT;
            let state = self.rng_next();
            self.entities[idx].thinker_state = state;
            self.sync_entity_state(idx);
        }
        // Temp/event pool
        self.temp_start = self.num_entities;
        for i in 0..STRESS_TEMP_POOL {
            let idx = self.alloc_entity(-1, -1, i);
            self.entities[idx].s.e_type = ET_EVENTS;
            self.entities[idx].s.generic1 = 0;
            self.sync_entity_state(idx);
        }
    }
}

fn register_cvar(name: &str, default: &str) -> VmCvar {
    let mut cvar = VmCvar::default();
    let name_z = nul(name);
    let default_z = nul(default);
    unsafe {
        traps::trap_Cvar_Register(
            &mut cvar as *mut VmCvar as *mut traps::VmCvar,
            name_z.as_ptr() as *const c_char,
            default_z.as_ptr() as *const c_char,
            0,
        );
    }
    cvar
}

impl Game {
    fn game_init(&mut self, init_time: i32) {
        self.level_time = init_time;
        self.init_level_time = init_time;
        self.tick = 0;
        self.active_zone = 0;
        self.dropped_events = 0;
        self.temp_cursor = 0;
        self.temp_live.clear();
        self.zones_seen = 0;
        for ent in self.entities.iter_mut() {
            *ent = Gentity::default();
        }
        self.client = Gclient::default();
        for i in 0..5 {
            self.zone_center_x[i] = STRESS_ZONE_CENTERS_X[i] as f32;
            self.zone_center_y[i] = STRESS_ZONE_CENTERS_Y[i] as f32;
        }

        let cv_seed = register_cvar("stress_seed", "1337");
        let cv_speed = register_cvar("stress_rail_speed", "256");
        let cv_movers = register_cvar("stress_movers", "64");
        let cv_grenades = register_cvar("stress_grenades", "128");
        let cv_rockets = register_cvar("stress_rockets", "48");
        let cv_turrets = register_cvar("stress_turrets", "32");
        let cv_visible = register_cvar("stress_visible", "240");
        let cv_thinkers = register_cvar("stress_thinkers", "384");
        let _cv_particles = register_cvar("stress_particles", "2048");
        let cv_all = register_cvar("stress_all_zones_think", "0");

        self.rail_speed = cv_speed.value;
        let cap = ENTITYNUM_MAX_NORMAL as i32;
        self.counts = [
            cv_movers.integer.clamp(0, cap),
            cv_grenades.integer.clamp(0, cap),
            cv_rockets.integer.clamp(0, cap),
            cv_turrets.integer.clamp(0, cap),
            cv_visible.integer.clamp(0, STRESS_VISIBLE_MAX),
            cv_thinkers.integer.clamp(0, cap),
        ];
        self.all_zones_think = cv_all.integer;
        let mut total = 1 + STRESS_TEMP_POOL + self.counts.iter().sum::<i32>();
        for i in (0..6).rev() {
            if total <= cap {
                break;
            }
            let excess = total - cap;
            let cut = self.counts[i].min(excess);
            self.counts[i] -= cut;
            total -= cut;
        }

        self.rng_state = cv_seed.integer as u32;
        if self.rng_state == 0 {
            self.rng_state = STRESS_SEED_DEFAULT as u32;
        }

        self.num_entities = 0;
        let player = self.alloc_entity(0, -1, 0);
        self.entities[player].s.e_type = ET_PLAYER;
        self.entities[player].s.client_num = 0;
        self.entities[player].origin = [-384.0, 0.0, STRESS_RAIL_Z];
        self.entities[player].velocity = [self.rail_speed, 0.0, 0.0];
        self.set_mins_maxs(player, 15.0, 15.0, -24.0, 32.0);
        self.sync_entity_state(player);

        while self.parse_entity() {}
        if self.zones_seen != 31 {
            print(
                "stressrail: WARNING missing info_stress_zone \
                   markers, using spec zone centers\n",
            );
        }

        self.init_pools();
        self.locate_game_data();

        set_configstring(CS_MODELS + 1, "models/players/sarge/lower.md3");
        set_configstring(CS_MODELS + 2, "models/ammo/grenade1.md3");
        set_configstring(CS_MODELS + 3, "models/ammo/rocket/rocket.md3");
        set_configstring(CS_GAME_VERSION, "stressrail-1");
        let mut start = String::new();
        push_i32(&mut start, self.init_level_time);
        set_configstring(CS_LEVEL_START_TIME, &start);

        for i in 0..self.counts[0] {
            let idx = self.pool_start[0] + i as usize;
            self.link_ent(idx);
        }

        let mut line = String::from("stressrail: game initialized entities=");
        push_i32(&mut line, self.num_entities as i32);
        line.push_str(" zones=");
        push_i32(&mut line, self.zones_seen);
        line.push('\n');
        print(&line);
    }

    /// S6 rail: arc length s along the E/N/E/N/E staircase
    /// with rooms spaced 832 apart and enclosed corridors at
    /// the turns (S5 rooms overlapped 384x384 and the open
    /// corner let the camera see the next zone's furniture
    /// through a full-height 384-wide opening; S6 overlap is
    /// a sealed 64x64 corner). Segment lengths 1216, 1664,
    /// 1664, 1664, 1216 (total STRESS_RAIL_LENGTH). The rail
    /// is tick-parameterized: segment boundaries fall on
    /// ticks 70/150/230/310/380 exactly as before, so segment
    /// speeds vary (347.4 u/s first/last, 416 middle at
    /// default rail_speed 256, now a scale reference:
    /// effective tick te = t * rail_speed / 256). At a
    /// boundary the pose belongs to the entered segment.
    fn rail_s(&self, t: i32) -> f32 {
        const BASE: [f32; 5] = [0.0, 1216.0, 2880.0, 4544.0, 6208.0];
        const LEN: [f32; 5] = [1216.0, 1664.0, 1664.0, 1664.0, 1216.0];
        const TSTART: [f32; 5] = [0.0, 70.0, 150.0, 230.0, 310.0];
        const TEND: [f32; 5] = [70.0, 150.0, 230.0, 310.0, 380.0];
        let te = t as f32 * self.rail_speed / 256.0;
        if te >= 380.0 {
            return STRESS_RAIL_LENGTH;
        }
        let mut zone = 0usize;
        while zone < 4 && te >= TEND[zone] {
            zone += 1;
        }
        BASE[zone] + LEN[zone] * (te - TSTART[zone]) / (TEND[zone] - TSTART[zone])
    }

    fn zone_for_s(&self, s: f32) -> i32 {
        // Boundaries at segment bases belong to the entered zone.
        const BASE: [f32; 5] = [0.0, 1216.0, 2880.0, 4544.0, 6208.0];
        let mut zone = 0i32;
        while zone < 4 && s >= BASE[(zone + 1) as usize] {
            zone += 1;
        }
        zone
    }

    fn rail_pose(&self, s: f32, zone: i32) -> (Vec3, Vec3, f32) {
        const START: [[f32; 2]; 5] = [
            [-384.0, 0.0],
            [832.0, 0.0],
            [832.0, 1664.0],
            [2496.0, 1664.0],
            [2496.0, 3328.0],
        ];
        const DIR: [[f32; 2]; 5] = [
            [1.0, 0.0],
            [0.0, 1.0],
            [1.0, 0.0],
            [0.0, 1.0],
            [1.0, 0.0],
        ];
        const BASE: [f32; 5] = [0.0, 1216.0, 2880.0, 4544.0, 6208.0];
        const LEN: [f32; 5] = [1216.0, 1664.0, 1664.0, 1664.0, 1216.0];
        const TSTART: [f32; 5] = [0.0, 70.0, 150.0, 230.0, 310.0];
        const TEND: [f32; 5] = [70.0, 150.0, 230.0, 310.0, 380.0];
        let z = zone as usize;
        let d = s - BASE[z];
        let origin = [
            START[z][0] + DIR[z][0] * d,
            START[z][1] + DIR[z][1] * d,
            STRESS_RAIL_Z,
        ];
        let velocity = if s >= STRESS_RAIL_LENGTH {
            [0.0, 0.0, 0.0]
        } else {
            let seg_speed =
                LEN[z] / (TEND[z] - TSTART[z]) * 20.0 * (self.rail_speed / 256.0);
            [DIR[z][0] * seg_speed, DIR[z][1] * seg_speed, 0.0]
        };
        // S5/S6 pin: view yaw rotates smoothly through each
        // turn, smoothstep over s in [boundary - 192,
        // boundary + 192] (384 units, about 1 s at segment
        // speeds, max rate about 7.3 degrees/tick), centered
        // on the corner; outside the windows yaw is the
        // segment yaw. Velocity stays the segment direction;
        // only view/entity yaw smooths.
        let mut yaw = if zone % 2 == 0 { 0.0 } else { 90.0 };
        for k in 0..4 {
            let b = BASE[k + 1];
            if s >= b - 192.0 && s <= b + 192.0 {
                let prev_yaw = if k % 2 == 0 { 0.0 } else { 90.0 };
                let delta = if k % 2 == 0 { 90.0 } else { -90.0 };
                let u = (s - (b - 192.0)) / 384.0;
                let smooth = u * u * (3.0 - 2.0 * u);
                yaw = prev_yaw + delta * smooth;
            }
        }
        (origin, velocity, yaw)
    }

    fn set_zone_linked(&mut self, zone: i32, linked: bool) {
        let pool = if zone < 4 { zone as usize } else { 4 };
        for i in 0..self.counts[pool] {
            let idx = self.pool_start[pool] + i as usize;
            if linked {
                self.link_ent(idx);
            } else {
                self.unlink_ent(idx);
            }
        }
        // thinkers never link
    }

    fn sync_player(&mut self, rail_s: f32, teleport: bool) {
        let (origin, velocity, yaw) = self.rail_pose(rail_s, self.active_zone);
        self.entities[0].origin = origin;
        self.entities[0].velocity = velocity;
        self.entities[0].s.angles = [0.0, yaw, 0.0];
        let ps = &mut self.client.ps;
        ps.origin = origin;
        ps.velocity = velocity;
        ps.viewangles = [0.0, yaw, 0.0];
        ps.delta_angles = [0; 3];
        ps.command_time = self.level_time;
        ps.pm_type = PM_NORMAL;
        ps.gravity = 800;
        ps.speed = self.rail_speed as i32;
        ps.viewheight = DEFAULT_VIEWHEIGHT;
        ps.ground_entity_num = ENTITYNUM_NONE;
        ps.client_num = 0;
        ps.stats[STAT_HEALTH] = 100;
        ps.stats[STAT_MAX_HEALTH] = 100;
        ps.stats[STAT_TICK] = self.tick;
        ps.stats[STAT_ZONE] = self.active_zone;
        if teleport {
            ps.e_flags |= 4;
        } else {
            ps.e_flags &= !4;
        }
        self.link_ent(0);
    }

    fn client_begin(&mut self, client_num: i32) {
        if client_num != 0 {
            return;
        }
        self.client.connected = 1;
        self.client.spawned = 1;
        let s = self.rail_s(self.tick);
        self.sync_player(s, self.tick == 0);
        print("stressrail: client 0 began\n");
    }

    fn client_disconnect(&mut self, client_num: i32) {
        if client_num != 0 {
            return;
        }
        self.unlink_ent(0);
        self.client.connected = 0;
        self.client.spawned = 0;
    }

    fn free_temp_entities(&mut self) {
        let live = core::mem::take(&mut self.temp_live);
        for idx in live {
            self.unlink_ent(idx);
        }
    }

    /// Temp/event spawn path: round-robin pool, per-tick budget
    /// by active zone, dropped counter on exhaustion.
    fn spawn_temp_event(&mut self, event: i32, origin: Vec3, event_parm: i32) -> bool {
        let budget = if self.active_zone == 4 { 7 } else { 32 };
        if self.temp_live.len() >= budget || self.temp_live.len() >= STRESS_TEMP_POOL as usize {
            self.dropped_events += 1;
            return false;
        }
        let idx = self.temp_start + self.temp_cursor;
        self.temp_cursor = (self.temp_cursor + 1) % STRESS_TEMP_POOL as usize;
        self.entities[idx].s.e_type = ET_EVENTS + event;
        self.entities[idx].s.event_parm = event_parm;
        self.entities[idx].origin = origin;
        self.link_ent(idx);
        self.temp_live.push(idx);
        true
    }

    fn hash_entity(&self, mut hash: u32, idx: usize) -> u32 {
        let ent = &self.entities[idx];
        hash = hash_i32(hash, ent.class_tag);
        for axis in 0..3 {
            hash = hash_i32(hash, quantize(ent.origin[axis]));
        }
        for axis in 0..3 {
            hash = hash_i32(hash, quantize(ent.velocity[axis]));
        }
        let thinker = ent.zone == 4
            && ent.class_tag == 0
            && idx >= self.pool_start[5]
            && idx < self.pool_start[5] + self.counts[5] as usize;
        if thinker {
            hash = hash_i32(hash, ent.thinker_state as i32);
            hash = hash_i32(hash, quantize(ent.accumulator));
        } else if ent.class_tag == STRESS_CLASS_MOVER || ent.class_tag == STRESS_CLASS_TURRET {
            // S3 pin: turrets hash their trace fraction quantized
            // to 1/256, as movers do; otherwise turret trace state
            // would be in no checkpoint hash.
            hash = hash_i32(hash, ent.trace_q);
        } else if ent.class_tag == STRESS_CLASS_GRENADE || ent.class_tag == STRESS_CLASS_ROCKET {
            hash = hash_i32(hash, ent.life);
        } else {
            hash = hash_i32(hash, 0);
        }
        hash
    }

    fn print_checkpoint(&self) {
        let mut hash = 2166136261u32;
        hash = hash_i32(hash, self.tick);
        hash = hash_i32(hash, self.active_zone);
        hash = hash_i32(hash, self.rng_state as i32);
        hash = hash_i32(hash, self.dropped_events);
        hash = self.hash_entity(hash, 0);
        // S1b pin: hash every pool in allocation order (pools 0-5;
        // zone 4 splits into visible pool 4 and thinker pool 5), not
        // just the active zone. Every checkpoint tick belongs to
        // zones 1-4, so active-only hashing never covered zone 0
        // mover state; frozen zones must not drift silently.
        for pool in 0..6 {
            for i in 0..self.counts[pool] {
                hash = self.hash_entity(hash, self.pool_start[pool] + i as usize);
            }
        }
        let mut line = String::from("STRESS_CHECKPOINT tick=");
        push_i32(&mut line, self.tick);
        line.push_str(" zone=");
        push_i32(&mut line, self.active_zone);
        line.push_str(" hash=");
        push_hex8(&mut line, hash);
        line.push('\n');
        print(&line);
    }

    /// Zone think logic. All zones are implemented per spec.
    fn think_zone(&mut self, zone: i32) {
        match zone {
            0 => self.think_movers(),
            1 => self.think_grenades(),
            2 => self.think_rockets(),
            3 => self.think_turrets(),
            4 => self.think_stress_room(),
            _ => {}
        }
    }

    /// Turrets (spec zone 3). S3 pins: the trace uses the
    /// turret's own mins/maxs (as movers/projectiles trace with
    /// theirs), pass self, from the fixed origin to the target
    /// point on the rail; the trace fraction is stored quantized
    /// to 1/256 exactly as movers store theirs and hashed the
    /// same way. Angles are presentation only (excluded from the
    /// checksum): yaw = atan2(dy, dx), pitch = -atan2(dz,
    /// sqrt(dx*dx + dy*dy)), both converted radians to degrees
    /// as `* 180.0 / PI` after the atan2, using the runtime
    /// polynomial atan2 and the sqrt trap. Tracer events emit in
    /// pool index order on (tick + i) % 4 == 0, subject to the
    /// temp budget keyed to the active zone. Turrets think
    /// unlinked under stress_all_zones_think with the same
    /// equations and events. Maintained velocity stays zero.
    fn think_turrets(&mut self) {
        let rail_origin = self.entities[0].origin;
        for i in 0..self.counts[3] {
            let idx = self.pool_start[3] + i as usize;
            let origin = self.entities[idx].origin;
            // S5: lateral offset along zone 3's v axis (-X).
            let target = [
                rail_origin[0] - ((i % 5) - 2) as f32 * 32.0,
                rail_origin[1],
                STRESS_RAIL_Z + ((i % 3) - 1) as f32 * 32.0,
            ];
            let trace = self.trace_segment(idx, origin, target);
            let d = [
                target[0] - origin[0],
                target[1] - origin[1],
                target[2] - origin[2],
            ];
            let yaw = qvm_runtime::math::atan2f(d[1], d[0]) * 180.0 / core::f32::consts::PI;
            let horiz = qvm_runtime::math::sqrtf(d[0] * d[0] + d[1] * d[1]);
            let pitch = -qvm_runtime::math::atan2f(d[2], horiz) * 180.0 / core::f32::consts::PI;
            let ent = &mut self.entities[idx];
            ent.trace_q = (trace.fraction * 256.0 + 0.5) as i32;
            ent.s.angles = [pitch, yaw, 0.0];
            self.relink_or_sync(idx);
            if (self.tick + i) % 4 == 0 {
                self.spawn_temp_event(STRESS_EV_TRACER, trace.endpos, i);
            }
        }
    }

    /// Stress room (spec zone 4). S3 pins: visible entities
    /// update first (pool order), then thinkers (pool order),
    /// then the zone's sound-start events. Visible origin is
    /// recomputed from the grid formula each tick with bob phase
    /// from the current tick, so on zone entry the pool jumps
    /// straight to the current tick's bob/yaw rather than
    /// resuming a frozen phase; yaw is the spec's integer
    /// formula. Thinkers think while zone 4 is active and also
    /// unlinked under stress_all_zones_think (the load-stacking
    /// exception); their trace is a point trace (zero
    /// mins/maxs), pass ENTITYNUM_NONE, from zone center +
    /// (0, -320 + (i % 16) * 40, 64) to that start + (512, 0, 0),
    /// and the raw trace fraction is added to the accumulator
    /// after the xorshift draw. Sound starts: the spec gives
    /// zone 4 a 7-temp budget but no event source, so each tick
    /// zone 4 thinks it emits 7 launch events (launch sound in
    /// cgame) at visible entities (tick * 7 + k) % visible_count
    /// for k in 0..7, eventParm 0, subject to the budget; with
    /// no visible entities it emits none. Maintained velocity
    /// stays zero for both pools.
    fn think_stress_room(&mut self) {
        let cx = self.zone_center_x[4];
        let cy = self.zone_center_y[4];
        for i in 0..self.counts[4] {
            let idx = self.pool_start[4] + i as usize;
            let g = i % 240;
            let p = ((self.tick + i * 7) % 80) as f32 / 80.0;
            let origin = self.zone_local(
                4,
                -440.0 + (g % 12) as f32 * 80.0,
                -330.0 + ((g / 12) % 5) as f32 * 165.0 + if (g / 12) % 5 == 2 { 96.0 } else { 0.0 },
                48.0 + (g / 60) as f32 * 80.0 + 16.0 * (i / 240) as f32 + 24.0 * tri(p),
            );
            let ent = &mut self.entities[idx];
            ent.origin = origin;
            ent.s.angles = [0.0, ((self.tick * 2 + i * 15) % 360) as f32, 0.0];
            self.relink_or_sync(idx);
        }
        for i in 0..self.counts[5] {
            let idx = self.pool_start[5] + i as usize;
            let mut state = self.entities[idx].thinker_state;
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            self.entities[idx].thinker_state = state;
            self.entities[idx].accumulator += (state >> 8) as f32 * (1.0 / 16777216.0);
            if (self.tick + i) % 16 == 0 {
                let start = [cx, cy - 320.0 + (i % 16) as f32 * 40.0, 64.0];
                let end = [start[0] + 512.0, start[1], start[2]];
                let zero = [0.0f32; 3];
                let mut trace = Trace::default();
                unsafe {
                    traps::trap_Trace(
                        &mut trace as *mut Trace as *mut traps::Trace,
                        start.as_ptr(),
                        zero.as_ptr(),
                        zero.as_ptr(),
                        end.as_ptr(),
                        ENTITYNUM_NONE,
                        MASK_SOLID,
                    );
                }
                self.entities[idx].accumulator += trace.fraction;
            }
            self.sync_entity_state(idx);
        }
        if self.counts[4] > 0 {
            for k in 0..7 {
                let i = (self.tick * 7 + k) % self.counts[4];
                let idx = self.pool_start[4] + i as usize;
                let origin = self.entities[idx].origin;
                self.spawn_temp_event(STRESS_EV_LAUNCH, origin, 0);
            }
        }
    }

    /// Grenade spawn equations (spec zone 1). `life` is the
    /// staggered initial life at init/zone entry, full life on
    /// expiry respawn (S2 pin). Draws x, y, z in that order.
    fn spawn_grenade(&mut self, i: i32, life: i32) {
        let idx = self.pool_start[1] + i as usize;
        let rx = self.rng_f32();
        let ry = self.rng_f32();
        let rz = self.rng_f32();
        let origin = self.zone_local(
            1,
            -384.0 + (i % 8) as f32 * 96.0,
            -256.0 + ((i / 8) % 4) as f32 * 128.0,
            320.0,
        );
        let ent = &mut self.entities[idx];
        ent.origin = origin;
        ent.velocity = local_vel_to_world(
            1,
            (rx - 0.5) * 240.0,
            (ry - 0.5) * 240.0,
            100.0 + rz * 200.0,
        );
        ent.life = life;
        ent.respawn_pending = 0;
        ent.s.angles = [0.0; 3];
    }

    /// Rocket spawn equations (spec zone 2). Draws y then z.
    fn spawn_rocket(&mut self, i: i32, life: i32) {
        let idx = self.pool_start[2] + i as usize;
        let vy = (self.rng_f32() - 0.5) * 60.0;
        let vz = (self.rng_f32() - 0.5) * 60.0;
        // S5 pin: rocket lanes in two banks, |v| in [96, 320],
        // so no lane sits on the rail (v = 0); nearest lane 96
        // units lateral from the rail.
        let lane_v = if i % 16 < 8 {
            -320.0 + (i % 16) as f32 * 32.0
        } else {
            96.0 + ((i % 16) - 8) as f32 * 32.0
        };
        let origin = self.zone_local(2, -448.0, lane_v, 64.0 + (i / 16) as f32 * 96.0);
        let ent = &mut self.entities[idx];
        ent.origin = origin;
        ent.velocity = [STRESS_ROCKET_SPEED, vy, vz];
        ent.life = life;
        ent.respawn_pending = 0;
        ent.s.angles = [0.0; 3];
    }

    /// Zone-entry fresh respawn for projectile pools (S2 pin):
    /// staggered life as at init, RNG draws in pool index order,
    /// before the entry tick's think, so the pool also moves on
    /// the entry tick. Rockets emit launch events (budget
    /// applies, excess drops count); grenades emit none.
    fn respawn_pool_on_entry(&mut self, zone: i32) {
        if zone == 1 {
            for i in 0..self.counts[1] {
                let life = STRESS_GRENADE_LIFE_TICKS - (i % STRESS_GRENADE_LIFE_TICKS);
                self.spawn_grenade(i, life);
                let idx = self.pool_start[1] + i as usize;
                self.link_ent(idx);
            }
        } else if zone == 2 {
            for i in 0..self.counts[2] {
                let life = STRESS_ROCKET_LIFE_TICKS - (i % STRESS_ROCKET_LIFE_TICKS);
                self.spawn_rocket(i, life);
                let idx = self.pool_start[2] + i as usize;
                self.link_ent(idx);
                let origin = self.entities[idx].origin;
                self.spawn_temp_event(STRESS_EV_LAUNCH, origin, 0);
            }
        }
    }

    fn trace_segment(&self, idx: usize, start: Vec3, end: Vec3) -> Trace {
        let mins = self.entities[idx].r.mins;
        let maxs = self.entities[idx].r.maxs;
        let mut trace = Trace::default();
        unsafe {
            traps::trap_Trace(
                &mut trace as *mut Trace as *mut traps::Trace,
                start.as_ptr(),
                mins.as_ptr(),
                maxs.as_ptr(),
                end.as_ptr(),
                idx as i32,
                MASK_SOLID,
            );
        }
        trace
    }

    fn relink_or_sync(&mut self, idx: usize) {
        if self.entities[idx].linked != 0 {
            self.link_ent(idx);
        } else {
            self.sync_entity_state(idx);
        }
    }

    fn think_grenades(&mut self) {
        for i in 0..self.counts[1] {
            let idx = self.pool_start[1] + i as usize;
            if self.entities[idx].respawn_pending != 0 {
                continue;
            }
            let origin = self.entities[idx].origin;
            let mut velocity = self.entities[idx].velocity;
            velocity[2] -= STRESS_GRAVITY * 0.05;
            let candidate = [
                origin[0] + velocity[0] * 0.05,
                origin[1] + velocity[1] * 0.05,
                origin[2] + velocity[2] * 0.05,
            ];
            let trace = self.trace_segment(idx, origin, candidate);
            let mut new_origin = candidate;
            let mut bounce_event = false;
            if trace.fraction < 1.0 {
                new_origin = trace.endpos;
                let n = trace.plane.normal;
                // S2 pin: equations apply as written even for a
                // zero normal (startsolid); no special case.
                let d = velocity[0] * n[0] + velocity[1] * n[1] + velocity[2] * n[2];
                for axis in 0..3 {
                    velocity[axis] -= (1.0 + STRESS_BOUNCE_RESTITUTION) * d * n[axis];
                }
                let d2 = velocity[0] * n[0] + velocity[1] * n[1] + velocity[2] * n[2];
                for axis in 0..3 {
                    velocity[axis] = velocity[axis] * STRESS_BOUNCE_FRICTION
                        + d2 * (1.0 - STRESS_BOUNCE_FRICTION) * n[axis];
                }
                bounce_event = d.abs() > 150.0;
            }
            let ent = &mut self.entities[idx];
            ent.origin = new_origin;
            ent.velocity = velocity;
            ent.life -= 1;
            let expired = ent.life == 0;
            if expired {
                ent.respawn_pending = self.tick + 1;
            }
            self.relink_or_sync(idx);
            // S2 pin: bounce event before explosion event when
            // both fire on the expiry tick; bounce origin is the
            // trace endpos, explosion origin the final origin,
            // explosion eventParm the pool index.
            if bounce_event {
                self.spawn_temp_event(STRESS_EV_BOUNCE, trace.endpos, 0);
            }
            if expired {
                self.spawn_temp_event(STRESS_EV_EXPLOSION, new_origin, i);
            }
        }
    }

    fn think_rockets(&mut self) {
        for i in 0..self.counts[2] {
            let idx = self.pool_start[2] + i as usize;
            if self.entities[idx].respawn_pending != 0 {
                continue;
            }
            let origin = self.entities[idx].origin;
            let velocity = self.entities[idx].velocity;
            let candidate = [
                origin[0] + velocity[0] * 0.05,
                origin[1] + velocity[1] * 0.05,
                origin[2] + velocity[2] * 0.05,
            ];
            let trace = self.trace_segment(idx, origin, candidate);
            // S2 pin: move/trace first, then decrement life;
            // impact origin is trace endpos, expiry origin the
            // candidate; one explosion either way, life set to
            // 0 when marked for respawn.
            let hit = trace.fraction < 1.0;
            let new_origin = if hit { trace.endpos } else { candidate };
            let ent = &mut self.entities[idx];
            ent.origin = new_origin;
            ent.life -= 1;
            let dead = hit || ent.life == 0;
            if dead {
                ent.life = 0;
                ent.respawn_pending = self.tick + 1;
            }
            self.relink_or_sync(idx);
            if dead {
                self.spawn_temp_event(STRESS_EV_EXPLOSION, new_origin, i);
            }
        }
    }

    /// Step 4 respawns (S2 pin): pools in zone order, index
    /// order within a pool, full life, after movement; expiry
    /// marks respawn for step 4 of the following tick
    /// (respawn_pending holds expiry tick + 1), and a
    /// respawned projectile does not move on its respawn tick.
    /// Rockets emit launch events here. Only the active zone
    /// respawns, plus every zone under stress_all_zones_think;
    /// a pending projectile in a frozen zone waits.
    fn respawn_pending(&mut self, active: i32) {
        for zone in 1..=2 {
            if zone != active && self.all_zones_think == 0 {
                continue;
            }
            let pool = zone as usize;
            for i in 0..self.counts[pool] {
                let idx = self.pool_start[pool] + i as usize;
                let pending = self.entities[idx].respawn_pending;
                if pending == 0 || pending > self.tick {
                    continue;
                }
                if zone == 1 {
                    self.spawn_grenade(i, STRESS_GRENADE_LIFE_TICKS);
                    self.relink_or_sync(idx);
                } else {
                    self.spawn_rocket(i, STRESS_ROCKET_LIFE_TICKS);
                    self.relink_or_sync(idx);
                    let origin = self.entities[idx].origin;
                    self.spawn_temp_event(STRESS_EV_LAUNCH, origin, 0);
                }
            }
        }
    }

    fn think_movers(&mut self) {
        for i in 0..self.counts[0] {
            let idx = self.pool_start[0] + i as usize;
            let period = 4.0 + (i % 4) as f32;
            let prev_origin = self.entities[idx].origin;
            let mut phase = self.entities[idx].phase + 0.05 / period;
            if phase >= 1.0 {
                phase -= 1.0;
            }
            let new_origin = [prev_origin[0], 320.0 * tri(phase), prev_origin[2]];
            // Trace before moving: load and checksum input only, the
            // position comes from the equation regardless of result.
            let mins = self.entities[idx].r.mins;
            let maxs = self.entities[idx].r.maxs;
            let mut trace = Trace::default();
            unsafe {
                traps::trap_Trace(
                    &mut trace as *mut Trace as *mut traps::Trace,
                    prev_origin.as_ptr(),
                    mins.as_ptr(),
                    maxs.as_ptr(),
                    new_origin.as_ptr(),
                    idx as i32,
                    MASK_SOLID,
                );
            }
            let ent = &mut self.entities[idx];
            ent.phase = phase;
            ent.origin = new_origin;
            // S1b pin: trace fraction quantized to 1/256 by round
            // half away from zero, as checksum quantization. The
            // Rust cast truncates, so this is exact; fraction is in
            // [0, 1], giving trace_q in [0, 256].
            ent.trace_q = (trace.fraction * 256.0 + 0.5) as i32;
            ent.s.angles[1] = if phase < 0.5 { 90.0 } else { 270.0 };
            // Movers keep maintained velocity zero (initial-state
            // pin); only origin, phase, trace state, and yaw move.
            if ent.linked != 0 {
                self.link_ent(idx);
            } else {
                // stress_all_zones_think: think unlinked, stay out
                // of snapshots.
                self.sync_entity_state(idx);
            }
        }
    }

    fn run_frame(&mut self, new_level_time: i32) {
        self.level_time = new_level_time;
        self.free_temp_entities();
        let rail_s = self.rail_s(self.tick);
        let zone = self.zone_for_s(rail_s);
        if zone != self.active_zone {
            let old = self.active_zone;
            self.set_zone_linked(old, false);
            self.active_zone = zone;
            self.set_zone_linked(zone, true);
            // S2 pin: projectile pools respawn fresh on zone
            // entry, in step 2 before think, including under
            // stress_all_zones_think.
            self.respawn_pool_on_entry(zone);
        }
        self.sync_player(rail_s, self.tick == 0);
        let active = self.active_zone;
        // S2 pin: under stress_all_zones_think zones think in
        // ascending zone order; otherwise only the active zone.
        for zone in 0..STRESS_ZONE_COUNT {
            if zone == active || self.all_zones_think != 0 {
                self.think_zone(zone);
            }
        }
        self.respawn_pending(active);
        if STRESS_CHECKPOINT_TICKS.contains(&self.tick) {
            self.print_checkpoint();
        }
        self.tick += 1;
    }

    fn handle(&mut self, args: &[i32; 13]) -> i32 {
        match args[0] {
            GAME_INIT => {
                self.game_init(args[1]);
                0
            }
            GAME_SHUTDOWN => {
                print("stressrail: shutdown\n");
                0
            }
            GAME_CLIENT_CONNECT => {
                if args[1] != 0 {
                    // Denial string pointer; the literal is static.
                    b"stressrail is single-client (sv_maxclients 1)\0".as_ptr() as i32
                } else {
                    0
                }
            }
            GAME_CLIENT_BEGIN => {
                self.client_begin(args[1]);
                0
            }
            GAME_CLIENT_DISCONNECT => {
                self.client_disconnect(args[1]);
                0
            }
            GAME_RUN_FRAME => {
                self.run_frame(args[1]);
                0
            }
            GAME_CLIENT_USERINFO_CHANGED
            | GAME_CLIENT_COMMAND
            | GAME_CLIENT_THINK
            | GAME_CONSOLE_COMMAND
            | BOTAI_START_FRAME => 0,
            _ => {
                print("stressrail: unknown vmMain command\n");
                -1
            }
        }
    }
}

qvm_runtime::vm_main!(|args: &[i32; 13]| {
    qvm_runtime::dispatch(
        args,
        &STATE,
        |slot, _| {
            slot.write(Game::new());
        },
        |game: &mut Game, args| game.handle(args),
        |_| -1,
    )
});

fn hash_i32(mut hash: u32, value: i32) -> u32 {
    let mut u = value as u32;
    for _ in 0..4 {
        hash ^= u & 255;
        hash = hash.wrapping_mul(16777619);
        u >>= 8;
    }
    hash
}

fn quantize(coord: f32) -> i32 {
    let v = coord * STRESS_CHECKSUM_QUANTUM;
    if v >= 0.0 {
        (v + 0.5) as i32
    } else {
        (v - 0.5) as i32
    }
}

fn nul(text: &str) -> Vec<u8> {
    let mut buf = Vec::from(text.as_bytes());
    buf.push(0);
    buf
}

fn print(text: &str) {
    let buf = nul(text);
    unsafe { traps::trap_Print(buf.as_ptr() as *const c_char) };
}

fn set_configstring(num: i32, text: &str) {
    let buf = nul(text);
    unsafe { traps::trap_SetConfigstring(num, buf.as_ptr() as *const c_char) };
}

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

fn push_hex8(out: &mut String, value: u32) {
    let digits = b"0123456789abcdef";
    for shift in (0..8).rev() {
        out.push(digits[((value >> (shift * 4)) & 15) as usize] as char);
    }
}
