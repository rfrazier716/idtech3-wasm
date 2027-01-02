//! The server side: [`ServerGame`], [`ServerCtx`] and the server
//! capability contexts.
//!
//! Each method's doc ends with `Caller:`, the one-line justification
//! the campaign requires: the `gameImport_t` trap or `vmMain` export
//! the qagame adapter maps onto it, and whether the native proof game
//! (push-cube) needs it. A method with neither caller is removed.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;

use abi::{EntityNum, UserCmd};

use crate::{EntityWords, GameFault, PlayerWords, Seat, Vec3};

/// A server game: the authoritative simulation. The typed host drives
/// it only through these entry points, in the host's frame order.
///
/// A panic in an implementation aborts the engine instance; it is not
/// a fault (crate docs). Every entry point returns a [`GameFault`]
/// instead for anything it cannot finish.
pub trait ServerGame {
    /// The map is loaded and the server is spawning (or restarting in
    /// place): build the level. Caller: `GAME_INIT` (adapter, also
    /// where it loads `vm/qagame.qvm` through `vfs`); proof.
    fn init(&mut self, ctx: &mut ServerCtx<'_>, info: InitInfo) -> Result<(), GameFault>;

    /// One step of the host frame (see [`FrameStep`]). Caller:
    /// `GAME_RUN_FRAME` for ticks and `BOTAI_START_FRAME` for the
    /// per-frame begin (adapter); proof (ticks).
    fn frame(&mut self, ctx: &mut ServerCtx<'_>, step: FrameStep) -> Result<(), GameFault>;

    /// A client asks for a seat; the game admits or refuses it.
    /// Caller: `GAME_CLIENT_CONNECT` (adapter); proof.
    fn client_connect(
        &mut self,
        ctx: &mut ServerCtx<'_>,
        seat: Seat,
        info: ConnectInfo,
    ) -> Result<Admission, GameFault>;

    /// An admitted client has the gamestate and enters the world.
    /// Caller: `GAME_CLIENT_BEGIN` (adapter); proof.
    fn client_begin(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault>;

    /// A reliable client command the host did not consume; its argv is
    /// read through [`Commands`]. A userinfo change also arrives here:
    /// the host applies a `userinfo` command itself (the new text is
    /// readable through [`Net::userinfo`]), then calls this with argv
    /// synthesized as `userinfo <text>` and restores argv afterwards, so a
    /// native game that tracks userinfo must match argv 0 against
    /// `"userinfo"`. One-way door, recorded for Ryan on #127 (review
    /// 1, adjudication b): a typed `client_userinfo_changed` entry is
    /// the alternative and is not taken without his decision. Caller:
    /// `GAME_CLIENT_COMMAND`, and `GAME_CLIENT_USERINFO_CHANGED` for
    /// argv `userinfo` (adapter).
    fn client_command(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault>;

    /// The seat's next usercmd is recorded; read it through
    /// [`Net::usercmd`] and move the player. Caller:
    /// `GAME_CLIENT_THINK` (adapter); proof.
    fn client_think(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault>;

    /// The seat is being dropped; this is the game's last call for it.
    /// Caller: `GAME_CLIENT_DISCONNECT` (adapter); proof.
    fn client_disconnect(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault>;

    /// A console command no host command claimed; argv is read through
    /// [`Commands`]. Returns whether the game claimed it. Caller:
    /// `GAME_CONSOLE_COMMAND` (adapter).
    fn console_command(&mut self, ctx: &mut ServerCtx<'_>) -> Result<bool, GameFault>;

    /// The server is shutting down, or about to restart in place
    /// (`restart`). Caller: `GAME_SHUTDOWN` (adapter); proof.
    fn shutdown(&mut self, ctx: &mut ServerCtx<'_>, restart: bool) -> Result<(), GameFault>;
}

/// What [`ServerGame::init`] is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InitInfo {
    /// Map time the level starts at, in milliseconds.
    pub level_time: i32,
    /// The host's seed for this level (`Com_Milliseconds` in stock;
    /// pinned in the harness).
    pub random_seed: i32,
    /// Restarting in place (`map_restart`), not a fresh spawn.
    pub restart: bool,
}

/// One step of the host frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameStep {
    /// The bot schedule's frame start, stock `BOTAI_START_FRAME`:
    /// sent only while the `bot_enable` cvar is set, once per host
    /// frame in which the server runs, before its ticks (even when
    /// no tick is due), at the host's frame time. With `bot_enable
    /// 0` no `Begin` arrives at all, so a game must not hang
    /// per-frame work on it; [`FrameStep::Tick`] is the step every
    /// game gets. The qagame adapter runs bot AI here. Making it
    /// unconditional would add `BOTAI_START_FRAME` calls stock never
    /// makes; the name is recorded for Ryan on #127 (review 1,
    /// adjudication c).
    Begin { time: i32 },
    /// One simulation tick at map time `time`.
    Tick { time: i32 },
}

/// What [`ServerGame::client_connect`] is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectInfo {
    /// The client is new to this server, not carried over a map change.
    pub first_time: bool,
    /// The seat was allocated for a server-side bot.
    pub is_bot: bool,
}

/// The game's answer to a connect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admission {
    Admit,
    /// Refused, with the text the client is shown.
    Refuse(Vec<u8>),
}

/// The context every server entry point takes: the capabilities the
/// host lends the game for the duration of the call. Borrow one
/// capability at a time; none of them re-enters the game.
pub struct ServerCtx<'a> {
    caps: &'a mut dyn ServerCapabilities,
}

impl<'a> ServerCtx<'a> {
    /// Hosts build the context around their capability set.
    pub fn new(caps: &'a mut dyn ServerCapabilities) -> Self {
        ServerCtx { caps }
    }

    /// Entity store, linking, area queries and traces. Caller: world
    /// traps (adapter); proof.
    pub fn world(&mut self) -> &mut dyn World {
        self.caps.world()
    }

    /// Configstrings, reliable commands, usercmds, userinfo. Caller:
    /// configstring/command/usercmd/userinfo traps (adapter); proof.
    pub fn net(&mut self) -> &mut dyn Net {
        self.caps.net()
    }

    /// Caller: cvar traps (adapter); proof.
    pub fn cvars(&mut self) -> &mut dyn Cvars {
        self.caps.cvars()
    }

    /// Caller: argv and console command traps (adapter).
    pub fn commands(&mut self) -> &mut dyn Commands {
        self.caps.commands()
    }

    /// Caller: file traps and the module image load (adapter).
    pub fn vfs(&mut self) -> &mut dyn Vfs {
        self.caps.vfs()
    }

    /// Caller: `G_MILLISECONDS`, `G_REAL_TIME` (adapter).
    pub fn clock(&mut self) -> &mut dyn Clock {
        self.caps.clock()
    }

    /// Caller: `G_PRINT` (adapter); proof.
    pub fn log(&mut self) -> &mut dyn Log {
        self.caps.log()
    }

    /// The adapter-only legacy capability set, opaque here: botlib,
    /// immediate execution, the nested-call settles and guest-view
    /// world queries the qagame adapter needs to keep QVM behavior
    /// exact. Its concrete type is a core-tier host type, which a
    /// game-tier crate cannot name (guardrails: game depends on
    /// contracts and sdk only), so it cannot downcast this; native
    /// games never call it. `None` from hosts without legacy support.
    /// Caller: adapter only.
    pub fn legacy(&mut self) -> Option<&mut dyn Any> {
        self.caps.legacy()
    }
}

/// The host side of [`ServerCtx`]: one value lends every capability,
/// so the host's state is borrowed once per call. Implemented by the
/// typed host in core and by test fakes; it exists because contracts
/// cannot name core types (tier rule), not as an extension point.
pub trait ServerCapabilities {
    /// See [`ServerCtx::world`].
    fn world(&mut self) -> &mut dyn World;
    /// See [`ServerCtx::net`].
    fn net(&mut self) -> &mut dyn Net;
    /// See [`ServerCtx::cvars`].
    fn cvars(&mut self) -> &mut dyn Cvars;
    /// See [`ServerCtx::commands`].
    fn commands(&mut self) -> &mut dyn Commands;
    /// See [`ServerCtx::vfs`].
    fn vfs(&mut self) -> &mut dyn Vfs;
    /// See [`ServerCtx::clock`].
    fn clock(&mut self) -> &mut dyn Clock;
    /// See [`ServerCtx::log`].
    fn log(&mut self) -> &mut dyn Log;
    /// See [`ServerCtx::legacy`]. Hosts without legacy support keep
    /// the default.
    fn legacy(&mut self) -> Option<&mut dyn Any> {
        None
    }
}

/// One entity as the host's world store keeps it: the stock state
/// words clients receive, and the shared fields linking and clipping
/// decide from.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Entity {
    pub state: EntityWords,
    pub shared: EntityShared,
}

/// The stock `entityShared_t` fields, typed. These are the host's
/// inputs (linking, clipping, snapshot audience), not wire layout.
/// Raw flag words keep their stock bit meanings, uninterpreted here.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntityShared {
    pub linked: bool,
    pub linkcount: i32,
    /// `SVF_*` bits.
    pub sv_flags: i32,
    /// The seat an `SVF_SINGLECLIENT`/`SVF_NOTSINGLECLIENT` entity
    /// names.
    pub single_client: i32,
    /// A brush entity (bounds from its inline model) or a box.
    pub bmodel: bool,
    pub mins: Vec3,
    pub maxs: Vec3,
    /// `CONTENTS_*` bits.
    pub contents: i32,
    pub absmin: Vec3,
    pub absmax: Vec3,
    pub current_origin: Vec3,
    pub current_angles: Vec3,
    /// The owning entity's number; the stock none number for none.
    pub owner: i32,
}

/// A swept box (or capsule) through the world and its linked entities.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraceRequest {
    pub start: Vec3,
    pub end: Vec3,
    pub mins: Vec3,
    pub maxs: Vec3,
    /// Skipped, with entities it owns and its owner: the stock
    /// entity number word, `EntityNum::NONE` for none. Kept as the
    /// word because the stock skip rule reads the pass entity's
    /// owner for any number it is given.
    pub pass_entity: i32,
    /// `CONTENTS_*` bits that stop the sweep.
    pub content_mask: i32,
    /// Sweep a capsule instead of a box (`G_TRACECAPSULE`).
    pub capsule: bool,
}

/// What a trace hit (stock `trace_t`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraceResult {
    pub all_solid: bool,
    pub start_solid: bool,
    pub fraction: f32,
    pub end_pos: Vec3,
    pub plane: Plane,
    pub surface_flags: i32,
    pub contents: i32,
    pub entity: HitEntity,
}

/// What a trace stopped on. The game module and the wire carry this
/// as one number word, with two numbers reserved; [`from_word`] and
/// [`word`] convert at those edges.
///
/// [`from_word`]: HitEntity::from_word
/// [`word`]: HitEntity::word
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitEntity {
    /// No entity (stock `ENTITYNUM_NONE`).
    None,
    /// The static world (stock `ENTITYNUM_WORLD`).
    World,
    /// An entity's `s.number` word, kept as the game wrote it: it
    /// need not be a slot in range. Never a reserved number when
    /// built by [`HitEntity::from_word`].
    Entity(i32),
}

impl HitEntity {
    const NONE_WORD: i32 = EntityNum::NONE.get() as i32;
    const WORLD_WORD: i32 = EntityNum::WORLD.get() as i32;

    pub const fn from_word(word: i32) -> Self {
        match word {
            Self::NONE_WORD => HitEntity::None,
            Self::WORLD_WORD => HitEntity::World,
            number => HitEntity::Entity(number),
        }
    }

    pub const fn word(self) -> i32 {
        match self {
            HitEntity::None => Self::NONE_WORD,
            HitEntity::World => Self::WORLD_WORD,
            HitEntity::Entity(number) => number,
        }
    }
}

/// The plane a trace stopped on (stock `cplane_t`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plane {
    pub normal: Vec3,
    pub dist: f32,
    /// Stock plane type (axial 0-2, or 3).
    pub kind: u8,
    pub signbits: u8,
}

/// The world: the host-owned entity store, linking, area queries and
/// traces. Entity and player records are copied in, never borrowed
/// across a call. Out-of-range numbers are a caller error the host
/// reports as [`GameFault::Drop`], as stock `SV_GentityNum` checks do;
/// a probe the collision map cannot answer (bad inline model, no map)
/// is the same `Drop` stock `CM_*` raises.
pub trait World {
    /// Entities in use, as numbers `0..count` (snapshot scans stop
    /// here). Caller: `G_LOCATE_GAME_DATA`'s entity count (adapter);
    /// proof.
    fn set_entity_count(&mut self, count: u32) -> Result<(), GameFault>;

    /// Stores entity `num`. The store is what snapshots and the host's
    /// own reads see between calls. Caller: the adapter's guest-entity
    /// mirror after each call; proof (its entities).
    fn set_entity(&mut self, num: EntityNum, entity: &Entity) -> Result<(), GameFault>;

    /// Stores the seat's player state. Caller: the adapter's guest
    /// player-state mirror after each call; proof.
    fn set_player(&mut self, seat: Seat, state: &PlayerWords) -> Result<(), GameFault>;

    /// Links `num` into the world at its current bounds, so traces,
    /// area queries and snapshots find it. Caller: `G_LINKENTITY`
    /// (adapter); proof.
    fn link(&mut self, num: EntityNum) -> Result<(), GameFault>;

    /// Caller: `G_UNLINKENTITY` (adapter); proof.
    fn unlink(&mut self, num: EntityNum) -> Result<(), GameFault>;

    /// Gives `num` the bounds and model index of the map's inline model
    /// `name` (`*N`), links it, and answers the bounds it set
    /// (mins, maxs). A name that is not `*N` and an `N` the map does
    /// not have are the stock `Drop`s (`SV_SetBrushModel`,
    /// `CM_InlineModel: bad number`). Caller: `G_SET_BRUSH_MODEL`
    /// (adapter, which ignores the answer: the bounds land in the
    /// guest's own entity); proof (the cube's brush model and its
    /// bounds).
    fn set_brush_model(&mut self, num: EntityNum, name: &[u8]) -> Result<(Vec3, Vec3), GameFault>;

    /// Linked entities whose absolute bounds touch the box, in the
    /// host's sector order, at most `limit` (area query; finding more
    /// prints the stock `SV_AreaEntities: MAXCOUNT`). Caller:
    /// `G_ENTITIES_IN_BOX` (adapter).
    fn entities_in_box(&mut self, mins: Vec3, maxs: Vec3, limit: usize) -> Vec<EntityNum>;

    /// Caller: `G_TRACE`, `G_TRACECAPSULE` (adapter); proof.
    fn trace(&mut self, request: &TraceRequest) -> Result<TraceResult, GameFault>;

    /// `CONTENTS_*` at a point, world and linked entities, skipping
    /// `pass_entity` (the stock number word, as [`TraceRequest`]).
    /// Caller: `G_POINT_CONTENTS` (adapter).
    fn point_contents(&mut self, point: Vec3, pass_entity: i32) -> Result<i32, GameFault>;

    /// Whether the box touches entity `num`'s shape (box, capsule or
    /// brush model). Caller: `G_ENTITY_CONTACT`,
    /// `G_ENTITY_CONTACTCAPSULE` (adapter).
    fn entity_contact(
        &mut self,
        mins: Vec3,
        maxs: Vec3,
        num: EntityNum,
        capsule: bool,
    ) -> Result<bool, GameFault>;

    /// Potential visibility between two points, through area portals
    /// unless `ignore_portals`. Caller: `G_IN_PVS`,
    /// `G_IN_PVS_IGNORE_PORTALS` (adapter).
    fn in_pvs(&mut self, a: Vec3, b: Vec3, ignore_portals: bool) -> Result<bool, GameFault>;

    /// Opens or closes the area portal entity `num` stands in. Caller:
    /// `G_ADJUST_AREA_PORTAL_STATE` (adapter: doors).
    fn set_area_portal(&mut self, num: EntityNum, open: bool) -> Result<(), GameFault>;

    /// Caller: `G_AREAS_CONNECTED` (adapter).
    fn areas_connected(&mut self, a: i32, b: i32) -> bool;

    /// The loaded map's entity lump text, which the game tokenizes to
    /// spawn its entities. Caller: `G_GET_ENTITY_TOKEN` (adapter keeps
    /// the parse point); proof.
    fn map_entities(&self) -> &[u8];
}

/// Who a reliable server command goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    All,
    Seat(Seat),
}

/// Configstrings, reliable commands, usercmds and userinfo. A post
/// that overflows a seat's reliable queue drops that seat; the drop's
/// [`ServerGame::client_disconnect`] runs after the calling entry point
/// returns.
pub trait Net {
    /// Sets configstring `index` and tells connected seats. Caller:
    /// `G_SET_CONFIGSTRING` (adapter); proof.
    fn set_configstring(&mut self, index: u32, text: &[u8]) -> Result<(), GameFault>;

    /// Configstring `index`, empty when unset. Caller:
    /// `G_GET_CONFIGSTRING` (adapter).
    fn configstring(&self, index: u32) -> Result<&[u8], GameFault>;

    /// Queues a reliable command. Caller: `G_SEND_SERVER_COMMAND`
    /// (adapter).
    fn send_command(&mut self, to: Audience, text: &[u8]) -> Result<(), GameFault>;

    /// The seat's last recorded usercmd. Caller: `G_GET_USERCMD`
    /// (adapter); proof.
    fn usercmd(&self, seat: Seat) -> UserCmd;

    /// Caller: `G_GET_USERINFO` (adapter).
    fn userinfo(&self, seat: Seat) -> &[u8];

    /// Replaces the seat's userinfo (no game call follows). Caller:
    /// `G_SET_USERINFO` (adapter).
    fn set_userinfo(&mut self, seat: Seat, text: &[u8]) -> Result<(), GameFault>;
}

/// A registered cvar, numbered in registration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CvarHandle(pub u32);

/// Stock `CVAR_*` flag bits, uninterpreted here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CvarFlags(pub i32);

/// A registered cvar's current value, as stock `vmCvar_t` carries it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CvarRead<'a> {
    pub modification_count: i32,
    pub value: f32,
    pub integer: i32,
    pub string: &'a [u8],
}

/// Console variables.
pub trait Cvars {
    /// Registers (or finds) a cvar, merging flags. A protected cvar
    /// refuses with the stock `Drop`. Caller: `G_CVAR_REGISTER`,
    /// `CG_CVAR_REGISTER`, `UI_CVAR_REGISTER`, `UI_CVAR_CREATE`
    /// (adapters).
    fn register(
        &mut self,
        name: &[u8],
        default: &[u8],
        flags: CvarFlags,
    ) -> Result<CvarHandle, GameFault>;

    /// The cvar's current value; `None` for a handle a
    /// `cvar_restart` cleared, `Drop` for one never registered.
    /// Caller: `G_CVAR_UPDATE` / `CG_CVAR_UPDATE` / `UI_CVAR_UPDATE`
    /// and the register traps' initial copy (adapters).
    fn read(&self, handle: CvarHandle) -> Result<Option<CvarRead<'_>>, GameFault>;

    /// Sets a cvar as the game may (no cheat or read-only override);
    /// `None` resets it to its default. A protected cvar refuses with
    /// the stock `Drop`. Caller: `G_CVAR_SET`, `CG_CVAR_SET`,
    /// `UI_CVAR_SET`, `UI_CVAR_SETVALUE` (adapters).
    fn set(&mut self, name: &[u8], value: Option<&[u8]>) -> Result<(), GameFault>;

    /// Caller: `G_CVAR_VARIABLE_INTEGER_VALUE` (adapter); proof.
    fn integer(&self, name: &[u8]) -> i32;

    /// The cvar's float value, 0 when no such cvar exists. Caller:
    /// `UI_CVAR_VARIABLEVALUE` (client adapter).
    fn value(&self, name: &[u8]) -> f32;

    /// Resets the cvar to its default, as the console's `reset`
    /// does (stock `Cvar_Reset`, which may change a read-only
    /// cvar); no cvar by that name is a no-op. Caller:
    /// `UI_CVAR_RESET` (client adapter).
    fn reset(&mut self, name: &[u8]);

    /// The info string of every cvar with any of `flags` set
    /// (stock `Cvar_InfoString`). Caller: `UI_CVAR_INFOSTRINGBUFFER`
    /// (client adapter).
    fn info(&self, flags: CvarFlags) -> Vec<u8>;

    /// `None` when no such cvar exists. Caller:
    /// `G_CVAR_VARIABLE_STRING_BUFFER`,
    /// `CG_CVAR_VARIABLESTRINGBUFFER`,
    /// `UI_CVAR_VARIABLESTRINGBUFFER` (adapters).
    fn string(&self, name: &[u8]) -> Option<&[u8]>;

    /// The serverinfo string the host builds from its cvars. Caller:
    /// `G_GET_SERVERINFO` (adapter).
    fn serverinfo(&self) -> Vec<u8>;
}

/// The command under consideration and the console command queue.
pub trait Commands {
    /// Arguments of the command being handled
    /// ([`ServerGame::client_command`], [`ServerGame::console_command`]).
    /// Caller: `G_ARGC` (adapter).
    fn argc(&self) -> usize;

    /// Argument `n`, empty past the end. Caller: `G_ARGV` (adapter).
    fn argv(&self, n: usize) -> &[u8];

    /// Appends console text to run after the calling entry point
    /// returns; it never runs inside the call. Caller:
    /// `G_SEND_CONSOLE_COMMAND` with `EXEC_APPEND` (adapter).
    fn queue(&mut self, text: &[u8]);
}

/// The content packs, read only and synchronous.
pub trait Vfs {
    /// The whole file, `None` when no pack or directory has it.
    /// Caller: the module image loads (adapters: `vm/qagame.qvm`,
    /// `vm/cgame.qvm` and `vm/ui.qvm` through `vfs`). File-handle
    /// traps stay in the legacy set and do not reach this.
    fn read(&mut self, path: &[u8]) -> Option<Vec<u8>>;

    /// Names under `dir` ending in `extension`, in search order.
    /// Caller: `G_FS_GETFILELIST` (adapter).
    fn list(&mut self, dir: &[u8], extension: &[u8]) -> Vec<Vec<u8>>;
}

/// Calendar time, as stock `qtime_t` (`struct tm` fields).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RealTime {
    /// Seconds since the epoch, the stock trap's return value.
    pub seconds: i32,
    pub sec: i32,
    pub min: i32,
    pub hour: i32,
    pub mday: i32,
    pub mon: i32,
    pub year: i32,
    pub wday: i32,
    pub yday: i32,
    pub isdst: i32,
}

/// Host time. Inputs to the engine, so pinned under the harness.
pub trait Clock {
    /// Milliseconds since the host started. Caller: `G_MILLISECONDS`
    /// (adapter).
    fn milliseconds(&mut self) -> i32;

    /// Caller: `G_REAL_TIME` (adapter).
    fn real_time(&mut self) -> RealTime;
}

/// The console log.
pub trait Log {
    /// Prints game text to the console. Caller: `G_PRINT` (adapter);
    /// proof.
    fn print(&mut self, text: &[u8]);
}

/// A server game's constructor, as composition registers it.
pub type ServerConstructor = fn() -> Box<dyn ServerGame>;

#[cfg(test)]
mod hit_entity_tests {
    use super::HitEntity;

    #[test]
    fn words_round_trip_and_reserved_numbers_have_their_own_variants() {
        assert_eq!(HitEntity::from_word(1022), HitEntity::World);
        assert_eq!(HitEntity::from_word(1023), HitEntity::None);
        assert_eq!(HitEntity::from_word(0), HitEntity::Entity(0));
        for word in [i32::MIN, -1, 0, 1021, 1022, 1023, 1024, i32::MAX] {
            assert_eq!(HitEntity::from_word(word).word(), word);
        }
    }
}
