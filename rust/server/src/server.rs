//! The server's domain state in one owner: seats, configstrings, the
//! reliable-command outbox, the snapshot ring, entity sectors,
//! per-entity server data, and the connectionless lobby. The decision
//! modules around this file become pieces `Server` calls directly
//! instead of C calling them through seams (M3.2-M3.9 fill the
//! behavior; this is the M3.1 skeleton they build against).
//!
//! Game entities and player states are not here: they stay in guest
//! memory where `LocateGameData` puts them, and the host reads them
//! through `abi` views. What lives here is what C kept outside the
//! guest, indexed by seat or entity number. Nothing mirrors
//! `client_t`/`svs` field by field.

use alloc::vec::Vec;

use crate::bulletin::Bulletin;
use crate::challenges::Peer;
use crate::lobby::{Connect, Line, Lobby};
use crate::outbox::Outbox;
use crate::sectors::Sectors;

/// Where a seat is in its lifecycle (`clientState_t`, server.h:119).
/// Declaration order is C's, so `>= Connected` comparisons carry over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum SeatState {
    #[default]
    Free,
    Zombie,
    Connected,
    Primed,
    Active,
}

/// Who sits in a seat. A bot has no network peer (`NA_BOT`); `Nobody`
/// is a slot no connect has claimed yet. A freed or game-refused slot
/// keeps its last occupant as residue, exactly as C leaves the
/// `client_t` contents in place (sv_client.c:683, :712).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SeatOccupant {
    #[default]
    Nobody,
    Client(Peer),
    Bot,
}

/// What the seat's userinfo was read as (`SV_UserinfoChanged` through
/// the `settings` module). The name lives on [`SeatSlot`] itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SeatSettings {
    /// Bytes per second the client may be sent (`rate`).
    pub rate: i32,
    /// Milliseconds between snapshots (`snapshotMsec`); zero until the
    /// first userinfo read sets it.
    pub snapshot_msec: i32,
    /// The client takes voice (`hasVoip`; computed even though the
    /// web build has no `USE_VOIP`, because `settings` decides it).
    pub voice: bool,
}

/// The seat's clocks, all in server time (`svs.time`) unless noted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SeatTiming {
    /// When the connection started (`lastConnectTime`); the lobby's
    /// reconnect limit reads it through `Facts`.
    pub connected_at: i32,
    /// When a packet was last received (`lastPacketTime`); zombie
    /// release and timeouts (M3.6) judge silence from it.
    pub last_packet_at: i32,
    /// When the last snapshot was sent (`lastSnapshotTime`); zero
    /// means send one immediately.
    pub last_snapshot_at: i32,
    /// Consecutive timeout strikes (`timeoutCount`, M3.6).
    pub timeout_strikes: i32,
    /// The ping shown for the seat (`ping`, M3.6).
    pub ping: i32,
    /// The client's previous server time (`oldServerTime`, M3.6).
    pub old_server_time: i32,
}

/// Reliable-command bookkeeping. The command texts themselves live in
/// [`Outbox`], not here (C's `reliableCommands` array is already
/// Rust-owned); M3.4 owns the sequencing rules.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeatReliable {
    /// Last command added (`reliableSequence`).
    pub sequence: i32,
    /// Last command the client acknowledged (`reliableAcknowledge`).
    pub acknowledge: i32,
    /// Last command sent (`reliableSent`).
    pub sent: i32,
    /// Netchan outgoing sequence of the gamestate message
    /// (`gamestateMessageNum`); -1 forces a gamestate retransmit.
    pub gamestate_message: i32,
    /// Last reliable client command received (`lastClientCommand`).
    pub last_client_command: i32,
    /// Its text (`lastClientCommandString`, M3.4).
    pub last_client_command_text: Vec<u8>,
    /// Server time when another reliable command is allowed
    /// (`nextReliableTime`, M3.4).
    pub next_at: i32,
}

/// Snapshot bookkeeping hooks. The retained frames C kept in
/// `frames[PACKET_BACKUP]` are M3.6's design (with [`SnapshotRing`]);
/// only the scalar hooks the lifecycle touches are named here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SeatSnapshot {
    /// Frame the last usercmd message named (`deltaMessage`); -1 on
    /// entering the world.
    pub delta_message: i32,
    /// Last snapshot message the client acknowledged
    /// (`messageAcknowledge`, M3.6).
    pub message_acknowledge: i32,
    /// Last message number received (`lastMessageNum`, M3.6).
    pub last_message_num: i32,
    /// The next snapshot time was set by rate, not interval
    /// (`rateDelayed`, M3.6).
    pub rate_delayed: bool,
}

/// Download state placeholder: M3.5 designs it (name, size, blocks,
/// EOF, ack times). Only whether a download is open is named now,
/// because freeing a seat must close it (sv_client.c:743).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SeatDownload {
    pub open: bool,
}

/// Purity placeholder: M3.5 owns the judgment; gamestate (M3.4)
/// resets both fields (sv_client.c:866).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SeatPurity {
    pub authentic: i32,
    pub got_cp: bool,
}

/// Netchan state placeholder: M3.4 designs the wrapper (sequences,
/// fragment queue) over the `Engine` netchan services, which are
/// keyed by seat index. Named here so the seat is its owner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SeatNetchan {}

/// One seat slot: what C kept in `client_t` outside the guest,
/// grouped by meaning. Seats are named by index into
/// [`Server::seats`] everywhere, never by reference held across a
/// game call. The index is the client number and the entity number.
///
/// Deliberately omitted from `client_t` (server.h:135):
/// `gentity` (the entity number is the seat index; guest state stays
/// in guest memory), `reliableCommands` texts ([`Outbox`] owns them),
/// `csUpdated` ([`Bulletin`] owns what a seat is owed),
/// `downloadBlocks` buffers and the VoIP queues (M3.5 / no `USE_VOIP`
/// in the web build), `frames[PACKET_BACKUP]` (M3.6 designs the
/// retained frames), and the netchan fragment-queue pointers (M3.4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeatSlot {
    pub state: SeatState,
    pub occupant: SeatOccupant,
    /// The client's qport (`netchan.qport`); reconnect matching
    /// reads it (sv_client.c:591).
    pub qport: i32,
    /// The challenge the connect quoted (`challenge`).
    pub challenge: i32,
    /// Speaking the legacy protocol (`compat`, LEGACY_PROTOCOL).
    pub compat: bool,
    /// The userinfo as last set, corrections included.
    pub userinfo: Vec<u8>,
    /// The name extracted from the userinfo, cut to the settings
    /// module's limit.
    pub name: Vec<u8>,
    pub settings: SeatSettings,
    pub timing: SeatTiming,
    pub reliable: SeatReliable,
    pub snapshot: SeatSnapshot,
    pub download: SeatDownload,
    pub purity: SeatPurity,
    pub netchan: SeatNetchan,
    /// The last usercmd received, as bytes until M3.4 designs the
    /// type (`lastUsercmd`); zeroed on entering without one.
    pub last_usercmd: Vec<u8>,
}

impl SeatSlot {
    /// A free slot.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> SeatState {
        self.state
    }

    pub fn set_state(&mut self, state: SeatState) {
        self.state = state;
    }

    pub fn is_bot(&self) -> bool {
        matches!(self.occupant, SeatOccupant::Bot)
    }
}

/// Plain values a connect is judged with, read by the host from the
/// runtime console and the packet's address. Never cvar pointers.
#[derive(Clone, Copy, Debug)]
pub struct ConnectFacts<'a> {
    /// `sv_privateClients`: slots reserved at the front.
    pub private_clients: i32,
    /// `sv_privatePassword`; empty means no password opens the
    /// reserved slots (sv_client.c:618).
    pub private_password: &'a [u8],
    /// `NET_IsLocalAddress(from)`: a local connect that finds the
    /// server full of non-bots raises instead of being refused.
    pub local: bool,
    /// What userinfo reading needs (address stamp, rate, fps).
    pub userinfo: UserinfoFacts<'a>,
}

/// Plain values userinfo reading needs (`SV_UserinfoChanged`,
/// sv_client.c:1838).
#[derive(Clone, Copy, Debug)]
pub struct UserinfoFacts<'a> {
    /// On the LAN of a non-public server that forces no rate there
    /// (`Sys_IsLANAddress && com_dedicated != 2 &&
    /// sv_lanForceRate == 1`, computed by the host).
    pub unthrottled: bool,
    /// How the address is stamped into the userinfo: `localhost` for
    /// a local client, else `NET_AdrToString` (host-spelled, E7).
    pub address_text: &'a [u8],
    /// `sv_fps`.
    pub fps: i32,
}

/// One thing the host performs for the domain, in C's order. Effects
/// are values: the domain never calls the engine or the game, so the
/// host can interleave game calls between effect batches exactly
/// where C did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeatEffect {
    /// Print a console line.
    Console(Line),
    /// Send an out-of-band payload to a peer (`NET_OutOfBandPrint`;
    /// the host frames it, M3.4).
    Reply { to: Peer, payload: Vec<u8> },
    /// A reliable server command to every seat
    /// (`SV_SendServerCommand(NULL, ...)`; posted through [`Outbox`]).
    Broadcast(Vec<u8>),
    /// A reliable server command to one seat.
    ToSeat { seat: usize, command: Vec<u8> },
    /// Send a heartbeat to the master soon (`SV_Heartbeat_f` only
    /// arms `nextHeartbeatTime`; the host owns that clock).
    Heartbeat,
    /// Close the seat's download (`SV_CloseDownload`, M3.5).
    CloseDownload { seat: usize },
    /// Free the seat's queued netchan fragments
    /// (`SV_Netchan_FreeQueue`, M3.4).
    FreeNetchanQueue { seat: usize },
    /// Clear the seat's userinfo configstring
    /// (`SV_SetUserinfo(seat, "")`, posted through [`Bulletin`]).
    ClearUserinfo { seat: usize },
    /// Resend every configstring to the seat
    /// (`SV_UpdateConfigstrings` on entering the world, M3.4).
    ResendConfigstrings { seat: usize },
    /// Release the bot seat's game-side marks (`SV_BotFreeClient`'s
    /// `SVF_BOT` clear; state and name are domain work).
    BotFree { seat: usize },
}

/// How far a connect got before the game must be asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectStep {
    /// No seat: perform the effects (the `Server is full` reply and
    /// its developer line, sv_client.c:655).
    Refused { effects: Vec<SeatEffect> },
    /// A local connect found every usable seat held by a bot: drop
    /// this seat with reason `only bots on server`
    /// (sv_client.c:645), then call `begin_connect` again with the
    /// same arguments, which then reaches `AskGame`. The drop is a
    /// full drop, game disconnect included, and it must finish
    /// before the slot is prepared for the new client.
    EvictBot { seat: usize },
    /// The seat is prepared (zeroed, occupant, challenge, userinfo,
    /// outbox and configstrings reset) and still `Free`, as C leaves
    /// it until the game accepts (sv_client.c:683). Ask the game
    /// (`GAME_CLIENT_CONNECT`, first time, not a bot), then
    /// [`Server::settle_connect`]. `reconnect` names the same-address
    /// reuse path (sv_client.c:591): no game disconnect is called
    /// for the previous occupant, as C's is commented out.
    AskGame { seat: usize, reconnect: bool },
    /// A local connect found the server full of non-bots:
    /// `Com_Error(ERR_FATAL, "server is full on local connect")`
    /// (sv_client.c:649), returned as a value for the host to raise
    /// after unwinding.
    FatalLocal { message: Vec<u8> },
}

/// The game's verdict on a connect, mapped by the host from
/// `GameAnswer`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameVerdict {
    Accepted,
    /// Refused, with the denial text the client is shown, byte-exact.
    Refused(Vec<u8>),
}

/// How a connect settled after the game's verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectOutcome {
    /// The game refused: the seat stays `Free` with the prepared
    /// residue in place (sv_client.c:712); effects carry the
    /// `print\n<reason>\n` reply and the developer line.
    Refused {
        seat: usize,
        effects: Vec<SeatEffect>,
    },
    /// Connected: userinfo read, `connectResponse` replied, state
    /// `Connected`, clocks set, heartbeat armed if first or last
    /// (sv_client.c:706). Effects are in C's order.
    Connected {
        seat: usize,
        effects: Vec<SeatEffect>,
    },
    /// The userinfo read dropped the seat (overlong stamp,
    /// sv_client.c:1878) inside an otherwise accepted connect. C
    /// then still sends `connectResponse` and sets the state back
    /// to `Connected` (sv_client.c:715), resurrecting the zombie.
    /// The host performs the full drop for `reason` (game
    /// disconnect included), then calls
    /// [`Server::finish_connect_after_drop`]. `effects` precede the
    /// drop in C's order.
    DropThenFinish {
        seat: usize,
        reason: Vec<u8>,
        effects: Vec<SeatEffect>,
    },
}

/// How far a drop got before the game must be told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropStep {
    /// Already a zombie: C returns at once (sv_client.c:778), no
    /// effects, no game call.
    AlreadyZombie,
    /// Challenge forgotten (non-bot), seat freed of download and
    /// queue, reliable sequence rewound, and the broadcast print is
    /// in `effects`. Tell the game (`GAME_CLIENT_DISCONNECT`), then
    /// [`Server::finish_drop`]. The print precedes the game call in
    /// C (sv_client.c:817), so the host performs `effects` first.
    AskGame {
        seat: usize,
        effects: Vec<SeatEffect>,
    },
}

/// How a userinfo update settled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserinfoOutcome {
    /// Read and applied; effects carry any lost-correction lines.
    Updated { effects: Vec<SeatEffect> },
    /// The address stamp did not fit: drop the seat with `reason`
    /// (`userinfo string length exceeded`, sv_client.c:1878).
    /// Effects precede the drop.
    Drop {
        reason: Vec<u8>,
        effects: Vec<SeatEffect>,
    },
}

/// Per-entity server data C kept outside the guest: link state, sector
/// filing, snapshot bookkeeping. Minimal placeholder until M3.3 (world)
/// and M3.6 (snapshots) design it; indexed by entity number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntityData {
    /// The entity is linked into the world (M3.3 owns the meaning).
    pub linked: bool,
}

/// One kept snapshot frame's identity. Placeholder until M3.6 designs
/// what the ring actually retains for delta encoding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotFrame {
    pub number: i32,
    pub time: i32,
}

/// The snapshot ring: frames kept so later snapshots can delta against
/// them. M3.6 owns retention and contents; the skeleton only holds the
/// frames in order.
#[derive(Clone, Debug, Default)]
pub struct SnapshotRing {
    frames: Vec<SnapshotFrame>,
}

impl SnapshotRing {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn frames(&self) -> &[SnapshotFrame] {
        &self.frames
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }
}

/// The domain state of one server. Constructed empty; spawn (M3.10)
/// sizes the seat and entity arrays and resets the sectors for the
/// map's world box.
#[derive(Default)]
pub struct Server {
    lobby: Lobby,
    /// Configstrings: what clients are told, and what each seat is owed.
    bulletin: Bulletin,
    /// Reliable server commands, per seat.
    outbox: Outbox,
    snapshots: SnapshotRing,
    /// The sector index of the current map; empty until spawn resets it
    /// for the world box.
    sectors: Sectors,
    seats: Vec<SeatSlot>,
    entities: Vec<EntityData>,
}

impl Server {
    /// An empty server: no seats, no entities, no map.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lobby(&self) -> &Lobby {
        &self.lobby
    }

    pub fn lobby_mut(&mut self) -> &mut Lobby {
        &mut self.lobby
    }

    pub fn bulletin(&self) -> &Bulletin {
        &self.bulletin
    }

    pub fn bulletin_mut(&mut self) -> &mut Bulletin {
        &mut self.bulletin
    }

    pub fn outbox(&self) -> &Outbox {
        &self.outbox
    }

    pub fn outbox_mut(&mut self) -> &mut Outbox {
        &mut self.outbox
    }

    pub fn snapshots(&self) -> &SnapshotRing {
        &self.snapshots
    }

    pub fn snapshots_mut(&mut self) -> &mut SnapshotRing {
        &mut self.snapshots
    }

    pub fn sectors(&self) -> &Sectors {
        &self.sectors
    }

    pub fn sectors_mut(&mut self) -> &mut Sectors {
        &mut self.sectors
    }

    /// Seat slots by index; the index is the client number.
    pub fn seats(&self) -> &[SeatSlot] {
        &self.seats
    }

    pub fn seats_mut(&mut self) -> &mut [SeatSlot] {
        &mut self.seats
    }

    /// Per-entity server data by entity number.
    pub fn entities(&self) -> &[EntityData] {
        &self.entities
    }

    pub fn entities_mut(&mut self) -> &mut [EntityData] {
        &mut self.entities
    }

    /// Sizes the seat and entity arrays, new slots free and unlinked.
    /// Spawn and `SV_ChangeMaxClients` (M3.10) decide when; shrinking
    /// past a live seat is the caller's problem to refuse first.
    pub fn resize(&mut self, seats: usize, entities: usize) {
        self.seats.resize(seats, SeatSlot::new());
        self.entities.resize(entities, EntityData::default());
    }

    // Seat lifecycle (M3.2 scaffold: signatures binding, bodies are
    // the fill executor's). The domain never calls the game or the
    // engine: each method runs to the point where C consulted the
    // game, returns a step, and the host orchestrates `call_game`
    // between phases, performing effects in order. Reference:
    // sv_client.c product arm (the `IDT3_C_CHALLENGES` arm at :440
    // is reference only; judgment before seat choice is the
    // lobby's, which hands over the checked `Connect`).

    /// The rest of `SV_DirectConnect` after the lobby
    /// (sv_client.c:571): same-address reconnect reuse, private-slot
    /// seat choice, server full, and seat preparation up to the
    /// game consultation. `now` is `svs.time`.
    pub fn begin_connect(
        &mut self,
        _from: Peer,
        _connect: Connect,
        _now: i32,
        _facts: &ConnectFacts<'_>,
    ) -> ConnectStep {
        todo!("M3.2: seats: connect, enter, drop")
    }

    /// Settles a connect after `GAME_CLIENT_CONNECT` answered
    /// (sv_client.c:706). On acceptance the userinfo is read
    /// through `facts` before the state becomes `Connected`.
    pub fn settle_connect(
        &mut self,
        _seat: usize,
        _verdict: GameVerdict,
        _now: i32,
        _facts: &UserinfoFacts<'_>,
    ) -> ConnectOutcome {
        todo!("M3.2: seats: connect, enter, drop")
    }

    /// Finishes an accepted connect whose userinfo read dropped the
    /// seat: `connectResponse`, state back to `Connected`, clocks,
    /// heartbeat (sv_client.c:715). See
    /// [`ConnectOutcome::DropThenFinish`].
    pub fn finish_connect_after_drop(&mut self, _seat: usize, _now: i32) -> Vec<SeatEffect> {
        todo!("M3.2: seats: connect, enter, drop")
    }

    /// Allocates a bot seat (`SV_BotAllocateClient`, sv_bot.c:44):
    /// first free slot, state `Active` at once, rate 16384. `None`
    /// when no slot is free. No game consultation here; the game's
    /// bot connect flow is M3.7's trap surface.
    pub fn allocate_bot(&mut self, _now: i32) -> Option<usize> {
        todo!("M3.2: seats: connect, enter, drop")
    }

    /// Frees what a seat holds (`SV_FreeClient`, sv_client.c:743):
    /// download closed, netchan queue freed, as effects. Does not
    /// change the seat's state.
    pub fn free_client(&mut self, _seat: usize) -> Vec<SeatEffect> {
        todo!("M3.2: seats: connect, enter, drop")
    }

    /// Starts a drop (`SV_DropClient`, sv_client.c:771) up to the
    /// game consultation. `reason` is shown to everyone and to the
    /// dropped client, byte-exact.
    pub fn begin_drop(&mut self, _seat: usize, _reason: &[u8]) -> DropStep {
        todo!("M3.2: seats: connect, enter, drop")
    }

    /// Finishes a drop after `GAME_CLIENT_DISCONNECT`
    /// (sv_client.c:822): disconnect command, zombie (or free at
    /// once for a bot), userinfo cleared, heartbeat if the server
    /// emptied.
    pub fn finish_drop(&mut self, _seat: usize, _reason: &[u8]) -> Vec<SeatEffect> {
        todo!("M3.2: seats: connect, enter, drop")
    }

    /// Releases a zombie seat to `Free` (the timeout sweep's half,
    /// sv_main.c:1269; when is M3.6's silence judgment). Residue
    /// stays in the slot, as in C.
    pub fn release_zombie(&mut self, _seat: usize) {
        todo!("M3.2: seats: connect, enter, drop")
    }

    /// Enters the world (`SV_ClientEnterWorld`, sv_client.c:944):
    /// state `Active`, configstrings resent, delta reset, last
    /// usercmd taken from `cmd` (zeroed when `None`). Returns the
    /// effects to perform before the host calls
    /// `GAME_CLIENT_BEGIN`.
    pub fn enter_world(&mut self, _seat: usize, _cmd: Option<&[u8]>) -> Vec<SeatEffect> {
        todo!("M3.2: seats: connect, enter, drop")
    }

    /// Reads the seat's current userinfo through the `settings`
    /// module and applies it (`SV_UserinfoChanged`,
    /// sv_client.c:1838): name, rate, snapshot interval (repacing
    /// zeroes the last snapshot time), voice, lost-correction
    /// lines, and the overlong drop.
    pub fn userinfo_changed(
        &mut self,
        _seat: usize,
        _facts: &UserinfoFacts<'_>,
    ) -> UserinfoOutcome {
        todo!("M3.2: seats: connect, enter, drop")
    }

    /// Replaces the seat's userinfo and reads it
    /// (`SV_UpdateUserinfo_f`, sv_client.c:1885). The host calls
    /// `GAME_CLIENT_USERINFO_CHANGED` after this returns, whether
    /// or not the read dropped the seat, as C does.
    pub fn update_userinfo(
        &mut self,
        _seat: usize,
        _userinfo: &[u8],
        _facts: &UserinfoFacts<'_>,
    ) -> UserinfoOutcome {
        todo!("M3.2: seats: connect, enter, drop")
    }
}

#[cfg(test)]
mod seat_tests {
    // M3.2 acceptance, scaffolded ignored: the fill executor
    // un-ignores each test and writes its body against sv_client.c.
    // Names state the behavior; reason strings are byte-exact.

    #[test]
    #[ignore = "M3.2 fill: connect accept"]
    fn connect_accept_prepares_then_connects_the_seat() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: game refusal"]
    fn connect_refused_by_game_replies_reason_and_leaves_seat_free() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: server full"]
    fn connect_to_a_full_server_is_refused_with_server_is_full() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: local full of non-bots"]
    fn local_connect_to_a_full_server_of_clients_is_fatal() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: local full of bots"]
    fn local_connect_evicts_the_last_bot_when_only_bots_hold_seats() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: private slots"]
    fn private_slots_are_skipped_without_the_password_and_open_with_it() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: reconnect reuse"]
    fn reconnect_from_the_same_address_reuses_the_seat_without_a_disconnect() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: drop with reason"]
    fn drop_broadcasts_the_reason_then_zombies_the_seat() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: drop is idempotent on zombies"]
    fn dropping_a_zombie_does_nothing() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: bot drop frees at once"]
    fn dropping_a_bot_frees_the_seat_without_a_zombie() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: zombie release"]
    fn zombie_seat_is_released_to_free() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: enter world"]
    fn enter_world_takes_a_primed_seat_active_and_resends_configstrings() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: userinfo change"]
    fn userinfo_change_rereads_name_rate_and_interval() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: overlong userinfo drops"]
    fn overlong_userinfo_drops_with_userinfo_string_length_exceeded() {
        todo!("M3.2: seats: connect, enter, drop")
    }

    #[test]
    #[ignore = "M3.2 fill: heartbeat edges"]
    fn first_and_last_connect_and_last_drop_arm_the_heartbeat() {
        todo!("M3.2: seats: connect, enter, drop")
    }
}
