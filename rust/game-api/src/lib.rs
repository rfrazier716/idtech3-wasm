//! The game module contract for single-binary SDK games:
//! what the engine calls on the game, and what the game may
//! call back, at trap-equivalent semantic granularity.
//!
//! This is not the QVM trap table with Rust spelling. The
//! 137 botlib traps, the memory and math traps, and the
//! `LocateGameData` pointer layout stay inside the QVM
//! adapter; a native game sees typed values, slices, and
//! [`WorldEntities`] split from its private state. The
//! capability boundary is the same one the traps drew: world
//! queries, entity linking, configstrings, commands, cvars,
//! and the virtual filesystem. Nothing here reaches engine
//! internals, and a game crate that depends on this crate
//! cannot name the cgame or UI contracts at all.
//!
//! Re-entrant host calls return [`HostStep::Nested`]; see
//! `sdk-types` for the protocol. Console commands the game
//! sends are queued, as `G_SEND_CONSOLE_COMMAND` queued
//! them: they do not mutate cvars synchronously inside the
//! call that sent them.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

/// Deterministic math, re-exported so a module crate needs
/// only its API crate to reach the shared implementation.
pub use math;

/// Shared contract types, re-exported so a module crate
/// needs only its API crate.
pub use sdk_types;

use alloc::string::String;
use alloc::vec::Vec;

pub use sdk_types::{
    Body, BoxRef, CONTENTS_HITBOX, CvarValue, EntityNum, EntityState, Hit, HitBox, HitList,
    HostStep, MAX_HIT_BOXES, ModelHandle, ModuleFault, PartId, PlayerState, Quat, Seat,
    ShaderHandle, SoundHandle, Trace, TraceQuery, UserCmd, Vec3,
};

/// The shared half of one entity: the state clients predict
/// and snapshots carry, plus the fields linking and clipping
/// decide from. A native game owns these in a [`NativeWorld`]
/// beside its private per-entity state; the QVM adapter reads
/// and writes the same fields in guest memory. Field meanings
/// are the stock `sharedEntity_t` ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SharedEntity {
    pub state: EntityState,
    pub linked: bool,
    pub linkcount: i32,
    pub sv_flags: i32,
    /// Seat this entity is shown to alone, or -1 for everyone.
    pub single_client: i32,
    pub bmodel: bool,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub contents: i32,
    pub absmin: Vec3,
    pub absmax: Vec3,
    pub origin: Vec3,
    pub angles: Vec3,
    /// Owning entity number, or the stock none number.
    pub owner: i32,
}

impl Default for SharedEntity {
    fn default() -> Self {
        Self {
            state: [sdk_types::Word::default(); 52],
            linked: false,
            linkcount: 0,
            sv_flags: 0,
            single_client: 0,
            bmodel: false,
            mins: [0.0; 3],
            maxs: [0.0; 3],
            contents: 0,
            absmin: [0.0; 3],
            absmax: [0.0; 3],
            origin: [0.0; 3],
            angles: [0.0; 3],
            owner: 0,
        }
    }
}

impl SharedEntity {
    /// `s.number`, word 0 of the entity state.
    pub fn number(&self) -> i32 {
        self.state[0].as_i32()
    }

    pub fn set_number(&mut self, number: i32) {
        self.state[0] = sdk_types::Word::from_i32(number);
    }

    /// `s.solid`, word 44: the size clients predict with,
    /// written by linking.
    pub fn solid(&self) -> i32 {
        self.state[44].as_i32()
    }

    pub fn set_solid(&mut self, solid: i32) {
        self.state[44] = sdk_types::Word::from_i32(solid);
    }

    /// `s.modelindex`, word 40: the inline model of a brush
    /// entity.
    pub fn modelindex(&self) -> i32 {
        self.state[40].as_i32()
    }
}

/// The world the engine reads while the game runs, split
/// from the game's private state so a host query can borrow
/// it disjointly from the module itself.
///
/// Reads copy the shared fields out; writes are the few
/// linking makes. Numbers outside the world read as a zero
/// entity and writes to them are dropped, which is what the
/// QVM view does at the edge of guest memory and what a
/// native world does at the edge of its vectors. The engine
/// never holds a reference into the world across a module
/// call.
pub trait WorldEntities {
    /// Entities the game located for this map.
    fn count(&self) -> usize;
    fn entity(&self, number: usize) -> SharedEntity;
    fn set_linked(&mut self, number: usize, linked: bool);
    fn bump_linkcount(&mut self, number: usize);
    fn set_solid(&mut self, number: usize, solid: i32);
    fn set_abs_box(&mut self, number: usize, absmin: Vec3, absmax: Vec3);
    fn set_number(&mut self, number: usize, number_value: i32);
    /// The brush-model writes: bounds, contents, and the
    /// brush flag a host sets when a game names an inline
    /// model for an entity, plus the model index clients
    /// render it by. Without these a typed host cannot
    /// implement `set_brush_model` over the split world;
    /// the QVM form wrote them into guest memory directly.
    fn set_bounds(&mut self, number: usize, mins: Vec3, maxs: Vec3);
    fn set_contents(&mut self, number: usize, contents: i32);
    fn set_bmodel(&mut self, number: usize, bmodel: bool);
    /// The shared-entity flags write: the host clears
    /// `SVF_BOT` on a freed bot seat between calls.
    fn set_sv_flags(&mut self, number: usize, sv_flags: i32);
    fn set_modelindex(&mut self, number: usize, modelindex: i32);
    /// Seats whose player state the game located.
    fn player_count(&self) -> usize;
    fn player_state(&self, seat: usize) -> PlayerState;
    fn write_player_ping(&mut self, seat: usize, ping: i32);
    /// The game's current body for entity `number`, which
    /// `link_entity` copies into the engine record. `None`
    /// means hull only, and so does a body with no boxes. The
    /// engine reads it only while linking, never while
    /// tracing. The QVM adapter keeps this default: guests
    /// have no hit boxes.
    fn body(&self, number: usize) -> Option<&Body> {
        let _ = number;
        None
    }
}

/// The native world's storage: dense vectors indexed by
/// entity and seat number, sized by the game at map load.
/// Capacity is a runtime value; the stock protocol and stock
/// guests stay at the default entity capacity unless more is
/// negotiated.
///
/// `bodies` runs beside `entities`, same index. It is the
/// game's copy: edit it freely, then link the entity to make
/// the engine see it. Entity numbers are reused, so free and
/// respawn go through [`NativeWorld::reset_entity`], which
/// clears entity and body together and keeps an old body from
/// being linked again under the new occupant.
#[derive(Clone, Debug, Default)]
pub struct NativeWorld {
    pub entities: Vec<SharedEntity>,
    /// Same index as `entities`. A number past its end reads
    /// as hull only.
    pub bodies: Vec<Body>,
    pub players: Vec<PlayerState>,
}

impl NativeWorld {
    pub fn new(entities: usize, players: usize) -> Self {
        Self {
            entities: alloc::vec![SharedEntity::default(); entities],
            bodies: alloc::vec![Body::default(); entities],
            players: alloc::vec![[sdk_types::Word::default(); 117]; players],
        }
    }

    /// Entity `number` back to a default entity with no body,
    /// keeping the body's box buffer. A number outside the
    /// world is ignored. This is game storage only: the engine
    /// record changes at the next link or unlink, so unlink a
    /// linked entity through the host before resetting it.
    pub fn reset_entity(&mut self, number: usize) {
        if let Some(entity) = self.entities.get_mut(number) {
            *entity = SharedEntity::default();
        }
        if let Some(body) = self.bodies.get_mut(number) {
            body.clear();
        }
    }
}

impl WorldEntities for NativeWorld {
    fn count(&self) -> usize {
        self.entities.len()
    }

    fn entity(&self, number: usize) -> SharedEntity {
        self.entities.get(number).copied().unwrap_or_default()
    }

    fn set_linked(&mut self, number: usize, linked: bool) {
        if let Some(entity) = self.entities.get_mut(number) {
            entity.linked = linked;
        }
    }

    fn bump_linkcount(&mut self, number: usize) {
        if let Some(entity) = self.entities.get_mut(number) {
            entity.linkcount = entity.linkcount.wrapping_add(1);
        }
    }

    fn set_solid(&mut self, number: usize, solid: i32) {
        if let Some(entity) = self.entities.get_mut(number) {
            entity.set_solid(solid);
        }
    }

    fn set_abs_box(&mut self, number: usize, absmin: Vec3, absmax: Vec3) {
        if let Some(entity) = self.entities.get_mut(number) {
            entity.absmin = absmin;
            entity.absmax = absmax;
        }
    }

    fn set_number(&mut self, number: usize, number_value: i32) {
        if let Some(entity) = self.entities.get_mut(number) {
            entity.set_number(number_value);
        }
    }

    fn set_bounds(&mut self, number: usize, mins: Vec3, maxs: Vec3) {
        if let Some(entity) = self.entities.get_mut(number) {
            entity.mins = mins;
            entity.maxs = maxs;
        }
    }

    fn set_contents(&mut self, number: usize, contents: i32) {
        if let Some(entity) = self.entities.get_mut(number) {
            entity.contents = contents;
        }
    }

    fn set_bmodel(&mut self, number: usize, bmodel: bool) {
        if let Some(entity) = self.entities.get_mut(number) {
            entity.bmodel = bmodel;
        }
    }

    fn set_modelindex(&mut self, number: usize, modelindex: i32) {
        if let Some(entity) = self.entities.get_mut(number) {
            sdk_types::entity_state::set_modelindex(&mut entity.state, modelindex);
        }
    }
    fn set_sv_flags(&mut self, number: usize, sv_flags: i32) {
        if let Some(entity) = self.entities.get_mut(number) {
            entity.sv_flags = sv_flags;
        }
    }

    fn player_count(&self) -> usize {
        self.players.len()
    }

    fn player_state(&self, seat: usize) -> PlayerState {
        self.players
            .get(seat)
            .copied()
            .unwrap_or([sdk_types::Word::default(); 117])
    }

    fn body(&self, number: usize) -> Option<&Body> {
        self.bodies.get(number).filter(|body| !body.is_hull_only())
    }

    fn write_player_ping(&mut self, seat: usize, ping: i32) {
        // `ps->ping` is byte 452 of playerState_t, word 113.
        if let Some(state) = self.players.get_mut(seat) {
            state[113] = sdk_types::Word::from_i32(ping);
        }
    }
}

/// One entry into the game module. The `gameExport_t` calls
/// a native game answers; bot frame entry stays with the
/// legacy botlib path until a clean bot API is designed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameCall {
    Init {
        level_time_ms: i32,
        random_seed: i32,
        restart: bool,
    },
    Shutdown {
        restart: bool,
    },
    ClientConnect {
        seat: Seat,
        first_time: bool,
        is_bot: bool,
    },
    ClientBegin {
        seat: Seat,
    },
    ClientUserInfoChanged {
        seat: Seat,
    },
    ClientDisconnect {
        seat: Seat,
    },
    ClientCommand {
        seat: Seat,
    },
    ClientThink {
        seat: Seat,
    },
    RunFrame {
        level_time_ms: i32,
    },
    ConsoleCommand,
    /// Bot frame entry. Legacy games drive botlib from
    /// here; a native game with no bots answers done.
    BotAiStartFrame {
        level_time_ms: i32,
    },
}

/// What a game call answered. Most calls answer nothing;
/// the ones the engine branches on say so in the type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameAnswer {
    Done,
    /// `ClientConnect`: allow the seat, or deny it with the
    /// reason shown to the connecting client.
    ClientConnect {
        allow: bool,
        deny_reason: String,
    },
    ConsoleCommand {
        handled: bool,
    },
}

/// The step a re-entrant game host call returns.
pub type GameStep = HostStep<(), GameCall>;

/// The legacy botlib surface, isolated: the 137
/// `BOTLIB_*` traps stay raw word frames behind this
/// sub-trait, consumed only by the QVM adapter. A native
/// game never calls it and a native host never implements
/// it; the default faults, so a legacy game reaching a
/// host without botlib fails loudly instead of answering
/// silent zeroes. New games get a clean bot API later if
/// one is designed, not 137 trait methods.
pub trait LegacyBotlib {
    fn botlib_trap(
        &mut self,
        trap: sdk_types::LegacyTrap,
        guest: &mut [u8],
    ) -> Result<sdk_types::LegacyStep<GameCall>, ModuleFault> {
        let _ = guest;
        Err(ModuleFault::drop(alloc::format!(
            "Bad game system trap: {}",
            trap.number
        )))
    }

    /// Settle a suspended botlib trap after its nested
    /// game call answered.
    fn botlib_resume(
        &mut self,
        call: GameCall,
        answer: GameAnswer,
        guest: &mut [u8],
    ) -> Result<sdk_types::LegacyStep<GameCall>, ModuleFault> {
        let _ = (call, answer, guest);
        Err(ModuleFault::drop(
            "botlib trap resume without a suspended trap",
        ))
    }
}

/// What the game may call on the engine. Every method is a
/// trap-equivalent capability with safe types; methods that
/// can re-enter the module return [`GameStep`] and settle
/// through [`GameHost::resume`].
pub trait GameHost: LegacyBotlib {
    fn print(&mut self, message: &str);
    fn milliseconds(&mut self) -> i32;

    fn cvar_register(&mut self, name: &str, default: &str, flags: u32) -> CvarValue;
    fn cvar_update(&mut self, name: &str) -> CvarValue;
    fn cvar_set(&mut self, name: &str, value: &str);

    fn configstring(&mut self, index: usize) -> String;
    fn set_configstring(&mut self, index: usize, value: &str);
    fn userinfo(&mut self, seat: Seat) -> String;
    fn set_userinfo(&mut self, seat: Seat, value: &str);

    /// Queue a console command. Queued, not immediate: the
    /// command runs after the current module call returns,
    /// so it cannot mutate state under the caller.
    fn send_console_command(&mut self, command: &str);
    /// Send a reliable command to one seat, or every seat.
    /// Re-entrant: a full reliable buffer drops the client,
    /// which enters the module again before this returns.
    fn send_server_command(
        &mut self,
        seat: Option<Seat>,
        command: &str,
    ) -> Result<GameStep, ModuleFault>;
    /// Drop a seat with a reason. Re-entrant: the disconnect
    /// enters the module again.
    fn drop_client(&mut self, seat: Seat, reason: &str) -> Result<GameStep, ModuleFault>;

    /// Link an entity into the world sectors. The world is
    /// borrowed disjointly from the module, so the game may
    /// hold its private state while the engine reads and
    /// writes the shared fields.
    fn link_entity(&mut self, world: &mut dyn WorldEntities, number: usize);
    fn unlink_entity(&mut self, world: &mut dyn WorldEntities, number: usize);
    /// Filed entities whose abs box meets the query box, in
    /// sector walk order, written into `list`. Answers how
    /// many were written.
    fn entities_in_box(
        &mut self,
        world: &dyn WorldEntities,
        mins: Vec3,
        maxs: Vec3,
        list: &mut [i32],
    ) -> usize;
    #[allow(clippy::too_many_arguments)]
    fn trace(
        &mut self,
        world: &dyn WorldEntities,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        pass_entity: i32,
        content_mask: i32,
    ) -> Trace;
    /// Every shape a swept box crosses, sorted, into `out`
    /// (cleared first, buffer reused). The shape rules are
    /// `trace`'s, the list rules are [`HitList`]'s. Reads hit
    /// boxes from the engine record linking made, never from
    /// `world`'s bodies.
    fn trace_hits(&mut self, world: &dyn WorldEntities, query: &TraceQuery, out: &mut HitList);
    /// Hulls only: hit boxes have no contents here.
    fn point_contents(&mut self, world: &dyn WorldEntities, point: Vec3, pass_entity: i32) -> i32;
    fn in_pvs(&mut self, eye: Vec3, target: Vec3) -> bool;
    fn set_brush_model(&mut self, world: &mut dyn WorldEntities, number: usize, name: &str);

    fn user_cmd(&mut self, seat: Seat) -> Option<UserCmd>;
    /// Read a whole file through the virtual filesystem.
    fn read_file(&mut self, name: &str) -> Option<Vec<u8>>;
    /// Arguments of the command being dispatched.
    fn argv(&mut self) -> Vec<String>;

    /// Wall-clock reading for logs and dates
    /// (`G_REAL_TIME`): seconds since the epoch. Simulation
    /// time is `milliseconds`; this is the one deliberately
    /// nondeterministic reading, as it was in stock.
    fn real_time(&mut self) -> i32 {
        0
    }
    /// The server info string clients see.
    fn server_info(&mut self) -> String {
        String::new()
    }
    /// A cvar's current readings by name, without
    /// registering it (the variable-value traps).
    fn cvar_reset(&mut self, name: &str) {
        let _ = name;
    }
    fn cvar_value(&mut self, name: &str) -> CvarValue {
        let _ = name;
        CvarValue::default()
    }
    fn in_pvs_ignore_portals(&mut self, eye: Vec3, target: Vec3) -> bool {
        let _ = (eye, target);
        false
    }
    fn adjust_area_portal_state(&mut self, entity: usize, open: bool) {
        let _ = (entity, open);
    }
    fn areas_connected(&mut self, area1: i32, area2: i32) -> bool {
        let _ = (area1, area2);
        false
    }
    /// Capsule sweep, the player-shaped trace.
    #[allow(clippy::too_many_arguments)]
    fn trace_capsule(
        &mut self,
        world: &dyn WorldEntities,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        pass_entity: i32,
        content_mask: i32,
    ) -> Trace {
        self.trace(world, start, mins, maxs, end, pass_entity, content_mask)
    }
    /// Whether an entity's box touches a brush model.
    fn entity_contact(
        &mut self,
        world: &dyn WorldEntities,
        mins: Vec3,
        maxs: Vec3,
        entity: usize,
        capsule: bool,
    ) -> bool {
        let _ = (world, mins, maxs, entity, capsule);
        false
    }
    /// Allocate or free a bot seat. Seat allocation is
    /// core; bot thinking is the legacy sub-trait.
    fn bot_allocate_client(&mut self) -> Option<Seat> {
        None
    }
    fn bot_free_client(&mut self, seat: Seat) {
        let _ = seat;
    }
    /// Next entity token from the map entity string.
    fn entity_token(&mut self) -> Option<String> {
        None
    }
    fn file_list(&mut self, directory: &str, extension: &str) -> Vec<String> {
        let _ = (directory, extension);
        Vec::new()
    }
    /// Write a whole file through the virtual filesystem.
    /// Answers whether the write landed.
    fn write_file(&mut self, name: &str, bytes: &[u8]) -> bool {
        let _ = (name, bytes);
        false
    }
    /// Debug polygon for bot navigation display; the
    /// answer is its handle, or none where unsupported.
    fn debug_polygon_create(&mut self, color: i32, points: &[Vec3]) -> Option<i32> {
        let _ = (color, points);
        None
    }
    fn debug_polygon_delete(&mut self, handle: i32) {
        let _ = handle;
    }

    /// Settle a suspended host call after its nested module
    /// call answered. Returns the next step: done, or another
    /// nested call the host needs first.
    fn resume(&mut self, call: GameCall, answer: GameAnswer) -> Result<GameStep, ModuleFault>;
}

/// The game module. The engine owns the value and calls
/// [`GameModule::dispatch`]; between calls it may borrow the
/// world through [`GameModule::with_world_entities`] for
/// snapshot building, baselines, and ping calculation.
///
/// The world borrow is a closure, not a returned reference:
/// a native game lends its [`NativeWorld`], while the QVM
/// adapter lends a view over guest memory it owns, and a
/// view that borrows the module cannot be returned from a
/// method on the module in safe Rust. The closure shape is
/// what lets both implementations answer the same trait.
pub trait GameModule {
    fn dispatch(
        &mut self,
        host: &mut dyn GameHost,
        call: GameCall,
    ) -> Result<GameAnswer, ModuleFault>;

    fn with_world_entities(&mut self, f: &mut dyn FnMut(&mut dyn WorldEntities));

    /// Whether this module loads from a `vm/qagame.qvm`
    /// image. A native module is linked into the binary
    /// and names no image; the QVM adapter answers true
    /// so composition reads and forwards the image at
    /// map load, the mixed-slot shape.
    fn needs_image(&self) -> bool {
        false
    }

    /// Load the module image composition read. Native
    /// modules ignore it; the QVM adapter loads its
    /// guest.
    fn load_image(&mut self, _image: &[u8]) -> Result<(), ModuleFault> {
        Ok(())
    }
}

/// Drive one re-entrant host step to completion: dispatch each
/// nested call against the module with the same host, resume
/// the host with the answer, and repeat until the host answers
/// done. This is the canonical loop module code writes around
/// `send_server_command` and `drop_client`; the borrow checker
/// sees disjoint module and host borrows throughout, which is
/// the whole point of the protocol. Nesting past
/// [`sdk_types::MAX_NESTED_DEPTH`] in one resume chain faults
/// instead of looping. Module-driven recursion, where a nested
/// dispatch itself drives another step, is the host's to bound:
/// only the host sees every re-entry.
pub fn drive_game_step(
    module: &mut dyn GameModule,
    host: &mut dyn GameHost,
    mut step: GameStep,
) -> Result<(), ModuleFault> {
    let mut depth = 0usize;
    loop {
        match step {
            HostStep::Done(()) => return Ok(()),
            HostStep::Nested(call) => {
                depth += 1;
                if depth > sdk_types::MAX_NESTED_DEPTH {
                    return Err(ModuleFault::fatal("nested game call depth exceeded"));
                }
                let answer = module.dispatch(host, call)?;
                step = host.resume(call, answer)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_world_reads_and_writes_by_number() {
        let mut world = NativeWorld::new(4, 2);
        assert_eq!(world.count(), 4);
        assert_eq!(world.player_count(), 2);
        world.entities[2].origin = [64.0, 0.0, 0.0];
        world.set_linked(2, true);
        world.bump_linkcount(2);
        world.set_solid(2, 0x1234);
        world.set_abs_box(2, [-1.0; 3], [1.0; 3]);
        world.set_number(2, 2);
        let entity = world.entity(2);
        assert!(entity.linked);
        assert_eq!(entity.linkcount, 1);
        assert_eq!(entity.solid(), 0x1234);
        assert_eq!(entity.number(), 2);
        assert_eq!(entity.origin, [64.0, 0.0, 0.0]);
        world.write_player_ping(1, 42);
        assert_eq!(world.player_state(1)[113].as_i32(), 42);
    }

    #[test]
    fn native_world_edges_read_zero_and_drop_writes() {
        let mut world = NativeWorld::new(2, 1);
        assert_eq!(world.entity(99), SharedEntity::default());
        assert_eq!(world.entity(usize::MAX), SharedEntity::default());
        world.set_linked(99, true);
        world.set_solid(usize::MAX, 7);
        world.write_player_ping(99, 7);
        assert_eq!(world.entity(0), SharedEntity::default());
        assert_eq!(world.player_state(99)[113].as_i32(), 0);
        assert!(world.body(99).is_none());
        world.reset_entity(99);
    }

    fn one_box() -> HitBox {
        HitBox {
            center: [0.0, 0.0, 16.0],
            rotation: Quat::IDENTITY,
            half: [4.0; 3],
            contents: CONTENTS_HITBOX,
            part: PartId(1),
        }
    }

    #[test]
    fn native_world_bodies_sit_beside_entities_and_empty_reads_as_hull() {
        let mut world = NativeWorld::new(3, 0);
        assert_eq!(world.bodies.len(), 3);
        assert!(world.body(1).is_none(), "a default body is hull only");
        world.bodies[1].hull_contents = 0x10000;
        assert!(world.body(1).is_none(), "no boxes is hull only");
        world.bodies[1].boxes.push(one_box());
        assert_eq!(world.body(1).map(|b| b.boxes.len()), Some(1));
        assert!(world.body(2).is_none());
    }

    #[test]
    fn reset_entity_clears_entity_and_body_together() {
        let mut world = NativeWorld::new(2, 0);
        world.entities[1].contents = 0x2000000;
        world.entities[1].linked = true;
        world.bodies[1].hull_contents = 0x10000;
        world.bodies[1].boxes.extend([one_box(); 5]);
        let capacity = world.bodies[1].boxes.capacity();
        world.reset_entity(1);
        assert_eq!(world.entity(1), SharedEntity::default());
        assert!(world.body(1).is_none());
        assert_eq!(
            world.bodies[1],
            Body {
                hull_contents: 0,
                boxes: Vec::new(),
            }
        );
        assert_eq!(world.bodies[1].boxes.capacity(), capacity);
    }

    #[test]
    fn the_default_world_view_reports_no_bodies() {
        // What the QVM adapter's view inherits.
        struct Bare;
        impl WorldEntities for Bare {
            fn count(&self) -> usize {
                1
            }
            fn entity(&self, _: usize) -> SharedEntity {
                SharedEntity::default()
            }
            fn set_linked(&mut self, _: usize, _: bool) {}
            fn bump_linkcount(&mut self, _: usize) {}
            fn set_solid(&mut self, _: usize, _: i32) {}
            fn set_abs_box(&mut self, _: usize, _: Vec3, _: Vec3) {}
            fn set_number(&mut self, _: usize, _: i32) {}
            fn set_bounds(&mut self, _: usize, _: Vec3, _: Vec3) {}
            fn set_contents(&mut self, _: usize, _: i32) {}
            fn set_bmodel(&mut self, _: usize, _: bool) {}
            fn set_sv_flags(&mut self, _: usize, _: i32) {}
            fn set_modelindex(&mut self, _: usize, _: i32) {}
            fn player_count(&self) -> usize {
                0
            }
            fn player_state(&self, _: usize) -> PlayerState {
                [sdk_types::Word::default(); 117]
            }
            fn write_player_ping(&mut self, _: usize, _: i32) {}
        }
        assert!(Bare.body(0).is_none());
    }
}
