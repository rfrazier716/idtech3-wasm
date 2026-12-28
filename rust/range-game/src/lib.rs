//! Target-range game module: the hull/hitbox split in a
//! playable SDK game (S3 of #116).
//!
//! The room holds scripted dummies that lean and turn, a crate
//! with no hit boxes, and the player with two hitscan weapons.
//! Every server frame each dummy's boxes are derived from its
//! entity state and the level time by
//! [`range_shared::dummy_hit_boxes`], the same function the
//! cgame draws them with, written into the dummy's [`Body`],
//! and linked. Shots ask the engine for the sorted hit list
//! (`trace_hits`) and apply the multi-hit policy
//! ([`resolve_shot`]): damage once per entity per shot, the
//! nearest part of each entity wins, only the rail pierces.
//!
//! Contents follow the SDK convention in `range_shared`:
//! movement (`MASK_MOVE`) stops on dummy hulls and the crate
//! and passes through hit boxes; shots (`MASK_SHOT`) hit boxes
//! and the crate and pass through hulls.
//!
//! S3 scaffold: spawning, posing, linking, and movement are
//! real; shot resolution, damage, weapon switching, and the
//! capture beats are `todo!()` for the executor. They are
//! reached only by firing or by the `weapon` and `range_beat`
//! client commands, so nothing else in the tree runs them.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use game_api::sdk_types::{Word, entity_state, player_state};
use game_api::{
    Body, GameAnswer, GameCall, GameHost, GameModule, Hit, HitList, ModuleFault, NativeWorld,
    PartId, Seat, SharedEntity, Trace, TraceQuery, Vec3, WorldEntities,
};
use movement::{MoveConfig, MoveState, Pmove, World};
use range_shared::{
    BUTTON_ATTACK, CRATE_CONTENTS, CS_GAME_VERSION, CS_LEVEL_START_TIME, CS_MESSAGE,
    DEFAULT_VIEWHEIGHT, DUMMY_CONTENTS, DUMMY_HULL_CONTENTS, DummyScript, ENTITYNUM_MAX_NORMAL,
    ENTITYNUM_NONE, ENTITYNUM_WORLD, ET_CRATE, ET_DUMMY, ET_INVISIBLE, ET_PLAYER, Feedback,
    GAME_VERSION, HULL_MAXS, HULL_MINS, MASK_MOVE, MASK_SHOT, MAX_CLIENTS, PART_CHEST, PART_HEAD,
    PART_LEFT_ARM, PART_LEFT_LEG, PART_PELVIS, PART_RIGHT_ARM, PART_RIGHT_LEG, PM_NORMAL,
    SHOT_RANGE, STAT_HEALTH, STAT_MAX_HEALTH, STOP_SHOT, TR_INTERPOLATE, TR_STATIONARY, Weapon,
};

/// Classnames this module spawns. Mirror of `entities.json`;
/// the test below keeps the two in agreement.
pub const ENTITY_CLASSNAMES: &[&str] = &["target_dummy", "target_crate"];

pub const DUMMY_HEALTH: i32 = 100;
/// A downed dummy stands back up after this long.
pub const DUMMY_RESPAWN_MS: i32 = 2000;

/// Damage by part. Head more than torso more than limbs;
/// modest multipliers until lag compensation (S5) is decided.
/// `None` is a shape with no part: a hull-only target.
pub fn part_damage(part: Option<PartId>) -> i32 {
    match part {
        Some(PART_HEAD) => 60,
        Some(PART_CHEST) => 30,
        Some(PART_PELVIS) => 25,
        Some(PART_LEFT_ARM | PART_RIGHT_ARM) => 15,
        Some(PART_LEFT_LEG | PART_RIGHT_LEG) => 15,
        _ => 20,
    }
}

// ------------------------------------------------------------ multi-hit policy

/// One entity's share of one shot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShotDamage {
    pub entity: i32,
    /// The nearest part of this entity the shot crossed.
    pub part: Option<PartId>,
    pub damage: i32,
}

/// What ended a shot's walk down the hit list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShotEnd {
    /// The world stopped it.
    World,
    /// An entity without hit boxes (a crate) stopped it. It is
    /// also in the damage list.
    Blocker(i32),
    /// The weapon reached its target limit.
    Spent,
    /// The list ran out.
    Clear,
}

/// The multi-hit policy, as a pure function of the sorted hit
/// list (`HitList` order: fraction, entity, box index) and the
/// weapon:
///
/// - Damage once per shot per entity. A later hit on an entity
///   already damaged by this shot adds nothing.
/// - The nearest part wins: an entity's first hit in the list
///   names the part, so an arm in front of the chest takes the
///   shot.
/// - The world ends the walk. An entity hit without a box (a
///   crate) is damaged and ends the walk.
/// - Piercing exception: the rifle ends the walk at the first
///   entity it damages; the rail continues through dummies up
///   to `weapon.max_targets()` distinct entities.
///
/// `out` is cleared first and its buffer kept.
pub fn resolve_shot(hits: &[Hit], weapon: Weapon, out: &mut Vec<ShotDamage>) -> ShotEnd {
    out.clear();
    for hit in hits {
        if hit.entity == ENTITYNUM_WORLD {
            return ShotEnd::World;
        }
        if hit.hit_box.is_none() {
            // An entity without hit boxes (a crate): hit, and
            // nothing behind it is reachable.
            out.push(ShotDamage {
                entity: hit.entity,
                part: None,
                damage: 0,
            });
            return ShotEnd::Blocker(hit.entity);
        }
        if out.iter().any(|d| d.entity == hit.entity) {
            continue;
        }
        let part = hit.hit_box.map(|b| b.part);
        out.push(ShotDamage {
            entity: hit.entity,
            part,
            damage: part_damage(part),
        });
        if out.len() >= weapon.max_targets() {
            return ShotEnd::Spent;
        }
    }
    ShotEnd::Clear
}

// ------------------------------------------------------------ capture beats

/// One scripted beat of the E2E capture: where the player
/// stands (the hull's origin, [`BEAT_LIFT`] below where it is
/// put), where it looks, and what it holds. `range_beat N`
/// puts the player at `BEATS[N - 1]`; the capture script then fires or
/// walks. Coordinates are in `examples/target-range/map/
/// range.map` space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beat {
    pub name: &'static str,
    pub origin: Vec3,
    /// Pitch, yaw, roll in degrees.
    pub angles: Vec3,
    pub weapon: Weapon,
}

/// How far above a beat's origin the player is stood.
pub const BEAT_LIFT: f32 = 1.0;

/// The five exit-gate beats of #125, in capture order. The
/// executor tunes origins and angles against the built map.
pub const BEATS: [Beat; 5] = [
    // From the north side of the corner wall, at the head of A
    // leaning out past its edge: the line clears the wall by
    // two units and A's hull is hidden behind it.
    Beat {
        name: "lean headshot around the corner",
        origin: [-384.0, 64.0, 24.0],
        angles: [1.14, -6.69, 0.0],
        weapon: Weapon::Rifle,
    },
    // Along +x at B's upper +y hull corner, which B's lean
    // toward -y has emptied.
    Beat {
        name: "miss through the empty hull corner",
        origin: [200.0, 213.0, 24.0],
        angles: [-1.72, 0.0, 0.0],
        weapon: Weapon::Rifle,
    },
    // Through C's chest and D's leaned head, which lines up
    // with it while D's body stands to the side.
    Beat {
        name: "rail pierces two dummies",
        origin: [-200.0, -282.0, 24.0],
        angles: [2.47, 22.30, 0.0],
        weapon: Weapon::Rail,
    },
    // At the crate with a dummy standing behind it: the crate
    // stops even the rail.
    Beat {
        name: "crate hit",
        origin: [-384.0, -64.0, 24.0],
        angles: [4.47, 0.0, 0.0],
        weapon: Weapon::Rail,
    },
    // Facing E down the movement lane: walking stops at its
    // hull, slides past through its leaned head, and stops at
    // the wide crate beyond.
    Beat {
        name: "blocked by hull and crate, not by boxes",
        origin: [-330.0, 120.0, 24.0],
        angles: [0.0, 0.0, 0.0],
        weapon: Weapon::Rifle,
    },
];

// ------------------------------------------------------------ state

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    None,
    Player,
    Dummy,
    Crate,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Dummy {
    health: i32,
    /// Level time it went down, while it is down.
    down_since: Option<i32>,
}

#[derive(Clone, Copy, Default)]
struct ClientPrivate {
    connected: bool,
    spawned: bool,
    need_spawn_angles: bool,
    spawn_yaw: f32,
    spawn_pitch: f32,
    /// Attack held on the last command, so a shot fires on the
    /// press, not every frame it is held.
    attack_held: bool,
}

/// Private game state: what the engine never reads. The shared
/// half (entities, bodies, players) is the [`NativeWorld`].
struct Private {
    kinds: Vec<Kind>,
    in_use: Vec<bool>,
    dummies: Vec<Option<Dummy>>,
    clients: Vec<ClientPrivate>,
    num_entities: usize,
    max_clients: i32,
    level_time: i32,
    spawn_origin: Vec3,
    spawn_yaw: f32,
    have_spawn: bool,
    world_message: String,
    /// Reused hit list, so shots allocate nothing once grown.
    hits: HitList,
    /// Reused policy output.
    damage: Vec<ShotDamage>,
}

impl Private {
    fn new() -> Self {
        Self {
            kinds: Vec::new(),
            in_use: Vec::new(),
            dummies: Vec::new(),
            clients: alloc::vec![ClientPrivate::default(); MAX_CLIENTS],
            num_entities: 0,
            max_clients: MAX_CLIENTS as i32,
            level_time: 0,
            spawn_origin: [0.0, 0.0, 64.0],
            spawn_yaw: 0.0,
            have_spawn: false,
            world_message: String::new(),
            hits: HitList::default(),
            damage: Vec::new(),
        }
    }

    fn grow_to(&mut self, world: &mut NativeWorld, count: usize) {
        if world.entities.len() < count {
            world.entities.resize(count, SharedEntity::default());
            world.bodies.resize(count, Body::default());
        }
        if self.kinds.len() < count {
            self.kinds.resize(count, Kind::None);
            self.in_use.resize(count, false);
            self.dummies.resize(count, None);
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
            return Err(ModuleFault::fatal("range: out of entities"));
        }
        let i = self.num_entities;
        self.num_entities += 1;
        self.grow_to(world, self.num_entities);
        self.reset_entity(world, i);
        Ok(i)
    }

    /// Entity and body reset together, so a reused number never
    /// links an old body (the #116 lifecycle rule).
    fn reset_entity(&mut self, world: &mut NativeWorld, i: usize) {
        world.reset_entity(i);
        entity_state::set_number(&mut world.entities[i].state, i as i32);
        world.entities[i].owner = ENTITYNUM_NONE;
        self.in_use[i] = true;
        self.kinds[i] = Kind::None;
        self.dummies[i] = None;
    }

    fn place_stationary(world: &mut NativeWorld, i: usize, origin: Vec3, level_time: i32) {
        let ent = &mut world.entities[i];
        entity_state::set_origin(&mut ent.state, origin);
        entity_state::set_pos_tr_base(&mut ent.state, origin);
        entity_state::set_pos_tr_type(&mut ent.state, TR_STATIONARY);
        entity_state::set_pos_tr_time(&mut ent.state, level_time);
        entity_state::set_pos_tr_delta(&mut ent.state, [0.0; 3]);
        entity_state::set_apos_tr_type(&mut ent.state, TR_STATIONARY);
        ent.origin = origin;
    }

    /// A dummy: hull for movement, boxes for shots, script in its
    /// state words. Posed and linked at once, so it is hittable
    /// from the frame it appears.
    fn spawn_dummy(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
        origin: Vec3,
        script: DummyScript,
    ) -> Result<usize, ModuleFault> {
        let i = self.alloc_entity(world)?;
        self.kinds[i] = Kind::Dummy;
        self.dummies[i] = Some(Dummy {
            health: DUMMY_HEALTH,
            down_since: None,
        });
        Self::place_stationary(world, i, origin, self.level_time);
        let ent = &mut world.entities[i];
        entity_state::set_e_type(&mut ent.state, ET_DUMMY);
        script.write(&mut ent.state);
        ent.mins = HULL_MINS;
        ent.maxs = HULL_MAXS;
        ent.contents = DUMMY_CONTENTS;
        world.bodies[i].hull_contents = DUMMY_HULL_CONTENTS;
        self.pose_dummy(world, host, i);
        Ok(i)
    }

    /// Derive the dummy's boxes at the level time from its state
    /// words, as the cgame will, and link. The body's buffer is
    /// rewritten in place.
    fn pose_dummy(&mut self, world: &mut NativeWorld, host: &mut dyn GameHost, i: usize) {
        let state = world.entities[i].state;
        range_shared::dummy_hit_boxes(&state, self.level_time, &mut world.bodies[i].boxes);
        host.link_entity(world, i);
    }

    /// A crate: a hull with body contents and no hit boxes.
    /// Movement and shots both stop on it.
    fn spawn_crate(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
        origin: Vec3,
        half: Vec3,
    ) -> Result<usize, ModuleFault> {
        let i = self.alloc_entity(world)?;
        self.kinds[i] = Kind::Crate;
        Self::place_stationary(world, i, origin, self.level_time);
        let ent = &mut world.entities[i];
        entity_state::set_e_type(&mut ent.state, ET_CRATE);
        ent.mins = [-half[0], -half[1], -half[2]];
        ent.maxs = half;
        ent.contents = CRATE_CONTENTS;
        world.bodies[i].clear();
        host.link_entity(world, i);
        Ok(i)
    }

    fn parse_entity(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
    ) -> Result<bool, ModuleFault> {
        let Some(token) = host.entity_token() else {
            return Ok(false);
        };
        if token != "{" {
            return Err(ModuleFault::fatal(
                "range: entity string does not start with {",
            ));
        }
        let mut classname = String::new();
        let mut message = String::new();
        let mut origin: Vec3 = [0.0; 3];
        let mut angle = 0.0f32;
        let mut lean = 30.0f32;
        let mut lean_period = 3000i32;
        let mut turn_rate = 0.0f32;
        let mut half: Vec3 = [16.0; 3];
        loop {
            let Some(key) = host.entity_token() else {
                return Err(ModuleFault::fatal("range: unterminated entity"));
            };
            if key == "}" {
                break;
            }
            let Some(value) = host.entity_token() else {
                return Err(ModuleFault::fatal("range: entity key without a value"));
            };
            match key.as_str() {
                "classname" => classname = value,
                "message" => message = value,
                "origin" => origin = parse_vec3(&value),
                "angle" => angle = value.parse().unwrap_or(0.0),
                "lean" => lean = value.parse().unwrap_or(lean),
                "lean_period" => lean_period = value.parse().unwrap_or(lean_period),
                "turn_rate" => turn_rate = value.parse().unwrap_or(0.0),
                "half" => half = parse_vec3(&value),
                _ => {}
            }
        }
        match classname.as_str() {
            "worldspawn" => self.world_message = message,
            "info_player_deathmatch" | "info_player_start" if !self.have_spawn => {
                self.spawn_origin = origin;
                self.spawn_yaw = angle;
                self.have_spawn = true;
            }
            "target_dummy" => {
                let script = DummyScript {
                    start_ms: self.level_time,
                    lean_period_ms: lean_period,
                    lean_amplitude_deg: lean,
                    base_yaw_deg: angle,
                    turn_rate_deg_s: turn_rate,
                };
                self.spawn_dummy(world, host, origin, script)?;
            }
            "target_crate" => {
                self.spawn_crate(world, host, origin, half)?;
            }
            _ => {}
        }
        Ok(true)
    }

    fn game_init(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
        level_time: i32,
    ) -> Result<(), ModuleFault> {
        *self = Self::new();
        self.level_time = level_time;
        *world = NativeWorld::new(MAX_CLIENTS, MAX_CLIENTS);
        self.grow_to(world, MAX_CLIENTS);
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
        host.set_configstring(CS_GAME_VERSION, GAME_VERSION);
        host.set_configstring(CS_LEVEL_START_TIME, &alloc::format!("{level_time}"));
        let message = self.world_message.clone();
        host.set_configstring(CS_MESSAGE, &message);
        host.print("range: game initialized\n");
        Ok(())
    }

    fn sync_player_entity(&mut self, world: &mut NativeWorld, host: &mut dyn GameHost, i: usize) {
        let ps = world.players[i];
        let origin = player_state::origin(&ps);
        let yaw = player_state::viewangles(&ps)[movement::YAW];
        let ent = &mut world.entities[i];
        entity_state::set_e_type(&mut ent.state, ET_PLAYER);
        entity_state::set_client_num(&mut ent.state, i as i32);
        entity_state::set_origin(&mut ent.state, origin);
        entity_state::set_pos_tr_base(&mut ent.state, origin);
        entity_state::set_pos_tr_type(&mut ent.state, TR_INTERPOLATE);
        entity_state::set_pos_tr_time(&mut ent.state, self.level_time);
        entity_state::set_pos_tr_delta(&mut ent.state, player_state::velocity(&ps));
        entity_state::set_angles(&mut ent.state, [0.0, yaw, 0.0]);
        entity_state::set_apos_tr_base(&mut ent.state, [0.0, yaw, 0.0]);
        entity_state::set_weapon(&mut ent.state, player_state::weapon(&ps));
        ent.origin = origin;
        ent.angles = [0.0, yaw, 0.0];
        ent.mins = HULL_MINS;
        ent.maxs = HULL_MAXS;
        // The player is a hull-only body: shots from others
        // would hit it, movement stops on it.
        ent.contents = range_shared::CONTENTS_BODY;
        host.link_entity(world, i);
    }

    fn spawn_player(&mut self, world: &mut NativeWorld, host: &mut dyn GameHost, i: usize) {
        let ps = &mut world.players[i];
        *ps = [Word::default(); 117];
        let mut origin = self.spawn_origin;
        origin[2] += 9.0;
        player_state::set_origin(ps, origin);
        player_state::set_viewangles(ps, [0.0, self.spawn_yaw, 0.0]);
        player_state::set_pm_type(ps, PM_NORMAL);
        player_state::set_gravity(ps, MoveConfig::PUSHCUBE.gravity as i32);
        player_state::set_speed(ps, MoveConfig::PUSHCUBE.speed as i32);
        player_state::set_viewheight(ps, DEFAULT_VIEWHEIGHT);
        player_state::set_ground_entity_num(ps, ENTITYNUM_NONE);
        player_state::set_client_num(ps, i as i32);
        player_state::set_weapon(ps, Weapon::Rifle.word());
        player_state::set_stat(ps, STAT_HEALTH, 100);
        player_state::set_stat(ps, STAT_MAX_HEALTH, 100);
        let client = &mut self.clients[i];
        client.spawned = true;
        client.need_spawn_angles = true;
        client.spawn_yaw = self.spawn_yaw;
        self.in_use[i] = true;
        self.sync_player_entity(world, host, i);
    }

    /// One shot from `start` along `dir` (unit), as `shooter`
    /// holding `weapon`: build the shot query (`MASK_SHOT`,
    /// `STOP_SHOT`, all hits), ask the engine for the sorted
    /// list, run [`resolve_shot`], apply damage, and tell the
    /// shooter what was hit.
    fn fire(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
        shooter: i32,
        start: Vec3,
        dir: Vec3,
        weapon: Weapon,
    ) -> Feedback {
        let end = [
            start[0] + dir[0] * SHOT_RANGE,
            start[1] + dir[1] * SHOT_RANGE,
            start[2] + dir[2] * SHOT_RANGE,
        ];
        let query = TraceQuery {
            start,
            end,
            mins: [0.0; 3],
            maxs: [0.0; 3],
            pass_entity: shooter,
            content_mask: MASK_SHOT,
            stop_mask: STOP_SHOT,
            max_hits: TraceQuery::ALL_HITS,
        };
        host.trace_hits(world, &query, &mut self.hits);
        let mut damage = core::mem::take(&mut self.damage);
        let end = resolve_shot(&self.hits.hits, weapon, &mut damage);
        let mut feedback = None;
        for d in &damage {
            if self.kinds.get(d.entity as usize) != Some(&Kind::Dummy) {
                continue;
            }
            let health = self.apply_damage(world, host, *d);
            feedback.get_or_insert(Feedback::Hit {
                entity: d.entity,
                part: d.part,
                damage: d.damage,
                health,
            });
        }
        self.damage = damage;
        feedback.unwrap_or(match end {
            ShotEnd::Blocker(entity) => Feedback::Crate { entity },
            _ => Feedback::Miss,
        })
    }

    /// Damage one dummy; at zero it goes down (entity contents
    /// to 0 so neither movement nor shots see it, unlinked body
    /// boxes) until [`DUMMY_RESPAWN_MS`] has passed.
    fn apply_damage(
        &mut self,
        world: &mut NativeWorld,
        host: &mut dyn GameHost,
        hit: ShotDamage,
    ) -> i32 {
        let i = hit.entity as usize;
        let Some(dummy) = self.dummies.get_mut(i).and_then(Option::as_mut) else {
            return 0;
        };
        if dummy.down_since.is_some() {
            return dummy.health;
        }
        dummy.health = (dummy.health - hit.damage).max(0);
        let health = dummy.health;
        if health == 0 {
            dummy.down_since = Some(self.level_time);
            // Invisible to movement and shots, and not drawn.
            entity_state::set_e_type(&mut world.entities[i].state, ET_INVISIBLE);
            world.entities[i].contents = 0;
            world.bodies[i].clear();
            host.link_entity(world, i);
        }
        health
    }

    /// Stand a downed dummy back up at full health: contents,
    /// hull contents, and type restored; the caller poses it.
    fn stand_up(&mut self, world: &mut NativeWorld, i: usize) {
        self.dummies[i] = Some(Dummy {
            health: DUMMY_HEALTH,
            down_since: None,
        });
        entity_state::set_e_type(&mut world.entities[i].state, ET_DUMMY);
        world.entities[i].contents = DUMMY_CONTENTS;
        world.bodies[i].hull_contents = DUMMY_HULL_CONTENTS;
    }

    fn run_frame(&mut self, world: &mut NativeWorld, host: &mut dyn GameHost, level_time: i32) {
        self.level_time = level_time;
        for i in MAX_CLIENTS..self.num_entities {
            if self.in_use[i] && self.kinds[i] == Kind::Dummy {
                if let Some(Dummy {
                    down_since: Some(since),
                    ..
                }) = self.dummies[i]
                {
                    if level_time - since < DUMMY_RESPAWN_MS {
                        continue;
                    }
                    self.stand_up(world, i);
                }
                self.pose_dummy(world, host, i);
            }
        }
        for i in 0..self.max_clients.max(0) as usize {
            if self.clients[i].connected && self.clients[i].spawned {
                self.sync_player_entity(world, host, i);
            }
        }
    }

    fn client_command(&mut self, world: &mut NativeWorld, host: &mut dyn GameHost, seat: Seat) {
        let argv = host.argv();
        match argv.first().map(String::as_str) {
            // `weapon rifle|rail`: switch weapons.
            Some("weapon") => {
                let weapon = match argv.get(1).map(String::as_str) {
                    Some("rifle") => Weapon::Rifle,
                    Some("rail") => Weapon::Rail,
                    _ => return,
                };
                let i = seat.index();
                if i < MAX_CLIENTS && self.clients[i].spawned {
                    player_state::set_weapon(&mut world.players[i], weapon.word());
                    self.sync_player_entity(world, host, i);
                }
            }
            // `range_beat N`: stand at capture beat N (BEATS).
            Some("range_beat") => {
                let i = seat.index();
                let Some(beat) = argv
                    .get(1)
                    .and_then(|n| n.parse::<usize>().ok())
                    .and_then(|n| BEATS.get(n.checked_sub(1)?))
                else {
                    return;
                };
                if i >= MAX_CLIENTS || !self.clients[i].spawned {
                    return;
                }
                // One unit up, so the hull does not start touching
                // the floor (a touching start falls through it).
                let mut origin = beat.origin;
                origin[2] += BEAT_LIFT;
                let ps = &mut world.players[i];
                player_state::set_origin(ps, origin);
                player_state::set_velocity(ps, [0.0; 3]);
                player_state::set_ground_entity_num(ps, ENTITYNUM_NONE);
                player_state::set_viewangles(ps, beat.angles);
                player_state::set_weapon(ps, beat.weapon.word());
                // The next command's delta angles land the view
                // on the beat's angles.
                let client = &mut self.clients[i];
                client.need_spawn_angles = true;
                client.spawn_yaw = beat.angles[movement::YAW];
                client.spawn_pitch = beat.angles[movement::PITCH];
                self.sync_player_entity(world, host, i);
            }
            _ => {}
        }
    }
}

/// Movement's world: host traces over the split world. No slide
/// hook: dummies and crates do not move when pushed.
struct RangeWorld<'a> {
    host: &'a mut dyn GameHost,
    world: &'a NativeWorld,
}

impl World for RangeWorld<'_> {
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
}

fn client_think(
    private: &mut Private,
    world: &mut NativeWorld,
    host: &mut dyn GameHost,
    seat: Seat,
) {
    let i = seat.index();
    if (seat.get() as i32) >= private.max_clients || i >= MAX_CLIENTS {
        return;
    }
    if !private.clients[i].connected {
        return;
    }
    if !private.clients[i].spawned {
        private.spawn_player(world, host, i);
    }
    let Some(cmd) = host.user_cmd(seat) else {
        return;
    };
    let mut state = MoveState::from_player_state(&world.players[i]);
    if private.clients[i].need_spawn_angles {
        let spawn_yaw = private.clients[i].spawn_yaw;
        let spawn_pitch = private.clients[i].spawn_pitch;
        state.delta_angles[movement::PITCH] =
            movement::angle2short(spawn_pitch) - cmd.angles[movement::PITCH];
        state.delta_angles[movement::YAW] =
            movement::angle2short(spawn_yaw) - cmd.angles[movement::YAW];
        state.delta_angles[movement::ROLL] = -cmd.angles[movement::ROLL];
        private.clients[i].need_spawn_angles = false;
        state.command_time = cmd.server_time;
    }
    movement::update_view_angles(&mut state, &cmd);
    let moved = {
        let mut range_world = RangeWorld { host, world };
        let mut pm = Pmove {
            state: &mut state,
            cmd,
            // The convention's movement mask: hulls and crates
            // block, hit boxes do not.
            tracemask: MASK_MOVE,
            pass_entity_num: seat.get() as i32,
            config: MoveConfig::PUSHCUBE,
            world: &mut range_world,
        };
        movement::pmove(&mut pm)
    };
    state.write_to(&mut world.players[i]);
    if moved {
        private.sync_player_entity(world, host, i);
    }

    let attack = cmd.buttons & BUTTON_ATTACK != 0;
    let pressed = attack && !private.clients[i].attack_held;
    private.clients[i].attack_held = attack;
    if pressed {
        let ps = &world.players[i];
        let mut eye = player_state::origin(ps);
        eye[2] += player_state::viewheight(ps) as f32;
        let (forward, _, _) = game_api::math::angle_vectors(player_state::viewangles(ps));
        let weapon = Weapon::from_word(player_state::weapon(ps));
        let feedback = private.fire(world, host, i as i32, eye, forward, weapon);
        let _ = host.send_server_command(Some(seat), &feedback.encode());
        // A piercing shot damaged more than one dummy: one more
        // command for each, so the HUD can name every part.
        if let Feedback::Hit { entity: first, .. } = feedback {
            for k in 0..private.damage.len() {
                let d = private.damage[k];
                let health = private.dummies.get(d.entity as usize).copied().flatten();
                if let (true, Some(dummy)) = (d.entity != first, health) {
                    let more = Feedback::Hit {
                        entity: d.entity,
                        part: d.part,
                        damage: d.damage,
                        health: dummy.health,
                    };
                    let _ = host.send_server_command(Some(seat), &more.encode());
                }
            }
        }
    }
}

// ------------------------------------------------------------ module

/// The target-range game module.
pub struct RangeGame {
    world: NativeWorld,
    private: Private,
}

impl Default for RangeGame {
    fn default() -> Self {
        Self::new()
    }
}

impl RangeGame {
    pub fn new() -> Self {
        Self {
            world: NativeWorld::default(),
            private: Private::new(),
        }
    }

    /// The shared half, for tests and benches.
    pub fn world(&self) -> &NativeWorld {
        &self.world
    }

    pub fn level_time(&self) -> i32 {
        self.private.level_time
    }

    /// Spawn a dummy outside the map's entity string (tests,
    /// benches). Call after `Init`.
    pub fn spawn_dummy(
        &mut self,
        host: &mut dyn GameHost,
        origin: Vec3,
        script: DummyScript,
    ) -> Result<usize, ModuleFault> {
        let Self { world, private } = self;
        private.spawn_dummy(world, host, origin, script)
    }

    /// Spawn a crate outside the map's entity string.
    pub fn spawn_crate(
        &mut self,
        host: &mut dyn GameHost,
        origin: Vec3,
        half: Vec3,
    ) -> Result<usize, ModuleFault> {
        let Self { world, private } = self;
        private.spawn_crate(world, host, origin, half)
    }

    /// Health of dummy `n`, or `None` for anything else.
    pub fn dummy_health(&self, n: usize) -> Option<i32> {
        self.private
            .dummies
            .get(n)
            .copied()
            .flatten()
            .map(|d| d.health)
    }

    /// Fire one shot as `shooter` (tests and the capture beats
    /// use this; `ClientThink` fires the same way).
    pub fn fire(
        &mut self,
        host: &mut dyn GameHost,
        shooter: i32,
        start: Vec3,
        dir: Vec3,
        weapon: Weapon,
    ) -> Feedback {
        let Self { world, private } = self;
        private.fire(world, host, shooter, start, dir, weapon)
    }
}

/// Constructor for the app `ModuleSpec` game slot.
pub fn module() -> Box<dyn GameModule> {
    Box::new(RangeGame::new())
}

impl GameModule for RangeGame {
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
                host.print("range: shutdown\n");
                Ok(GameAnswer::Done)
            }
            GameCall::ClientConnect { seat, .. } => {
                if seat.get() as i32 >= private.max_clients {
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
                if (seat.get() as i32) < private.max_clients
                    && seat.index() < world.players.len()
                    && seat.index() < private.in_use.len()
                {
                    private.clients[seat.index()].connected = true;
                    private.spawn_player(world, host, seat.index());
                }
                Ok(GameAnswer::Done)
            }
            GameCall::ClientDisconnect { seat } => {
                let i = seat.index();
                if i < MAX_CLIENTS && i < world.entities.len() && i < private.in_use.len() {
                    host.unlink_entity(world, i);
                    private.in_use[i] = false;
                    entity_state::set_e_type(&mut world.entities[i].state, ET_INVISIBLE);
                    world.entities[i].contents = 0;
                    private.clients[i] = ClientPrivate::default();
                }
                Ok(GameAnswer::Done)
            }
            GameCall::ClientCommand { seat } => {
                private.client_command(world, host, seat);
                Ok(GameAnswer::Done)
            }
            GameCall::ClientThink { seat } => {
                client_think(private, world, host, seat);
                Ok(GameAnswer::Done)
            }
            GameCall::RunFrame { level_time_ms } => {
                private.run_frame(world, host, level_time_ms);
                Ok(GameAnswer::Done)
            }
            GameCall::ClientUserInfoChanged { .. } | GameCall::BotAiStartFrame { .. } => {
                Ok(GameAnswer::Done)
            }
            GameCall::ConsoleCommand => Ok(GameAnswer::ConsoleCommand { handled: false }),
        }
    }

    fn with_world_entities(&mut self, f: &mut dyn FnMut(&mut dyn WorldEntities)) {
        f(&mut self.world);
    }
}

fn parse_vec3(value: &str) -> Vec3 {
    let mut out = [0.0; 3];
    let mut parts = value.split_whitespace();
    for slot in &mut out {
        *slot = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_api::{BoxRef, CONTENTS_HITBOX};

    #[test]
    fn manifest_classnames_agree() {
        let manifest = include_str!("../entities.json");
        for classname in ENTITY_CLASSNAMES {
            assert!(
                manifest.contains(classname),
                "entities.json is missing {classname}"
            );
        }
        assert_eq!(
            manifest.matches("\"classname\"").count(),
            ENTITY_CLASSNAMES.len()
        );
    }

    #[test]
    fn head_is_worth_more_than_an_arm() {
        assert!(part_damage(Some(PART_HEAD)) > part_damage(Some(PART_CHEST)));
        assert!(part_damage(Some(PART_CHEST)) > part_damage(Some(PART_LEFT_ARM)));
    }

    fn box_hit(entity: i32, part: PartId, index: u16, fraction: f32) -> Hit {
        Hit {
            entity,
            hit_box: Some(BoxRef { part, index }),
            fraction,
            end: [0.0; 3],
            normal: [0.0; 3],
            contents: CONTENTS_HITBOX,
            surface_flags: 0,
            start_solid: false,
        }
    }

    fn plain_hit(entity: i32, contents: i32, fraction: f32) -> Hit {
        Hit {
            entity,
            hit_box: None,
            fraction,
            end: [0.0; 3],
            normal: [0.0; 3],
            contents,
            surface_flags: 0,
            start_solid: false,
        }
    }

    // Policy cases on hand-built lists. The same cases through
    // real link and trace_hits are the named scenarios in
    // apps/pushcube/tests/range.rs.

    #[test]
    fn damage_once_per_entity_nearest_part_wins() {
        // Arm then chest of one dummy: one damage, the arm.
        let hits = [
            box_hit(70, PART_LEFT_ARM, 2, 0.30),
            box_hit(70, PART_CHEST, 1, 0.31),
        ];
        let mut out = Vec::new();
        let end = resolve_shot(&hits, Weapon::Rail, &mut out);
        assert_eq!(end, ShotEnd::Clear);
        assert_eq!(
            out,
            [ShotDamage {
                entity: 70,
                part: Some(PART_LEFT_ARM),
                damage: part_damage(Some(PART_LEFT_ARM)),
            }]
        );
    }

    #[test]
    fn rifle_stops_at_the_first_entity_rail_pierces() {
        let hits = [
            box_hit(70, PART_CHEST, 1, 0.2),
            box_hit(71, PART_HEAD, 0, 0.4),
        ];
        let mut out = Vec::new();
        assert_eq!(resolve_shot(&hits, Weapon::Rifle, &mut out), ShotEnd::Spent);
        assert_eq!(out.len(), 1);
        assert_eq!(resolve_shot(&hits, Weapon::Rail, &mut out), ShotEnd::Clear);
        assert_eq!(out.iter().map(|d| d.entity).collect::<Vec<_>>(), [70, 71]);
    }

    #[test]
    fn world_and_crates_stop_even_the_rail() {
        let crate_then_dummy = [
            plain_hit(80, range_shared::CONTENTS_BODY, 0.2),
            box_hit(71, PART_HEAD, 0, 0.4),
        ];
        let mut out = Vec::new();
        assert_eq!(
            resolve_shot(&crate_then_dummy, Weapon::Rail, &mut out),
            ShotEnd::Blocker(80)
        );
        assert_eq!(out.len(), 1, "the crate itself is hit");
        let world = [plain_hit(
            range_shared::ENTITYNUM_WORLD,
            range_shared::CONTENTS_SOLID,
            0.1,
        )];
        assert_eq!(resolve_shot(&world, Weapon::Rail, &mut out), ShotEnd::World);
        assert!(out.is_empty());
    }
}
