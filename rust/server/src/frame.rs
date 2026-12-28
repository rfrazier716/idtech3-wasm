//! Snapshots, rate, schedule, liveness, and the frame body
//! (M3.6, filled in two commits against the scaffold shape:
//! snapshot build/compose/rate/send-round, then
//! frame/schedule/pings/timeouts).
//!
//! Composition, as the stock server keeps it (`sv_snapshot.c`
//! product arm and `SV_Frame`/`SV_RateMsec`/`SV_CalcPings`/
//! `SV_CheckTimeouts` in `sv_main.c` are the reference; the
//! `IDT3_C_REPORT`/`IDT3_C_SNAPSHOT`/`IDT3_C_PACING`/
//! `IDT3_C_SCHEDULE`/`IDT3_C_LIVENESS` arms are reference only):
//!
//! - the decision modules already own the judgments: `sight`
//!   picks entities, `report` writes the snapshot body and
//!   chooses the delta basis, `pacing` decides whose turn it is
//!   and how long a line waits, `schedule` cuts time into ticks
//!   and names what holds them back, `liveness` shows the ping
//!   and judges silence. This module is the composition those
//!   pieces were waiting for, over the state in
//!   [`Server`](crate::Server): per-seat retained frames, the
//!   shared entity-state ring they point into, and the clocks.
//! - a snapshot message is, in C's order: the
//!   `lastClientCommand` long, the unacknowledged reliable
//!   server commands ([`Server::write_server_commands`]), the
//!   snapshot body (`report::write`), the queued voice packets
//!   ([`Server::write_voice`]), and nothing else; the wrapper
//!   appends `svc_EOF` at transmit. Overflow clears the whole
//!   message and warns, as C does.
//! - every transmit goes through the M3.4 wrapper
//!   ([`Server::prepare_transmit`]/[`Server::next_transmit`]);
//!   the outgoing-sequence mirror is exact only under that rule.
//! - the domain never calls the game or the engine. The frame
//!   is split so the host interleaves game calls between domain
//!   phases exactly where C did: [`Server::begin_frame`], then
//!   per tick [`Server::tick_clocks`] and `GAME_RUN_FRAME`,
//!   then [`Server::finish_frame`]. Seats and entities are
//!   named by index; no reference is held across a game call.

use alloc::vec::Vec;

use collision::{Space, Vec3};
use game_api::WorldEntities;

use crate::bulletin::{Reader as BulletinReader, Standing};
use crate::challenges::{Peer, kind as peer_kind};
use crate::liveness::{self, Occupant, Round, Seat as SilenceSeat, Silence, Verdict};
use crate::lobby::Line;
use crate::pacing::{Client as PaceClient, Line as PaceLine, Turn};
use crate::report::{self, Basis, Client as ReportClient, Frame as ReportFrame, Header, Span};
use crate::schedule::{self, Clocks as ScheduleClocks, Hold, Pace, Tick};
use crate::server::{SeatEffect, SeatOccupant, SeatState, Server};
use crate::sight::{Audience, Entity as SightEntity, Picker, Portal, Refusal, Viewer};
use crate::wire::Outgoing;

/// `SVF_NOCLIENT` (g_public.h:32): never sent to anyone.
const SVF_NOCLIENT: i32 = 0x0000_0001;
/// `SVF_CLIENTMASK` (g_public.h:36): sent to the clients
/// whose bit `singleClient` sets.
const SVF_CLIENTMASK: i32 = 0x0000_0002;
/// `SVF_BROADCAST` (g_public.h:39): sent to everyone the
/// audience admits, wherever they are.
const SVF_BROADCAST: i32 = 0x0000_0020;
/// `SVF_PORTAL` (g_public.h:40): a second view from
/// `s.origin2` merges into the snapshot.
const SVF_PORTAL: i32 = 0x0000_0040;
/// `SVF_SINGLECLIENT` (g_public.h:43): only the client
/// `singleClient` names.
const SVF_SINGLECLIENT: i32 = 0x0000_0100;
/// `SVF_NOTSINGLECLIENT` (g_public.h:48): everyone but the
/// client `singleClient` names.
const SVF_NOTSINGLECLIENT: i32 = 0x0000_0800;

/// The baseline an entity with no recorded one deltas
/// against: the null state, as a fresh `svEntity_t` holds.
pub(crate) const NO_BASELINE: abi::EntityState = [abi::Word::from_u32(0); 52];

fn console(developer: bool, text: Vec<u8>) -> SeatEffect {
    SeatEffect::Console(Line { developer, text })
}

/// `name` followed by `tail`, the shape of C's per-client
/// snapshot prints.
fn named(name: &[u8], tail: &[u8]) -> Vec<u8> {
    let mut text = Vec::with_capacity(name.len() + tail.len());
    text.extend_from_slice(name);
    text.extend_from_slice(tail);
    text
}

/// Entities one snapshot may hold (`MAX_SNAPSHOT_ENTITIES`,
/// qcommon.h). Picks past the limit are silently dropped in
/// traversal order (`sight::Picker` keeps that rule).
pub const MAX_SNAPSHOT_ENTITIES: usize = 256;

/// Area-mask bytes a retained frame keeps
/// (`MAX_MAP_AREA_BYTES`); `report` sends at most this many.
pub const AREA_BYTES: usize = 32;

/// The shared entity world one snapshot or frame reads, erased
/// behind [`WorldEntities`], plus the collision world borrowed
/// for the call. Both the QVM guest view (`GuestEntities` with
/// players named via `with_players`) and a native game's
/// `NativeWorld` sit behind the same trait, so snapshot build
/// and ping calculation never depend on QVM memory layout.
pub struct SnapshotWorld<'a> {
    pub world: &'a mut dyn WorldEntities,
    pub space: &'a Space,
}

/// Plain values rate metering is judged with. Never cvar
/// pointers; the host reads the console once per entry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RateFacts {
    /// `sv_maxRate`; 0 is no limit. A nonzero value under 1000
    /// is corrected to 1000 in the console as C corrects it;
    /// the correction rides back in [`RateWait`].
    pub max_rate: i32,
    /// `sv_minRate`; 0 is no limit, corrected like `max_rate`.
    pub min_rate: i32,
    /// `com_timescale`.
    pub timescale: f32,
    /// `sv_lanForceRate != 0`: LAN seats are unmetered.
    pub lan_force_rate: bool,
}

/// Plain values one snapshot round is judged with.
#[derive(Clone, Copy, Debug)]
pub struct SnapshotFacts<'a> {
    /// `Sys_Milliseconds` at entry: rate waits are reckoned
    /// from it against the seat's last-sent stamp. Server time
    /// itself lives in the domain clocks.
    pub now_ms: i32,
    /// `sv_padPackets`: empty commands appended to the
    /// snapshot body for rate testing.
    pub pad_packets: i32,
    /// `svs.snapFlagServerBit`: flipped on every map change,
    /// carried in the snapshot flags byte.
    pub server_flags: u32,
    /// `cm_noAreas != 0`: doors do not block snapshot sight.
    pub no_areas: bool,
    /// The game is running (`sv.state == SS_GAME`). Before
    /// that, entity choice is skipped and the area mask is all
    /// ones, as C leaves it for an error-shutdown message.
    pub game_running: bool,
    pub rate: RateFacts,
    /// Per seat, `Sys_IsLANAddress` of its peer, host-computed
    /// (E7: the domain never spells or classifies addresses).
    /// Seats past the end read as not LAN; a bot seat's entry
    /// is never read.
    pub lan: &'a [bool],
}

/// Why a snapshot could not be built or written. Each arm is a
/// C raise, returned as a value for the host to raise after
/// unwinding (`RaiseDrop`, or `RaiseFatal` for the ring wrap).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotFault {
    /// `ps.clientNum` outside the entity capacity
    /// (`SV_SvEntityForGentity: bad gEnt`, ERR_DROP).
    BadClientNum(i32),
    /// A client-mask entity met a client numbered 32 or more
    /// (`SVF_CLIENTMASK: clientNum >= 32`, ERR_DROP).
    MaskedClientOver31,
    /// An entity names an area the map does not have
    /// (`area >= cm.numAreas`, ERR_DROP).
    AreaOutOfRange,
    /// The eye is in no leaf of the map
    /// (`CM_LeafArea: bad number`, ERR_DROP).
    BadLeaf,
    /// An entity number that cannot go on the wire
    /// (`MSG_WriteDeltaEntity: Bad entity number`, ERR_FATAL
    /// in C's product arm; the host raises it as C did).
    BadNumber(i32),
    /// The entity-state ring counter reached the wrap C
    /// restarts the map to avoid
    /// (`svs.nextSnapshotEntities wrapped`, ERR_FATAL). The
    /// frame hold should have restarted first; reaching this
    /// is a sequencing defect, not a routine path.
    RingWrapped,
}

/// What building one seat's snapshot settled. The retained
/// frame is already stored in the seat's ring under the
/// outgoing sequence it will carry; `entities` is the chosen
/// set, ascending, for the dry run and the ledger comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuiltSnapshot {
    pub entities: Vec<u16>,
    /// Developer lines in C's order (`FIXING ENT->S.NUMBER!!!`
    /// for a guest entity whose `s.number` disagrees with its
    /// index; the domain also fixes the guest word, as C
    /// does, through the view).
    pub effects: Vec<SeatEffect>,
}

/// What composing one seat's snapshot message settled. The
/// message is ready for [`Server::prepare_transmit`]; the
/// frame record (sent time, size, ack cleared) is
/// [`Server::record_message`], which the host calls for every
/// composed message, snapshot, gamestate, or download alike,
/// as `SV_SendMessageToClient` records every one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposedSnapshot {
    pub message: Vec<u8>,
    /// The delta basis `report` chose; `TooOld` and
    /// `Overwritten` carry C's developer lines in `effects`.
    pub basis: Basis,
    /// The seat is a bot: C builds its snapshot and sends
    /// nothing (`SVF_BOT` return in `SV_SendClientSnapshot`).
    /// The host transmits only when this is false, and still
    /// stamps the seat's snapshot clock.
    pub build_only: bool,
    pub effects: Vec<SeatEffect>,
}

/// How long a seat's line must wait, and which console
/// corrections C would have made on the way (`SV_RateMsec`
/// writes `sv_MaxRate`/`sv_minRate` back when they are nonzero
/// and under 1000; players see the cvars change).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RateWait {
    /// Milliseconds until another message may go; 0 is clear.
    pub wait: i32,
    pub correct_max_rate: bool,
    pub correct_min_rate: bool,
}

/// One seat's turn in a send round, in seat order. Only seats
/// C's loop reaches appear (state nonzero); the host sends to
/// the `send` seats and stamps their snapshot clocks, and the
/// domain has already settled `rate_delayed` on the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeatTurn {
    pub seat: usize,
    pub send: bool,
}

/// What one send round decided (`SV_SendClientMessages`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendPlan {
    pub turns: Vec<SeatTurn>,
    pub correct_max_rate: bool,
    pub correct_min_rate: bool,
}

/// What one timeout pass settled (`SV_CheckTimeouts`). The
/// domain has settled strikes, last-heard clamping, and the
/// freed zombies' state; the host performs each drop as a
/// full `drop_client` with reason `timed out` and then frees
/// the seat at once, in seat order, as C does. The zombie
/// developer line rides in `effects`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeoutOutcome {
    pub freed: Vec<usize>,
    pub dropped: Vec<usize>,
    pub effects: Vec<SeatEffect>,
}

/// One thing the host performs for the frame, in C's order,
/// beyond the seat effects the domain already names.
#[derive(Clone, Debug, PartialEq)]
pub enum FrameEffect {
    Seat(SeatEffect),
    /// `Cvar_Set("sv_paused", ...)`: the pause verdict changed
    /// the cvar, and players see it.
    SetPaused(bool),
    /// `Cvar_Set("sv_fps", "10")`: the setting was below 1.
    CorrectFps,
    /// `Cvar_Set("timescale", ...)`: the tick would have
    /// lasted under a millisecond; the carried value is what
    /// C writes (`sv_fps / 1000.0`), spelled by the host.
    CorrectTimescale(f32),
    /// A configstring entry changed and these seats are told
    /// now, through the bulletin notices for `entry`, posted
    /// as reliable commands in slot order. Loading seats are
    /// owed instead and do not appear.
    TellConfigstring {
        entry: usize,
        seats: Vec<usize>,
    },
}

/// Plain values the master heartbeat is judged with. Address
/// resolution and the legacy message choice stay with the
/// caller (C resolves `sv_master` names and caches them; the
/// host has no resolver service, as with authorize).
#[derive(Clone, Copy, Debug)]
pub struct HeartbeatFacts<'a> {
    /// `com_dedicated == 2` and a network family is enabled:
    /// only then are heartbeats sent at all.
    pub public: bool,
    /// The resolved masters, in `sv_master` order.
    pub masters: &'a [Peer],
    /// The `sv_master` cvar string each resolved master came
    /// from, aligned with `masters` (a master resolving to
    /// both families appears twice): C's heartbeat line
    /// names it once per master (sv_main.c:359, punch 3).
    pub master_names: &'a [&'a [u8]],
    /// The heartbeat text, legacy or current as the caller
    /// chose it (`HEARTBEAT_FOR_MASTER` and kin).
    pub message: &'a [u8],
}

/// Plain values one frame is judged with.
#[derive(Clone, Copy, Debug)]
pub struct FrameFacts<'a> {
    pub snapshot: SnapshotFacts<'a>,
    /// `sv_killserver != 0`: shut down and clear the cvar.
    /// The shutdown sequence is M3.10's; the frame only names
    /// it ([`FrameAction::KillServer`]).
    pub killserver: bool,
    /// `com_sv_running != 0`: a map is loaded.
    pub running: bool,
    /// `cl_paused != 0` and `sv_paused != 0`: pause is
    /// possible only with at most one non-bot seat connected,
    /// which the domain counts itself.
    pub cl_paused: bool,
    pub sv_paused: bool,
    /// `sv_fps` as an integer and as the setting's float
    /// value; the tick length reads the first, the wait until
    /// the next frame the second (schedule's kept quirk).
    pub fps: i32,
    pub fps_value: f32,
    /// `com_dedicated != 0`: decides which side of the tick
    /// loop the bot frame runs on, and at what time.
    pub dedicated: bool,
    /// bot_enable != 0: SV_BotFrame returns at once
    /// without it (sv_bot.c:435); running the bot frame
    /// against an unsetup botlib printed BotStartFrame
    /// errors every frame in scenes (M3.12).
    pub bot_enable: bool,
    /// `sv_timeout` and `sv_zombietime`, seconds.
    pub timeout_secs: i32,
    pub zombie_secs: i32,
    /// The serverinfo and systeminfo texts when their cvars
    /// changed since the last frame
    /// (`cvar_modifiedFlags`); the domain posts them as
    /// configstrings and the host clears the flags.
    pub serverinfo: Option<&'a [u8]>,
    pub systeminfo: Option<&'a [u8]>,
    pub heartbeat: HeartbeatFacts<'a>,
}

/// What a frame does instead of ticking, when it does not tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameAction {
    /// Tick `ticks` times, then finish.
    Run,
    /// `sv_killserver`: the host shuts down (M3.10 sequence)
    /// and clears the cvar; no tick, no sends.
    KillServer,
    /// No map loaded: nothing happens.
    NotRunning,
    /// Paused for the single local client: nothing ticks,
    /// but the pause cvar effect may ride along.
    Paused,
    /// The schedule hold: restart the map (clock or ring
    /// about to wrap) or run the pending `map_restart`. The
    /// host performs it as a request sequence (M3.10 owns
    /// shutdown-plus-map; `map_restart 0` is a command
    /// request) and no tick runs. The bot frame C runs before
    /// the hold check on a listen server has already been
    /// named in the plan.
    Hold(Hold),
}

/// What [`Server::begin_frame`] settled: everything before the
/// tick loop, in C's order. The host performs `effects`, runs
/// the bot frame at `bot_frame_at` when named (listen server:
/// before the hold check, at map time plus residual;
/// dedicated: after ping calculation, at map time), then
/// ticks. Ping calculation is [`Server::calc_pings`], which
/// the host calls where C does: after the configstring
/// settle, before the dedicated bot frame.
#[derive(Clone, Debug, PartialEq)]
pub struct FramePlan {
    pub action: FrameAction,
    /// Ticks the banked time runs; 0 unless `action` is `Run`.
    pub ticks: i32,
    /// Milliseconds per tick, at least 1.
    pub tick_ms: i32,
    pub bot_frame_at: Option<i32>,
    pub effects: Vec<FrameEffect>,
}

/// What [`Server::finish_frame`] settled: timeouts, the send
/// round's decisions, and whether a heartbeat goes out. The
/// host performs drops first, then sends, then the heartbeat,
/// as C orders them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinishPlan {
    pub timeouts: TimeoutOutcome,
    pub sends: SendPlan,
    pub heartbeat_due: bool,
}

impl Server {
    /// Sizes the shared entity-state ring for `max_clients`
    /// seats (`svs.numSnapshotEntities`: seats × 32 × 256 on
    /// a dedicated server, seats × 4 × 256 locally, because a
    /// listen server needs far fewer). Spawn (M3.10) decides
    /// when; the stored counter resets with the ring, as a
    /// fresh allocation reads.
    pub fn resize_snapshot_entities(&mut self, max_clients: usize, dedicated: bool) {
        let frames = if dedicated { 32 } else { 4 };
        self.entity_ring.states =
            alloc::vec![NO_BASELINE; max_clients * frames * MAX_SNAPSHOT_ENTITIES];
        self.entity_ring.stored = 0;
        // Retained per-seat frames name spans into the old
        // ring; with the counter reset, report::Ring::still_holds
        // would judge a stale span held and delta the new
        // map against the old one (M3.12 scenes crash:
        // ET_ITEM with a brush modelindex). Invalidate every
        // seat basis at spawn; first snapshot is un-deltaed.
        for slot in self.seats_mut() {
            slot.snapshot.ring = crate::server::SnapshotRing::new();
            slot.snapshot.delta_message = -1;
            slot.snapshot.message_acknowledge = -1;
        }
    }

    /// Builds one seat's snapshot into its retained frame
    /// (`SV_BuildClientSnapshot`): bump the snapshot counter,
    /// copy the player state out of the guest through the
    /// view, choose entities with `sight::Picker` over the
    /// linked guest entities (audience from `r.svFlags` and
    /// `r.singleClient`, footprint from `EntityData`, portal
    /// from `s.origin`/`s.origin2`/`s.generic1`), and copy
    /// the chosen entity states into the shared ring in
    /// ascending number order. A zombie seat, or one with no
    /// guest entity, builds an empty frame and returns, as C
    /// does. The viewer's own entity is never chosen.
    pub fn build_client_snapshot(
        &mut self,
        seat: usize,
        world: &mut SnapshotWorld<'_>,
        facts: &SnapshotFacts<'_>,
    ) -> Result<BuiltSnapshot, SnapshotFault> {
        // `sv.snapshotCounter++` (sv_snapshot.c:634): bumped
        // even for a seat that builds nothing, as C bumps it
        // before the zombie return.
        self.clocks.snapshot_counter = self.clocks.snapshot_counter.wrapping_add(1);
        let sequence = self.seats()[seat].netchan.outgoing_sequence;
        {
            let frame = self.seats_mut()[seat].snapshot.ring.frame_mut(sequence);
            frame.areas = [0; AREA_BYTES];
            frame.entities.count = 0;
        }
        let slot = &self.seats()[seat];
        if slot.state == SeatState::Zombie
            || slot.occupant == SeatOccupant::Nobody
            || seat >= world.world.player_count()
        {
            // No guest entity, or a zombie: the empty frame
            // stands, player state and area byte count left
            // as the slot last held them (sv_snapshot.c:646).
            return Ok(BuiltSnapshot {
                entities: Vec::new(),
                effects: Vec::new(),
            });
        }
        let player = world.world.player_state(seat);
        self.seats_mut()[seat]
            .snapshot
            .ring
            .frame_mut(sequence)
            .player = player;
        // `ps.clientNum` (word 35) names the viewer's own
        // entity, which is never chosen.
        let client_num = player[35].as_i32();
        if !(0..abi::DEFAULT_ENTITY_CAPACITY as i32).contains(&client_num) {
            return Err(SnapshotFault::BadClientNum(client_num));
        }
        if !facts.game_running {
            // The error-shutdown message: no choice, the area
            // mask all ones, the span empty at the ring's
            // next store (sv_snapshot.c:678). The area byte
            // count is left as the frame held it, as C
            // leaves `areabytes` on this path.
            let first = self.entity_ring.stored;
            let frame = self.seats_mut()[seat].snapshot.ring.frame_mut(sequence);
            frame.areas = [0xFF; AREA_BYTES];
            frame.entities = Span { first, count: 0 };
            return Ok(BuiltSnapshot {
                entities: Vec::new(),
                effects: Vec::new(),
            });
        }
        // The eye: `ps.origin` (words 5-7) raised by
        // `ps.viewheight` (word 41).
        let eye = Vec3([
            player[5].as_f32(),
            player[6].as_f32(),
            player[7].as_f32() + player[41].as_i32() as f32,
        ]);
        let mut effects = Vec::new();
        let mut candidates = Vec::new();
        for number in 0..world.world.count() {
            if !world.world.is_linked(number) {
                continue;
            }
            let meta = world.world.snapshot_meta(number);
            if meta.number != number as i32 {
                effects.push(console(true, b"FIXING ENT->S.NUMBER!!!\n".to_vec()));
                world.world.set_number(number, number as i32);
            }
            let flags = meta.sv_flags;
            // A portal's surface is `s.origin` (words 23-25),
            // its camera `s.origin2` (words 26-28), its range
            // `s.generic1` (word 51); broadcast entities
            // never open theirs, which `sight` keeps. Read
            // those 7 words only when `SVF_PORTAL` is set.
            let portal = (flags & SVF_PORTAL != 0).then(|| {
                let (at, camera, range) = world.world.portal_fields(number);
                Portal {
                    at: Vec3(at),
                    camera: Vec3(camera),
                    range,
                }
            });
            candidates.push(SightEntity {
                number: number as u16,
                hidden: flags & SVF_NOCLIENT != 0,
                broadcast: flags & SVF_BROADCAST != 0,
                audience: Audience {
                    only: flags & SVF_SINGLECLIENT != 0,
                    all_but: flags & SVF_NOTSINGLECLIENT != 0,
                    mask: flags & SVF_CLIENTMASK != 0,
                    value: meta.single_client,
                },
                footprint: self
                    .entities
                    .get(number)
                    .map(|data| data.footprint())
                    .unwrap_or_default(),
                portal,
            });
        }
        let mut mask = [0u8; AREA_BYTES];
        let mut picker = Picker::new();
        let (numbers, area_bytes) = {
            let picked = picker
                .pick(
                    world.space,
                    facts.no_areas,
                    Viewer {
                        eye,
                        client: client_num,
                    },
                    &candidates,
                    MAX_SNAPSHOT_ENTITIES,
                    &mut mask,
                )
                .map_err(|refusal| match refusal {
                    Refusal::MaskedClientOver31 => SnapshotFault::MaskedClientOver31,
                    Refusal::AreaOutOfRange => SnapshotFault::AreaOutOfRange,
                    Refusal::BadLeaf => SnapshotFault::BadLeaf,
                })?;
            (picked.numbers.to_vec(), picked.area_bytes)
        };
        // Copy the chosen states into the shared ring in
        // ascending order; the frame names the span.
        let first = self.entity_ring.stored;
        if !numbers.is_empty() && self.entity_ring.states.is_empty() {
            // Spawn sizes the ring before any snapshot
            // builds; an unsized ring has nowhere to copy to,
            // which is the wrap's sequencing defect, not a
            // routine path.
            return Err(SnapshotFault::RingWrapped);
        }
        let mut copied = 0i32;
        for &number in &numbers {
            let state = world.world.entity_state(usize::from(number));
            let len = self.entity_ring.states.len() as i32;
            let at = self.entity_ring.stored.rem_euclid(len) as usize;
            self.entity_ring.states[at] = state;
            self.entity_ring.stored = self.entity_ring.stored.wrapping_add(1);
            copied += 1;
            if self.entity_ring.stored >= 0x7FFF_FFFE {
                let frame = self.seats_mut()[seat].snapshot.ring.frame_mut(sequence);
                frame.areas = mask;
                frame.area_bytes = area_bytes;
                frame.entities = Span {
                    first,
                    count: copied,
                };
                return Err(SnapshotFault::RingWrapped);
            }
        }
        let frame = self.seats_mut()[seat].snapshot.ring.frame_mut(sequence);
        frame.areas = mask;
        frame.area_bytes = area_bytes;
        frame.entities = Span {
            first,
            count: copied,
        };
        Ok(BuiltSnapshot {
            entities: numbers,
            effects,
        })
    }

    /// Composes one seat's snapshot message from its retained
    /// frame (`SV_SendClientSnapshot` past the build): the
    /// `lastClientCommand` long, reliable commands, the
    /// `report` body delta'd against the acknowledged frame
    /// (basis fallback is `report`'s), voice packets, and
    /// the overflow clear. Builds first, as C does, so the
    /// `SnapshotNow` effect and the send round share this
    /// one path.
    pub fn compose_snapshot(
        &mut self,
        seat: usize,
        world: &mut SnapshotWorld<'_>,
        facts: &SnapshotFacts<'_>,
    ) -> Result<ComposedSnapshot, SnapshotFault> {
        let built = self.build_client_snapshot(seat, world, facts)?;
        let mut effects = built.effects;
        if self.seats()[seat].is_bot() {
            // Bots build and send nothing: no reliable
            // commands are marked sent and the voice queue
            // is not drained (sv_snapshot.c:788).
            return Ok(ComposedSnapshot {
                message: Vec::new(),
                basis: Basis::Nothing,
                build_only: true,
                effects,
            });
        }
        let slot = &self.seats()[seat];
        let sequence = slot.netchan.outgoing_sequence;
        let delta = slot.snapshot.delta_message;
        let name = slot.name.clone();
        let last_client_command = slot.reliable.last_client_command;
        let active = slot.state == SeatState::Active;
        let rate_delayed = slot.snapshot.rate_delayed;
        let old_server_time = slot.timing.old_server_time;
        let (player, areas, area_bytes, span) = {
            let frame = slot.snapshot.ring.frame(sequence);
            (frame.player, frame.areas, frame.area_bytes, frame.entities)
        };
        let (ack_player, ack_span) = {
            let frame = slot.snapshot.ring.frame(delta);
            (frame.player, frame.entities)
        };
        let mut out = Outgoing::new();
        out.long(last_client_command);
        self.write_server_commands(seat, &mut out);
        let mut result = Ok(Basis::Nothing);
        out.with_writer(|writer| {
            result = report::write(
                writer,
                &ReportClient {
                    acknowledged: delta,
                    sequence,
                    active,
                    rate_delayed,
                },
                &Header {
                    // `sv.time + oldServerTime`: the shift a
                    // client that has not acknowledged a
                    // restart is told time by.
                    time: self.clocks.map_time.wrapping_add(old_server_time),
                    server_flags: facts.server_flags,
                    areas: &areas[..area_bytes.min(AREA_BYTES)],
                    padding: facts.pad_packets,
                },
                &self.entity_ring.view(),
                ReportFrame {
                    player: &player,
                    entities: span,
                },
                ReportFrame {
                    player: &ack_player,
                    entities: ack_span,
                },
                |number| match self.entities.get(number.index()) {
                    Some(data) => &data.baseline,
                    None => &NO_BASELINE,
                },
            );
        });
        let basis = result.map_err(|bad| SnapshotFault::BadNumber(bad.0))?;
        match basis {
            Basis::TooOld => effects.push(console(
                true,
                named(&name, b": Delta request from out of date packet.\n"),
            )),
            Basis::Overwritten => effects.push(console(
                true,
                named(&name, b": Delta request from out of date entities.\n"),
            )),
            Basis::Nothing | Basis::Frame(_) => {}
        }
        self.write_voice(seat, &mut out);
        // The wrapper `svc_EOF`, through the bitstream at the
        // message's bit position (see `prepare_transmit`).
        out.byte(crate::wire::svc::EOF);
        let message = if out.overflowed() {
            effects.push(console(
                false,
                named(b"WARNING: msg overflowed for ", &named(&name, b"\n")),
            ));
            Vec::new()
        } else {
            out.bytes().to_vec()
        };
        Ok(ComposedSnapshot {
            message,
            basis,
            build_only: false,
            effects,
        })
    }

    /// Records a composed message in the seat's retained
    /// frame (`SV_SendMessageToClient`'s bookkeeping): sent
    /// at server time `now`, `size` bytes, acknowledgement
    /// cleared. Every composed message records, snapshot,
    /// gamestate, and download alike, under the outgoing
    /// sequence it carries.
    pub fn record_message(&mut self, seat: usize, size: i32, now: i32) {
        // Scaffold body: the stamp is interface, not judgment;
        // the fill's tests pin it through the send round.
        let sequence = self.seats()[seat].netchan.outgoing_sequence;
        let frame = self.seats_mut()[seat].snapshot.ring.frame_mut(sequence);
        frame.size = size;
        frame.sent = now;
        frame.acked = -1;
    }

    /// A client packet acknowledged message `message` at
    /// server time `now`: stamp the retained frame it names
    /// (`frames[messageAcknowledge & PACKET_MASK]
    /// .messageAcked`). This is the `MessageAcked` effect's
    /// body; ping calculation reads the stamps.
    pub fn note_message_acked(&mut self, seat: usize, message: i32, now: i32) {
        self.seats_mut()[seat]
            .snapshot
            .ring
            .frame_mut(message)
            .acked = now;
    }

    /// Milliseconds until another message may go to the seat
    /// (`SV_RateMsec` over `pacing::Line`): the seat's rate
    /// clamped by the server limits, the last message's size
    /// plus its address family's header, scaled by timescale,
    /// against the time since it was sent. The last-sent
    /// size and stamp are the netchan mirror's, updated at
    /// every transmit the wrapper performs, fragments
    /// included.
    pub fn rate_msec(&self, seat: usize, facts: &SnapshotFacts<'_>) -> RateWait {
        let slot = &self.seats()[seat];
        let ipv6 = matches!(
            slot.occupant,
            SeatOccupant::Client(peer) if peer.kind == peer_kind::IP6
        );
        let line = PaceLine {
            rate: slot.settings.rate,
            max_rate: facts.rate.max_rate,
            min_rate: facts.rate.min_rate,
            timescale: facts.rate.timescale,
            ipv6,
        };
        RateWait {
            wait: line.wait(
                slot.netchan.last_sent_size,
                facts.now_ms.wrapping_sub(slot.netchan.last_sent_at),
            ),
            // The corrections C writes back into the cvars
            // before metering (sv_main.c:1610); the line
            // itself never meters below 1000 either way.
            correct_max_rate: facts.rate.max_rate != 0 && facts.rate.max_rate < 1000,
            correct_min_rate: facts.rate.min_rate != 0 && facts.rate.min_rate < 1000,
        }
    }

    /// Whose turn it is to be sent a snapshot
    /// (`SV_SendClientMessages` decisions over
    /// `pacing::Client::turn`, with `rate_msec` asked where
    /// the turn says meter). Settles `rate_delayed` on
    /// skipped seats; sending and clock-stamping are the
    /// host's, through [`Server::compose_snapshot`] and the
    /// wrapper.
    pub fn send_client_messages(&mut self, facts: &SnapshotFacts<'_>) -> SendPlan {
        let mut turns = Vec::new();
        let mut correct_max_rate = false;
        let mut correct_min_rate = false;
        for seat in 0..self.seats().len() {
            let slot = &self.seats()[seat];
            if slot.state == SeatState::Free {
                continue;
            }
            let unmetered = match slot.occupant {
                SeatOccupant::Client(peer) if peer.kind == peer_kind::LOOPBACK => true,
                SeatOccupant::Client(_) => {
                    facts.rate.lan_force_rate && facts.lan.get(seat).copied().unwrap_or(false)
                }
                SeatOccupant::Bot | SeatOccupant::Nobody => false,
            };
            let turn = PaceClient {
                since_snapshot: self
                    .clocks
                    .server_time
                    .wrapping_sub(slot.timing.last_snapshot_at),
                interval: slot.settings.snapshot_msec,
                timescale: facts.rate.timescale,
                downloading: slot.download.is_open(),
                backlog: slot.netchan.fragmenting || !slot.netchan.queue.is_empty(),
                unmetered,
            }
            .turn();
            let send = match turn {
                Turn::Skip => false,
                Turn::Delayed => {
                    self.seats_mut()[seat].snapshot.rate_delayed = true;
                    false
                }
                Turn::Send => {
                    self.seats_mut()[seat].snapshot.rate_delayed = false;
                    true
                }
                Turn::Meter => {
                    let wait = self.rate_msec(seat, facts);
                    correct_max_rate |= wait.correct_max_rate;
                    correct_min_rate |= wait.correct_min_rate;
                    let send = wait.wait <= 0;
                    self.seats_mut()[seat].snapshot.rate_delayed = !send;
                    send
                }
            };
            turns.push(SeatTurn { seat, send });
        }
        SendPlan {
            turns,
            correct_max_rate,
            correct_min_rate,
        }
    }

    /// The ping shown for every seat (`SV_CalcPings` over
    /// `liveness::ping` and the retained frames' round
    /// trips), stored on the seat and written into the guest
    /// player state for a person, as C writes `ps->ping`.
    /// Away and bot seats show 999 and 0 and are not written.
    pub fn calc_pings(&mut self, world: &mut SnapshotWorld<'_>) {
        for seat in 0..self.seats().len() {
            let slot = &self.seats()[seat];
            // `SV_CalcPings` (sv_main.c:1208): not active or no
            // guest entity shows 999, a bot 0, a person the mean
            // of acknowledged round trips. Only a person's ping
            // is written into the guest player state.
            let who = if slot.state != SeatState::Active || seat >= world.world.player_count() {
                Occupant::Away
            } else if slot.occupant == SeatOccupant::Bot {
                Occupant::Bot
            } else {
                Occupant::Person
            };
            let rounds: Vec<Round> = slot
                .snapshot
                .ring
                .frames()
                .iter()
                .map(|frame| Round {
                    sent: frame.sent,
                    acked: frame.acked,
                })
                .collect();
            let shown = liveness::ping(who, &rounds);
            self.seats_mut()[seat].timing.ping = shown;
            if who == Occupant::Person {
                world.world.write_player_ping(seat, shown);
            }
        }
    }

    /// Judges every seat's silence (`SV_CheckTimeouts` over
    /// `liveness::Silence`): zombie release, timeout strikes,
    /// and the drop list. See [`TimeoutOutcome`].
    pub fn check_timeouts(&mut self, facts: &FrameFacts<'_>) -> TimeoutOutcome {
        let now = self.clocks.server_time;
        let mut outcome = TimeoutOutcome {
            freed: Vec::new(),
            dropped: Vec::new(),
            effects: Vec::new(),
        };
        for seat in 0..self.seats().len() {
            let slot = &self.seats()[seat];
            let standing = match slot.state {
                SeatState::Free => SilenceSeat::Free,
                SeatState::Zombie => SilenceSeat::Zombie,
                _ => SilenceSeat::Joined,
            };
            let mut silence = Silence {
                last_heard: slot.timing.last_packet_at,
                strikes: slot.timing.timeout_strikes,
            };
            let verdict = silence.judge(standing, now, facts.timeout_secs, facts.zombie_secs);
            let slot = &mut self.seats_mut()[seat];
            slot.timing.last_packet_at = silence.last_heard;
            slot.timing.timeout_strikes = silence.strikes;
            match verdict {
                Verdict::Keep => {}
                Verdict::Free => {
                    // The zombie developer line, byte-exact
                    // (sv_main.c:1310), then the seat frees.
                    outcome.effects.push(console(
                        true,
                        alloc::format!("Going from CS_ZOMBIE to CS_FREE for client {seat}\n")
                            .into_bytes(),
                    ));
                    self.release_zombie(seat);
                    outcome.freed.push(seat);
                }
                Verdict::Drop => outcome.dropped.push(seat),
            }
        }
        outcome
    }

    /// Everything before the tick loop (`SV_Frame` down to
    /// the game simulation): killserver, not-running, pause,
    /// fps and timescale correction, banking `msec`, the
    /// listen-server bot frame point, the schedule hold, and
    /// the serverinfo/systeminfo configstring settle through
    /// the bulletin. See [`FramePlan`].
    pub fn begin_frame(&mut self, msec: i32, facts: &FrameFacts<'_>) -> FramePlan {
        let mut effects = Vec::new();
        let plan = |action, ticks, tick_ms, bot_frame_at, effects| FramePlan {
            action,
            ticks,
            tick_ms,
            bot_frame_at,
            effects,
        };
        // The menu kills the server with this cvar
        // (sv_main.c:1402); the shutdown sequence is M3.10's.
        if facts.killserver {
            return plan(FrameAction::KillServer, 0, 1, None, effects);
        }
        if !facts.running {
            return plan(FrameAction::NotRunning, 0, 1, None, effects);
        }
        // Pause only with at most one non-bot seat connected
        // (`SV_CheckPaused`, sv_main.c:1331). A cleared
        // `cl_paused` leaves `sv_paused` as it stands, as C
        // returns before touching it.
        if facts.cl_paused {
            let connected = self
                .seats()
                .iter()
                .filter(|slot| {
                    slot.state >= SeatState::Connected && slot.occupant != SeatOccupant::Bot
                })
                .count();
            if connected > 1 {
                if facts.sv_paused {
                    effects.push(FrameEffect::SetPaused(false));
                }
            } else {
                if !facts.sv_paused {
                    effects.push(FrameEffect::SetPaused(true));
                }
                return plan(FrameAction::Paused, 0, 1, None, effects);
            }
        }
        if facts.fps < 1 {
            effects.push(FrameEffect::CorrectFps);
        }
        let pace = Pace {
            fps: facts.fps,
            timescale: facts.snapshot.rate.timescale,
        };
        let tick_ms = match pace.tick() {
            Tick::Lasts(ms) => ms,
            Tick::Floored(corrected) => {
                effects.push(FrameEffect::CorrectTimescale(corrected));
                1
            }
        };
        self.clocks.residual = self.clocks.residual.wrapping_add(msec);
        // A listen server runs the bot frame before the hold
        // check, at map time plus the banked residual
        // (sv_main.c:1448); a dedicated server runs it after
        // ping calculation, at map time, and only when the
        // frame ticks.
        let listen_bot_at = if facts.dedicated || !facts.bot_enable {
            None
        } else {
            Some(self.clocks.map_time.wrapping_add(self.clocks.residual))
        };
        let hold = ScheduleClocks {
            server: self.clocks.server_time,
            map: self.clocks.map_time,
            restart_at: self.clocks.restart_at,
            ring_next: self.entity_ring.stored,
            ring_size: self.entity_ring.states.len() as i32,
        }
        .hold();
        if hold != Hold::Go {
            if hold == Hold::Restart {
                self.clocks.restart_at = 0;
            }
            return plan(FrameAction::Hold(hold), 0, tick_ms, listen_bot_at, effects);
        }
        // Changed info texts settle as configstrings, in C's
        // order (sv_main.c:1497). Readers are built from seat
        // state as `SV_SetConfigstring` builds them
        // (sv_init.c:237); the guest `SVF_NOSERVERINFO` flag
        // is not in the domain, so no seat hides serverinfo
        // here until trap dispatch owns the guest view (M3.7).
        let readers: Vec<BulletinReader> = self
            .seats()
            .iter()
            .map(|slot| BulletinReader {
                standing: match slot.state {
                    SeatState::Primed => Standing::Loading,
                    SeatState::Active => Standing::Present,
                    _ => Standing::Away,
                },
                hides_server_info: false,
            })
            .collect();
        for (entry, text) in [(0usize, facts.serverinfo), (1usize, facts.systeminfo)] {
            if let Some(text) = text
                && let Ok(Some(seats)) = self.post_configstring(entry, text, true, &readers)
                && !seats.is_empty()
            {
                effects.push(FrameEffect::TellConfigstring { entry, seats });
            }
        }
        let run = schedule::spend(self.clocks.residual, tick_ms);
        self.clocks.residual = run.banked;
        let bot_frame_at = if facts.dedicated && facts.bot_enable {
            Some(self.clocks.map_time)
        } else if facts.dedicated {
            None
        } else {
            listen_bot_at
        };
        plan(FrameAction::Run, run.ticks, tick_ms, bot_frame_at, effects)
    }

    /// Advances both clocks by one tick and returns the map
    /// time the game frame runs at. The host calls this once
    /// per tick, then `GAME_RUN_FRAME` with the returned
    /// time, index-based, holding no reference across the
    /// call.
    pub fn tick_clocks(&mut self, tick_ms: i32) -> i32 {
        self.clocks.server_time = self.clocks.server_time.wrapping_add(tick_ms);
        self.clocks.map_time = self.clocks.map_time.wrapping_add(tick_ms);
        self.clocks.map_time
    }

    /// Everything after the tick loop: timeouts, the send
    /// round, and the heartbeat verdict, in C's order. See
    /// [`FinishPlan`].
    pub fn finish_frame(&mut self, facts: &FrameFacts<'_>) -> FinishPlan {
        // C's order (sv_main.c:1534): timeouts, the send
        // round's decisions, the heartbeat verdict. The host
        // performs drops before sends, so a dropped seat's
        // turn in the plan is skipped there.
        let timeouts = self.check_timeouts(facts);
        let sends = self.send_client_messages(&facts.snapshot);
        let heartbeat_due = self.heartbeat_due(&facts.heartbeat);
        FinishPlan {
            timeouts,
            sends,
            heartbeat_due,
        }
    }

    /// Milliseconds until the next frame is due
    /// (`SV_FrameMsec` over `schedule::wait` and the banked
    /// residual). `None` is C's null `sv_fps`, which answers
    /// 1; the product always has the cvar, so the arm exists
    /// only to keep C's shape honest.
    pub fn frame_msec(&self, fps_value: Option<f32>) -> i32 {
        match fps_value {
            Some(fps) => schedule::wait(fps, self.clocks.residual),
            None => 1,
        }
    }

    /// Whether a master heartbeat goes out now, settling the
    /// next due time when it does (`SV_MasterHeartbeat`'s
    /// gate: public server, due time reached; the send
    /// itself is the host's OOB path to the resolved
    /// masters). Arming from seat lifecycle effects sets the
    /// due time in the past, as C arms it.
    pub fn heartbeat_due(&mut self, facts: &HeartbeatFacts<'_>) -> bool {
        // `SV_MasterHeartbeat`'s gate (sv_main.c:292): only a
        // public server, only when due; the next due time
        // settles before any master is resolved or sent to,
        // so an empty master list still re-arms.
        if !facts.public || self.clocks.server_time < self.clocks.next_heartbeat {
            return false;
        }
        self.clocks.next_heartbeat = self.clocks.server_time.wrapping_add(300_000);
        true
    }

    /// Posts a changed configstring entry and names the
    /// seats to tell now, through the bulletin. The frame's
    /// serverinfo/systeminfo settle and the game trap
    /// (M3.7) share this; `readers` is built by the caller
    /// from seat state and guest flags, as the bulletin
    /// already expects.
    pub fn post_configstring(
        &mut self,
        entry: usize,
        text: &[u8],
        live: bool,
        readers: &[BulletinReader],
    ) -> Result<Option<Vec<usize>>, crate::bulletin::BadEntry> {
        // The bulletin answers with a slot mask; the frame
        // names seats in slot order, as `SV_SetConfigstring`
        // tells them (sv_init.c:249).
        Ok(self
            .bulletin_mut()
            .post(entry, text, live, readers)?
            .map(|tell| {
                (0..crate::bulletin::SLOTS)
                    .filter(|seat| tell >> seat & 1 != 0)
                    .collect()
            }))
    }
}

/// A console line as a frame effect, for the fill's
/// convenience; the shape is the seat effect's.
impl From<Line> for FrameEffect {
    fn from(line: Line) -> Self {
        FrameEffect::Seat(SeatEffect::Console(line))
    }
}

#[cfg(test)]
mod tests {
    // Acceptance tests for the M3.6 fill, commit 1
    // (snapshot build/compose/rate/send-round). The frame,
    // ping, and timeout tests stay ignored for commit 2;
    // deleting one is a defect report, not an edit.
    use super::*;
    use crate::server::VoicePacket;
    use crate::world::{EntityFields, GuestEntities, GuestLayout, PlayerLayout};
    use alloc::vec;
    use collision::Space;

    const ENTITIES: usize = 320;
    const PLAYERS_AT: usize = ENTITIES * 1024;

    fn memory() -> Vec<u8> {
        vec![0; PLAYERS_AT + 8 * 512]
    }

    fn put(memory: &mut [u8], at: usize, value: i32) {
        memory[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// A linked guest entity with the given audience flags.
    fn entity(memory: &mut [u8], number: usize, flags: i32, single: i32) {
        let f = EntityFields::SHARED;
        let at = number * 1024;
        put(memory, at + f.number, number as i32);
        put(memory, at + f.linked, 1);
        put(memory, at + f.sv_flags, flags);
        put(memory, at + f.single_client, single);
    }

    /// `s.origin`/`s.origin2`/`s.generic1` for a portal.
    fn portal(memory: &mut [u8], number: usize, at: [f32; 3], camera: [f32; 3], range: i32) {
        let base = number * 1024;
        for i in 0..3 {
            put(memory, base + (23 + i) * 4, at[i].to_bits() as i32);
            put(memory, base + (26 + i) * 4, camera[i].to_bits() as i32);
        }
        put(memory, base + 51 * 4, range);
    }

    /// Seat `seat`'s player state: client number, eye origin,
    /// view height.
    fn player(memory: &mut [u8], seat: usize, client: i32, origin: [f32; 3]) {
        let at = PLAYERS_AT + seat * 512;
        put(memory, at + 35 * 4, client);
        for (i, component) in origin.iter().enumerate() {
            put(memory, at + (5 + i) * 4, component.to_bits() as i32);
        }
        put(memory, at + 41 * 4, 26);
    }

    fn footprint(server: &mut Server, number: usize, area: i32, cluster: i32) {
        let data = &mut server.entities_mut()[number];
        data.linked = true;
        data.areas = [area, -1];
        data.clusters[0] = cluster;
        data.cluster_count = 1;
    }

    fn server() -> Server {
        let mut server = Server::new();
        server.resize(8, ENTITIES);
        server.resize_snapshot_entities(8, true);
        server.clocks_mut().server_time = 10_000;
        server.clocks_mut().map_time = 5_000;
        server
    }

    fn seat(server: &mut Server, index: usize, state: SeatState) {
        let slot = &mut server.seats_mut()[index];
        slot.state = state;
        slot.occupant = SeatOccupant::Client(Peer {
            kind: peer_kind::IP,
            address: [127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            port: 27960,
            scope: 0,
        });
        slot.name = b"Tester".to_vec();
        slot.settings.rate = 25_000;
        slot.settings.snapshot_msec = 50;
    }

    fn facts() -> SnapshotFacts<'static> {
        SnapshotFacts {
            now_ms: 10_000,
            pad_packets: 0,
            server_flags: 0,
            no_areas: false,
            game_running: true,
            rate: RateFacts {
                max_rate: 0,
                min_rate: 0,
                timescale: 1.0,
                lan_force_rate: false,
            },
            lan: &[false; 8],
        }
    }

    fn guest_entities(memory: &mut [u8]) -> GuestEntities<'_> {
        GuestEntities::new(
            memory,
            GuestLayout {
                base: 0,
                stride: 1024,
                count: ENTITIES,
                fields: EntityFields::SHARED,
            },
        )
        .with_players(PlayerLayout {
            base: PLAYERS_AT,
            stride: 512,
            count: 8,
        })
    }

    fn frame_facts() -> FrameFacts<'static> {
        FrameFacts {
            snapshot: facts(),
            killserver: false,
            running: true,
            cl_paused: false,
            sv_paused: false,
            fps: 20,
            fps_value: 20.0,
            dedicated: true,
            bot_enable: true,
            timeout_secs: 200,
            zombie_secs: 2,
            serverinfo: None,
            systeminfo: None,
            heartbeat: HeartbeatFacts {
                public: false,
                masters: &[],
                master_names: &[],
                message: b"QuakeArena-1",
            },
        }
    }

    fn build(
        server: &mut Server,
        memory: &mut [u8],
        space: &Space,
    ) -> Result<BuiltSnapshot, SnapshotFault> {
        let mut entities = guest_entities(memory);
        let mut world = SnapshotWorld {
            world: &mut entities,
            space,
        };
        server.build_client_snapshot(0, &mut world, &facts())
    }

    #[test]
    fn entity_choice_sets_match_c_rules() {
        // The synthetic map (world tests): clusters 0 and 1
        // see all, cluster 2 sees only cluster 1; areas 0
        // (x 0..128), 1 (x 128..512).
        let space = crate::world::tests::map();

        // Audience, hidden, broadcast, unlinked, own entity.
        // Eye in cluster 0, which sees every cluster.
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        let mut mem = memory();
        player(&mut mem, 0, 0, [64.0, 0.0, 0.0]);
        entity(&mut mem, 0, 0, 0); // the viewer's own
        footprint(&mut srv, 0, 0, 0);
        entity(&mut mem, 1, 0, 0);
        footprint(&mut srv, 1, 0, 0);
        entity(&mut mem, 2, SVF_NOCLIENT, 0);
        footprint(&mut srv, 2, 0, 0);
        entity(&mut mem, 3, SVF_SINGLECLIENT, 0);
        footprint(&mut srv, 3, 0, 0);
        entity(&mut mem, 4, SVF_SINGLECLIENT, 1);
        footprint(&mut srv, 4, 0, 0);
        entity(&mut mem, 5, SVF_NOTSINGLECLIENT, 1);
        footprint(&mut srv, 5, 0, 0);
        entity(&mut mem, 6, SVF_NOTSINGLECLIENT, 0);
        footprint(&mut srv, 6, 0, 0);
        entity(&mut mem, 7, SVF_CLIENTMASK, 0b1);
        footprint(&mut srv, 7, 0, 0);
        entity(&mut mem, 8, SVF_CLIENTMASK, 0b10);
        footprint(&mut srv, 8, 0, 0);
        entity(&mut mem, 9, SVF_BROADCAST, 0);
        footprint(&mut srv, 9, 1, 2);
        entity(&mut mem, 10, 0, 0);
        footprint(&mut srv, 10, 0, 0);
        put(&mut mem, 10 * 1024 + EntityFields::SHARED.linked, 0);
        let built = build(&mut srv, &mut mem, &space).unwrap();
        assert_eq!(built.entities, vec![1, 3, 5, 7, 9]);
        assert!(built.effects.is_empty());
        // The retained frame names the span just stored, and
        // the ring counter advanced by the chosen count.
        let frame = srv.seats()[0].snapshot.ring.frame(1);
        assert_eq!(frame.entities, Span { first: 0, count: 5 });
        assert_eq!(srv.entity_ring().stored, 5);
        assert_eq!(frame.player[35].as_i32(), 0);

        // PVS gate: eye in cluster 2 sees cluster 1 only.
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        let mut mem = memory();
        player(&mut mem, 0, 0, [320.0, 0.0, 0.0]);
        entity(&mut mem, 1, 0, 0);
        footprint(&mut srv, 1, 1, 1);
        entity(&mut mem, 2, 0, 0);
        footprint(&mut srv, 2, 1, 2);
        entity(&mut mem, 3, 0, 0);
        footprint(&mut srv, 3, 0, 0);
        entity(&mut mem, 4, SVF_BROADCAST, 0);
        footprint(&mut srv, 4, 0, 0);
        let built = build(&mut srv, &mut mem, &space).unwrap();
        assert_eq!(built.entities, vec![1, 4]);

        // Portal recursion: the camera in cluster 0 adds
        // what the eye in cluster 2 cannot see, once.
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        let mut mem = memory();
        player(&mut mem, 0, 0, [320.0, 0.0, 0.0]);
        entity(&mut mem, 5, SVF_PORTAL, 0);
        footprint(&mut srv, 5, 1, 1);
        portal(&mut mem, 5, [320.0, 0.0, 0.0], [64.0, 0.0, 0.0], 0);
        entity(&mut mem, 6, 0, 0);
        footprint(&mut srv, 6, 0, 0);
        entity(&mut mem, 7, SVF_NOCLIENT, 0);
        footprint(&mut srv, 7, 0, 0);
        let built = build(&mut srv, &mut mem, &space).unwrap();
        assert_eq!(built.entities, vec![5, 6]);

        // A ranged portal far from the eye does not open.
        portal(&mut mem, 5, [64.0, 0.0, 0.0], [64.0, 0.0, 0.0], 10);
        let built = build(&mut srv, &mut mem, &space).unwrap();
        assert_eq!(built.entities, vec![5]);

        // A broadcast portal never opens its view.
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        let mut mem = memory();
        player(&mut mem, 0, 0, [320.0, 0.0, 0.0]);
        entity(&mut mem, 5, SVF_PORTAL | SVF_BROADCAST, 0);
        footprint(&mut srv, 5, 1, 1);
        portal(&mut mem, 5, [320.0, 0.0, 0.0], [64.0, 0.0, 0.0], 0);
        entity(&mut mem, 6, 0, 0);
        footprint(&mut srv, 6, 0, 0);
        let built = build(&mut srv, &mut mem, &space).unwrap();
        assert_eq!(built.entities, vec![5]);

        // The 256 limit drops in traversal order.
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        let mut mem = memory();
        player(&mut mem, 0, 0, [64.0, 0.0, 0.0]);
        for number in 1..=300 {
            entity(&mut mem, number, SVF_BROADCAST, 0);
            footprint(&mut srv, number, 0, 0);
        }
        let built = build(&mut srv, &mut mem, &space).unwrap();
        assert_eq!(built.entities.len(), MAX_SNAPSHOT_ENTITIES);
        assert_eq!(built.entities.first(), Some(&1));
        assert_eq!(built.entities.last(), Some(&256));

        // A wrong guest number is fixed and reported.
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        let mut mem = memory();
        player(&mut mem, 0, 0, [64.0, 0.0, 0.0]);
        entity(&mut mem, 3, 0, 0);
        footprint(&mut srv, 3, 0, 0);
        put(&mut mem, 3 * 1024, 99);
        let built = build(&mut srv, &mut mem, &space).unwrap();
        assert_eq!(built.entities, vec![3]);
        assert_eq!(
            built.effects,
            vec![console(true, b"FIXING ENT->S.NUMBER!!!\n".to_vec())]
        );
        assert_eq!(
            guest_entities(&mut mem).entity(3).number(),
            3,
            "the guest word is fixed"
        );

        // Zombie and entity-less seats build empty; the
        // counter still bumps.
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Zombie);
        let mut mem = memory();
        player(&mut mem, 0, 0, [64.0, 0.0, 0.0]);
        entity(&mut mem, 1, SVF_BROADCAST, 0);
        footprint(&mut srv, 1, 0, 0);
        let built = build(&mut srv, &mut mem, &space).unwrap();
        assert!(built.entities.is_empty());
        assert_eq!(srv.clocks().snapshot_counter, 1);
        srv.seats_mut()[0].state = SeatState::Active;
        srv.seats_mut()[0].occupant = SeatOccupant::Nobody;
        let built = build(&mut srv, &mut mem, &space).unwrap();
        assert!(built.entities.is_empty());

        // Game not running: no choice, mask all ones.
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        let mut mem = memory();
        player(&mut mem, 0, 0, [64.0, 0.0, 0.0]);
        entity(&mut mem, 1, SVF_BROADCAST, 0);
        footprint(&mut srv, 1, 0, 0);
        let stopped = SnapshotFacts {
            game_running: false,
            ..facts()
        };
        let built = {
            let mut entities = guest_entities(&mut mem);
            let mut world = SnapshotWorld {
                world: &mut entities,
                space: &space,
            };
            srv.build_client_snapshot(0, &mut world, &stopped).unwrap()
        };
        assert!(built.entities.is_empty());
        assert_eq!(srv.seats()[0].snapshot.ring.frame(1).areas, [0xFF; 32]);

        // Refusals are values: bad client number, masked
        // client past 31, eye in no leaf.
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        let mut mem = memory();
        player(&mut mem, 0, 1024, [64.0, 0.0, 0.0]);
        assert_eq!(
            build(&mut srv, &mut mem, &space),
            Err(SnapshotFault::BadClientNum(1024))
        );
        player(&mut mem, 0, 32, [64.0, 0.0, 0.0]);
        entity(&mut mem, 1, SVF_CLIENTMASK, -1);
        footprint(&mut srv, 1, 0, 0);
        assert_eq!(
            build(&mut srv, &mut mem, &space),
            Err(SnapshotFault::MaskedClientOver31)
        );
        player(&mut mem, 0, 0, [64.0, 0.0, 0.0]);
        let nowhere = Space::default();
        assert_eq!(
            build(&mut srv, &mut mem, &nowhere),
            Err(SnapshotFault::BadLeaf)
        );

        // Ring sizing: dedicated keeps 32 frames a seat,
        // local 4, each of 256 states; the counter resets.
        let mut srv = server();
        assert_eq!(srv.entity_ring().states.len(), 8 * 32 * 256);
        srv.resize_snapshot_entities(8, false);
        assert_eq!(srv.entity_ring().states.len(), 8 * 4 * 256);
        assert_eq!(srv.entity_ring().stored, 0);
    }

    fn compose_at(
        server: &mut Server,
        memory: &mut [u8],
        space: &Space,
        sequence: i32,
        delta: i32,
    ) -> ComposedSnapshot {
        server.seats_mut()[0].netchan.outgoing_sequence = sequence;
        server.seats_mut()[0].snapshot.delta_message = delta;
        let mut entities = guest_entities(memory);
        let mut world = SnapshotWorld {
            world: &mut entities,
            space,
        };
        server.compose_snapshot(0, &mut world, &facts()).unwrap()
    }

    #[test]
    fn delta_basis_fallbacks() {
        let space = crate::world::tests::map();
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        let mut mem = memory();
        player(&mut mem, 0, 0, [64.0, 0.0, 0.0]);
        entity(&mut mem, 1, SVF_BROADCAST, 0);
        footprint(&mut srv, 1, 0, 0);

        // No acknowledgement: full resend.
        let composed = compose_at(&mut srv, &mut mem, &space, 9, -1);
        assert_eq!(composed.basis, Basis::Nothing);
        // Acknowledged one back: delta against it.
        let composed = compose_at(&mut srv, &mut mem, &space, 10, 9);
        assert_eq!(composed.basis, Basis::Frame(1));
        // Not active: full resend whatever was acknowledged.
        srv.seats_mut()[0].state = SeatState::Primed;
        let composed = compose_at(&mut srv, &mut mem, &space, 11, 10);
        assert_eq!(composed.basis, Basis::Nothing);
        srv.seats_mut()[0].state = SeatState::Active;
        // 29 messages old: too old, developer line, resend.
        let composed = compose_at(&mut srv, &mut mem, &space, 38, 9);
        assert_eq!(composed.basis, Basis::TooOld);
        assert!(composed.effects.contains(&console(
            true,
            b"Tester: Delta request from out of date packet.\n".to_vec()
        )));
        // Acknowledged span overwritten in the shared ring.
        srv.resize_snapshot_entities(1, false);
        let composed = compose_at(&mut srv, &mut mem, &space, 40, -1);
        assert_eq!(composed.basis, Basis::Nothing);
        srv.entity_ring_mut().stored = 2000;
        let composed = compose_at(&mut srv, &mut mem, &space, 41, 40);
        assert_eq!(composed.basis, Basis::Overwritten);
        assert!(composed.effects.contains(&console(
            true,
            b"Tester: Delta request from out of date entities.\n".to_vec()
        )));
    }

    #[test]
    fn snapshot_byte_composition_order() {
        let space = crate::world::tests::map();
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        srv.seats_mut()[0].reliable.last_client_command = 77;
        let mut mem = memory();
        player(&mut mem, 0, 0, [64.0, 0.0, 0.0]);
        entity(&mut mem, 1, SVF_BROADCAST, 0);
        footprint(&mut srv, 1, 0, 0);
        srv.post_server_command(0, b"print \"one\"\n");
        srv.post_server_command(0, b"print \"two\"\n");
        srv.seats_mut()[0].voice.queue.push_back(VoicePacket {
            sender: 1,
            generation: 2,
            sequence: 3,
            frames: 4,
            flags: 0,
            data: vec![9, 8, 7],
        });
        let composed = compose_at(&mut srv, &mut mem, &space, 9, -1);
        assert!(!composed.build_only);
        // Decode the head: lastClientCommand long, reliable
        // commands oldest first, then the snapshot body.
        let mut reader = netcode::Reader {
            data: &composed.message,
            framing: netcode::Framing::Compressed,
            bit: 0,
            position: 0,
        };
        assert_eq!(reader.long(), Some(77));
        assert_eq!(reader.byte(), Some(5)); // svc_serverCommand
        assert_eq!(reader.long(), Some(1));
        let text: Vec<u8> = reader.text(netcode::TextEnd::Terminator).collect();
        assert_eq!(text, b"print \"one\"\n".to_vec());
        assert_eq!(reader.byte(), Some(5));
        assert_eq!(reader.long(), Some(2));
        let text: Vec<u8> = reader.text(netcode::TextEnd::Terminator).collect();
        assert_eq!(text, b"print \"two\"\n".to_vec());
        assert_eq!(reader.byte(), Some(7)); // svc_snapshot
        assert_eq!(srv.seats()[0].reliable.sent, 2);
        assert!(srv.seats()[0].voice.queue.is_empty(), "voice written");
        let with_voice = composed.message.len();

        // Without queued voice the same snapshot is shorter:
        // voice rides after the body, inside the message.
        let composed = compose_at(&mut srv, &mut mem, &space, 10, -1);
        assert!(composed.message.len() < with_voice);

        // A voice packet past half the room left stays
        // queued, and the one behind it with it.
        srv.seats_mut()[0].voice.queue.push_back(VoicePacket {
            sender: 1,
            generation: 2,
            sequence: 4,
            frames: 4,
            flags: 0,
            data: vec![0; 9000],
        });
        let composed = compose_at(&mut srv, &mut mem, &space, 11, -1);
        assert!(!composed.message.is_empty());
        assert_eq!(srv.seats()[0].voice.queue.len(), 1);

        // A downloading seat's voice queue drains unsent.
        srv.seats_mut()[0].download.name = b"pak0.pk3".to_vec();
        let composed = compose_at(&mut srv, &mut mem, &space, 12, -1);
        assert!(!composed.message.is_empty());
        assert!(srv.seats()[0].voice.queue.is_empty());
        srv.seats_mut()[0].download.name.clear();

        // Overflow clears the message and warns; padding
        // past the message size is the honest way there.
        let padded = SnapshotFacts {
            pad_packets: 200_000,
            ..facts()
        };
        srv.seats_mut()[0].netchan.outgoing_sequence = 13;
        let composed = {
            let mut entities = guest_entities(&mut mem);
            let mut world = SnapshotWorld {
                world: &mut entities,
                space: &space,
            };
            srv.compose_snapshot(0, &mut world, &padded).unwrap()
        };
        assert!(composed.message.is_empty());
        assert!(composed.effects.contains(&console(
            false,
            b"WARNING: msg overflowed for Tester\n".to_vec()
        )));

        // Bot seats build and send nothing: reliable
        // commands unmarked, voice queue untouched, the
        // retained frame still built.
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        srv.seats_mut()[0].occupant = SeatOccupant::Bot;
        srv.post_server_command(0, b"print \"bot\"\n");
        srv.seats_mut()[0].voice.queue.push_back(VoicePacket {
            sender: 1,
            generation: 2,
            sequence: 3,
            frames: 4,
            flags: 0,
            data: vec![1],
        });
        let composed = compose_at(&mut srv, &mut mem, &space, 9, -1);
        assert!(composed.build_only);
        assert!(composed.message.is_empty());
        assert_eq!(srv.seats()[0].reliable.sent, 0);
        assert_eq!(srv.seats()[0].voice.queue.len(), 1);
        assert_eq!(srv.seats()[0].snapshot.ring.frame(9).entities.count, 1);
    }

    #[test]
    fn rate_msec_rounding_and_corrections() {
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        srv.seats_mut()[0].settings.rate = 10_000;
        srv.seats_mut()[0].netchan.last_sent_size = 1000;
        srv.seats_mut()[0].netchan.last_sent_at = 10_000;
        // IPv4 header 28: (1000 + 28) * 1000 / 10000 = 102.
        let wait = srv.rate_msec(0, &facts());
        assert_eq!(wait.wait, 102);
        assert!(!wait.correct_max_rate && !wait.correct_min_rate);
        // Elapsed time counts against it, never below zero.
        let later = SnapshotFacts {
            now_ms: 10_050,
            ..facts()
        };
        assert_eq!(srv.rate_msec(0, &later).wait, 52);
        let much_later = SnapshotFacts {
            now_ms: 99_000,
            ..facts()
        };
        assert_eq!(srv.rate_msec(0, &much_later).wait, 0);
        // IPv6 header 48: (1000 + 48) * 1000 / 10000 = 104.
        if let SeatOccupant::Client(peer) = &mut srv.seats_mut()[0].occupant {
            peer.kind = peer_kind::IP6;
        }
        assert_eq!(srv.rate_msec(0, &facts()).wait, 104);
        if let SeatOccupant::Client(peer) = &mut srv.seats_mut()[0].occupant {
            peer.kind = peer_kind::IP;
        }
        // Limits clamp then raise, in C's order; nonzero
        // limits under 1000 are corrected and reported.
        let limited = SnapshotFacts {
            rate: RateFacts {
                max_rate: 5000,
                min_rate: 0,
                timescale: 1.0,
                lan_force_rate: false,
            },
            ..facts()
        };
        assert_eq!(srv.rate_msec(0, &limited).wait, 205);
        let raised = SnapshotFacts {
            rate: RateFacts {
                max_rate: 5000,
                min_rate: 20_000,
                timescale: 1.0,
                lan_force_rate: false,
            },
            ..facts()
        };
        assert_eq!(srv.rate_msec(0, &raised).wait, 51);
        let corrected = SnapshotFacts {
            rate: RateFacts {
                max_rate: 500,
                min_rate: 10,
                timescale: 1.0,
                lan_force_rate: false,
            },
            ..facts()
        };
        let wait = srv.rate_msec(0, &corrected);
        assert!(wait.correct_max_rate && wait.correct_min_rate);
        assert_eq!(wait.wait, 1028, "metered at the corrected 1000");
        // Timescale truncates the scaled rate.
        let slow = SnapshotFacts {
            rate: RateFacts {
                timescale: 0.5,
                ..facts().rate
            },
            ..facts()
        };
        assert_eq!(srv.rate_msec(0, &slow).wait, 205);
        // A fragment send restamps size and time on the
        // mirror rate reads.
        srv.seats_mut()[0]
            .netchan
            .note_fragment_sent(false, 512, 10_000);
        assert_eq!(srv.seats()[0].netchan.last_sent_size, 512);
        assert_eq!(srv.seats()[0].netchan.last_sent_at, 10_000);
        assert_eq!(srv.rate_msec(0, &facts()).wait, 54);
    }

    #[test]
    fn send_round_turns_and_rate_delayed() {
        let mut srv = server();
        // Seat 0 stays free and absent. The rest are due
        // (last snapshot 100ms ago, interval 50) unless
        // named otherwise.
        for index in 1..8 {
            seat(&mut srv, index, SeatState::Active);
            srv.seats_mut()[index].timing.last_snapshot_at = 9_900;
        }
        srv.seats_mut()[1].timing.last_snapshot_at = 9_990; // not due
        srv.seats_mut()[2].download.name = b"pak0.pk3".to_vec();
        srv.seats_mut()[3].netchan.fragmenting = true; // backlog
        if let SeatOccupant::Client(peer) = &mut srv.seats_mut()[4].occupant {
            peer.kind = peer_kind::LOOPBACK;
        }
        srv.seats_mut()[4].snapshot.rate_delayed = true;
        // Seat 5 meters clear; seat 6's line is still full.
        srv.seats_mut()[6].netchan.last_sent_size = 10_000;
        srv.seats_mut()[6].netchan.last_sent_at = 9_999;
        // Seat 7 is LAN with forced rate: unmetered.
        srv.seats_mut()[7].netchan.last_sent_size = 10_000;
        srv.seats_mut()[7].netchan.last_sent_at = 9_999;
        let round = SnapshotFacts {
            rate: RateFacts {
                max_rate: 500,
                min_rate: 0,
                timescale: 1.0,
                lan_force_rate: true,
            },
            lan: &[false, false, false, false, false, false, false, true],
            ..facts()
        };
        let plan = srv.send_client_messages(&round);
        assert_eq!(
            plan.turns,
            vec![
                SeatTurn {
                    seat: 1,
                    send: false
                },
                SeatTurn {
                    seat: 2,
                    send: false
                },
                SeatTurn {
                    seat: 3,
                    send: false
                },
                SeatTurn {
                    seat: 4,
                    send: true
                },
                SeatTurn {
                    seat: 5,
                    send: true
                },
                SeatTurn {
                    seat: 6,
                    send: false
                },
                SeatTurn {
                    seat: 7,
                    send: true
                },
            ]
        );
        assert!(plan.correct_max_rate, "metered seats asked");
        assert!(!plan.correct_min_rate);
        assert!(srv.seats()[3].snapshot.rate_delayed, "backlog");
        assert!(!srv.seats()[4].snapshot.rate_delayed, "cleared on send");
        assert!(!srv.seats()[5].snapshot.rate_delayed, "cleared on send");
        assert!(srv.seats()[6].snapshot.rate_delayed, "metered skip");
        assert!(!srv.seats()[1].snapshot.rate_delayed, "not due: untouched");
        assert!(
            !srv.seats()[2].snapshot.rate_delayed,
            "downloading: untouched"
        );
    }

    #[test]
    fn ping_calculation_and_guest_write() {
        // Away 999, bot 0, person the mean of acknowledged
        // round trips capped at 999, none acknowledged 999;
        // only a person's ping is written to the guest.
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        seat(&mut srv, 1, SeatState::Active);
        srv.seats_mut()[1].occupant = SeatOccupant::Bot;
        seat(&mut srv, 2, SeatState::Primed);
        seat(&mut srv, 3, SeatState::Active);
        // Seat 0: acknowledged rounds 50 and 100, one
        // unacknowledged; the mean is 75.
        for (number, sent, acked) in [(1, 100, 150), (2, 200, 300), (3, 300, -1)] {
            let frame = srv.seats_mut()[0].snapshot.ring.frame_mut(number);
            frame.sent = sent;
            frame.acked = acked;
        }
        // Seat 3: a round trip past the cap.
        let frame = srv.seats_mut()[3].snapshot.ring.frame_mut(1);
        frame.sent = 0;
        frame.acked = 5000;
        let space = crate::world::tests::map();
        let mut mem = memory();
        // Guest ping words start at a sentinel only a person
        // overwrites.
        for index in 0..4 {
            put(&mut mem, PLAYERS_AT + index * 512 + 452, 777);
        }
        {
            let mut entities = guest_entities(&mut mem);
            let mut world = SnapshotWorld {
                world: &mut entities,
                space: &space,
            };
            srv.calc_pings(&mut world);
        }
        assert_eq!(srv.seats()[0].timing.ping, 75);
        assert_eq!(srv.seats()[1].timing.ping, 0, "bot");
        assert_eq!(srv.seats()[2].timing.ping, 999, "away");
        assert_eq!(srv.seats()[3].timing.ping, 999, "capped");
        let guest_ping = |mem: &[u8], index: usize| {
            i32::from_le_bytes(
                mem[PLAYERS_AT + index * 512 + 452..PLAYERS_AT + index * 512 + 452 + 4]
                    .try_into()
                    .unwrap(),
            )
        };
        assert_eq!(guest_ping(&mem, 0), 75, "person written");
        assert_eq!(guest_ping(&mem, 1), 777, "bot not written");
        assert_eq!(guest_ping(&mem, 2), 777, "away not written");
        assert_eq!(guest_ping(&mem, 3), 999, "capped person written");
    }

    #[test]
    fn timeout_drops_and_zombie_release() {
        // Silence past the timeout drops on the sixth
        // consecutive frame, not before; any heard frame
        // forgets the strikes; a zombie past its time frees
        // with the developer line; a last-heard time from the
        // future clamps to now.
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        seat(&mut srv, 1, SeatState::Zombie);
        seat(&mut srv, 2, SeatState::Active);
        // Server time is 10_000; seat 0 last heard long past
        // the 200s timeout, seat 1 past the 2s zombie time,
        // seat 2 heard from the future.
        srv.seats_mut()[0].timing.last_packet_at = -500_000;
        srv.seats_mut()[1].timing.last_packet_at = 7_999;
        srv.seats_mut()[2].timing.last_packet_at = 99_000;
        let facts = frame_facts();
        for round in 1..=5 {
            let outcome = srv.check_timeouts(&facts);
            assert!(outcome.dropped.is_empty(), "round {round}: not yet");
            if round == 1 {
                assert_eq!(outcome.freed, vec![1]);
                assert_eq!(srv.seats()[1].state, SeatState::Free);
                assert_eq!(
                    outcome.effects,
                    vec![console(
                        true,
                        b"Going from CS_ZOMBIE to CS_FREE for client 1\n".to_vec()
                    )]
                );
                assert_eq!(
                    srv.seats()[2].timing.last_packet_at,
                    10_000,
                    "future clamps to now"
                );
            }
        }
        assert_eq!(srv.seats()[0].timing.timeout_strikes, 5);
        // A heard frame forgets the strikes.
        srv.seats_mut()[0].timing.last_packet_at = 10_000;
        assert!(srv.check_timeouts(&facts).dropped.is_empty());
        assert_eq!(srv.seats()[0].timing.timeout_strikes, 0);
        // Silent again: the sixth consecutive frame drops.
        srv.seats_mut()[0].timing.last_packet_at = -500_000;
        for _ in 0..5 {
            assert!(srv.check_timeouts(&facts).dropped.is_empty());
        }
        let outcome = srv.check_timeouts(&facts);
        assert_eq!(outcome.dropped, vec![0]);
        // The domain names the drop; freeing is the host's,
        // after the full drop, so the seat still stands.
        assert_eq!(srv.seats()[0].state, SeatState::Active);
    }

    #[test]
    fn frame_tick_counts_at_fps_values() {
        // Banked time runs whole ticks only, remainder stays
        // banked; fps 20/30/60 tick lengths truncate as
        // schedule keeps them; fps below 1 corrects to 10;
        // timescale flooring corrects and ticks at 1ms; the
        // hold actions run no tick; pause only with at most
        // one non-bot seat; frame_msec waits from the float
        // setting, not the tick length.
        let mut srv = server();
        let facts = frame_facts();
        // fps 20: 50ms ticks; 120 banked runs 2, banks 20.
        let plan = srv.begin_frame(120, &facts);
        assert_eq!(plan.action, FrameAction::Run);
        assert_eq!((plan.ticks, plan.tick_ms), (2, 50));
        assert_eq!(srv.clocks().residual, 20);
        assert_eq!(plan.bot_frame_at, Some(5_000), "dedicated: map time");
        // The bank carries: 30 more completes a tick.
        let plan = srv.begin_frame(30, &facts);
        assert_eq!(plan.ticks, 1);
        assert_eq!(srv.clocks().residual, 0);
        // tick_clocks advances both clocks, returns map time.
        assert_eq!(srv.tick_clocks(50), 5_050);
        assert_eq!(srv.clocks().server_time, 10_050);
        // fps 30 ticks at 33, fps 60 at 16 (truncated).
        let plan = srv.begin_frame(99, &FrameFacts { fps: 30, ..facts });
        assert_eq!((plan.ticks, plan.tick_ms), (3, 33));
        let plan = srv.begin_frame(32, &FrameFacts { fps: 60, ..facts });
        assert_eq!((plan.ticks, plan.tick_ms), (2, 16));
        // fps below 1 corrects to 10 and says so.
        let plan = srv.begin_frame(100, &FrameFacts { fps: 0, ..facts });
        assert_eq!((plan.ticks, plan.tick_ms), (1, 100));
        assert!(plan.effects.contains(&FrameEffect::CorrectFps));
        // A timescale under a millisecond floors and corrects.
        let mut slow = facts;
        slow.snapshot.rate.timescale = 0.01;
        let plan = srv.begin_frame(3, &slow);
        assert_eq!((plan.ticks, plan.tick_ms), (3, 1));
        assert!(plan.effects.contains(&FrameEffect::CorrectTimescale(0.02)));
        // Killserver and not-running run nothing.
        let plan = srv.begin_frame(
            50,
            &FrameFacts {
                killserver: true,
                ..facts
            },
        );
        assert_eq!((plan.action, plan.ticks), (FrameAction::KillServer, 0));
        let plan = srv.begin_frame(
            50,
            &FrameFacts {
                running: false,
                ..facts
            },
        );
        assert_eq!((plan.action, plan.ticks), (FrameAction::NotRunning, 0));
        // Holds run no tick; a pending restart clears.
        srv.clocks_mut().restart_at = 5_050;
        let plan = srv.begin_frame(50, &facts);
        assert_eq!(plan.action, FrameAction::Hold(Hold::Restart));
        assert_eq!(plan.ticks, 0);
        assert_eq!(srv.clocks().restart_at, 0);
        assert_eq!(plan.bot_frame_at, None, "dedicated bot waits for ticks");
        srv.clocks_mut().server_time = crate::schedule::CLOCK_LIMIT + 1;
        let plan = srv.begin_frame(50, &facts);
        assert_eq!(plan.action, FrameAction::Hold(Hold::ClockWraps));
        srv.clocks_mut().server_time = 10_050;
        // A listen server names the bot frame before the hold,
        // at map time plus residual.
        srv.clocks_mut().restart_at = 5_050;
        let plan = srv.begin_frame(
            50,
            &FrameFacts {
                dedicated: false,
                ..facts
            },
        );
        assert_eq!(plan.action, FrameAction::Hold(Hold::Restart));
        assert_eq!(plan.bot_frame_at, Some(5_050 + 150));
        // Pause: one non-bot seat pauses and sets the cvar;
        // two do not, and clear it.
        seat(&mut srv, 0, SeatState::Active);
        let paused = FrameFacts {
            cl_paused: true,
            ..facts
        };
        let plan = srv.begin_frame(50, &paused);
        assert_eq!(plan.action, FrameAction::Paused);
        assert!(plan.effects.contains(&FrameEffect::SetPaused(true)));
        seat(&mut srv, 1, SeatState::Active);
        srv.seats_mut()[1].occupant = SeatOccupant::Bot;
        let plan = srv.begin_frame(50, &paused);
        assert_eq!(plan.action, FrameAction::Paused, "a bot does not count");
        seat(&mut srv, 2, SeatState::Connected);
        let plan = srv.begin_frame(
            50,
            &FrameFacts {
                sv_paused: true,
                ..paused
            },
        );
        assert_eq!(plan.action, FrameAction::Run);
        assert!(plan.effects.contains(&FrameEffect::SetPaused(false)));
        // frame_msec waits from the float setting: fps 30
        // waits 33, not the 33ms tick by coincidence of
        // truncation, and a fractional setting counts.
        srv.clocks_mut().residual = 10;
        assert_eq!(srv.frame_msec(Some(30.0)), 23);
        assert_eq!(srv.frame_msec(Some(7.5)), 123);
        assert_eq!(srv.frame_msec(Some(20.0)), 40);
        assert_eq!(srv.frame_msec(None), 1);
        srv.clocks_mut().residual = 60;
        assert_eq!(srv.frame_msec(Some(20.0)), 0);
        // Heartbeat gate: public and due settles the next.
        let public = HeartbeatFacts {
            public: true,
            masters: &[],
            master_names: &[],
            message: b"QuakeArena-1",
        };
        srv.clocks_mut().next_heartbeat = 10_050;
        assert!(!srv.heartbeat_due(&HeartbeatFacts {
            public: false,
            ..public
        }));
        assert!(srv.heartbeat_due(&public));
        assert_eq!(srv.clocks().next_heartbeat, 310_050);
        assert!(!srv.heartbeat_due(&public), "not due again yet");
        // Changed info texts settle and name present seats.
        let plan = srv.begin_frame(
            0,
            &FrameFacts {
                serverinfo: Some(b"\\sv_hostname\\test"),
                ..facts
            },
        );
        assert!(plan.effects.contains(&FrameEffect::TellConfigstring {
            entry: 0,
            seats: vec![0, 1],
        }));
        // Unchanged text tells nobody.
        let plan = srv.begin_frame(
            0,
            &FrameFacts {
                serverinfo: Some(b"\\sv_hostname\\test"),
                ..facts
            },
        );
        assert!(
            !plan
                .effects
                .iter()
                .any(|effect| matches!(effect, FrameEffect::TellConfigstring { .. }))
        );
    }

    #[test]
    #[ignore = "M3.6: ledger carries entity hashes only, no snapshot entity set"]
    fn snapshot_entity_set_matches_c_ledger_sample() {
        // Provenance checked 2026-12-24 before asserting
        // anything: the pre-flip C ledger sample on the host
        // (harness/out/bot-match/run1.jsonl, seed 1337,
        // 2400 ticks) carries per-tick hashes only
        // (`entities`, `players`, `packets` are 64-bit
        // hashes, sv_harness.c), never a snapshot's chosen
        // entity set, and no other recorded ledger on the
        // host carries one either. Comparing the dry run's
        // chosen set against C therefore needs a recording
        // that names the set: the harness observer surface
        // (M3.7) or the flip comparison (M3.12). No bytes
        // are invented here; this stays ignored until one
        // of those records the set.
        todo!("M3.6: ledger entity set")
    }

    #[test]
    fn snapshot_and_pings_work_on_native_world_with_zero_full_entity_copies() {
        use core::cell::Cell;
        use game_api::{EntityBody, EntityClip, EntitySnapshotMeta, NativeWorld, SharedEntity};

        struct CountingWorld {
            inner: NativeWorld,
            full_copies: Cell<usize>,
            linked_checks: Cell<usize>,
            meta_reads: Cell<usize>,
            portal_reads: Cell<usize>,
            state_reads: Cell<usize>,
        }
        impl WorldEntities for CountingWorld {
            fn count(&self) -> usize {
                self.inner.count()
            }
            fn entity(&self, number: usize) -> SharedEntity {
                self.full_copies.set(self.full_copies.get() + 1);
                self.inner.entity(number)
            }
            fn is_linked(&self, number: usize) -> bool {
                self.linked_checks.set(self.linked_checks.get() + 1);
                self.inner.is_linked(number)
            }
            fn sv_flags(&self, number: usize) -> i32 {
                self.inner.sv_flags(number)
            }
            fn abs_bounds(&self, number: usize) -> ([f32; 3], [f32; 3]) {
                self.inner.abs_bounds(number)
            }
            fn entity_body(&self, number: usize) -> EntityBody {
                self.inner.entity_body(number)
            }
            fn entity_clip(&self, number: usize) -> EntityClip {
                self.inner.entity_clip(number)
            }
            fn snapshot_meta(&self, number: usize) -> EntitySnapshotMeta {
                self.meta_reads.set(self.meta_reads.get() + 1);
                self.inner.snapshot_meta(number)
            }
            fn portal_fields(&self, number: usize) -> ([f32; 3], [f32; 3], i32) {
                self.portal_reads.set(self.portal_reads.get() + 1);
                self.inner.portal_fields(number)
            }
            fn entity_state(&self, number: usize) -> abi::EntityState {
                self.state_reads.set(self.state_reads.get() + 1);
                self.inner.entity_state(number)
            }
            fn set_linked(&mut self, number: usize, linked: bool) {
                self.inner.set_linked(number, linked);
            }
            fn bump_linkcount(&mut self, number: usize) {
                self.inner.bump_linkcount(number);
            }
            fn set_solid(&mut self, number: usize, solid: i32) {
                self.inner.set_solid(number, solid);
            }
            fn set_abs_box(&mut self, number: usize, absmin: [f32; 3], absmax: [f32; 3]) {
                self.inner.set_abs_box(number, absmin, absmax);
            }
            fn set_number(&mut self, number: usize, number_value: i32) {
                self.inner.set_number(number, number_value);
            }
            fn set_bounds(&mut self, number: usize, mins: [f32; 3], maxs: [f32; 3]) {
                self.inner.set_bounds(number, mins, maxs);
            }
            fn set_contents(&mut self, number: usize, contents: i32) {
                self.inner.set_contents(number, contents);
            }
            fn set_bmodel(&mut self, number: usize, bmodel: bool) {
                self.inner.set_bmodel(number, bmodel);
            }
            fn set_modelindex(&mut self, number: usize, modelindex: i32) {
                self.inner.set_modelindex(number, modelindex);
            }
            fn set_sv_flags(&mut self, number: usize, sv_flags: i32) {
                self.inner.set_sv_flags(number, sv_flags);
            }
            fn player_count(&self) -> usize {
                self.inner.player_count()
            }
            fn player_state(&self, seat: usize) -> abi::PlayerState {
                self.inner.player_state(seat)
            }
            fn write_player_ping(&mut self, seat: usize, ping: i32) {
                self.inner.write_player_ping(seat, ping);
            }
        }

        let space = crate::world::tests::map();
        let mut srv = server();
        seat(&mut srv, 0, SeatState::Active);
        let mut native = NativeWorld::new(ENTITIES, 8);
        // Seat 0 player state: client 0 at x=64, viewheight=26.
        native.players[0][35] = abi::Word::from_i32(0);
        native.players[0][5] = abi::Word::from_f32(64.0);
        native.players[0][41] = abi::Word::from_i32(26);
        // Linked visible entity 3 with wrong s.number (must be fixed)
        // plus linked hidden entity 4.
        native.entities[3].linked = true;
        native.entities[3].set_number(99);
        native.entities[3].state[1] = abi::Word::from_i32(7);
        footprint(&mut srv, 3, 0, 0);
        native.entities[4].linked = true;
        native.entities[4].set_number(4);
        native.entities[4].sv_flags = SVF_NOCLIENT;
        footprint(&mut srv, 4, 0, 0);

        let mut counting = CountingWorld {
            inner: native,
            full_copies: Cell::new(0),
            linked_checks: Cell::new(0),
            meta_reads: Cell::new(0),
            portal_reads: Cell::new(0),
            state_reads: Cell::new(0),
        };
        let composed = {
            let mut world = SnapshotWorld {
                world: &mut counting,
                space: &space,
            };
            srv.compose_snapshot(0, &mut world, &facts()).unwrap()
        };
        assert!(!composed.message.is_empty());
        assert_eq!(counting.inner.entities[3].number(), 3);
        assert_eq!(
            counting.full_copies.get(),
            0,
            "compose_snapshot must not copy SharedEntity"
        );
        assert_eq!(counting.linked_checks.get(), ENTITIES);
        assert_eq!(
            counting.meta_reads.get(),
            2,
            "only linked entities read meta"
        );
        assert_eq!(counting.portal_reads.get(), 0, "no portal entities present");
        assert_eq!(
            counting.state_reads.get(),
            1,
            "only chosen visible entities copy EntityState"
        );

        let frame = srv.seats_mut()[0].snapshot.ring.frame_mut(1);
        frame.sent = 1000;
        frame.acked = 1045;
        {
            let mut world = SnapshotWorld {
                world: &mut counting,
                space: &space,
            };
            srv.calc_pings(&mut world);
        }
        assert_eq!(srv.seats()[0].timing.ping, 45);
        assert_eq!(counting.inner.players[0][113].as_i32(), 45);
        assert_eq!(counting.full_copies.get(), 0);
    }
}
