//! Sandbox, server side. The game module the engine runs as the
//! authority: it reads the map's entity lump, finds the spawn
//! point and the trigger volumes, places the player at the spawn,
//! and moves them from the usercmds the client sends. The moving
//! is the shared side's `walk::step`, run here over the host's
//! trace; after each step the server checks the triggers (jump
//! pads, teleporters) the player's body touches. The server owns
//! the result and publishes it. Written against `contracts` plus
//! this game's shared side, so it cannot name the client half
//! (guardrails `game sides`).
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod movers;
mod script;
mod table;
mod timer;
mod triggers;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use contracts::{
    Admission, ConnectInfo, Entity, EntityNum, EntityShared, EntityWords, FrameStep, GameFault,
    InitInfo, PlayerWords, Seat, ServerCtx, ServerGame, TraceResult, UserCmd, Vec3, Word,
};
use sandbox_shared as shared;
use shared::walk::{self, Mover, Moves};
use shared::{entity_word as ew, player_word as pw};
use triggers::{Effect, Trigger};
use world_entities::{EntityRecord, parse_entity_lump};

/// Entity slots reserved for seats: entity number = seat index.
const MAX_SEATS: usize = 64;

// ANCHOR: player
/// One seat's state: connected, begun, and the movement state the
/// shared routine runs over.
#[derive(Clone, Copy, Debug, Default)]
struct Player {
    connected: bool,
    begun: bool,
    mover: Mover,
    /// The yaw the player should face at spawn. The first command
    /// turns it into `delta_angles`; until then nothing moves.
    spawn_yaw: f32,
    awaiting_first_command: bool,
    /// Which triggers the body overlapped after the last step, one
    /// bit each. A trigger fires on the step that sets its bit, not
    /// on every step the player stays inside.
    touching: u32,
    /// Flipped at each teleport, published as `EF_TELEPORT_BIT`.
    teleport_bit: bool,
    /// The flight in progress, for the console line that reports
    /// how high it went.
    flight: Flight,
    /// The last command the player sent. A teleport chosen by the
    /// script while no command is being answered aims the view
    /// relative to it.
    last_cmd: UserCmd,
    /// The course timer; the server's clock, published in `stats`.
    timer: timer::Timer,
}

/// What the server remembers of one stretch in the air.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Flight {
    airborne: bool,
    takeoff_z: f32,
    peak_rise: f32,
}

impl Flight {
    /// Note where the player is after a step, given where they were
    /// before it (the takeoff point is the last place on the floor).
    /// Returns the highest rise above it when the stretch just ended.
    fn note(&mut self, on_ground: bool, z_before: f32, z: f32) -> Option<f32> {
        if !on_ground && !self.airborne {
            *self = Flight {
                airborne: true,
                takeoff_z: z_before,
                peak_rise: 0.0,
            };
        }
        if self.airborne {
            self.peak_rise = self.peak_rise.max(z - self.takeoff_z);
            if on_ground {
                self.airborne = false;
                return Some(self.peak_rise);
            }
        }
        None
    }
}
// ANCHOR_END: player

// ANCHOR: advance
/// Move one player by one command. This is the whole of the
/// server's movement: the shared routine, over whatever answers
/// the trace. In the game that is the host's world; in the tests
/// it is a floor.
fn advance<T>(player: &mut Player, cmd: &UserCmd, trace: &mut T) -> Result<Moves, GameFault>
where
    T: FnMut(walk::Sweep) -> Result<TraceResult, GameFault>,
{
    if player.awaiting_first_command {
        player.mover.begin(cmd, player.spawn_yaw);
        player.awaiting_first_command = false;
    }
    walk::step(&mut player.mover, cmd, trace)
}
// ANCHOR_END: advance

/// The server game. Constructed once per server spawn through
/// [`new`], the non-capturing constructor composition registers.
#[derive(Debug, Default)]
pub struct SandboxServer {
    level_time: i32,
    max_clients: i32,
    spawn_origin: Vec3,
    spawn_yaw: f32,
    have_spawn: bool,
    players: Vec<Player>,
    /// The map's trigger volumes, measured at init.
    triggers: Vec<Trigger>,
    /// The map's doors and platforms.
    parts: Vec<movers::Part>,
    /// The map's script, if it loaded.
    script: Option<script::Script>,
    /// The time of the previous server frame.
    last_frame_ms: i32,
}

/// The constructor `sandbox-app` registers as
/// `contracts::ServerConstructor`.
pub fn new() -> Box<dyn ServerGame> {
    Box::new(SandboxServer::default())
}

fn set_i32(words: &mut EntityWords, index: usize, value: i32) {
    words.set_word(index, Word::from_i32(value));
}
fn set_vec3(words: &mut EntityWords, index: usize, value: Vec3) {
    for (i, component) in value.iter().enumerate() {
        words.set_word(index + i, Word::from_f32(*component));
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

fn invisible(number: i32) -> Entity {
    let mut state = EntityWords::zeroed();
    set_i32(&mut state, ew::NUMBER, number);
    set_i32(&mut state, ew::E_TYPE, shared::ET_INVISIBLE);
    set_i32(&mut state, ew::GROUND_ENTITY_NUM, shared::ENTITYNUM_NONE);
    Entity {
        state,
        shared: EntityShared {
            owner: shared::ENTITYNUM_NONE,
            ..EntityShared::default()
        },
    }
}

impl SandboxServer {
    fn player(&mut self, seat: Seat) -> &mut Player {
        if self.players.len() <= seat.index() {
            self.players.resize(seat.index() + 1, Player::default());
        }
        &mut self.players[seat.index()]
    }

    /// Publish one seat: the entity other clients see, and the
    /// player state its own client renders its view from.
    fn publish_player(&self, ctx: &mut ServerCtx<'_>, index: usize) -> Result<(), GameFault> {
        let Some(player) = self.players.get(index).copied() else {
            return Ok(());
        };
        if !player.begun {
            return Ok(());
        }
        let (origin, velocity) = (player.mover.body.origin, player.mover.body.velocity);
        let (hull_mins, hull_maxs) = (player.mover.body.mins, player.mover.body.maxs);
        let ground = if player.mover.ground.on_ground {
            player.mover.ground.entity.word()
        } else {
            shared::ENTITYNUM_NONE
        };
        // Other clients see the body turn with the yaw only.
        let angles = [0.0, player.mover.view[1], 0.0];
        let mut state = EntityWords::zeroed();
        set_i32(&mut state, ew::NUMBER, index as i32);
        set_i32(&mut state, ew::E_TYPE, shared::ET_PLAYER);
        set_i32(&mut state, ew::CLIENT_NUM, index as i32);
        set_vec3(&mut state, ew::ORIGIN, origin);
        set_i32(&mut state, ew::POS_TR_TYPE, shared::TR_INTERPOLATE);
        set_i32(&mut state, ew::POS_TR_TIME, self.level_time);
        set_vec3(&mut state, ew::POS_TR_BASE, origin);
        set_vec3(&mut state, ew::POS_TR_DELTA, velocity);
        set_vec3(&mut state, ew::ANGLES, angles);
        set_i32(&mut state, ew::APOS_TR_TYPE, shared::TR_INTERPOLATE);
        set_vec3(&mut state, ew::APOS_TR_BASE, angles);
        set_i32(&mut state, ew::GROUND_ENTITY_NUM, ground);
        let entity = Entity {
            state,
            shared: EntityShared {
                mins: hull_mins,
                maxs: hull_maxs,
                contents: shared::CONTENTS_BODY,
                current_origin: origin,
                current_angles: angles,
                owner: shared::ENTITYNUM_NONE,
                ..EntityShared::default()
            },
        };
        ctx.world().set_entity(entity_num(index as i32), &entity)?;

        let mut ps = PlayerWords::zeroed();
        player_i32(&mut ps, pw::COMMAND_TIME, player.mover.command_time);
        player_vec3(&mut ps, pw::ORIGIN, origin);
        player_vec3(&mut ps, pw::VELOCITY, velocity);
        player_i32(&mut ps, pw::GRAVITY, walk::GRAVITY as i32);
        player_i32(&mut ps, pw::SPEED, walk::SPEED as i32);
        for (i, delta) in player.mover.delta_angles.iter().enumerate() {
            player_i32(&mut ps, pw::DELTA_ANGLES + i, *delta);
        }
        player_i32(&mut ps, pw::GROUND_ENTITY_NUM, ground);
        player_i32(&mut ps, pw::CLIENT_NUM, index as i32);
        player_vec3(&mut ps, pw::VIEW_ANGLES, player.mover.view);
        player_i32(&mut ps, pw::VIEW_HEIGHT, player.mover.view_height());
        // Only the bit the game defines is set: the client reads it
        // as "moved by the game between snapshots".
        let eflags = if player.teleport_bit {
            shared::EF_TELEPORT_BIT
        } else {
            0
        };
        player_i32(&mut ps, pw::EFLAGS, eflags);
        // ANCHOR: publish_timer
        let [state, start, elapsed, best] = player.timer.words();
        player_i32(&mut ps, shared::timer::STATE, state);
        for (first, ms) in [
            (shared::timer::START, start),
            (shared::timer::ELAPSED, elapsed),
            (shared::timer::BEST, best),
        ] {
            for (i, word) in shared::timer::split(ms).into_iter().enumerate() {
                player_i32(&mut ps, first + i, word);
            }
        }
        // ANCHOR_END: publish_timer
        let seat = Seat::new(index as i32, MAX_SEATS as u32).expect("seat in range");
        ctx.world().set_player(seat, &ps)?;
        ctx.world().link(entity_num(index as i32))
    }
}

impl SandboxServer {
    // ANCHOR: apply_outcomes
    /// Do what the script asked for. The script runtime has
    /// returned, so the server is free again.
    fn apply(
        &mut self,
        ctx: &mut ServerCtx<'_>,
        outcomes: Vec<script::Outcome>,
    ) -> Result<(), GameFault> {
        for outcome in outcomes {
            match outcome {
                script::Outcome::Say(line) => ctx.log().print(format!("{line}\n").as_bytes()),
                // ANCHOR: apply_timer
                script::Outcome::TimerStart { seat } => {
                    let now = self.level_time;
                    if let Some(player) = self.players.get_mut(seat).filter(|p| p.begun)
                        && player.timer.start(now)
                    {
                        ctx.log()
                            .print(format!("sandbox: client {seat} timer started\n").as_bytes());
                    }
                }
                script::Outcome::TimerStop { seat } => {
                    let now = self.level_time;
                    let finish = self
                        .players
                        .get_mut(seat)
                        .filter(|p| p.begun)
                        .and_then(|p| p.timer.stop(now));
                    if let Some(done) = finish {
                        ctx.log().print(
                            format!(
                                "sandbox: client {seat} timer stopped, {} ms{}\n",
                                done.elapsed,
                                if done.best { ", best" } else { "" }
                            )
                            .as_bytes(),
                        );
                    }
                }
                // ANCHOR_END: apply_timer
                script::Outcome::UseMover(entity) => {
                    let now = self.level_time;
                    if let Some(part) = self.parts.iter_mut().find(|p| p.entity == entity) {
                        let line = movers::activate(ctx, part, now)?;
                        ctx.log().print(format!("{line}\n").as_bytes());
                    }
                }
                script::Outcome::SendTo {
                    seat,
                    origin,
                    yaw,
                    keep_speed,
                } => {
                    let Some(player) = self.players.get_mut(seat).filter(|p| p.begun) else {
                        continue;
                    };
                    let cmd = player.last_cmd;
                    let velocity = player.mover.body.velocity;
                    player.mover.relocate(&cmd, origin, yaw);
                    if !keep_speed {
                        player.mover.body.velocity = [0.0; 3];
                    } else {
                        player.mover.body.velocity[2] = velocity[2].min(0.0);
                    }
                    player.teleport_bit = !player.teleport_bit;
                    player.flight = Flight::default();
                    let body = player.mover.body;
                    player.touching =
                        overlapping(&self.triggers, body.origin, body.mins, body.maxs);
                    ctx.log().print(
                        format!(
                            "sandbox: client {seat} sent to {:.0} {:.0} {:.0}\n",
                            origin[0], origin[1], origin[2]
                        )
                        .as_bytes(),
                    );
                }
            }
        }
        Ok(())
    }
    // ANCHOR_END: apply_outcomes
}

// ANCHOR: find_spawn
/// The first `sandbox_spawn` in the lump: its `origin` and
/// `angle` (yaw, degrees). `None` if the map has none. The lump is
/// the text of the map's entities, handed over as bytes; the
/// world-entities SDK walks it and the classname is ours.
fn find_spawn(lump: &[u8]) -> Option<(Vec3, f32)> {
    parse_entity_lump(lump)
        .map_while(Result::ok)
        .find(|record| {
            record
                .get("classname")
                .is_some_and(|class| class.eq_ignore_ascii_case(shared::SPAWN_CLASSNAME))
        })
        .map(|record| {
            (
                record.get("origin").map_or([0.0; 3], |v| v.vec3_stock()),
                record.get("angle").map_or(0.0, |v| v.f32_stock()),
            )
        })
}
// ANCHOR_END: find_spawn

// ANCHOR: touch_triggers
/// What entering the triggers did: a console line for a pad or a
/// teleporter, and the entities whose touch the script should hear.
#[derive(Debug, Default, PartialEq)]
struct Touched {
    line: Option<String>,
    scripted: Vec<EntityNum>,
}

/// Which triggers the body overlaps, one bit each.
fn overlapping(triggers: &[Trigger], origin: Vec3, mins: Vec3, maxs: Vec3) -> u32 {
    triggers
        .iter()
        .enumerate()
        .take(32)
        .filter(|(_, t)| triggers::touches(t, origin, mins, maxs))
        .fold(0, |bits, (i, _)| bits | 1 << i)
}

/// Fire the triggers the player has just entered.
fn touch_triggers(
    triggers: &[Trigger],
    player: &mut Player,
    cmd: &UserCmd,
    index: usize,
) -> Touched {
    let before = player.touching;
    let mut touched = Touched::default();
    let body = player.mover.body;
    let now = overlapping(triggers, body.origin, body.mins, body.maxs);
    for (i, trigger) in triggers.iter().enumerate().take(32) {
        if now & (1 << i) == 0 || before & (1 << i) != 0 {
            continue;
        }
        if let Effect::Touch { entity } = trigger.effect {
            touched.scripted.push(entity);
            continue;
        }
        if touched.line.is_some() {
            continue;
        }
        match trigger.effect {
            Effect::Launch { velocity } => {
                player.mover.launch(velocity);
                touched.line = Some(format!(
                    "sandbox: client {index} jump pad, launched at {:.0} {:.0} {:.0}",
                    velocity[0], velocity[1], velocity[2]
                ));
            }
            Effect::Teleport { origin, yaw } => {
                player.mover.relocate(cmd, origin, yaw);
                player.teleport_bit = !player.teleport_bit;
                // The body is somewhere else now: its old flight is over.
                player.flight = Flight::default();
                touched.line = Some(format!(
                    "sandbox: client {index} teleport to {:.0} {:.0} {:.0}",
                    origin[0], origin[1], origin[2]
                ));
            }
            Effect::Touch { .. } => {}
        }
    }
    // What the body touches is decided by where it is now, after
    // any teleport, so the next step compares against that.
    let body = player.mover.body;
    player.touching = overlapping(triggers, body.origin, body.mins, body.maxs);
    touched
}
// ANCHOR_END: touch_triggers

/// The console lines for what a command did. The lines are the
/// game's own telemetry: the end-to-end scenarios read them to see
/// a jump in the air or a dodge without reaching into the server.
fn describe_moves(index: usize, moves: &Moves, mover: &Mover) -> Vec<String> {
    let [x, y, z] = mover.body.origin;
    let vz = mover.body.velocity[2];
    let mut lines = Vec::new();
    if moves.jumped {
        lines.push(format!("sandbox: client {index} jump, z {z:.0} vz {vz:.0}"));
    }
    if moves.air_jumped {
        lines.push(format!(
            "sandbox: client {index} air jump, z {z:.0} vz {vz:.0}"
        ));
    }
    if let Some(dir) = moves.dodged {
        let speed = shared::horizontal_speed(mover.body.velocity);
        lines.push(format!(
            "sandbox: client {index} dodge {dir:?}, speed {speed:.0} vz {vz:.0}"
        ));
    }
    match moves.stance {
        Some(true) => lines.push(format!(
            "sandbox: client {index} crouch, at {x:.0} {y:.0} {z:.0}"
        )),
        Some(false) => lines.push(format!(
            "sandbox: client {index} stand, at {x:.0} {y:.0} {z:.0}"
        )),
        None => {}
    }
    lines
}

impl ServerGame for SandboxServer {
    fn init(&mut self, ctx: &mut ServerCtx<'_>, info: InitInfo) -> Result<(), GameFault> {
        self.level_time = info.level_time;
        self.players.clear();

        let max_clients = ctx.cvars().integer(b"sv_maxclients");
        self.max_clients = if (1..=MAX_SEATS as i32).contains(&max_clients) {
            max_clients
        } else {
            MAX_SEATS as i32
        };

        match find_spawn(ctx.world().map_entities()) {
            Some((origin, yaw)) => {
                self.spawn_origin = origin;
                self.spawn_yaw = yaw;
                self.have_spawn = true;
            }
            None => {
                self.spawn_origin = [0.0, 0.0, 64.0];
                self.spawn_yaw = 0.0;
                self.have_spawn = false;
                ctx.log().print(
                    format!(
                        "sandbox: WARNING no {} in this map, spawning at 0 0 64\n",
                        shared::SPAWN_CLASSNAME
                    )
                    .as_bytes(),
                );
            }
        }

        // Seats first, then one slot per entity the game owns.
        // ANCHOR: spawn_entities
        let lump = ctx.world().map_entities().to_vec();
        let records: Vec<EntityRecord<'_>> =
            parse_entity_lump(&lump).map_while(Result::ok).collect();
        let table = table::Table::new(&records, MAX_SEATS);
        ctx.world()
            .set_entity_count((MAX_SEATS + table.owned()) as u32)?;
        for seat in 0..MAX_SEATS {
            ctx.world()
                .set_entity(entity_num(seat as i32), &invisible(seat as i32))?;
        }
        for (_, number, _) in table.iter() {
            ctx.world()
                .set_entity(number, &invisible(number.get() as i32))?;
        }
        // ANCHOR_END: spawn_entities

        // ANCHOR: spawn_triggers
        self.triggers.clear();
        self.parts.clear();
        let (specs, problems) = triggers::find_specs(&records, &table);
        for problem in problems {
            ctx.log()
                .print(format!("sandbox: WARNING trigger skipped: {problem}\n").as_bytes());
        }
        for (slot, spec) in specs.iter().take(32) {
            let (mins, maxs) = ctx.world().set_brush_model(*slot, spec.model.as_bytes())?;
            // The slot only measured the brush: take it out of the
            // world again so nothing traces against it.
            ctx.world().unlink(*slot)?;
            match spec.resolve(mins, maxs) {
                Ok(trigger) => {
                    ctx.log().print(
                        format!("sandbox: trigger {} {:?}\n", spec.model, trigger.effect)
                            .as_bytes(),
                    );
                    self.triggers.push(trigger);
                }
                Err(problem) => ctx
                    .log()
                    .print(format!("sandbox: WARNING trigger skipped: {problem}\n").as_bytes()),
            }
        }
        // ANCHOR_END: spawn_triggers

        // ANCHOR: spawn_movers
        let (specs, problems) = movers::find_specs(&records, &table);
        for problem in problems {
            ctx.log()
                .print(format!("sandbox: WARNING mover skipped: {problem}\n").as_bytes());
        }
        for spec in &specs {
            // A mover stays in the world: it is solid and it moves.
            let (mins, maxs) = ctx
                .world()
                .set_brush_model(spec.entity, spec.model.as_bytes())?;
            match spec.resolve(mins, maxs) {
                Ok(part) => {
                    movers::publish(ctx, &part)?;
                    ctx.log().print(
                        format!(
                            "sandbox: mover {} model {} to {:.0} {:.0} {:.0} in {} ms\n",
                            part.entity.get(),
                            spec.model,
                            part.mover.pos2[0],
                            part.mover.pos2[1],
                            part.mover.pos2[2],
                            part.mover.duration_ms
                        )
                        .as_bytes(),
                    );
                    self.parts.push(part);
                }
                Err(problem) => {
                    ctx.world().unlink(spec.entity)?;
                    ctx.log()
                        .print(format!("sandbox: WARNING mover skipped: {problem}\n").as_bytes());
                }
            }
        }
        // ANCHOR_END: spawn_movers

        // ANCHOR: spawn_script
        self.last_frame_ms = self.level_time;
        let map = ctx.cvars().string(b"mapname").map(<[u8]>::to_vec);
        let companion = map.as_ref().and_then(|name| {
            let name = String::from_utf8_lossy(name).into_owned();
            ctx.vfs()
                .read(map_scripting::companion_path(&name).as_bytes())
        });
        self.script =
            match script::Script::load(&records, &table, companion.as_deref(), info.random_seed) {
                Ok(script) => {
                    ctx.log()
                        .print(format!("{}\n", script.summary()).as_bytes());
                    Some(script)
                }
                Err(findings) => {
                    for finding in findings {
                        ctx.log().print(
                            format!("sandbox: WARNING script refused: {finding}\n").as_bytes(),
                        );
                    }
                    None
                }
            };
        // ANCHOR_END: spawn_script

        ctx.net()
            .set_configstring(shared::CS_GAME_VERSION, b"sandbox-1")?;
        ctx.net().set_configstring(
            shared::CS_LEVEL_START_TIME,
            format!("{}", self.level_time).as_bytes(),
        )?;
        ctx.log().print(b"sandbox: game initialized\n");
        Ok(())
    }

    // ANCHOR: frame
    fn frame(&mut self, ctx: &mut ServerCtx<'_>, step: FrameStep) -> Result<(), GameFault> {
        let FrameStep::Tick { time } = step else {
            return Ok(());
        };
        let frame_ms = time.wrapping_sub(self.last_frame_ms);
        self.level_time = time;
        self.last_frame_ms = time;
        // Movers first, so a player standing on one is carried before
        // they are published; then the script's waiting sequences.
        for i in 0..self.parts.len() {
            let lines = movers::run(ctx, &mut self.players, &mut self.parts[i], time, frame_ms)?;
            for line in lines {
                ctx.log().print(format!("{line}\n").as_bytes());
            }
        }
        if let Some(script) = self.script.as_mut() {
            let outcomes = script.tick(time);
            self.apply(ctx, outcomes)?;
        }
        for index in 0..self.players.len() {
            self.publish_player(ctx, index)?;
        }
        Ok(())
    }
    // ANCHOR_END: frame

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
        let (origin, yaw) = (self.spawn_origin, self.spawn_yaw);
        let mut mover = Mover::at(origin);
        mover.view = [0.0, yaw, 0.0];
        *self.player(seat) = Player {
            connected: true,
            begun: true,
            mover,
            spawn_yaw: yaw,
            awaiting_first_command: true,
            ..Player::default()
        };
        self.publish_player(ctx, seat.index())?;
        ctx.log().print(
            format!(
                "sandbox: client {} spawned at {:.0} {:.0} {:.0}\n",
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
        if index as i32 >= self.max_clients || !self.player(seat).begun {
            return Ok(());
        }
        let cmd = ctx.net().usercmd(seat);
        // ANCHOR: think
        // The pass entity is the player's own body, so its sweeps
        // do not stop on itself.
        let pass = index as i32;
        let z_before = self.players[index].mover.body.origin[2];
        let world = ctx.world();
        let moves = advance(&mut self.players[index], &cmd, &mut |sweep| {
            world.trace(&sweep.request(pass, walk::MASK_PLAYERSOLID, false))
        })?;
        let mut report = describe_moves(index, &moves, &self.players[index].mover);
        // Triggers are checked on where the step left the player.
        // A trigger fires when the body enters it; staying inside
        // does not fire it again.
        self.players[index].last_cmd = cmd;
        let touched = touch_triggers(&self.triggers, &mut self.players[index], &cmd, index);
        report.extend(touched.line);
        let player = &mut self.players[index];
        let on_ground = player.mover.ground.on_ground;
        if let Some(rise) = player
            .flight
            .note(on_ground, z_before, player.mover.body.origin[2])
            && rise >= 8.0
        {
            let at = player.mover.body.origin;
            report.push(format!(
                "sandbox: client {index} landed, rise {rise:.0}, at {:.0} {:.0} {:.0}",
                at[0], at[1], at[2]
            ));
        }
        // ANCHOR_END: think
        for line in report {
            ctx.log().print(format!("{line}\n").as_bytes());
        }
        // ANCHOR: touch_script
        // A touch is the script's to answer: each volume the body
        // entered tells the script which entity it was and who did it.
        for entity in touched.scripted {
            if let Some(script) = self.script.as_mut() {
                let outcomes = script.touched(entity, entity_num(index as i32), self.level_time);
                self.apply(ctx, outcomes)?;
            }
        }
        // ANCHOR_END: touch_script
        self.publish_player(ctx, index)
    }

    fn client_disconnect(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        let index = seat.index();
        ctx.world().unlink(entity_num(index as i32))?;
        ctx.world()
            .set_entity(entity_num(index as i32), &invisible(index as i32))?;
        *self.player(seat) = Player::default();
        Ok(())
    }

    fn console_command(&mut self, _ctx: &mut ServerCtx<'_>) -> Result<bool, GameFault> {
        Ok(false)
    }

    fn shutdown(&mut self, ctx: &mut ServerCtx<'_>, _restart: bool) -> Result<(), GameFault> {
        ctx.log().print(b"sandbox: shutdown\n");
        self.players.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn constructor_builds_a_fresh_game() {
        let _game = new();
    }

    #[test]
    fn find_spawn_reads_the_first_spawn_block() {
        let lump = b"{\n\"classname\" \"worldspawn\"\n}\n{\n\"classname\" \"sandbox_spawn\"\n\"origin\" \"-128 0 24\"\n\"angle\" \"90\"\n}\n{\n\"classname\" \"sandbox_spawn\"\n\"origin\" \"1 2 3\"\n}\n";
        assert_eq!(find_spawn(lump), Some(([-128.0, 0.0, 24.0], 90.0)));
    }

    #[test]
    fn find_spawn_is_none_without_a_spawn() {
        assert_eq!(find_spawn(b"{\n\"classname\" \"worldspawn\"\n}\n"), None);
    }

    /// A world that is one floor, top face at z = 0.
    fn floor(sweep: walk::Sweep) -> Result<TraceResult, GameFault> {
        let bottom_start = sweep.start[2] + sweep.mins[2];
        let bottom_end = sweep.end[2] + sweep.mins[2];
        let mut hit = TraceResult {
            all_solid: false,
            start_solid: false,
            fraction: 1.0,
            end_pos: sweep.end,
            plane: contracts::Plane::default(),
            surface_flags: 0,
            contents: 0,
            entity: contracts::HitEntity::None,
        };
        if bottom_end >= 0.0 {
            return Ok(hit);
        }
        hit.plane.normal = [0.0, 0.0, 1.0];
        hit.plane.kind = 2;
        hit.contents = 1;
        hit.entity = contracts::HitEntity::World;
        if bottom_start < 0.0 {
            hit.all_solid = true;
            hit.start_solid = true;
            hit.fraction = 0.0;
            hit.end_pos = sweep.start;
        } else {
            hit.fraction = bottom_start / (bottom_start - bottom_end);
            for (i, end) in hit.end_pos.iter_mut().enumerate() {
                *end = sweep.start[i] + (sweep.end[i] - sweep.start[i]) * hit.fraction;
            }
        }
        Ok(hit)
    }

    fn spawned(yaw: f32) -> Player {
        let mut mover = Mover::at([0.0, 0.0, 24.0]);
        mover.view = [0.0, yaw, 0.0];
        Player {
            connected: true,
            begun: true,
            mover,
            spawn_yaw: yaw,
            awaiting_first_command: true,
            ..Player::default()
        }
    }

    fn command(time: i32, forward: i8, up: i8) -> UserCmd {
        UserCmd {
            server_time: time,
            angles: [0; 3],
            buttons: 0,
            weapon: 0,
            forward,
            right: 0,
            up,
        }
    }

    #[test]
    fn the_server_moves_a_player_with_the_shared_routine() {
        // The server's step and a direct call of the shared walk
        // over the same commands land on the same bits: there is no
        // second copy of the movement rules in the server.
        let mut server = spawned(0.0);
        let mut direct = Mover::at([0.0, 0.0, 24.0]);
        direct.begin(&command(1000, 0, 0), 0.0);
        let mut first = true;
        for time in (1000..1600).step_by(50) {
            let cmd = command(time, 127, 0);
            advance(&mut server, &cmd, &mut floor).unwrap();
            if !first {
                walk::step(&mut direct, &cmd, &mut floor).unwrap();
            }
            first = false;
        }
        assert!(server.mover.body.origin[0] > 40.0);
        assert_eq!(server.mover.body.origin, direct.body.origin);
        assert_eq!(server.mover.body.velocity, direct.body.velocity);
    }

    #[test]
    fn the_first_command_sets_the_spawn_angles_once() {
        let mut player = spawned(90.0);
        let mut first = command(1000, 0, 0);
        first.angles = [0, 4000, 0];
        advance(&mut player, &first, &mut floor).unwrap();
        assert!(!player.awaiting_first_command);
        assert!((player.mover.view[1] - 90.0).abs() < 0.1);
        // Turning the mouse afterwards turns the view; the spawn
        // adjustment is not applied again.
        let mut turned = command(1050, 0, 0);
        turned.angles = [0, 4000 + 2048, 0];
        advance(&mut player, &turned, &mut floor).unwrap();
        assert!((player.mover.view[1] - 101.25).abs() < 0.1);
    }

    #[test]
    fn a_fault_in_the_trace_reaches_the_host() {
        let mut player = spawned(0.0);
        advance(&mut player, &command(1000, 0, 0), &mut floor).unwrap();
        let result = advance(&mut player, &command(1100, 127, 0), &mut |_| {
            Err(GameFault::Drop(String::from("trace")))
        });
        assert!(result.is_err());
    }

    #[test]
    fn seats_are_dense_by_index() {
        let mut server = SandboxServer::default();
        server.player(Seat::new(2, 8).unwrap()).connected = true;
        assert_eq!(server.players.len(), 3);
        assert!(!server.players[0].connected);
        assert!(server.players[2].connected);
    }

    fn pad_and_teleporter() -> Vec<Trigger> {
        vec![
            Trigger {
                mins: [100.0, -32.0, 0.0],
                maxs: [164.0, 32.0, 48.0],
                effect: Effect::Launch {
                    velocity: [50.0, 0.0, 600.0],
                },
            },
            Trigger {
                mins: [300.0, -32.0, 0.0],
                maxs: [364.0, 32.0, 48.0],
                effect: Effect::Teleport {
                    origin: [-64.0, 0.0, 24.0],
                    yaw: 180.0,
                },
            },
        ]
    }

    #[test]
    fn a_pad_fires_once_on_entry_not_every_step_inside() {
        let triggers = pad_and_teleporter();
        let mut player = spawned(0.0);
        player.mover.body.origin = [132.0, 0.0, 24.0];
        let c = command(1000, 0, 0);
        let touched = touch_triggers(&triggers, &mut player, &c, 0);
        assert!(touched.line.unwrap().contains("jump pad"));
        assert_eq!(player.mover.body.velocity, [50.0, 0.0, 600.0]);
        // Still inside: a second check changes nothing, even if the
        // velocity has since changed.
        player.mover.body.velocity = [0.0; 3];
        assert_eq!(
            touch_triggers(&triggers, &mut player, &c, 0),
            Touched::default()
        );
        assert_eq!(player.mover.body.velocity, [0.0; 3]);
        // Out and in again fires again.
        player.mover.body.origin = [0.0, 0.0, 24.0];
        touch_triggers(&triggers, &mut player, &c, 0);
        player.mover.body.origin = [132.0, 0.0, 24.0];
        assert!(touch_triggers(&triggers, &mut player, &c, 0).line.is_some());
    }

    #[test]
    fn a_teleporter_moves_turns_and_flips_the_bit() {
        let triggers = pad_and_teleporter();
        let mut player = spawned(0.0);
        player.mover.body.origin = [330.0, 0.0, 24.0];
        let mut c = command(1000, 0, 0);
        c.angles = [0, 9000, 0];
        let line = touch_triggers(&triggers, &mut player, &c, 0).line.unwrap();
        assert!(line.contains("teleport to -64 0 24"), "{line}");
        assert_eq!(player.mover.body.origin, [-64.0, 0.0, 24.0]);
        assert!(player.teleport_bit);
        assert_eq!(player.touching, 0, "the exit is outside every trigger");
        // Teleporting again flips it back: the client compares two
        // snapshots, so the bit alternates.
        player.mover.body.origin = [330.0, 0.0, 24.0];
        touch_triggers(&triggers, &mut player, &c, 0);
        assert!(!player.teleport_bit);
    }

    #[test]
    fn a_flight_reports_its_highest_rise_when_it_ends() {
        let mut flight = Flight::default();
        assert_eq!(flight.note(true, 24.0, 24.0), None);
        assert_eq!(flight.note(false, 24.0, 28.0), None);
        assert_eq!(flight.note(false, 28.0, 70.0), None);
        assert_eq!(flight.note(false, 70.0, 50.0), None);
        // Took off from 24, peaked at 70.
        assert_eq!(flight.note(true, 50.0, 24.0), Some(46.0));
        assert_eq!(flight.note(true, 24.0, 24.0), None);
    }
}
