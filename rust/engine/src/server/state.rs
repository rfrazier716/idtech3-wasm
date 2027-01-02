//! [`ServerState`]: everything the typed server host owns, and the
//! capability contexts implemented over it. It is one owned value
//! (`'static`), so `ServerCtx::legacy` can lend it to the qagame
//! adapter as `dyn Any` and the adapter can downcast it; a game crate
//! cannot name this type and so cannot.
//!
//! Two halves, so a capability call can borrow the entity memory and
//! everything else at once:
//!
//! - [`Core`]: the server domain, the platform services, the console,
//!   the collision space, the facts traps are judged with, the
//!   command under consideration, printed lines, queued console text
//!   and the drops a post overflowed.
//! - [`Store`]: the host-owned entity store, a byte image of the
//!   stock `sharedEntity_t` prefix (516 bytes) of every entity in use
//!   and the `playerState_t` (468 bytes) of every seat, in the stock
//!   layout. Snapshots, baselines and the host's between-call reads
//!   and writes go to it. The qagame adapter copies the guest's
//!   located arrays into it after each outermost call and, when a
//!   host write made it dirty, back into the guest before the next
//!   one; native games write it through `World::set_entity`.
//!
//! Every capability body is written once, on [`Scope`]: the core
//! plus one entity memory. [`ServerState`]'s own capabilities run on
//! a scope over the store; the qagame adapter runs each trap on a
//! scope over the guest's own memory ([`ServerState::guest_scope`]),
//! so a trap reads and links the entities C read through
//! `sv.gentities` at that moment, with no copy.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;

use abi::{EntityNum, UserCmd, Word};
use collision::{Bounds as ClipBounds, Rules, Scratch, Space, Sweep, Trace, Vec3 as ClipVec3};
use contracts::{
    Audience, Clock, Commands, CvarFlags, CvarHandle, CvarRead, Cvars, Entity, EntityWords,
    GameFault, HitEntity, Log, Net, Plane, PlayerWords, RealTime, Seat, ServerCapabilities,
    TraceRequest, TraceResult, Vec3, Vfs, World,
};
use server::{
    Bounds, Collision, DropStep, EntityFields, Found, GuestEntities, GuestLayout, NAME_LIMIT,
    PlayerLayout, PostStep, Reader as BulletinReader, SeatEffect, SeatState, Server, SnapshotWorld,
    Standing,
};

use super::legacy::ExecWhen;
use super::services::{Address, AddressKind, BotTrapAnswer, Engine, FileHandle, NoServices, Trap};
use super::world::{WorldView, clear_miss, world_fault};
use crate::console::Console;
use crate::output::Fault;

/// Where `LocateGameData` put the guest arrays
/// (`SV_LocateGameData`, sv_game.c:264): entity base/stride/
/// count and player-state base/stride, as offsets into an entity
/// memory. The field layout is `EntityFields::SHARED`, verified
/// against the C headers' `offsetof` values 2026-12-24. Until the
/// trap fires, world traps have no layout and answer as a clear
/// miss / no-op, where C would read through a NULL `sv.gentities`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocatedData {
    pub entities: GuestLayout,
    pub players: PlayerLayout,
}

/// Plain values capability calls are judged with, read by the host
/// entry from the console and spawn state before each game call.
/// Never cvar pointers.
#[derive(Clone, Debug)]
pub struct TrapFacts {
    /// `sv_maxclients->integer`: seat bounds every call checks.
    /// Zero means the entry has not populated facts yet; the seat
    /// array's size bounds instead, which spawn sizes to
    /// `sv_maxclients`.
    pub max_clients: i32,
    /// `sv.state == SS_GAME || sv.restarting`: configstring posts
    /// broadcast (sv_init.c:129).
    pub live: bool,
    /// Still spawning: crowded-area link prints (sv_world.c:464).
    pub loading: bool,
    /// `com_dedicated->integer`: broadcast `print` commands echo to
    /// the console (sv_main.c:250).
    pub dedicated: bool,
    /// `cm_noAreas`: PVS ignores areas.
    pub no_areas: bool,
    /// Collision rules from cvars (`cm_noCurves` and friends).
    pub rules: Rules,
    /// Platform `sin`/`cos` for turning brush entities and the
    /// adapter's math traps (musl's in the product). The default is
    /// the identity rotation; the host entry sets the real pair.
    pub trig: fn(f64) -> (f64, f64),
    /// Platform `atan2` for `TRAP_ATAN2`; the default answers zero.
    pub atan2: fn(f64, f64) -> f64,
    /// `Com_RealTime`'s answer at entry time: epoch seconds and the
    /// nine `qtime_t` fields (common.c:769).
    pub real_time: i32,
    pub real_time_fields: [i32; 9],
    /// `Cvar_InfoString(CVAR_SERVERINFO)` as of the entry, what
    /// `Cvars::serverinfo` answers (`G_GET_SERVERINFO`).
    pub serverinfo: Vec<u8>,
    /// `harness_seed` cvar, for bot RNG seeding at setup.
    pub harness_seed: i32,
}

impl Default for TrapFacts {
    fn default() -> Self {
        TrapFacts {
            max_clients: 0,
            live: false,
            loading: false,
            dedicated: false,
            no_areas: false,
            rules: Rules::default(),
            trig: |_| (0.0, 1.0),
            atan2: |_, _| 0.0,
            real_time: 0,
            real_time_fields: [0; 9],
            serverinfo: Vec::new(),
            harness_seed: 0,
        }
    }
}

/// `SVF_BOT` (g_public.h:41).
const SVF_BOT: i32 = 0x8;
/// `SVF_NOSERVERINFO` (g_public.h:47).
const SVF_NOSERVERINFO: i32 = 0x200;
/// `MAX_FILE_HANDLES` (qcommon.h:597).
pub const MAX_FILE_HANDLES: i32 = 64;
/// Bytes of `sharedEntity_t` (`entityState_t`, the `r.unused` pad,
/// `entityShared_t`): every field the host reads or writes.
pub const SHARED_ENTITY_BYTES: usize = 516;
/// Bytes of `playerState_t` (117 words).
pub const PLAYER_STATE_BYTES: usize = 468;

/// Everything but the entity store (module docs).
pub struct Core {
    /// The server domain: seats, bulletin (configstrings), sectors,
    /// usercmds, clocks.
    pub server: Server,
    /// The platform services the app composed in.
    pub engine: Box<dyn Engine>,
    /// The console the host and the client share.
    pub console: Console,
    /// The collision world probes borrow, installed at map load.
    pub space: Option<Space>,
    pub scratch: Scratch,
    pub facts: TrapFacts,
    /// The tokenized command the game is handling.
    pub argv: Vec<Vec<u8>>,
    /// Lines the game printed (and capability warnings) during the
    /// current entry point, for the host entry to return in order.
    pub lines: Vec<Vec<u8>>,
    /// Console text the game queued, executed by the host after the
    /// entry point (never inside it).
    pub commands: Vec<Vec<u8>>,
    /// The loaded map's entity lump text (`CM_EntityString`).
    pub map_entities: Vec<u8>,
    /// Traps the adapter dispatched, when recording.
    pub traps: Vec<Trap>,
    pub record_traps: bool,
    /// Seats a post overflowed, with the drop reason, in order:
    /// dropped after the entry point returns (native games) or
    /// nested by the adapter in C's order.
    pub overflow_drops: Vec<(usize, Vec<u8>)>,
    /// The host is running `SV_Frame`'s game ticks (not settle
    /// ticks): the harness observer samples only these.
    pub frame_ticks: bool,
}

/// The host-owned entity store (module docs).
#[derive(Default)]
pub struct Store {
    bytes: Vec<u8>,
    /// The guest layout the store was last mirrored from (the
    /// adapter's located arrays); `None` before a game locates.
    source: Option<LocatedData>,
    /// The same layout over `bytes`.
    view: Option<LocatedData>,
    /// A host write landed since the last mirror.
    dirty: bool,
}

/// How many bytes of each block a layout's array covers: a stride
/// at least as wide as the block keeps one block per element; a
/// narrower one (test guests) keeps the contiguous span, so field
/// offsets read the same bytes either way.
fn region(stride: usize, count: usize, block: usize) -> (usize, usize) {
    if stride >= block {
        (block, count * block)
    } else if count == 0 {
        (stride, 0)
    } else {
        (stride, (count - 1) * stride + block)
    }
}

impl Store {
    /// The guest layout the store mirrors, if a game located.
    pub fn located(&self) -> Option<LocatedData> {
        self.source
    }

    pub fn clear(&mut self) {
        *self = Store::default();
    }

    fn layout_for(source: LocatedData) -> (LocatedData, usize, usize) {
        let (entity_stride, entity_len) = region(
            source.entities.stride,
            source.entities.count,
            SHARED_ENTITY_BYTES,
        );
        let (player_stride, player_len) = region(
            source.players.stride,
            source.players.count,
            PLAYER_STATE_BYTES,
        );
        let view = LocatedData {
            entities: GuestLayout {
                base: 0,
                stride: entity_stride,
                count: source.entities.count,
                fields: source.entities.fields,
            },
            players: PlayerLayout {
                base: entity_len,
                stride: player_stride,
                count: source.players.count,
            },
        };
        (view, entity_len, player_len)
    }

    /// Mirrors the guest's located arrays into the store (copy-out
    /// after the adapter's outermost call). Bytes past the guest
    /// read as zero, as `GuestEntities` reads them.
    pub fn mirror_from(&mut self, guest: &[u8], located: Option<LocatedData>) {
        self.dirty = false;
        self.source = located;
        let Some(source) = located else {
            self.view = None;
            self.bytes.clear();
            return;
        };
        let (view, entity_len, player_len) = Self::layout_for(source);
        self.bytes.clear();
        self.bytes.resize(entity_len + player_len, 0);
        let copy = |out: &mut [u8], from: usize| {
            let end = from.saturating_add(out.len()).min(guest.len());
            if from < end {
                out[..end - from].copy_from_slice(&guest[from..end]);
            }
        };
        let (entities, players) = self.bytes.split_at_mut(entity_len);
        each_block(
            source.entities.base,
            source.entities.stride,
            source.entities.count,
            view.entities.stride,
            entities,
            &copy,
        );
        each_block(
            source.players.base,
            source.players.stride,
            source.players.count,
            view.players.stride,
            players,
            &copy,
        );
        self.view = Some(view);
    }

    /// Writes the store back into the guest (copy-in before the
    /// adapter's next outermost call) when a host write made it
    /// dirty; returns whether it wrote.
    pub fn copy_into(&mut self, guest: &mut [u8]) -> bool {
        if !self.dirty {
            return false;
        }
        self.dirty = false;
        let (Some(source), Some(view)) = (self.source, self.view) else {
            return false;
        };
        let entity_len = view.players.base;
        let (entities, players) = self.bytes.split_at(entity_len);
        let mut put = |from: &[u8], to: usize| {
            let end = to.saturating_add(from.len()).min(guest.len());
            if to < end {
                guest[to..end].copy_from_slice(&from[..end - to]);
            }
        };
        each_block_ref(
            source.entities.base,
            source.entities.stride,
            source.entities.count,
            view.entities.stride,
            entities,
            &mut put,
        );
        each_block_ref(
            source.players.base,
            source.players.stride,
            source.players.count,
            view.players.stride,
            players,
            &mut put,
        );
        true
    }

    /// The store and its layout, marked dirty (the caller may write).
    fn view_mut(&mut self) -> (&mut [u8], Option<LocatedData>) {
        self.dirty = true;
        (&mut self.bytes, self.view)
    }

    /// One word of entity `number` at the field `field` picks, read
    /// from the store; 0 when no game located or past the store.
    pub fn entity_word(&self, number: usize, field: impl Fn(&EntityFields) -> usize) -> i32 {
        let Some(view) = self.view else { return 0 };
        let at = number * view.entities.stride + field(&view.entities.fields);
        if number >= view.entities.count {
            return 0;
        }
        i32::from_le_bytes(word_bytes(&self.bytes, at))
    }

    /// Writes one word of entity `number` (a host write between
    /// calls: copied into the guest before the next one).
    pub fn set_entity_word(
        &mut self,
        number: usize,
        field: impl Fn(&EntityFields) -> usize,
        value: i32,
    ) {
        let Some(view) = self.view else { return };
        if number >= view.entities.count {
            return;
        }
        let at = number * view.entities.stride + field(&view.entities.fields);
        if let Some(slot) = self.bytes.get_mut(at..at + 4) {
            slot.copy_from_slice(&value.to_le_bytes());
            self.dirty = true;
        }
    }

    /// Word `offset` (bytes) of seat `seat`'s player state.
    pub fn player_word(&self, seat: usize, offset: usize) -> i32 {
        let Some(view) = self.view else { return 0 };
        if seat >= view.players.count {
            return 0;
        }
        i32::from_le_bytes(word_bytes(
            &self.bytes,
            view.players.base + seat * view.players.stride + offset,
        ))
    }

    /// The store as the domain's snapshot world (snapshot compose,
    /// pings, baselines); `None` before a game locates. Marked dirty:
    /// ping writes land in the player states.
    pub fn world<'a>(&'a mut self, space: &'a Space) -> Option<SnapshotWorld<'a>> {
        let (bytes, view) = self.view_mut();
        let view = view?;
        Some(SnapshotWorld {
            guest: GuestEntities::new(bytes, view.entities),
            players: view.players,
            space,
        })
    }

    /// The store's entities alone, for reads that need no space.
    /// Marked dirty, as [`Store::world`] is.
    pub fn entities(&mut self) -> Option<GuestEntities<'_>> {
        let (bytes, view) = self.view_mut();
        Some(GuestEntities::new(bytes, view?.entities))
    }

    /// Lays the store out for a native game: `count` entities and
    /// `seats` player states, stock stride, zeroed.
    fn reshape(&mut self, count: usize, seats: usize) {
        let source = LocatedData {
            entities: GuestLayout {
                base: 0,
                stride: SHARED_ENTITY_BYTES,
                count,
                fields: EntityFields::SHARED,
            },
            players: PlayerLayout {
                base: count * SHARED_ENTITY_BYTES,
                stride: PLAYER_STATE_BYTES,
                count: seats,
            },
        };
        let old = core::mem::take(&mut self.bytes);
        let old_view = self.view;
        let (view, entity_len, player_len) = Self::layout_for(source);
        self.bytes = alloc::vec![0; entity_len + player_len];
        if let Some(old_view) = old_view {
            let keep = old_view.entities.count.min(count) * SHARED_ENTITY_BYTES;
            self.bytes[..keep].copy_from_slice(&old[..keep]);
            let old_players = &old[old_view.players.base..];
            let keep = old_players.len().min(player_len);
            self.bytes[entity_len..entity_len + keep].copy_from_slice(&old_players[..keep]);
        }
        self.source = Some(source);
        self.view = Some(view);
        self.dirty = true;
    }
}

/// Visits each array element's block: `from` is the element's offset
/// in the guest, `out` its block in the store.
fn each_block(
    base: usize,
    stride: usize,
    count: usize,
    store_stride: usize,
    store: &mut [u8],
    copy: &dyn Fn(&mut [u8], usize),
) {
    if count == 0 {
        return;
    }
    if store_stride < stride {
        for i in 0..count {
            let at = i * store_stride;
            let end = (at + store_stride).min(store.len());
            copy(
                &mut store[at..end],
                base.saturating_add(i.saturating_mul(stride)),
            );
        }
    } else {
        // Contiguous span (narrow stride): one copy.
        copy(store, base);
    }
}

fn each_block_ref(
    base: usize,
    stride: usize,
    count: usize,
    store_stride: usize,
    store: &[u8],
    put: &mut dyn FnMut(&[u8], usize),
) {
    if count == 0 {
        return;
    }
    if store_stride < stride {
        for i in 0..count {
            let at = i * store_stride;
            let end = (at + store_stride).min(store.len());
            put(
                &store[at..end],
                base.saturating_add(i.saturating_mul(stride)),
            );
        }
    } else {
        put(store, base);
    }
}

/// The typed server host's state (module docs).
pub struct ServerState {
    pub core: Core,
    pub store: Store,
}

impl Default for ServerState {
    fn default() -> Self {
        Self::new()
    }
}

impl ServerState {
    /// A state with no platform services ([`NoServices`]).
    pub fn new() -> Self {
        Self::with_services(Box::new(NoServices))
    }

    pub fn with_services(engine: Box<dyn Engine>) -> Self {
        ServerState {
            core: Core {
                server: Server::new(),
                engine,
                console: Console::new(),
                space: None,
                scratch: Scratch::default(),
                facts: TrapFacts::default(),
                argv: Vec::new(),
                lines: Vec::new(),
                commands: Vec::new(),
                map_entities: Vec::new(),
                traps: Vec::new(),
                record_traps: true,
                frame_ticks: false,
                overflow_drops: Vec::new(),
            },
            store: Store::default(),
        }
    }

    /// Entities in use in the store.
    pub fn entity_count(&self) -> u32 {
        self.store.view.map_or(0, |view| view.entities.count as u32)
    }

    /// Entity `num` as the store holds it, typed.
    pub fn entity(&self, num: EntityNum) -> Option<Entity> {
        let view = self.store.view?;
        if num.index() >= view.entities.count {
            return None;
        }
        let at = num.index() * view.entities.stride;
        let bytes = self.store.bytes.get(at..)?;
        Some(read_entity(bytes, &view.entities.fields))
    }

    /// The seat's player state as the store holds it.
    pub fn player(&self, seat: Seat) -> Option<PlayerWords> {
        let view = self.store.view?;
        if seat.index() >= view.players.count {
            return None;
        }
        let at = view.players.base + seat.index() * view.players.stride;
        let bytes = self.store.bytes.get(at..at + PLAYER_STATE_BYTES)?;
        Some(PlayerWords::from_words(core::array::from_fn(|i| {
            Word::from_u32(u32::from_le_bytes(word_bytes(bytes, i * 4)))
        })))
    }

    /// Takes the console text the game queued.
    pub fn take_queued_commands(&mut self) -> Vec<Vec<u8>> {
        core::mem::take(&mut self.core.commands)
    }

    /// Takes the lines the game printed.
    pub fn take_printed(&mut self) -> Vec<Vec<u8>> {
        core::mem::take(&mut self.core.lines)
    }

    pub(super) fn set_argv(&mut self, argv: &[&[u8]]) {
        self.core.argv = argv.iter().map(|arg| arg.to_vec()).collect();
    }

    /// The scope over the store (a native game's capability calls,
    /// and the host's own).
    pub fn scope(&mut self) -> Scope<'_> {
        let (memory, located) = self.store.view_mut();
        Scope {
            core: &mut self.core,
            memory,
            located,
        }
    }

    /// Runs `f` on a scope over the guest's own memory, laid out as
    /// `located` (the qagame adapter's world view inside a QVM call).
    /// Zero-copy and exact: entities are read from, and linked into,
    /// the guest's array at the moment of the trap, as C read
    /// `sv.gentities`. Generalizes the scaffold's `guest_world`:
    /// configstring posts read the guest's `SVF_NOSERVERINFO` and
    /// drops write its `SVF_BOT` inside a trap too, so every
    /// entity-touching capability runs here, not only `World`.
    pub fn guest_scope<R>(
        &mut self,
        guest: &mut [u8],
        located: Option<LocatedData>,
        f: impl FnOnce(&mut Scope<'_>) -> R,
    ) -> R {
        let mut scope = Scope {
            core: &mut self.core,
            memory: guest,
            located,
        };
        f(&mut scope)
    }
}

fn word_bytes(bytes: &[u8], at: usize) -> [u8; 4] {
    let mut out = [0u8; 4];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = bytes.get(at + i).copied().unwrap_or(0);
    }
    out
}

fn read_entity(bytes: &[u8], fields: &EntityFields) -> Entity {
    let word = |at: usize| i32::from_le_bytes(word_bytes(bytes, at));
    let float = |at: usize| f32::from_bits(word(at) as u32);
    let vec3 = |at: usize| [float(at), float(at + 4), float(at + 8)];
    let mut state = EntityWords::zeroed();
    for i in 0..EntityWords::LEN {
        state.set_word(i, Word::from_i32(word(i * 4)));
    }
    Entity {
        state,
        shared: contracts::EntityShared {
            linked: word(fields.linked) != 0,
            linkcount: word(fields.linkcount),
            sv_flags: word(fields.sv_flags),
            single_client: word(fields.single_client),
            bmodel: word(fields.bmodel) != 0,
            mins: vec3(fields.mins),
            maxs: vec3(fields.maxs),
            contents: word(fields.contents),
            absmin: vec3(fields.absmin),
            absmax: vec3(fields.absmax),
            current_origin: vec3(fields.origin),
            current_angles: vec3(fields.angles),
            owner: word(fields.owner),
        },
    }
}

fn write_entity(bytes: &mut [u8], fields: &EntityFields, entity: &Entity) {
    let mut put = |at: usize, value: i32| {
        if let Some(slot) = bytes.get_mut(at..at + 4) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
    };
    for (i, word) in entity.state.words().iter().enumerate() {
        put(i * 4, word.as_i32());
    }
    let shared = &entity.shared;
    let mut put_vec = |at: usize, value: Vec3| {
        for (i, component) in value.iter().enumerate() {
            put(at + 4 * i, component.to_bits() as i32);
        }
    };
    put_vec(fields.mins, shared.mins);
    put_vec(fields.maxs, shared.maxs);
    put_vec(fields.absmin, shared.absmin);
    put_vec(fields.absmax, shared.absmax);
    put_vec(fields.origin, shared.current_origin);
    put_vec(fields.angles, shared.current_angles);
    let mut put = |at: usize, value: i32| {
        if let Some(slot) = bytes.get_mut(at..at + 4) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
    };
    put(fields.linked, shared.linked as i32);
    put(fields.linkcount, shared.linkcount);
    put(fields.sv_flags, shared.sv_flags);
    put(fields.single_client, shared.single_client);
    put(fields.bmodel, shared.bmodel as i32);
    put(fields.contents, shared.contents);
    put(fields.owner, shared.owner);
}

pub(crate) fn game_fault(fault: Fault) -> GameFault {
    match fault {
        Fault::Drop(text) => GameFault::Drop(text),
        Fault::Fatal(text) => GameFault::Fatal(text),
    }
}

impl From<Fault> for GameFault {
    fn from(fault: Fault) -> Self {
        game_fault(fault)
    }
}

impl From<GameFault> for Fault {
    fn from(fault: GameFault) -> Self {
        match fault {
            GameFault::Drop(text) => Fault::Drop(text),
            GameFault::Fatal(text) => Fault::Fatal(text),
        }
    }
}

/// The adapter's seat bound, as a seat. Seats the domain names are
/// below the seat array's size.
fn seat_of(server: &Server, index: usize) -> Option<Seat> {
    Seat::new(index as i32, server.seats().len() as u32)
}

/// What a drop's first half settled (`SV_DropClient` up to
/// `GAME_CLIENT_DISCONNECT`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropPlan {
    pub seat: Seat,
    /// False when the seat was already a zombie: no disconnect runs
    /// and `finish_drop` is not called.
    pub disconnect: bool,
}

/// The core plus one entity memory: where every capability body
/// runs (module docs).
pub struct Scope<'a> {
    pub(crate) core: &'a mut Core,
    memory: &'a mut [u8],
    located: Option<LocatedData>,
}

impl Scope<'_> {
    /// Seat bound calls check: `sv_maxclients`, capped by the seat
    /// array spawn sized (see [`TrapFacts::max_clients`]).
    pub fn max_clients(&self) -> usize {
        let seats = self.core.server.seats().len();
        if self.core.facts.max_clients > 0 {
            (self.core.facts.max_clients as usize).min(seats)
        } else {
            seats
        }
    }

    /// The seat for a guest client number, below [`Self::max_clients`].
    pub fn seat(&self, client: i32) -> Option<Seat> {
        Seat::new(client, self.max_clients() as u32)
    }

    pub fn facts(&self) -> &TrapFacts {
        &self.core.facts
    }

    /// The platform services, for the adapter's botlib, file and
    /// observer traps.
    pub fn services(&mut self) -> &mut dyn Engine {
        &mut *self.core.engine
    }

    /// Records a dispatched trap, when recording is on.
    pub fn record_trap(&mut self, trap: &Trap) {
        if self.core.record_traps {
            self.core.traps.push(*trap);
        }
    }

    fn line(&mut self, text: Vec<u8>) {
        if !text.is_empty() {
            self.core.lines.push(text);
        }
    }

    /// Prints a host line (the adapter's refusal warnings).
    pub fn print_line(&mut self, text: Vec<u8>) {
        self.line(text);
    }

    /// Console output the cvar machinery printed (warnings), in
    /// order after whatever the call already printed.
    fn drain_console(&mut self) {
        for text in self.core.console.out.take() {
            self.line(text);
        }
    }

    fn entities(&mut self) -> Option<GuestEntities<'_>> {
        let located = self.located?;
        Some(GuestEntities::new(self.memory, located.entities))
    }

    fn word(&self, at: usize) -> i32 {
        let len = self.memory.len();
        if len.is_power_of_two() {
            let mask = len - 1;
            i32::from_le_bytes(core::array::from_fn(|i| self.memory[(at + i) & mask]))
        } else {
            i32::from_le_bytes(word_bytes(self.memory, at))
        }
    }

    fn set_word(&mut self, at: usize, value: i32) {
        let len = self.memory.len();
        for (i, byte) in value.to_le_bytes().iter().enumerate() {
            let at = if len.is_power_of_two() {
                (at + i) & (len - 1)
            } else {
                at + i
            };
            if let Some(slot) = self.memory.get_mut(at) {
                *slot = *byte;
            }
        }
    }

    /// `r.svFlags` of seat `seat`'s entity, zero before locate.
    fn seat_sv_flags(&self, seat: usize) -> i32 {
        let Some(located) = self.located else {
            return 0;
        };
        let at = located
            .entities
            .base
            .wrapping_add(seat.wrapping_mul(located.entities.stride))
            .wrapping_add(located.entities.fields.sv_flags);
        self.word(at)
    }

    fn clear_bot_mark(&mut self, seat: usize) {
        if let Some(entities) = self.entities() {
            let flags = entities.entity(seat).sv_flags();
            if flags & SVF_BOT != 0 {
                let layout = entities.layout();
                let at = layout.base + seat * layout.stride + layout.fields.sv_flags;
                self.set_word(at, flags & !SVF_BOT);
            }
        }
    }

    /// Posts one reliable command (`SV_AddServerCommand`): on
    /// overflow the pending list prints and the seat's drop is
    /// recorded in [`Core::overflow_drops`].
    fn post(&mut self, seat: usize, command: &[u8]) {
        if seat >= self.core.server.seats().len() {
            return;
        }
        match self.core.server.post_server_command(seat, command) {
            PostStep::Posted(_) => {}
            PostStep::Overflow { console, reason } => {
                for line in console {
                    self.line(line.text);
                }
                self.core.overflow_drops.push((seat, reason));
            }
        }
    }

    /// `SV_SendServerCommand(NULL, ...)`: the dedicated
    /// broadcast-print echo, then a post to every seat in order
    /// (sv_main.c:227).
    fn broadcast(&mut self, command: &[u8]) {
        if self.core.facts.dedicated && command.starts_with(b"print") {
            let mut line = b"broadcast: ".to_vec();
            for &byte in command.iter().take(1021) {
                if byte == b'\n' {
                    line.extend_from_slice(b"\\n");
                } else {
                    line.push(byte);
                }
            }
            line.push(b'\n');
            self.line(line);
        }
        for seat in 0..self.max_clients() {
            self.post(seat, command);
        }
    }

    /// Performs domain effects in C's order, as the host's own
    /// `perform` does outside a call. Console lines join the call's
    /// lines; a post overflow records its drop.
    fn perform(&mut self, effects: Vec<SeatEffect>) {
        for effect in effects {
            match effect {
                SeatEffect::Console(line) => self.line(line.text),
                SeatEffect::Reply { to, payload } => {
                    let mut framed = alloc::vec![0xff, 0xff, 0xff, 0xff];
                    framed.extend_from_slice(&payload);
                    let kind = match to.kind {
                        server::peer_kind::IP => AddressKind::Ip,
                        server::peer_kind::IP6 => AddressKind::Ip6,
                        _ => AddressKind::Loopback,
                    };
                    self.core.engine.send_packet(
                        &Address {
                            kind,
                            bytes: to.address,
                            port: to.port,
                            scope: to.scope,
                        },
                        &framed,
                    );
                }
                SeatEffect::Broadcast(command) => self.broadcast(&command),
                SeatEffect::ToSeat { seat, command } => self.post(seat, &command),
                SeatEffect::Heartbeat => {
                    self.core.server.clocks_mut().next_heartbeat = -9999999;
                }
                SeatEffect::FreeNetchanQueue { seat } => {
                    self.core.server.free_netchan_queue(seat);
                }
                SeatEffect::ResendConfigstrings { seat } => {
                    let hides = self.seat_sv_flags(seat) & SVF_NOSERVERINFO != 0;
                    for command in self.core.server.owed_configstring_commands(seat, hides) {
                        self.post(seat, &command);
                    }
                }
                SeatEffect::CloseDownload { handle, .. } => {
                    if let Some(handle) = handle {
                        self.core.engine.fs_close(FileHandle::new(handle));
                    }
                }
                SeatEffect::MessageAcked { seat, message, now } => {
                    self.core.server.note_message_acked(seat, message, now);
                }
                SeatEffect::BotFree { seat } => self.clear_bot_mark(seat),
                SeatEffect::SnapshotNow { .. }
                | SeatEffect::ClearUserinfo { .. }
                | SeatEffect::UsercmdObserved { .. } => {}
            }
        }
    }

    // The legacy mechanism the qagame adapter's re-entrant traps
    // build on (legacy.rs documents the set).

    /// `SV_DropClient` up to the game call. The adapter runs its
    /// nested `GAME_CLIENT_DISCONNECT`, then [`Scope::finish_drop`].
    pub fn begin_drop(&mut self, seat: Seat, reason: &[u8]) -> DropPlan {
        match self.core.server.begin_drop(seat.index(), reason) {
            DropStep::AlreadyZombie => DropPlan {
                seat,
                disconnect: false,
            },
            DropStep::AskGame { effects, .. } => {
                self.perform(effects);
                DropPlan {
                    seat,
                    disconnect: true,
                }
            }
        }
    }

    /// `SV_DropClient` after the game call: disconnect command, bot
    /// free, userinfo clear, zombie state.
    pub fn finish_drop(&mut self, seat: Seat, reason: &[u8]) {
        let effects = self.core.server.finish_drop(seat.index(), reason);
        self.perform(effects);
    }

    /// Seats the capability calls so far overflowed, with the drop
    /// reason, for the adapter to drop nested in C's order instead of
    /// after the entry point.
    pub fn take_overflow_drops(&mut self) -> Vec<(Seat, Vec<u8>)> {
        let drops = core::mem::take(&mut self.core.overflow_drops);
        drops
            .into_iter()
            .filter_map(|(seat, reason)| Some((seat_of(&self.core.server, seat)?, reason)))
            .collect()
    }

    /// `SV_ClientThink` up to the game call for a bot seat
    /// (`BOTLIB_USER_COMMAND`, sv_client.c:2084): the usercmd
    /// observer first (its fault may mutate the cmd), recorded
    /// unconditionally; true when the seat is active and the adapter
    /// runs its nested think.
    pub fn record_bot_usercmd(&mut self, seat: Seat, cmd: UserCmd) -> bool {
        let mut cmd = cmd;
        self.core
            .engine
            .harness_usercmd(seat.index(), false, &mut cmd);
        self.core.server.note_think(seat.index(), cmd);
        self.core.server.seats()[seat.index()].state == SeatState::Active
    }

    /// Whether a captured bot client command may consult the game
    /// (`SV_ExecuteClientCommand`'s gate, sv_client.c:1974).
    pub fn seat_may_command(&self, seat: usize) -> bool {
        let state = self.core.server.seats().get(seat).map(|slot| slot.state);
        matches!(state, Some(SeatState::Primed | SeatState::Active))
    }

    /// Replaces the argv the game reads (a captured bot command,
    /// tokenized as `SV_ExecuteClientCommand` tokenizes).
    pub fn set_argv(&mut self, argv: Vec<Vec<u8>>) {
        self.core.argv = argv;
    }

    /// `G_BOT_ALLOCATE_CLIENT`: first free seat, active at once, the
    /// entity's `s.number` written (sv_bot.c:44).
    pub fn allocate_bot_seat(&mut self) -> Option<Seat> {
        let now = self.core.server.clocks().server_time;
        match self.core.server.allocate_bot(now) {
            Some(seat) if seat < self.max_clients() => {
                if let Some(mut entities) = self.entities() {
                    entities.entity_mut(seat).set_number(seat as i32);
                }
                seat_of(&self.core.server, seat)
            }
            _ => None,
        }
    }

    /// `G_BOT_FREE_CLIENT`.
    pub fn free_bot_seat(&mut self, seat: Seat) {
        self.core.server.free_bot_client(seat.index());
        self.clear_bot_mark(seat.index());
    }

    /// Console text with its stock exec position. Every position
    /// queues at the end today, run after the entry point: C runs
    /// `EXEC_NOW` at once inside the trap and puts `EXEC_INSERT`
    /// first; the one-entry delay is the recorded quirk the corpus
    /// pins (vstr nextmap), so only this legacy set could change it.
    pub fn queue_console(&mut self, when: ExecWhen, text: &[u8]) {
        let _ = when;
        if !text.is_empty() {
            self.core.commands.push(text.to_vec());
        }
    }

    /// A `BOTLIB_*` trap, whole, to the botlib service over the world
    /// view. Setup, shutdown and load-map route to their lifecycle
    /// services, as the C cases call `SV_BotLibSetup`,
    /// `SV_BotLibShutdown` and `BotLibLoadMap` by name
    /// (sv_game.c:445-457).
    pub fn botlib(&mut self, trap: &Trap) -> BotTrapAnswer {
        let Core {
            server,
            engine,
            space,
            scratch,
            facts,
            lines,
            ..
        } = &mut *self.core;
        let mut world = WorldView {
            server,
            space: space.as_mut(),
            scratch,
            rules: facts.rules,
            trig: facts.trig,
            no_areas: facts.no_areas,
            located: self.located,
            guest: self.memory,
            console_lines: lines,
        };
        match trap.number {
            200 => {
                engine.set_bot_seed(facts.harness_seed);
                engine.bot_setup(&mut world)
            }
            201 => engine.bot_shutdown(&mut world),
            206 => {
                let name = world.guest_string(trap.arg(1) as u32);
                engine.bot_load_map(&mut world, &name)
            }
            _ => engine.bot_trap(&mut world, trap),
        }
    }

    /// `BOTLIB_GET_SNAPSHOT_ENTITY`: the bot seat's `sequence`th
    /// entity in its current frame (sv_bot.c:629), or -1.
    pub fn snapshot_entity(&mut self, seat: Seat, sequence: i32) -> i32 {
        let slot = &self.core.server.seats()[seat.index()];
        let frame = slot.snapshot.ring.frame(slot.netchan.outgoing_sequence);
        if sequence < 0 || sequence >= frame.entities.count {
            return -1;
        }
        let ring = self.core.server.entity_ring();
        if ring.states.is_empty() {
            return -1;
        }
        let index = (frame.entities.first + sequence).rem_euclid(ring.states.len() as i32);
        ring.states[index as usize][0].as_i32()
    }

    /// `BOTLIB_GET_CONSOLE_MESSAGE` (sv_bot.c:571): the packet stamp
    /// moves before the check; the next unacknowledged reliable
    /// command's text, or `None`.
    pub fn console_message(&mut self, seat: Seat) -> Option<Vec<u8>> {
        let now = self.core.server.clocks().server_time;
        let slot = &mut self.core.server.seats_mut()[seat.index()];
        slot.timing.last_packet_at = now;
        if slot.reliable.acknowledge == slot.reliable.sequence {
            return None;
        }
        slot.reliable.acknowledge += 1;
        let acknowledge = slot.reliable.acknowledge;
        let text = self
            .core
            .server
            .outbox()
            .read(seat.index(), acknowledge)
            .to_vec();
        (!text.is_empty()).then_some(text)
    }

    fn settle(&mut self, overflows: u32) {
        for _ in 0..overflows {
            self.line(b"SV_AreaEntities: MAXCOUNT\n".to_vec());
        }
    }
}

fn trace_result(trace: Trace) -> TraceResult {
    TraceResult {
        all_solid: trace.all_solid,
        start_solid: trace.start_solid,
        fraction: trace.fraction,
        end_pos: trace.end_pos.0,
        plane: Plane {
            normal: trace.plane.normal.0,
            dist: trace.plane.dist,
            kind: trace.plane.plane_type,
            signbits: trace.plane.sign_mask,
        },
        surface_flags: trace.surface_flags,
        contents: trace.contents,
        entity: HitEntity::from_word(trace.entity_num),
    }
}

fn out_of_range(what: &str, raw: usize) -> GameFault {
    GameFault::Drop(format!("{what} {raw} out of range"))
}

impl World for Scope<'_> {
    fn set_entity_count(&mut self, count: u32) -> Result<(), GameFault> {
        let Some(located) = self.located.as_mut() else {
            return Err(out_of_range("entity count", count as usize));
        };
        if count as usize > located.entities.count {
            return Err(out_of_range("entity count", count as usize));
        }
        located.entities.count = count as usize;
        Ok(())
    }

    fn set_entity(&mut self, num: EntityNum, entity: &Entity) -> Result<(), GameFault> {
        let located = self
            .located
            .filter(|located| num.index() < located.entities.count)
            .ok_or_else(|| out_of_range("entity", num.index()))?;
        let at = located.entities.base + num.index() * located.entities.stride;
        let bytes = self
            .memory
            .get_mut(at..)
            .ok_or_else(|| out_of_range("entity", num.index()))?;
        write_entity(bytes, &located.entities.fields, entity);
        Ok(())
    }

    fn set_player(&mut self, seat: Seat, state: &PlayerWords) -> Result<(), GameFault> {
        let located = self
            .located
            .filter(|located| seat.index() < located.players.count)
            .ok_or_else(|| out_of_range("seat", seat.index()))?;
        let at = located.players.base + seat.index() * located.players.stride;
        let bytes = self
            .memory
            .get_mut(at..at + PLAYER_STATE_BYTES)
            .ok_or_else(|| out_of_range("seat", seat.index()))?;
        for (i, word) in state.words().iter().enumerate() {
            bytes[i * 4..i * 4 + 4].copy_from_slice(&word.as_i32().to_le_bytes());
        }
        Ok(())
    }

    fn link(&mut self, num: EntityNum) -> Result<(), GameFault> {
        let number = num.index();
        if let (Some(located), Some(space)) = (self.located, self.core.space.as_ref()) {
            let mut entities = GuestEntities::new(self.memory, located.entities);
            let report = self.core.server.link_entity(&mut entities, space, number);
            if self.core.facts.loading {
                let absmin = entities.entity(number).absmin();
                for _ in 0..report.crowded {
                    self.core.lines.push(
                        format!(
                            "Object {number} touching 3 areas at {:.6} {:.6} {:.6}\n",
                            absmin[0], absmin[1], absmin[2]
                        )
                        .into_bytes(),
                    );
                }
            }
        }
        Ok(())
    }

    fn unlink(&mut self, num: EntityNum) -> Result<(), GameFault> {
        if let (Some(located), Some(_)) = (self.located, self.core.space.as_ref()) {
            let mut entities = GuestEntities::new(self.memory, located.entities);
            self.core.server.unlink_entity(&mut entities, num.index());
        }
        Ok(())
    }

    fn set_brush_model(&mut self, num: EntityNum, name: &[u8]) -> Result<(Vec3, Vec3), GameFault> {
        // SV_SetBrushModel (sv_game.c:112): modelindex from "*N",
        // bounds from the submodel, bmodel set, contents -1, then
        // link. An N the map lacks is CM_InlineModel's drop
        // (cm_load.c:704), before anything is written.
        if name.first() != Some(&b'*') {
            return Err(GameFault::Drop(format!(
                "SV_SetBrushModel: {} isn't a brush model",
                String::from_utf8_lossy(name)
            )));
        }
        let index: i32 = String::from_utf8_lossy(&name[1..])
            .trim()
            .parse()
            .unwrap_or(0);
        let bad = || GameFault::Drop(String::from("CM_InlineModel: bad number"));
        let space = self.core.space.as_ref().ok_or_else(bad)?;
        let bounds = space
            .submodel_handle(index)
            .ok()
            .and_then(|handle| space.bounds_of(handle).ok())
            .ok_or_else(bad)?;
        let number = num.index();
        if let Some(located) = self.located {
            let fields = located.entities.fields;
            let base = located.entities.base + number * located.entities.stride;
            self.set_word(base + fields.modelindex, index);
            for i in 0..3 {
                self.set_word(
                    base + fields.mins + 4 * i,
                    bounds.mins.0[i].to_bits() as i32,
                );
                self.set_word(
                    base + fields.maxs + 4 * i,
                    bounds.maxs.0[i].to_bits() as i32,
                );
            }
            self.set_word(base + fields.bmodel, 1);
            self.set_word(base + fields.contents, -1);
            let space = self.core.space.as_ref().expect("checked above");
            let mut entities = GuestEntities::new(self.memory, located.entities);
            self.core.server.link_entity(&mut entities, space, number);
        }
        Ok((bounds.mins.0, bounds.maxs.0))
    }

    fn entities_in_box(&mut self, mins: Vec3, maxs: Vec3, limit: usize) -> Vec<EntityNum> {
        let query = Bounds { mins, maxs };
        let mut found = Found::default();
        if let Some(located) = self.located {
            let entities = GuestEntities::new(self.memory, located.entities);
            self.core
                .server
                .area_entities(&entities, &query, limit, &mut found);
        }
        self.settle(found.overflows);
        found
            .numbers
            .iter()
            .filter_map(|number| EntityNum::new(i32::from(*number), u32::MAX))
            .collect()
    }

    fn trace(&mut self, request: &TraceRequest) -> Result<TraceResult, GameFault> {
        // NULL mins/maxs are the origin in C (`SV_Trace`,
        // sv_world.c:746); the adapter decodes them to zero.
        let sweep = Sweep {
            start: ClipVec3(request.start),
            end: ClipVec3(request.end),
            bounds: ClipBounds {
                mins: ClipVec3(request.mins),
                maxs: ClipVec3(request.maxs),
            },
            mask: request.content_mask,
            capsule: request.capsule,
        };
        let Some(located) = self.located else {
            return Ok(trace_result(clear_miss(request.end)));
        };
        let Core {
            server,
            space,
            scratch,
            facts,
            lines,
            ..
        } = &mut *self.core;
        let Some(space) = space.as_mut() else {
            return Ok(trace_result(clear_miss(request.end)));
        };
        let entities = GuestEntities::new(self.memory, located.entities);
        let mut collision = Collision {
            space,
            scratch,
            rules: facts.rules,
            trig: &facts.trig,
        };
        let mut found = Found::default();
        let probe = server
            .trace(
                &entities,
                &mut collision,
                sweep,
                request.pass_entity,
                &mut found,
            )
            .map_err(|error| game_fault(world_fault(error)))?;
        for _ in 0..probe.tally.overflows {
            lines.push(b"SV_AreaEntities: MAXCOUNT\n".to_vec());
        }
        Ok(trace_result(probe.value))
    }

    fn point_contents(&mut self, point: Vec3, pass_entity: i32) -> Result<i32, GameFault> {
        let Some(located) = self.located else {
            return Ok(0);
        };
        let Core {
            server,
            space,
            scratch,
            facts,
            lines,
            ..
        } = &mut *self.core;
        let Some(space) = space.as_mut() else {
            return Ok(0);
        };
        let entities = GuestEntities::new(self.memory, located.entities);
        let mut collision = Collision {
            space,
            scratch,
            rules: facts.rules,
            trig: &facts.trig,
        };
        let mut found = Found::default();
        let probe = server
            .point_contents(
                &entities,
                &mut collision,
                ClipVec3(point),
                pass_entity,
                &mut found,
            )
            .map_err(|error| game_fault(world_fault(error)))?;
        for _ in 0..probe.tally.overflows {
            lines.push(b"SV_AreaEntities: MAXCOUNT\n".to_vec());
        }
        Ok(probe.value)
    }

    fn entity_contact(
        &mut self,
        mins: Vec3,
        maxs: Vec3,
        num: EntityNum,
        capsule: bool,
    ) -> Result<bool, GameFault> {
        // SV_EntityContact (sv_game.c:228): a zero-move sweep of
        // the box against the entity alone; startsolid answers.
        let Some(located) = self.located else {
            return Ok(false);
        };
        let Core {
            server,
            space,
            scratch,
            facts,
            ..
        } = &mut *self.core;
        let Some(space) = space.as_mut() else {
            return Ok(false);
        };
        let entities = GuestEntities::new(self.memory, located.entities);
        let mut collision = Collision {
            space,
            scratch,
            rules: facts.rules,
            trig: &facts.trig,
        };
        let sweep = Sweep {
            start: ClipVec3([0.0; 3]),
            end: ClipVec3([0.0; 3]),
            bounds: ClipBounds {
                mins: ClipVec3(mins),
                maxs: ClipVec3(maxs),
            },
            mask: -1,
            capsule,
        };
        server
            .clip_to_entity(&entities, &mut collision, sweep, num.index() as i32)
            .map(|probe| probe.value.start_solid)
            .map_err(|error| game_fault(world_fault(error)))
    }

    fn in_pvs(&mut self, a: Vec3, b: Vec3, ignore_portals: bool) -> Result<bool, GameFault> {
        let Some(space) = self.core.space.as_ref() else {
            return Ok(true);
        };
        let glance = if ignore_portals {
            self.core
                .server
                .in_pvs_ignore_portals(space, ClipVec3(a), ClipVec3(b))
        } else {
            self.core
                .server
                .in_pvs(space, ClipVec3(a), ClipVec3(b), self.core.facts.no_areas)
        }
        .map_err(|error| game_fault(world_fault(error)))?;
        Ok(glance.seen)
    }

    fn set_area_portal(&mut self, num: EntityNum, open: bool) -> Result<(), GameFault> {
        let areas = self
            .core
            .server
            .entities()
            .get(num.index())
            .map(|data| data.areas)
            .unwrap_or([-1, -1]);
        if areas[1] != -1
            && let Some(space) = self.core.space.as_mut()
        {
            let _ = space.set_area_portal(areas[0], areas[1], open);
        }
        Ok(())
    }

    fn areas_connected(&mut self, a: i32, b: i32) -> bool {
        match self.core.space.as_ref() {
            Some(space) => space
                .are_areas_joined(a, b, self.core.facts.no_areas)
                .unwrap_or(false),
            None => true,
        }
    }

    fn map_entities(&self) -> &[u8] {
        &self.core.map_entities
    }
}

impl Net for Scope<'_> {
    fn set_configstring(&mut self, index: u32, text: &[u8]) -> Result<(), GameFault> {
        let bad = || GameFault::Drop(format!("SV_SetConfigstring: bad index {}", index as i32));
        if index as usize >= server::ENTRIES {
            return Err(bad());
        }
        let readers: Vec<BulletinReader> = (0..self.max_clients())
            .map(|seat| BulletinReader {
                standing: match self.core.server.seats()[seat].state {
                    SeatState::Primed => Standing::Loading,
                    SeatState::Active => Standing::Present,
                    _ => Standing::Away,
                },
                hides_server_info: self.seat_sv_flags(seat) & SVF_NOSERVERINFO != 0,
            })
            .collect();
        let live = self.core.facts.live;
        let tell = self
            .core
            .server
            .bulletin_mut()
            .post(index as usize, text, live, &readers)
            .map_err(|_| bad())?;
        if let Some(tell) = tell {
            let lines: Vec<Vec<u8>> = self
                .core
                .server
                .bulletin()
                .notices(index as usize)
                .map(|notices| notices.map(|notice| notice.line()).collect())
                .unwrap_or_default();
            for seat in 0..self.max_clients() {
                if tell >> seat & 1 == 1 {
                    for line in &lines {
                        self.post(seat, line);
                    }
                }
            }
        }
        Ok(())
    }

    fn configstring(&self, index: u32) -> Result<&[u8], GameFault> {
        if index as usize >= server::ENTRIES {
            return Err(GameFault::Drop(format!(
                "SV_GetConfigstring: bad index {}",
                index as i32
            )));
        }
        Ok(self
            .core
            .server
            .bulletin()
            .entry(index as usize)
            .unwrap_or(&[]))
    }

    fn send_command(&mut self, to: Audience, text: &[u8]) -> Result<(), GameFault> {
        // `SV_SendServerCommand` drops overlong text whole
        // (sv_main.c:241).
        if text.len() > 1022 {
            return Ok(());
        }
        match to {
            Audience::All => self.broadcast(text),
            Audience::Seat(seat) => {
                if seat.index() < self.max_clients() {
                    self.post(seat.index(), text);
                }
            }
        }
        Ok(())
    }

    fn usercmd(&self, seat: Seat) -> UserCmd {
        self.core
            .server
            .seats()
            .get(seat.index())
            .map(|slot| slot.last_usercmd)
            .unwrap_or_default()
    }

    fn userinfo(&self, seat: Seat) -> &[u8] {
        self.core
            .server
            .seats()
            .get(seat.index())
            .map(|slot| slot.userinfo.as_slice())
            .unwrap_or(&[])
    }

    fn set_userinfo(&mut self, seat: Seat, text: &[u8]) -> Result<(), GameFault> {
        // `Q_strncpyz` into MAX_INFO_STRING, name from the value as
        // passed, cut to MAX_NAME_LENGTH (sv_init.c:290).
        let name = netcode::info::value(text, b"name");
        let name = name[..name.len().min(NAME_LIMIT)].to_vec();
        let slot = self
            .core
            .server
            .seats_mut()
            .get_mut(seat.index())
            .ok_or_else(|| {
                GameFault::Drop(format!("SV_SetUserinfo: bad index {}", seat.index()))
            })?;
        slot.userinfo = text[..text.len().min(1023)].to_vec();
        slot.name = name;
        Ok(())
    }
}

impl Cvars for Scope<'_> {
    fn register(
        &mut self,
        name: &[u8],
        default: &[u8],
        flags: CvarFlags,
    ) -> Result<CvarHandle, GameFault> {
        let (cvars, out) = self.core.console.cvars_and_out();
        let handle = cvars
            .register(name, default, flags.0 as u32, out)
            .map_err(game_fault)?;
        self.drain_console();
        Ok(CvarHandle(handle as u32))
    }

    fn read(&self, handle: CvarHandle) -> Result<Option<CvarRead<'_>>, GameFault> {
        let cvars = &self.core.console.cvars;
        let slot = handle.0 as usize;
        if slot >= cvars.slots_used() {
            return Err(GameFault::Drop(format!(
                "Cvar_Update: handle {} out of range",
                handle.0 as i32
            )));
        }
        Ok(cvars.slot(slot).map(|cvar| CvarRead {
            modification_count: cvar.modification_count,
            value: cvar.value,
            integer: cvar.integer,
            string: &cvar.string,
        }))
    }

    fn set(&mut self, name: &[u8], value: Option<&[u8]>) -> Result<(), GameFault> {
        let (cvars, out) = self.core.console.cvars_and_out();
        let result = cvars.set_safe(name, value, out);
        self.drain_console();
        result.map_err(game_fault)
    }

    fn integer(&self, name: &[u8]) -> i32 {
        self.core.console.cvars.integer(name)
    }

    fn value(&self, name: &[u8]) -> f32 {
        self.core.console.cvars.value(name)
    }

    fn reset(&mut self, name: &[u8]) {
        let (cvars, out) = self.core.console.cvars_and_out();
        if let Some(reset) = cvars.by_name(name).map(|cvar| cvar.reset.clone()) {
            cvars.set(name, Some(&reset), true, out);
        }
        self.drain_console();
    }

    fn info(&self, flags: CvarFlags) -> Vec<u8> {
        let mut out = crate::output::Output::default();
        self.core
            .console
            .cvars
            .info_string(flags.0 as u32, false, &mut out)
    }

    fn string(&self, name: &[u8]) -> Option<&[u8]> {
        self.core
            .console
            .cvars
            .by_name(name)
            .map(|cvar| cvar.string.as_slice())
    }

    fn serverinfo(&self) -> Vec<u8> {
        // The info string the host read at entry
        // (`TrapFacts::serverinfo`), as the trap answered it.
        self.core.facts.serverinfo.clone()
    }
}

impl Commands for Scope<'_> {
    fn argc(&self) -> usize {
        self.core.argv.len()
    }

    fn argv(&self, n: usize) -> &[u8] {
        self.core.argv.get(n).map(Vec::as_slice).unwrap_or(&[])
    }

    fn queue(&mut self, text: &[u8]) {
        if !text.is_empty() {
            self.core.commands.push(text.to_vec());
        }
    }
}

impl Vfs for Scope<'_> {
    fn read(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        // Through the same open/read/close the host's own reads
        // use, so the services' handle numbering (guest-visible
        // through the file traps) advances as it did.
        let engine = &mut self.core.engine;
        let (file, len) = engine.fs_open_read(path)?;
        let mut bytes = alloc::vec![0u8; len];
        let read = engine.fs_read(file, &mut bytes);
        bytes.truncate(read.max(0) as usize);
        engine.fs_close(file);
        Some(bytes)
    }

    fn list(&mut self, dir: &[u8], extension: &[u8]) -> Vec<Vec<u8>> {
        self.core.engine.fs_file_list(dir, extension)
    }
}

impl Clock for Scope<'_> {
    fn milliseconds(&mut self) -> i32 {
        self.core.engine.milliseconds()
    }

    fn real_time(&mut self) -> RealTime {
        let facts = &self.core.facts;
        let f = facts.real_time_fields;
        RealTime {
            seconds: facts.real_time,
            sec: f[0],
            min: f[1],
            hour: f[2],
            mday: f[3],
            mon: f[4],
            year: f[5],
            wday: f[6],
            yday: f[7],
            isdst: f[8],
        }
    }
}

impl Log for Scope<'_> {
    fn print(&mut self, text: &[u8]) {
        self.line(text.to_vec());
    }
}

impl ServerCapabilities for Scope<'_> {
    fn world(&mut self) -> &mut dyn World {
        self
    }
    fn net(&mut self) -> &mut dyn Net {
        self
    }
    fn cvars(&mut self) -> &mut dyn Cvars {
        self
    }
    fn commands(&mut self) -> &mut dyn Commands {
        self
    }
    fn vfs(&mut self) -> &mut dyn Vfs {
        self
    }
    fn clock(&mut self) -> &mut dyn Clock {
        self
    }
    fn log(&mut self) -> &mut dyn Log {
        self
    }
}

// ServerState's own capabilities: the scope over the store, except
// the three calls that shape the store itself.

impl ServerCapabilities for ServerState {
    fn world(&mut self) -> &mut dyn World {
        self
    }
    fn net(&mut self) -> &mut dyn Net {
        self
    }
    fn cvars(&mut self) -> &mut dyn Cvars {
        self
    }
    fn commands(&mut self) -> &mut dyn Commands {
        self
    }
    fn vfs(&mut self) -> &mut dyn Vfs {
        self
    }
    fn clock(&mut self) -> &mut dyn Clock {
        self
    }
    fn log(&mut self) -> &mut dyn Log {
        self
    }
    #[cfg(feature = "legacy-qvm")]
    fn legacy(&mut self) -> Option<&mut dyn Any> {
        Some(self)
    }
    #[cfg(not(feature = "legacy-qvm"))]
    fn legacy(&mut self) -> Option<&mut dyn Any> {
        None
    }
}

impl World for ServerState {
    fn set_entity_count(&mut self, count: u32) -> Result<(), GameFault> {
        if count as usize > abi::DEFAULT_ENTITY_CAPACITY as usize {
            return Err(out_of_range("entity count", count as usize));
        }
        let seats = self.core.server.seats().len();
        self.store.reshape(count as usize, seats);
        Ok(())
    }
    fn set_entity(&mut self, num: EntityNum, entity: &Entity) -> Result<(), GameFault> {
        self.scope().set_entity(num, entity)
    }
    fn set_player(&mut self, seat: Seat, state: &PlayerWords) -> Result<(), GameFault> {
        let seats = self.core.server.seats().len();
        if self
            .store
            .view
            .is_none_or(|view| view.players.count < seats)
        {
            let count = self.entity_count() as usize;
            self.store.reshape(count, seats);
        }
        self.scope().set_player(seat, state)
    }
    fn link(&mut self, num: EntityNum) -> Result<(), GameFault> {
        self.scope().link(num)
    }
    fn unlink(&mut self, num: EntityNum) -> Result<(), GameFault> {
        self.scope().unlink(num)
    }
    fn set_brush_model(&mut self, num: EntityNum, name: &[u8]) -> Result<(Vec3, Vec3), GameFault> {
        self.scope().set_brush_model(num, name)
    }
    fn entities_in_box(&mut self, mins: Vec3, maxs: Vec3, limit: usize) -> Vec<EntityNum> {
        self.scope().entities_in_box(mins, maxs, limit)
    }
    fn trace(&mut self, request: &TraceRequest) -> Result<TraceResult, GameFault> {
        self.scope().trace(request)
    }
    fn point_contents(&mut self, point: Vec3, pass_entity: i32) -> Result<i32, GameFault> {
        self.scope().point_contents(point, pass_entity)
    }
    fn entity_contact(
        &mut self,
        mins: Vec3,
        maxs: Vec3,
        num: EntityNum,
        capsule: bool,
    ) -> Result<bool, GameFault> {
        self.scope().entity_contact(mins, maxs, num, capsule)
    }
    fn in_pvs(&mut self, a: Vec3, b: Vec3, ignore_portals: bool) -> Result<bool, GameFault> {
        self.scope().in_pvs(a, b, ignore_portals)
    }
    fn set_area_portal(&mut self, num: EntityNum, open: bool) -> Result<(), GameFault> {
        self.scope().set_area_portal(num, open)
    }
    fn areas_connected(&mut self, a: i32, b: i32) -> bool {
        self.scope().areas_connected(a, b)
    }
    fn map_entities(&self) -> &[u8] {
        &self.core.map_entities
    }
}

impl Net for ServerState {
    fn set_configstring(&mut self, index: u32, text: &[u8]) -> Result<(), GameFault> {
        self.scope().set_configstring(index, text)
    }
    fn configstring(&self, index: u32) -> Result<&[u8], GameFault> {
        if index as usize >= server::ENTRIES {
            return Err(GameFault::Drop(format!(
                "SV_GetConfigstring: bad index {}",
                index as i32
            )));
        }
        Ok(self
            .core
            .server
            .bulletin()
            .entry(index as usize)
            .unwrap_or(&[]))
    }
    fn send_command(&mut self, to: Audience, text: &[u8]) -> Result<(), GameFault> {
        self.scope().send_command(to, text)
    }
    fn usercmd(&self, seat: Seat) -> UserCmd {
        self.core
            .server
            .seats()
            .get(seat.index())
            .map(|slot| slot.last_usercmd)
            .unwrap_or_default()
    }
    fn userinfo(&self, seat: Seat) -> &[u8] {
        self.core
            .server
            .seats()
            .get(seat.index())
            .map(|slot| slot.userinfo.as_slice())
            .unwrap_or(&[])
    }
    fn set_userinfo(&mut self, seat: Seat, text: &[u8]) -> Result<(), GameFault> {
        self.scope().set_userinfo(seat, text)
    }
}

impl Cvars for ServerState {
    fn register(
        &mut self,
        name: &[u8],
        default: &[u8],
        flags: CvarFlags,
    ) -> Result<CvarHandle, GameFault> {
        self.scope().register(name, default, flags)
    }
    fn read(&self, handle: CvarHandle) -> Result<Option<CvarRead<'_>>, GameFault> {
        let cvars = &self.core.console.cvars;
        let slot = handle.0 as usize;
        if slot >= cvars.slots_used() {
            return Err(GameFault::Drop(format!(
                "Cvar_Update: handle {} out of range",
                handle.0 as i32
            )));
        }
        Ok(cvars.slot(slot).map(|cvar| CvarRead {
            modification_count: cvar.modification_count,
            value: cvar.value,
            integer: cvar.integer,
            string: &cvar.string,
        }))
    }
    fn set(&mut self, name: &[u8], value: Option<&[u8]>) -> Result<(), GameFault> {
        self.scope().set(name, value)
    }
    fn integer(&self, name: &[u8]) -> i32 {
        self.core.console.cvars.integer(name)
    }
    fn value(&self, name: &[u8]) -> f32 {
        self.core.console.cvars.value(name)
    }
    fn reset(&mut self, name: &[u8]) {
        self.scope().reset(name)
    }
    fn info(&self, flags: CvarFlags) -> Vec<u8> {
        let mut out = crate::output::Output::default();
        self.core
            .console
            .cvars
            .info_string(flags.0 as u32, false, &mut out)
    }
    fn string(&self, name: &[u8]) -> Option<&[u8]> {
        self.core
            .console
            .cvars
            .by_name(name)
            .map(|cvar| cvar.string.as_slice())
    }
    fn serverinfo(&self) -> Vec<u8> {
        self.core.facts.serverinfo.clone()
    }
}

impl Commands for ServerState {
    fn argc(&self) -> usize {
        self.core.argv.len()
    }
    fn argv(&self, n: usize) -> &[u8] {
        self.core.argv.get(n).map(Vec::as_slice).unwrap_or(&[])
    }
    fn queue(&mut self, text: &[u8]) {
        self.scope().queue(text)
    }
}

impl Vfs for ServerState {
    fn read(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        Vfs::read(&mut self.scope(), path)
    }
    fn list(&mut self, dir: &[u8], extension: &[u8]) -> Vec<Vec<u8>> {
        self.scope().list(dir, extension)
    }
}

impl Clock for ServerState {
    fn milliseconds(&mut self) -> i32 {
        self.core.engine.milliseconds()
    }
    fn real_time(&mut self) -> RealTime {
        self.scope().real_time()
    }
}

impl Log for ServerState {
    fn print(&mut self, text: &[u8]) {
        if !text.is_empty() {
            self.core.lines.push(text.to_vec());
        }
    }
}
