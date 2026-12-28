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
    CvarValue, EntityNum, EntityState, ExecMode, HostStep, ModelHandle, ModuleFault, PlayerState,
    RealTime, Seat, ShaderHandle, SoundHandle, Trace, UserCmd, Vec3,
};

/// Stock `SVF_*` entity flags (`g_public.h`).
pub mod sv_flags {
    pub const NOCLIENT: i32 = 0x0001;
    pub const CLIENTMASK: i32 = 0x0002;
    pub const BOT: i32 = 0x0008;
    pub const BROADCAST: i32 = 0x0020;
    pub const PORTAL: i32 = 0x0040;
    pub const USE_CURRENT_ORIGIN: i32 = 0x0080;
    pub const SINGLECLIENT: i32 = 0x0100;
    pub const NOSERVERINFO: i32 = 0x0200;
    pub const CAPSULE: i32 = 0x0400;
    pub const NOTSINGLECLIENT: i32 = 0x0800;
}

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

    pub fn set_modelindex(&mut self, modelindex: i32) {
        self.state[40] = sdk_types::Word::from_i32(modelindex);
    }
}

/// Narrow entity geometry needed by `link_entity` so hot-path
/// linking avoids copying the full [`SharedEntity`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntityBody {
    pub bmodel: bool,
    pub contents: i32,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub origin: Vec3,
    pub angles: Vec3,
}

/// Narrow entity collision shape needed by trace, clip, and
/// point-contents queries without copying `entityState_t`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntityClip {
    pub number: i32,
    pub owner: i32,
    pub contents: i32,
    pub bmodel: bool,
    pub modelindex: i32,
    pub sv_flags: i32,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub origin: Vec3,
    pub angles: Vec3,
}

/// Narrow entity visibility metadata needed during snapshot
/// candidate selection without copying `entityState_t`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntitySnapshotMeta {
    pub linked: bool,
    pub number: i32,
    pub sv_flags: i32,
    pub single_client: i32,
}

/// The world the engine reads while the game runs, split
/// from the game's private state so a host query can borrow
/// it disjointly from the module itself.
///
/// Hot paths use narrow field queries (`is_linked`, `abs_bounds`,
/// `entity_body`, `entity_clip`, `snapshot_meta`, `portal_fields`,
/// `entity_state`, `sv_flags`) instead of copying a full
/// [`SharedEntity`]; writes are the ones linking, brush-model
/// setup, and bot seat lifecycle make.
/// Numbers outside the world read as a zero entity and writes
/// to them are dropped, which is what the QVM view does at
/// the edge of guest memory and what a native world does at
/// the edge of its vectors. The engine never holds a
/// reference into the world across a module call.
pub trait WorldEntities {
    /// Entities the game located for this map.
    fn count(&self) -> usize;
    /// Full shared entity copy for cold inspection and tests;
    /// hot server paths use the narrow accessors below.
    fn entity(&self, number: usize) -> SharedEntity;
    /// Narrow read of `r.linked`.
    fn is_linked(&self, number: usize) -> bool;
    /// Narrow read of `r.svFlags` (`SVF_NOSERVERINFO`,
    /// `SVF_BOT`, `SVF_CAPSULE`) without copying the full
    /// entity state.
    fn sv_flags(&self, number: usize) -> i32;
    /// Narrow read of `r.absmin` and `r.absmax` for sector box
    /// filtering.
    fn abs_bounds(&self, number: usize) -> (Vec3, Vec3);
    /// Narrow read of linking geometry (`bmodel`, `contents`,
    /// `mins`, `maxs`, `origin`, `angles`).
    fn entity_body(&self, number: usize) -> EntityBody;
    /// Narrow read of collision fields (`s.number`, `r.ownerNum`,
    /// `r.contents`, `r.bmodel`, `s.modelindex`, `r.svFlags`,
    /// `r.mins`, `r.maxs`, `r.currentOrigin`, `r.currentAngles`).
    fn entity_clip(&self, number: usize) -> EntityClip;
    /// Narrow read of snapshot candidate flags (`r.linked`,
    /// `s.number`, `r.svFlags`, `r.singleClient`).
    fn snapshot_meta(&self, number: usize) -> EntitySnapshotMeta;
    /// Narrow read of portal fields (`s.origin`, `s.origin2`,
    /// `s.generic1`) for `SVF_PORTAL` entities only.
    fn portal_fields(&self, number: usize) -> (Vec3, Vec3, i32);
    /// Narrow read of `s` (`EntityState`) for chosen snapshot
    /// entities and baseline capture, skipping `entityShared_t`.
    fn entity_state(&self, number: usize) -> EntityState;
    fn set_linked(&mut self, number: usize, linked: bool);
    fn bump_linkcount(&mut self, number: usize);
    fn set_solid(&mut self, number: usize, solid: i32);
    fn set_abs_box(&mut self, number: usize, absmin: Vec3, absmax: Vec3);
    fn set_number(&mut self, number: usize, number_value: i32);
    /// Brush-model writes made by `set_brush_model`: bounds,
    /// contents, brush flag, and inline model index.
    fn set_bounds(&mut self, number: usize, mins: Vec3, maxs: Vec3);
    fn set_contents(&mut self, number: usize, contents: i32);
    fn set_bmodel(&mut self, number: usize, bmodel: bool);
    fn set_modelindex(&mut self, number: usize, modelindex: i32);
    /// Entity server flags write: used to clear `SVF_BOT`
    /// immediately when a bot seat is freed or dropped.
    fn set_sv_flags(&mut self, number: usize, sv_flags: i32);
    /// Seats whose player state the game located.
    fn player_count(&self) -> usize;
    fn player_state(&self, seat: usize) -> PlayerState;
    fn write_player_ping(&mut self, seat: usize, ping: i32);
}

/// The native world's storage: dense vectors indexed by
/// entity and seat number, sized by the game at map load.
/// Capacity is a runtime value; the stock protocol and stock
/// guests stay at the default entity capacity unless more is
/// negotiated.
#[derive(Clone, Debug, Default)]
pub struct NativeWorld {
    pub entities: Vec<SharedEntity>,
    pub players: Vec<PlayerState>,
}

impl NativeWorld {
    pub fn new(entities: usize, players: usize) -> Self {
        Self {
            entities: alloc::vec![SharedEntity::default(); entities],
            players: alloc::vec![[sdk_types::Word::default(); 117]; players],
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

    fn is_linked(&self, number: usize) -> bool {
        self.entities.get(number).is_some_and(|e| e.linked)
    }

    fn sv_flags(&self, number: usize) -> i32 {
        self.entities.get(number).map_or(0, |e| e.sv_flags)
    }

    fn abs_bounds(&self, number: usize) -> (Vec3, Vec3) {
        self.entities
            .get(number)
            .map_or(([0.0; 3], [0.0; 3]), |e| (e.absmin, e.absmax))
    }

    fn entity_body(&self, number: usize) -> EntityBody {
        self.entities
            .get(number)
            .map_or_else(EntityBody::default, |e| EntityBody {
                bmodel: e.bmodel,
                contents: e.contents,
                mins: e.mins,
                maxs: e.maxs,
                origin: e.origin,
                angles: e.angles,
            })
    }

    fn entity_clip(&self, number: usize) -> EntityClip {
        self.entities
            .get(number)
            .map_or_else(EntityClip::default, |e| EntityClip {
                number: e.number(),
                owner: e.owner,
                contents: e.contents,
                bmodel: e.bmodel,
                modelindex: e.modelindex(),
                sv_flags: e.sv_flags,
                mins: e.mins,
                maxs: e.maxs,
                origin: e.origin,
                angles: e.angles,
            })
    }

    fn snapshot_meta(&self, number: usize) -> EntitySnapshotMeta {
        self.entities
            .get(number)
            .map_or_else(EntitySnapshotMeta::default, |e| EntitySnapshotMeta {
                linked: e.linked,
                number: e.number(),
                sv_flags: e.sv_flags,
                single_client: e.single_client,
            })
    }

    fn portal_fields(&self, number: usize) -> (Vec3, Vec3, i32) {
        self.entities
            .get(number)
            .map_or(([0.0; 3], [0.0; 3], 0), |e| {
                (
                    [
                        e.state[23].as_f32(),
                        e.state[24].as_f32(),
                        e.state[25].as_f32(),
                    ],
                    [
                        e.state[26].as_f32(),
                        e.state[27].as_f32(),
                        e.state[28].as_f32(),
                    ],
                    e.state[51].as_i32(),
                )
            })
    }

    fn entity_state(&self, number: usize) -> EntityState {
        self.entities
            .get(number)
            .map_or([sdk_types::Word::default(); 52], |e| e.state)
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
            entity.set_modelindex(modelindex);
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
    /// Set a cvar (`Cvar_SetSafe`). Faults on protected cvars.
    fn cvar_set(&mut self, name: &str, value: &str) -> Result<(), ModuleFault>;

    fn configstring(&mut self, index: usize) -> String;
    /// Set a configstring and notify primed/active seats
    /// (`G_SET_CONFIGSTRING`). Reads seat `sv_flags` from `world`
    /// for `SVF_NOSERVERINFO`, faults on an out-of-range index,
    /// and returns `HostStep::Nested` if a seat's reliable buffer
    /// overflows and drops the client.
    fn set_configstring(
        &mut self,
        world: &dyn WorldEntities,
        index: usize,
        value: &str,
    ) -> Result<GameStep, ModuleFault>;
    fn userinfo(&mut self, seat: Seat) -> String;
    fn set_userinfo(&mut self, seat: Seat, value: &str);

    /// Schedule a console command (`G_SEND_CONSOLE_COMMAND`,
    /// `Cbuf_ExecuteText`). `mode` carries stock `EXEC_NOW`,
    /// `EXEC_INSERT`, or `EXEC_APPEND`.
    fn send_console_command(&mut self, mode: ExecMode, command: &str);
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
    fn point_contents(&mut self, world: &dyn WorldEntities, point: Vec3, pass_entity: i32) -> i32;
    fn in_pvs(&mut self, eye: Vec3, target: Vec3) -> bool;
    /// Attach an inline brush model (`"*N"`) to entity `number`,
    /// writing its modelindex, bounds, brush flag, and contents
    /// (`-1`) into `world` and linking it. Faults if `name` is
    /// not a brush model name.
    fn set_brush_model(
        &mut self,
        world: &mut dyn WorldEntities,
        number: usize,
        name: &str,
    ) -> Result<(), ModuleFault>;

    /// Allocate the first free client seat for a bot, writing
    /// `s.number` on the seat's entity in `world` (`sv_bot.c`).
    /// Answers `None` when no seat is free.
    fn bot_allocate_client(&mut self, world: &mut dyn WorldEntities) -> Option<Seat>;
    /// Free a bot seat and clear `SVF_BOT` on its entity in
    /// `world` immediately. Faults on an out-of-range seat.
    fn bot_free_client(
        &mut self,
        world: &mut dyn WorldEntities,
        seat: Seat,
    ) -> Result<(), ModuleFault>;

    fn user_cmd(&mut self, seat: Seat) -> Option<UserCmd>;
    /// Read a whole file through the virtual filesystem.
    fn read_file(&mut self, name: &str) -> Option<Vec<u8>>;
    /// Arguments of the command being dispatched.
    fn argv(&mut self) -> Vec<String>;

    /// Wall-clock reading for logs and dates (`G_REAL_TIME`):
    /// epoch seconds plus broken-down `qtime_t` fields.
    /// Simulation time is `milliseconds`; this is the one
    /// deliberately nondeterministic reading, as it was in
    /// stock.
    fn real_time(&mut self) -> RealTime;
    /// The server info string clients see.
    fn server_info(&mut self) -> String;
    /// Reset a cvar to its default (`Cvar_SetSafe(name, NULL)`).
    /// Faults on protected cvars.
    fn cvar_reset(&mut self, name: &str) -> Result<(), ModuleFault>;
    /// A cvar's current readings by name, without
    /// registering it (the variable-value traps).
    fn cvar_value(&mut self, name: &str) -> CvarValue;
    fn in_pvs_ignore_portals(&mut self, eye: Vec3, target: Vec3) -> bool;
    fn adjust_area_portal_state(&mut self, entity: usize, open: bool);
    fn areas_connected(&mut self, area1: i32, area2: i32) -> bool;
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
    ) -> Trace;
    /// Whether an entity's box touches a brush model.
    fn entity_contact(
        &mut self,
        world: &dyn WorldEntities,
        mins: Vec3,
        maxs: Vec3,
        entity: usize,
        capsule: bool,
    ) -> bool;
    /// Next entity token from the map entity string.
    fn entity_token(&mut self) -> Option<String>;
    fn file_list(&mut self, directory: &str, extension: &str) -> Vec<String>;
    /// Write a whole file through the virtual filesystem.
    /// Answers whether the write landed.
    fn write_file(&mut self, name: &str, bytes: &[u8]) -> bool;
    /// Debug polygon for bot navigation display; the
    /// answer is its handle, or none where unsupported.
    fn debug_polygon_create(&mut self, color: i32, points: &[Vec3]) -> Option<i32>;
    fn debug_polygon_delete(&mut self, handle: i32);

    /// Settle a suspended host call after its nested module
    /// call answered. Borrows `world` mutably so finishing a
    /// bot drop can clear `SVF_BOT` immediately and resending
    /// configstrings can read `SVF_NOSERVERINFO` without a
    /// shadow cache.
    fn resume(
        &mut self,
        world: &mut dyn WorldEntities,
        call: GameCall,
        answer: GameAnswer,
    ) -> Result<GameStep, ModuleFault>;
}

/// The game module. The engine owns the value and calls
/// [`GameModule::dispatch`]; between calls it may borrow the
/// world through [`GameModule::with_world_entities`] for
/// snapshot building, baselines, and ping calculation.
///
/// The world borrow is a closure rather than a returned
/// reference so both a native game (owning [`NativeWorld`])
/// and the QVM adapter (borrowing a transient view over guest
/// memory) can implement this trait in safe Rust.
pub trait GameModule {
    fn dispatch(
        &mut self,
        host: &mut dyn GameHost,
        call: GameCall,
    ) -> Result<GameAnswer, ModuleFault>;

    fn with_world_entities(&mut self, f: &mut dyn FnMut(&mut dyn WorldEntities));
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
                let mut answer = Some(answer);
                let mut resumed = None;
                module.with_world_entities(&mut |world| {
                    if let Some(answer) = answer.take() {
                        resumed = Some(host.resume(world, call, answer));
                    }
                });
                step = resumed.ok_or_else(|| {
                    ModuleFault::fatal("game module did not yield world entities to resume")
                })??;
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
        world.set_bounds(2, [-8.0; 3], [8.0; 3]);
        world.set_contents(2, -1);
        world.set_bmodel(2, true);
        world.set_modelindex(2, 5);
        world.set_sv_flags(2, sv_flags::BOT | sv_flags::NOSERVERINFO);
        let entity = world.entity(2);
        assert!(entity.linked);
        assert_eq!(entity.linkcount, 1);
        assert_eq!(entity.solid(), 0x1234);
        assert_eq!(entity.number(), 2);
        assert_eq!(entity.origin, [64.0, 0.0, 0.0]);
        assert_eq!(entity.mins, [-8.0; 3]);
        assert_eq!(entity.maxs, [8.0; 3]);
        assert_eq!(entity.contents, -1);
        assert!(entity.bmodel);
        assert_eq!(entity.modelindex(), 5);
        assert!(world.is_linked(2));
        assert_eq!(world.sv_flags(2), sv_flags::BOT | sv_flags::NOSERVERINFO);
        assert_eq!(world.abs_bounds(2), ([-1.0; 3], [1.0; 3]));
        let body = world.entity_body(2);
        assert!(body.bmodel);
        assert_eq!(body.contents, -1);
        assert_eq!(body.mins, [-8.0; 3]);
        assert_eq!(body.maxs, [8.0; 3]);
        assert_eq!(body.origin, [64.0, 0.0, 0.0]);
        let clip = world.entity_clip(2);
        assert_eq!(clip.number, 2);
        assert_eq!(clip.modelindex, 5);
        assert_eq!(clip.sv_flags, sv_flags::BOT | sv_flags::NOSERVERINFO);
        let meta = world.snapshot_meta(2);
        assert!(meta.linked);
        assert_eq!(meta.number, 2);
        assert_eq!(meta.sv_flags, sv_flags::BOT | sv_flags::NOSERVERINFO);
        assert_eq!(world.entity_state(2), entity.state);
        world.entities[2].state[23] = sdk_types::Word::from_f32(10.0);
        world.entities[2].state[26] = sdk_types::Word::from_f32(20.0);
        world.entities[2].state[51] = sdk_types::Word::from_i32(512);
        assert_eq!(
            world.portal_fields(2),
            ([10.0, 0.0, 0.0], [20.0, 0.0, 0.0], 512)
        );
        world.write_player_ping(1, 42);
        assert_eq!(world.player_state(1)[113].as_i32(), 42);
    }

    #[test]
    fn native_world_edges_read_zero_and_drop_writes() {
        let mut world = NativeWorld::new(2, 1);
        assert_eq!(world.entity(99), SharedEntity::default());
        assert_eq!(world.entity(usize::MAX), SharedEntity::default());
        assert!(!world.is_linked(99));
        assert_eq!(world.sv_flags(99), 0);
        assert_eq!(world.abs_bounds(99), ([0.0; 3], [0.0; 3]));
        assert_eq!(world.entity_body(99), EntityBody::default());
        assert_eq!(world.entity_clip(99), EntityClip::default());
        assert_eq!(world.snapshot_meta(99), EntitySnapshotMeta::default());
        assert_eq!(world.portal_fields(99), ([0.0; 3], [0.0; 3], 0));
        assert_eq!(world.entity_state(99), [sdk_types::Word::default(); 52]);
        world.set_linked(99, true);
        world.set_solid(usize::MAX, 7);
        world.set_bounds(99, [-1.0; 3], [1.0; 3]);
        world.set_contents(99, -1);
        world.set_bmodel(99, true);
        world.set_modelindex(99, 3);
        world.set_sv_flags(99, sv_flags::BOT);
        world.write_player_ping(99, 7);
        assert_eq!(world.entity(0), SharedEntity::default());
        assert_eq!(world.player_state(99)[113].as_i32(), 0);
    }

    #[test]
    fn game_host_contract_supports_configstring_bots_and_brush_models() {
        struct MockHost {
            max_clients: usize,
            active_bots: Vec<bool>,
            overflow_seat: Option<usize>,
            pending_drop: Option<usize>,
            notified: Vec<usize>,
            configstrings: Vec<String>,
        }

        impl MockHost {
            fn new(max_clients: usize) -> Self {
                Self {
                    max_clients,
                    active_bots: alloc::vec![false; max_clients],
                    overflow_seat: None,
                    pending_drop: None,
                    notified: Vec::new(),
                    configstrings: alloc::vec![String::new(); 16],
                }
            }
        }

        impl LegacyBotlib for MockHost {}

        impl GameHost for MockHost {
            fn print(&mut self, _message: &str) {}
            fn milliseconds(&mut self) -> i32 {
                0
            }
            fn cvar_register(&mut self, _name: &str, _default: &str, _flags: u32) -> CvarValue {
                CvarValue::default()
            }
            fn cvar_update(&mut self, _name: &str) -> CvarValue {
                CvarValue::default()
            }
            fn cvar_set(&mut self, name: &str, _value: &str) -> Result<(), ModuleFault> {
                if name == "rconPassword" {
                    return Err(ModuleFault::drop("protected cvar"));
                }
                Ok(())
            }
            fn configstring(&mut self, index: usize) -> String {
                self.configstrings.get(index).cloned().unwrap_or_default()
            }
            fn set_configstring(
                &mut self,
                world: &dyn WorldEntities,
                index: usize,
                value: &str,
            ) -> Result<GameStep, ModuleFault> {
                if index >= self.configstrings.len() {
                    return Err(ModuleFault::drop(alloc::format!(
                        "SV_SetConfigstring: bad index {index}"
                    )));
                }
                self.configstrings[index] = String::from(value);
                for seat in 0..self.max_clients {
                    if index == 0 && (world.sv_flags(seat) & sv_flags::NOSERVERINFO) != 0 {
                        continue;
                    }
                    self.notified.push(seat);
                    if self.overflow_seat == Some(seat) {
                        self.pending_drop = Some(seat);
                        return Ok(HostStep::Nested(GameCall::ClientDisconnect {
                            seat: Seat::new(seat as u32),
                        }));
                    }
                }
                Ok(HostStep::Done(()))
            }
            fn userinfo(&mut self, _seat: Seat) -> String {
                String::new()
            }
            fn set_userinfo(&mut self, _seat: Seat, _value: &str) {}
            fn send_console_command(&mut self, _mode: ExecMode, _command: &str) {}
            fn send_server_command(
                &mut self,
                _seat: Option<Seat>,
                _command: &str,
            ) -> Result<GameStep, ModuleFault> {
                Ok(HostStep::Done(()))
            }
            fn drop_client(&mut self, seat: Seat, _reason: &str) -> Result<GameStep, ModuleFault> {
                self.pending_drop = Some(seat.index());
                Ok(HostStep::Nested(GameCall::ClientDisconnect { seat }))
            }
            fn link_entity(&mut self, world: &mut dyn WorldEntities, number: usize) {
                world.set_linked(number, true);
                world.bump_linkcount(number);
            }
            fn unlink_entity(&mut self, world: &mut dyn WorldEntities, number: usize) {
                world.set_linked(number, false);
            }
            fn entities_in_box(
                &mut self,
                _world: &dyn WorldEntities,
                _mins: Vec3,
                _maxs: Vec3,
                _list: &mut [i32],
            ) -> usize {
                0
            }
            fn trace(
                &mut self,
                _world: &dyn WorldEntities,
                _start: Vec3,
                _mins: Vec3,
                _maxs: Vec3,
                _end: Vec3,
                _pass_entity: i32,
                _content_mask: i32,
            ) -> Trace {
                Trace::default()
            }
            fn point_contents(
                &mut self,
                _world: &dyn WorldEntities,
                _point: Vec3,
                _pass_entity: i32,
            ) -> i32 {
                0
            }
            fn in_pvs(&mut self, _eye: Vec3, _target: Vec3) -> bool {
                true
            }
            fn set_brush_model(
                &mut self,
                world: &mut dyn WorldEntities,
                number: usize,
                name: &str,
            ) -> Result<(), ModuleFault> {
                let Some(rest) = name.strip_prefix('*') else {
                    return Err(ModuleFault::drop(alloc::format!(
                        "SV_SetBrushModel: {name} isn't a brush model"
                    )));
                };
                let index: i32 = rest.parse().unwrap_or(0);
                world.set_modelindex(number, index);
                world.set_bounds(number, [-16.0; 3], [16.0; 3]);
                world.set_bmodel(number, true);
                world.set_contents(number, -1);
                self.link_entity(world, number);
                Ok(())
            }
            fn bot_allocate_client(&mut self, world: &mut dyn WorldEntities) -> Option<Seat> {
                let seat = self.active_bots.iter().position(|used| !*used)?;
                self.active_bots[seat] = true;
                world.set_number(seat, seat as i32);
                Some(Seat::new(seat as u32))
            }
            fn bot_free_client(
                &mut self,
                world: &mut dyn WorldEntities,
                seat: Seat,
            ) -> Result<(), ModuleFault> {
                let idx = seat.index();
                if idx >= self.max_clients {
                    return Err(ModuleFault::drop(alloc::format!(
                        "SV_BotFreeClient: bad clientNum: {idx}"
                    )));
                }
                self.active_bots[idx] = false;
                let flags = world.sv_flags(idx);
                world.set_sv_flags(idx, flags & !sv_flags::BOT);
                Ok(())
            }
            fn user_cmd(&mut self, _seat: Seat) -> Option<UserCmd> {
                None
            }
            fn read_file(&mut self, _name: &str) -> Option<Vec<u8>> {
                None
            }
            fn argv(&mut self) -> Vec<String> {
                Vec::new()
            }
            fn real_time(&mut self) -> RealTime {
                RealTime::default()
            }
            fn server_info(&mut self) -> String {
                String::new()
            }
            fn cvar_reset(&mut self, name: &str) -> Result<(), ModuleFault> {
                if name == "rconPassword" {
                    return Err(ModuleFault::drop("protected cvar"));
                }
                Ok(())
            }
            fn cvar_value(&mut self, _name: &str) -> CvarValue {
                CvarValue::default()
            }
            fn in_pvs_ignore_portals(&mut self, _eye: Vec3, _target: Vec3) -> bool {
                true
            }
            fn adjust_area_portal_state(&mut self, _entity: usize, _open: bool) {}
            fn areas_connected(&mut self, _area1: i32, _area2: i32) -> bool {
                true
            }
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
            fn entity_contact(
                &mut self,
                _world: &dyn WorldEntities,
                _mins: Vec3,
                _maxs: Vec3,
                _entity: usize,
                _capsule: bool,
            ) -> bool {
                false
            }
            fn entity_token(&mut self) -> Option<String> {
                None
            }
            fn file_list(&mut self, _directory: &str, _extension: &str) -> Vec<String> {
                Vec::new()
            }
            fn write_file(&mut self, _name: &str, _bytes: &[u8]) -> bool {
                false
            }
            fn debug_polygon_create(&mut self, _color: i32, _points: &[Vec3]) -> Option<i32> {
                None
            }
            fn debug_polygon_delete(&mut self, _handle: i32) {}
            fn resume(
                &mut self,
                world: &mut dyn WorldEntities,
                _call: GameCall,
                _answer: GameAnswer,
            ) -> Result<GameStep, ModuleFault> {
                if let Some(seat) = self.pending_drop.take()
                    && self.active_bots[seat]
                {
                    self.active_bots[seat] = false;
                    let flags = world.sv_flags(seat);
                    world.set_sv_flags(seat, flags & !sv_flags::BOT);
                }
                Ok(HostStep::Done(()))
            }
        }

        struct MockGame {
            world: NativeWorld,
            disconnected: Vec<Seat>,
        }

        impl GameModule for MockGame {
            fn dispatch(
                &mut self,
                host: &mut dyn GameHost,
                call: GameCall,
            ) -> Result<GameAnswer, ModuleFault> {
                match call {
                    GameCall::ClientDisconnect { seat } => {
                        self.disconnected.push(seat);
                        Ok(GameAnswer::Done)
                    }
                    GameCall::RunFrame { .. } => {
                        let mut step = host.set_configstring(&self.world, 0, "map\\test")?;
                        while let HostStep::Nested(nested) = step {
                            let answer = self.dispatch(host, nested)?;
                            step = host.resume(&mut self.world, nested, answer)?;
                        }
                        Ok(GameAnswer::Done)
                    }
                    _ => Ok(GameAnswer::Done),
                }
            }

            fn with_world_entities(&mut self, f: &mut dyn FnMut(&mut dyn WorldEntities)) {
                f(&mut self.world);
            }
        }

        let mut host = MockHost::new(2);
        let mut game = MockGame {
            world: NativeWorld::new(8, 2),
            disconnected: Vec::new(),
        };

        // Bot allocation writes s.number and stops when full.
        let s0 = host.bot_allocate_client(&mut game.world).unwrap();
        let s1 = host.bot_allocate_client(&mut game.world).unwrap();
        assert_eq!((s0.get(), s1.get()), (0, 1));
        assert_eq!(game.world.entity(0).number(), 0);
        assert_eq!(game.world.entity(1).number(), 1);
        assert_eq!(host.bot_allocate_client(&mut game.world), None);

        // Seat 0 hides serverinfo; seat 1 overflows and drops as a bot.
        game.world.entities[0].sv_flags = sv_flags::BOT | sv_flags::NOSERVERINFO;
        game.world.entities[1].sv_flags = sv_flags::BOT;
        host.overflow_seat = Some(1);
        game.dispatch(&mut host, GameCall::RunFrame { level_time_ms: 50 })
            .unwrap();
        assert_eq!(host.notified, alloc::vec![1]);
        assert_eq!(game.disconnected, alloc::vec![Seat::new(1)]);
        assert_eq!(game.world.sv_flags(1) & sv_flags::BOT, 0);

        // Out-of-range configstring faults cleanly.
        assert!(host.set_configstring(&game.world, 99, "bad").is_err());

        // bot_free_client clears SVF_BOT immediately and faults out of range.
        host.bot_free_client(&mut game.world, s0).unwrap();
        assert_eq!(game.world.sv_flags(0) & sv_flags::BOT, 0);
        assert!(host.bot_free_client(&mut game.world, Seat::new(9)).is_err());

        // set_brush_model updates world and faults on non-brush name.
        host.set_brush_model(&mut game.world, 4, "*2").unwrap();
        let brush = game.world.entity(4);
        assert_eq!(brush.modelindex(), 2);
        assert!(brush.bmodel);
        assert_eq!(brush.contents, -1);
        assert!(brush.linked);
        assert!(
            host.set_brush_model(&mut game.world, 4, "models/x.md3")
                .is_err()
        );

        // Protected cvar write faults.
        assert!(host.cvar_set("rconPassword", "nope").is_err());
        assert!(host.cvar_set("g_gravity", "800").is_ok());

        // with_world_entities exposes the world to the host between calls.
        let mut count = 0;
        game.with_world_entities(&mut |w| count = w.count());
        assert_eq!(count, 8);
    }
}
