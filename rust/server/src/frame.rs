//! Snapshots, rate, schedule, liveness, and the frame body (M3.6
//! scaffold: binding signatures, `todo!()` bodies, ignored
//! acceptance tests; the fill may split snapshot-build from
//! frame/schedule against this shape).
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

use collision::Space;

use crate::bulletin::Reader as BulletinReader;
use crate::challenges::Peer;
use crate::lobby::Line;
use crate::report::Basis;
use crate::schedule::Hold;
use crate::server::{SeatEffect, Server};
use crate::world::{GuestEntities, PlayerLayout};

/// Entities one snapshot may hold (`MAX_SNAPSHOT_ENTITIES`,
/// qcommon.h). Picks past the limit are silently dropped in
/// traversal order (`sight::Picker` keeps that rule).
pub const MAX_SNAPSHOT_ENTITIES: usize = 256;

/// Area-mask bytes a retained frame keeps
/// (`MAX_MAP_AREA_BYTES`); `report` sends at most this many.
pub const AREA_BYTES: usize = 32;

/// The guest world one snapshot or frame reads: the entity view
/// and the player-state layout over the same guest slice, plus
/// the collision world borrowed for the call. The host builds
/// this per entry from the VM memory and the map world it
/// borrows (M3.7 wires the product's; the dry run supplies a
/// synthetic map and a scripted guest slice). One bundle, so
/// no caller can hand the domain entities from one map and
/// areas from another.
pub struct SnapshotWorld<'a> {
    pub guest: GuestEntities<'a>,
    pub players: PlayerLayout,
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
    pub fn resize_snapshot_entities(&mut self, _max_clients: usize, _dedicated: bool) {
        todo!("M3.6: entity-state ring sizing")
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
        _seat: usize,
        _world: &mut SnapshotWorld<'_>,
        _facts: &SnapshotFacts<'_>,
    ) -> Result<BuiltSnapshot, SnapshotFault> {
        todo!("M3.6: snapshot build")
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
        _seat: usize,
        _world: &mut SnapshotWorld<'_>,
        _facts: &SnapshotFacts<'_>,
    ) -> Result<ComposedSnapshot, SnapshotFault> {
        todo!("M3.6: snapshot composition")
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
    pub fn rate_msec(&self, _seat: usize, _facts: &SnapshotFacts<'_>) -> RateWait {
        todo!("M3.6: rate wait")
    }

    /// Whose turn it is to be sent a snapshot
    /// (`SV_SendClientMessages` decisions over
    /// `pacing::Client::turn`, with `rate_msec` asked where
    /// the turn says meter). Settles `rate_delayed` on
    /// skipped seats; sending and clock-stamping are the
    /// host's, through [`Server::compose_snapshot`] and the
    /// wrapper.
    pub fn send_client_messages(&mut self, _facts: &SnapshotFacts<'_>) -> SendPlan {
        todo!("M3.6: send round decisions")
    }

    /// The ping shown for every seat (`SV_CalcPings` over
    /// `liveness::ping` and the retained frames' round
    /// trips), stored on the seat and written into the guest
    /// player state for a person, as C writes `ps->ping`.
    /// Away and bot seats show 999 and 0 and are not written.
    pub fn calc_pings(&mut self, _world: &mut SnapshotWorld<'_>) {
        todo!("M3.6: ping calculation")
    }

    /// Judges every seat's silence (`SV_CheckTimeouts` over
    /// `liveness::Silence`): zombie release, timeout strikes,
    /// and the drop list. See [`TimeoutOutcome`].
    pub fn check_timeouts(&mut self, _facts: &FrameFacts<'_>) -> TimeoutOutcome {
        todo!("M3.6: timeout judgment")
    }

    /// Everything before the tick loop (`SV_Frame` down to
    /// the game simulation): killserver, not-running, pause,
    /// fps and timescale correction, banking `msec`, the
    /// listen-server bot frame point, the schedule hold, and
    /// the serverinfo/systeminfo configstring settle through
    /// the bulletin. See [`FramePlan`].
    pub fn begin_frame(&mut self, _msec: i32, _facts: &FrameFacts<'_>) -> FramePlan {
        todo!("M3.6: frame head")
    }

    /// Advances both clocks by one tick and returns the map
    /// time the game frame runs at. The host calls this once
    /// per tick, then `GAME_RUN_FRAME` with the returned
    /// time, index-based, holding no reference across the
    /// call.
    pub fn tick_clocks(&mut self, _tick_ms: i32) -> i32 {
        todo!("M3.6: tick clocks")
    }

    /// Everything after the tick loop: timeouts, the send
    /// round, and the heartbeat verdict, in C's order. See
    /// [`FinishPlan`].
    pub fn finish_frame(&mut self, _facts: &FrameFacts<'_>) -> FinishPlan {
        todo!("M3.6: frame tail")
    }

    /// Milliseconds until the next frame is due
    /// (`SV_FrameMsec` over `schedule::wait` and the banked
    /// residual). `None` is C's null `sv_fps`, which answers
    /// 1; the product always has the cvar, so the arm exists
    /// only to keep C's shape honest.
    pub fn frame_msec(&self, _fps_value: Option<f32>) -> i32 {
        todo!("M3.6: frame interval")
    }

    /// Whether a master heartbeat goes out now, settling the
    /// next due time when it does (`SV_MasterHeartbeat`'s
    /// gate: public server, due time reached; the send
    /// itself is the host's OOB path to the resolved
    /// masters). Arming from seat lifecycle effects sets the
    /// due time in the past, as C arms it.
    pub fn heartbeat_due(&mut self, _facts: &HeartbeatFacts<'_>) -> bool {
        todo!("M3.6: heartbeat gate")
    }

    /// Posts a changed configstring entry and names the
    /// seats to tell now, through the bulletin. The frame's
    /// serverinfo/systeminfo settle and the game trap
    /// (M3.7) share this; `readers` is built by the caller
    /// from seat state and guest flags, as the bulletin
    /// already expects.
    pub fn post_configstring(
        &mut self,
        _entry: usize,
        _text: &[u8],
        _live: bool,
        _readers: &[BulletinReader],
    ) -> Result<Option<Vec<usize>>, crate::bulletin::BadEntry> {
        todo!("M3.6: configstring settle")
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
    // Acceptance tests for the M3.6 fill. Each is ignored
    // until the body it names lands; deleting one is a defect
    // report, not an edit.

    #[test]
    #[ignore = "M3.6 fill: snapshot build"]
    fn entity_choice_sets_match_c_rules() {
        // Linked entities only; SVF_NOCLIENT never; single,
        // not-single, and mask audiences; broadcast always and
        // never opens its portal; PVS cluster and joined-area
        // gates; portal recursion with range; the viewer's own
        // entity excluded; dedup across portal views; the
        // 256 limit drops in traversal order; the final set
        // ascending. Zombie and entity-less seats build empty.
        todo!("M3.6: entity choice sets")
    }

    #[test]
    #[ignore = "M3.6 fill: snapshot composition"]
    fn delta_basis_fallbacks() {
        // No acknowledgement or not active: full resend.
        // Acknowledgement 29+ messages old: too old, developer
        // line, full resend. Acknowledged span overwritten in
        // the shared ring: developer line, full resend.
        // Otherwise delta against the acknowledged frame, age
        // byte wrapping as C cuts it.
        todo!("M3.6: delta basis fallback")
    }

    #[test]
    #[ignore = "M3.6 fill: snapshot composition"]
    fn snapshot_byte_composition_order() {
        // lastClientCommand long, reliable commands oldest
        // first, snapshot body, voice packets within half the
        // room left, wrapper svc_EOF last. Overflow clears
        // the message and warns. A downloading seat's voice
        // queue drains unsent. Bot seats build and send
        // nothing.
        todo!("M3.6: snapshot byte order")
    }

    #[test]
    #[ignore = "M3.6 fill: rate"]
    fn rate_msec_rounding_and_corrections() {
        // Header by address family, limits clamped and raised
        // in C's order, nonzero limits under 1000 corrected
        // and reported, timescale truncation, wait never
        // negative, fragment sends restamp size and time.
        todo!("M3.6: rate msec rounding")
    }

    #[test]
    #[ignore = "M3.6 fill: liveness"]
    fn ping_calculation_and_guest_write() {
        // Away 999, bot 0, person the mean of acknowledged
        // round trips capped at 999, none acknowledged 999;
        // only a person's ping is written to the guest.
        todo!("M3.6: ping calculation")
    }

    #[test]
    #[ignore = "M3.6 fill: liveness"]
    fn timeout_drops_and_zombie_release() {
        // Silence past the timeout drops on the sixth
        // consecutive frame, not before; any heard frame
        // forgets the strikes; a zombie past its time frees
        // with the developer line; a last-heard time from the
        // future clamps to now.
        todo!("M3.6: timeout drops")
    }

    #[test]
    #[ignore = "M3.6 fill: frame body"]
    fn frame_tick_counts_at_fps_values() {
        // Banked time runs whole ticks only, remainder stays
        // banked; fps 20/30/60 tick lengths truncate as
        // schedule keeps them; fps below 1 corrects to 10;
        // timescale flooring corrects and ticks at 1ms; the
        // hold actions run no tick; pause only with at most
        // one non-bot seat; frame_msec waits from the float
        // setting, not the tick length.
        todo!("M3.6: frame tick counts")
    }

    #[test]
    #[ignore = "M3.6 fill: frame body"]
    fn send_round_turns_and_rate_delayed() {
        // Not due, downloading, backlog, unmetered, and
        // metered seats in one round; rate_delayed set on
        // backlog and metered skips, cleared on send; seat
        // order preserved; free seats absent.
        todo!("M3.6: send round turns")
    }

    #[test]
    #[ignore = "M3.6 fill: snapshot build"]
    fn snapshot_entity_set_matches_c_ledger_sample() {
        // Provenance, recorded before the fill asserts
        // anything: a C ledger sample of the same seed from
        // the pre-flip build (harness/out, bot-match seed
        // 1337), frame N's entity set read from the ledger's
        // snapshot record, compared against the dry run's
        // chosen set for the same frame. No bytes are
        // invented here; if the ledger does not carry the
        // set, the fill records the sample first and names
        // the file in the progress entry.
        todo!("M3.6: ledger entity set")
    }
}
