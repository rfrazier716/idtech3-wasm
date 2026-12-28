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
use crate::settings::{self, Line as SettingsLine};
use crate::wire::SeatNetchan;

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

/// Snapshot bookkeeping: the scalar hooks the lifecycle
/// touches, plus the retained frames C kept in
/// `frames[PACKET_BACKUP]` (M3.6 design). The ring is
/// per-seat because delta basis, acknowledgement, and ping
/// are per-seat; the entity states the frames point into are
/// shared ([`EntityRing`] on [`Server`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeatSnapshot {
    /// The last [`report::KEPT_FRAMES`] frames, indexed by
    /// outgoing sequence modulo the ring, as C indexes
    /// `frames[netchan.outgoingSequence & PACKET_MASK]`.
    pub ring: SnapshotRing,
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

/// Blocks kept ahead of the client's acknowledgement
/// (`MAX_DOWNLOAD_WINDOW`, qcommon.h:187).
pub const DOWNLOAD_WINDOW: usize = 48;
/// Bytes read per download block (`MAX_DOWNLOAD_BLKSIZE`,
/// qcommon.h:189).
pub const DOWNLOAD_BLOCK_SIZE: usize = 1024;
/// Longest download name kept (`MAX_QPATH`, q_shared.h:64; the
/// name is cut to one byte less, as `Q_strncpyz` cuts it).
pub const DOWNLOAD_PATH_LIMIT: usize = 64;

/// One buffered download block (`downloadBlocks` /
/// `downloadBlockSize`, server.h:165). The size is kept beside
/// the bytes because C keeps it: a zero size is the EOF block,
/// and a stale size outlives the close that frees the bytes
/// (`SV_CloseDownload` clears neither, sv_client.c:988), which
/// `nextdl` still reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DownloadBlock {
    pub size: i32,
    pub data: Vec<u8>,
}

/// A seat's download (`SV_BeginDownload_f` /
/// `SV_WriteDownloadToClient`, sv_client.c:1075, :1094; M3.5
/// design). A non-empty `name` is a download wanted or running,
/// exactly C's test (`*cl->downloadName`); `handle` is the open
/// file's opaque engine handle, `None` until the first write
/// opens it and after any close. The domain never interprets
/// the handle: the host opens, reads, and closes through its
/// `Engine` services and hands the raw value in and out.
/// Block numbers are C's three counters: `current_block` read
/// ahead, `client_block` awaiting acknowledgement,
/// `xmit_block` next to send. Rate pacing around the sends is
/// M3.6 (`SV_RateMsec` over the seat's `settings.rate`);
/// `sv_dlRate` is read nowhere in the download path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeatDownload {
    /// `downloadName`, cut to [`DOWNLOAD_PATH_LIMIT`] - 1.
    pub name: Vec<u8>,
    /// `download`, the open file's opaque handle.
    pub handle: Option<u32>,
    /// `downloadSize`, total bytes; set when the file opens.
    pub size: i32,
    /// `downloadCount`, bytes read into blocks so far.
    pub count: i32,
    /// `downloadClientBlock`, last block awaiting ack.
    pub client_block: i32,
    /// `downloadCurrentBlock`, next block to read.
    pub current_block: i32,
    /// `downloadXmitBlock`, next block to send.
    pub xmit_block: i32,
    /// The [`DOWNLOAD_WINDOW`] buffered blocks, by block number
    /// modulo the window.
    pub blocks: Vec<DownloadBlock>,
    /// `downloadEOF`: the zero-size EOF block is buffered.
    pub eof: bool,
    /// `downloadSendTime`: last ack or send, server time; the
    /// retransmit window judges silence from it.
    pub send_time: i32,
}

impl Default for SeatDownload {
    fn default() -> Self {
        SeatDownload {
            name: Vec::new(),
            handle: None,
            size: 0,
            count: 0,
            client_block: 0,
            current_block: 0,
            xmit_block: 0,
            blocks: alloc::vec![DownloadBlock::default(); DOWNLOAD_WINDOW],
            eof: false,
            send_time: 0,
        }
    }
}

impl SeatDownload {
    /// A download is wanted or running (`*cl->downloadName`).
    pub fn is_open(&self) -> bool {
        !self.name.is_empty()
    }
}

/// A seat's purity verdict (`pureAuthentic` / `gotCP`,
/// server.h:181; M3.5 design). Gamestate resets both
/// (sv_client.c:866), `vdr` resets both (sv_client.c:1719),
/// and a judged `cp` sets `got_cp` with `authentic` 1 or 0
/// (sv_client.c:1697). The judgment itself is
/// `purity::judge`; move intake reads both fields (M3.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SeatPurity {
    pub authentic: i32,
    pub got_cp: bool,
}

/// Seats a voice ignore list can name (`MAX_CLIENTS`,
/// q_shared.h:64).
pub const VOICE_SEATS: usize = 64;

/// Voice packets queued for one seat (`VOIP_QUEUE_LENGTH`,
/// server.h:37).
pub const VOICE_QUEUE: usize = 64;
/// Largest voice packet relayed (`voipServerPacket_t.data`,
/// server.h:46); a larger one is skipped whole and dropped.
pub const VOICE_DATA_LIMIT: usize = 4000;

/// One queued voice packet (`voipServerPacket_t`,
/// server.h:39): what `SV_UserVoip` relays to a recipient
/// and `SV_WriteVoipToClient` writes into its snapshot
/// message (M3.6 calls the writer). `flags` carries the
/// per-recipient `VOIP_DIRECT` bit as C sets it in the
/// relay loop; `data` is the opus payload, unexamined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoicePacket {
    pub sender: usize,
    pub generation: i32,
    pub sequence: i32,
    pub frames: i32,
    pub flags: i32,
    pub data: Vec<u8>,
}

/// A seat's voice state (`SV_Voip_f`, sv_client.c:1914;
/// `SV_UserVoip`, sv_client.c:2304). The web build defines
/// `USE_VOIP` (engine/CMakeLists.txt:32, on by default; the
/// product target's flags carry `-DUSE_VOIP`), so the
/// `voip` command and the voice packet path are live, not
/// reported-only as the plan had it: `ignore` / `unignore`
/// name a seat, `muteall` / `unmuteall` set `muted_all`,
/// and relayed packets queue here for the snapshot writer.
/// Whether the seat takes voice at all is `settings.voice`
/// (`hasVoip`). The queue is freed with the seat
/// (`SV_FreeClient`, sv_client.c:745).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeatVoice {
    /// `muteAllVoip`.
    pub muted_all: bool,
    /// `ignoreVoipFromClient`, by seat index.
    pub ignore: [bool; VOICE_SEATS],
    /// `voipPacket` queue, oldest first.
    pub queue: alloc::collections::VecDeque<VoicePacket>,
}

impl Default for SeatVoice {
    fn default() -> Self {
        SeatVoice {
            muted_all: false,
            ignore: [false; VOICE_SEATS],
            queue: alloc::collections::VecDeque::new(),
        }
    }
}

/// One seat slot: what C kept in `client_t` outside the guest,
/// grouped by meaning. Seats are named by index into
/// [`Server::seats`] everywhere, never by reference held across a
/// game call. The index is the client number and the entity number.
///
/// Deliberately omitted from `client_t` (server.h:135):
/// `gentity` (the entity number is the seat index; guest state stays
/// in guest memory), `reliableCommands` texts ([`Outbox`] owns them),
/// `csUpdated` ([`Bulletin`] owns what a seat is owed),
/// `frames[PACKET_BACKUP]` (M3.6 designs the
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
    pub voice: SeatVoice,
    pub netchan: SeatNetchan,
    /// The last usercmd received (`lastUsercmd`); zeroed on
    /// entering without one. The game reads it through the
    /// usercmd trap (M3.7).
    pub last_usercmd: abi::UserCmd,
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
    /// `NET_AdrToString(from)`, host-spelled (E7): the reconnect
    /// line prints it byte-exact (sv_client.c:595), where the
    /// userinfo stamp reads `localhost` for a local client.
    /// M3.4 closes the M3.2 spelling divergence with this field.
    pub from_text: &'a [u8],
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
    /// Close the seat's download file (`SV_CloseDownload`,
    /// sv_client.c:988). The domain state is already settled
    /// (name and handle taken); the host closes `handle`
    /// through its engine service when one was open. (M3.5
    /// scaffold: the handle rides the effect, because freeing
    /// a seat settles the state before the host performs it.)
    CloseDownload { seat: usize, handle: Option<u32> },
    /// Send the seat a snapshot now (`SV_SendClientSnapshot`
    /// on the unpure drop, sv_client.c:1705), before the drop
    /// that follows it. The snapshot body is M3.6; until then
    /// the host performs this as a named no-op, and the seat
    /// state C sets first (active, snapshot clock cleared) is
    /// already settled in the domain.
    SnapshotNow { seat: usize },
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
    /// A client packet acknowledged message `message` at server
    /// time `now` (`frames[messageAcknowledge & PACKET_MASK]
    /// .messageAcked`, sv_client.c:2248). The retained frames
    /// are M3.6's design; intake names the event so ping
    /// calculation has its input.
    MessageAcked { seat: usize, message: i32, now: i32 },
    /// A move is about to be thought with
    /// (`Harness_MatchUsercmd`, sv_client.c:2085): the harness
    /// usercmd observer's input, fed by the host (M3.7 wires
    /// the observer service; observers feed nothing back).
    UsercmdObserved { seat: usize, cmd: abi::UserCmd },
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

/// Per-entity server data C kept outside the guest (`svEntity_t`,
/// server.h:51, minus the sector chain, which `Sectors` owns):
/// link state, the areas and clusters linking found, and the
/// snapshot bookkeeping M3.6 fills. Indexed by entity number.
/// Areas and clusters are recorded at link time and read back by
/// snapshot selection (`sight::Footprint`); they are not recomputed
/// per query, because C records them once (`SV_LinkEntity`,
/// sv_world.c:458) and the game may move the entity afterwards
/// without relinking.
///
/// It also holds the linked copy of the entity's hit boxes
/// (`body`), which no C structure had: traces read boxes only
/// from here, never from the game's body.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityData {
    /// The entity is filed in the sectors. Mirrors the guest
    /// `r.linked` the world writes; kept here so snapshot
    /// selection iterates linked entities without reading the
    /// guest array. Maintained by link/unlink only: `clear_world`
    /// does not touch it, as C clears only the sector index.
    pub linked: bool,
    /// First and second area the abs box touches, -1 for none
    /// (`areanum`/`areanum2`).
    pub areas: [i32; 2],
    /// Clusters the abs box touches, by number, up to
    /// `link::KEPT_CLUSTERS` (`clusternums`).
    pub clusters: [i32; crate::link::KEPT_CLUSTERS],
    /// How many of `clusters` are recorded (`numClusters`).
    pub cluster_count: usize,
    /// The cluster of the last leaf when the list was cut short,
    /// else 0 (`lastCluster`).
    pub last_cluster: i32,
    /// M3.6 placeholder: the baseline entity state snapshots
    /// delta against (`baseline`, sv_snapshot.c:100). Named now
    /// so the array shape is settled; M3.6 owns when it is taken
    /// and read.
    pub baseline: abi::EntityState,
    /// M3.6 placeholder: the snapshot counter that last picked
    /// this entity, against double-adding from portal views
    /// (`snapshotCounter`, sv_snapshot.c:358).
    pub snapshot_counter: i32,
    /// The entity's hit boxes as last linked, in world space.
    /// Every link replaces it (a link with no body, or of a
    /// brush entity, clears it); unlink, `clear_world` (map
    /// load), and `clear_level` (restart) clear it, so a
    /// reused entity number never inherits boxes. Empty means
    /// the stock hull-only path.
    pub body: crate::link::LinkedBody,
}

impl Default for EntityData {
    fn default() -> Self {
        Self {
            linked: false,
            areas: [-1, -1],
            clusters: [0; crate::link::KEPT_CLUSTERS],
            cluster_count: 0,
            last_cluster: 0,
            baseline: [abi::Word::default(); 52],
            snapshot_counter: 0,
            body: crate::link::LinkedBody::default(),
        }
    }
}

impl EntityData {
    /// Where snapshot selection sees this entity touching the map
    /// (`sight::Footprint`). M3.6 is the caller; the conversion
    /// is named here so the two cluster lists cannot drift.
    pub fn footprint(&self) -> crate::sight::Footprint {
        crate::sight::Footprint {
            areas: self.areas,
            clusters: self.clusters,
            cluster_count: self.cluster_count,
            last_cluster: self.last_cluster,
        }
    }
}

/// One retained snapshot frame (`clientSnapshot_t`,
/// server.h:119): what a later snapshot delta-encodes
/// against, and what ping calculation reads. The player state
/// is an owned copy (117 words, 468 bytes) taken from the
/// guest at build time, exactly as C copies `*ps` into the
/// frame; the entity states are not copied here, only named
/// by span into the shared [`EntityRing`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotFrame {
    /// Visible-area mask bytes the frame was built with,
    /// already inverted for the renderer.
    pub areas: [u8; crate::frame::AREA_BYTES],
    /// How many of `areas` the map uses (`areabytes`).
    pub area_bytes: usize,
    /// The player state as the guest held it at build time.
    pub player: abi::PlayerState,
    /// The frame's entity states in the shared ring,
    /// ascending by entity number.
    pub entities: crate::report::Span,
    /// Server time the message went out (`messageSent`).
    pub sent: i32,
    /// Server time the client acknowledged it
    /// (`messageAcked`); -1 until it does, and a message
    /// number of 0 or less is not an acknowledgement.
    pub acked: i32,
    /// Message size in bytes (`messageSize`), recorded for
    /// rate dropping as C records it.
    pub size: i32,
}

impl Default for SnapshotFrame {
    fn default() -> Self {
        SnapshotFrame {
            areas: [0; crate::frame::AREA_BYTES],
            area_bytes: 0,
            player: [abi::Word::default(); 117],
            entities: crate::report::Span { first: 0, count: 0 },
            sent: 0,
            acked: -1,
            size: 0,
        }
    }
}

/// A seat's retained frames: [`report::KEPT_FRAMES`] of them,
/// indexed by outgoing sequence modulo the ring. A frame is
/// overwritten when its slot comes round again; the delta
/// basis rules in `report` decide whether the acknowledged
/// frame is still usable, so nothing here invalidates
/// eagerly. Seat preparation zeroes the ring with the rest
/// of the slot, as C zeroes the `client_t`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotRing {
    frames: Vec<SnapshotFrame>,
}

impl Default for SnapshotRing {
    fn default() -> Self {
        SnapshotRing {
            frames: alloc::vec![
                SnapshotFrame::default();
                crate::report::KEPT_FRAMES as usize
            ],
        }
    }
}

impl SnapshotRing {
    pub fn new() -> Self {
        Self::default()
    }

    /// The frame a message number names
    /// (`frames[number & PACKET_MASK]`).
    pub fn frame(&self, number: i32) -> &SnapshotFrame {
        &self.frames[(number & (crate::report::KEPT_FRAMES - 1)) as usize]
    }

    pub fn frame_mut(&mut self, number: i32) -> &mut SnapshotFrame {
        &mut self.frames[(number & (crate::report::KEPT_FRAMES - 1)) as usize]
    }

    pub fn frames(&self) -> &[SnapshotFrame] {
        &self.frames
    }
}

/// The shared ring of copied entity states
/// (`svs.snapshotEntities`): every seat's frames point into
/// it by span, and a span is overwritten when the counter
/// wraps past it, which `report` detects. Sized at spawn
/// ([`Server::resize_snapshot_entities`]); empty until then.
#[derive(Clone, Debug, Default)]
pub struct EntityRing {
    pub states: Vec<abi::EntityState>,
    /// How many states were ever stored
    /// (`svs.nextSnapshotEntities`); the next goes at this
    /// count, modulo the ring size.
    pub stored: i32,
}

impl EntityRing {
    /// The `report` view of the ring.
    pub fn view(&self) -> crate::report::Ring<'_> {
        crate::report::Ring {
            states: &self.states,
            stored: self.stored,
        }
    }
}

/// The server's clocks, as C keeps them across `svs` and
/// `sv`: server time runs across maps, map time restarts,
/// and the residual banks frame time between ticks. Spawn
/// (M3.10) initializes them; the frame (M3.6) advances them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ServerClocks {
    /// `svs.time`: timeouts, pings, and snapshot stamps read
    /// it; the schedule hold restarts the map before it wraps.
    pub server_time: i32,
    /// `sv.time`: the game frame's clock.
    pub map_time: i32,
    /// `sv.timeResidual`: banked frame milliseconds.
    pub residual: i32,
    /// `sv.restartTime`: when a pending `map_restart` is due
    /// on the map clock; 0 is none.
    pub restart_at: i32,
    /// `sv.snapshotCounter`: bumped per snapshot built,
    /// against double-adding entities through portals.
    pub snapshot_counter: i32,
    /// `svs.nextHeartbeatTime`: when the next master
    /// heartbeat is due; armed in the past to send at once.
    pub next_heartbeat: i32,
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
    /// The shared entity-state ring frames point into.
    pub(crate) entity_ring: EntityRing,
    /// Server and map clocks.
    pub(crate) clocks: ServerClocks,
    /// The sector index of the current map; empty until spawn resets it
    /// for the world box.
    pub(crate) sectors: Sectors,
    seats: Vec<SeatSlot>,
    pub(crate) entities: Vec<EntityData>,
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

    pub fn entity_ring(&self) -> &EntityRing {
        &self.entity_ring
    }

    pub fn entity_ring_mut(&mut self) -> &mut EntityRing {
        &mut self.entity_ring
    }

    pub fn clocks(&self) -> &ServerClocks {
        &self.clocks
    }

    pub fn clocks_mut(&mut self) -> &mut ServerClocks {
        &mut self.clocks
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

    // Seat lifecycle (M3.2). The domain never calls the game or the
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
        from: Peer,
        connect: Connect,
        _now: i32,
        facts: &ConnectFacts<'_>,
    ) -> ConnectStep {
        // If there is already a slot for this address, reuse it
        // (sv_client.c:589). No game disconnect for the previous
        // occupant: C's call is commented out (:598), and the slot
        // is zeroed below, so the old address and challenge do not
        // survive.
        for seat in 0..self.seats.len() {
            let slot = &self.seats[seat];
            if slot.state == SeatState::Free {
                continue;
            }
            if let SeatOccupant::Client(peer) = slot.occupant
                && base_match(from, peer)
                && (slot.qport == connect.qport || from.port == peer.port)
            {
                self.prepare_seat(seat, from, &connect);
                return ConnectStep::AskGame {
                    seat,
                    reconnect: true,
                };
            }
        }

        // Private slots are skipped unless the userinfo password
        // opens them (sv_client.c:618). An empty password in the
        // userinfo never opens them, so an empty private password
        // reserves the slots against everyone.
        let password = netcode::info::value(&connect.userinfo, b"password");
        let start = if !password.is_empty() && password == facts.private_password {
            0
        } else {
            facts.private_clients.clamp(0, self.seats.len() as i32) as usize
        };

        if let Some(seat) =
            (start..self.seats.len()).find(|&seat| self.seats[seat].state == SeatState::Free)
        {
            self.prepare_seat(seat, from, &connect);
            return ConnectStep::AskGame {
                seat,
                reconnect: false,
            };
        }

        if facts.local {
            // A local connect to a full server evicts a bot when
            // only bots hold the usable seats, and is fatal
            // otherwise (sv_client.c:639).
            let bots = self.seats[start..]
                .iter()
                .filter(|slot| slot.is_bot())
                .count();
            if !self.seats.is_empty() && bots >= self.seats.len() - start {
                ConnectStep::EvictBot {
                    seat: self.seats.len() - 1,
                }
            } else {
                ConnectStep::FatalLocal {
                    message: b"server is full on local connect".to_vec(),
                }
            }
        } else {
            ConnectStep::Refused {
                effects: alloc::vec![
                    SeatEffect::Reply {
                        to: from,
                        payload: b"print\nServer is full\n".to_vec(),
                    },
                    console(true, b"Rejected a connection.\n".to_vec()),
                ],
            }
        }
    }

    /// Zeroes and prepares a seat for the game consultation
    /// (sv_client.c:683): occupant, qport, challenge, compat, and
    /// userinfo are set; the outbox and configstring debts are
    /// cleared; the state stays `Free` until the game accepts.
    fn prepare_seat(&mut self, seat: usize, from: Peer, connect: &Connect) {
        let slot = &mut self.seats[seat];
        *slot = SeatSlot::new();
        slot.occupant = SeatOccupant::Client(from);
        slot.qport = connect.qport;
        slot.challenge = connect.challenge;
        slot.compat = connect.compat;
        slot.userinfo = connect.userinfo.clone();
        self.outbox.clear(seat);
        self.bulletin.seat(seat);
    }

    /// Settles a connect after `GAME_CLIENT_CONNECT` answered
    /// (sv_client.c:706). On acceptance the userinfo is read
    /// through `facts` before the state becomes `Connected`.
    pub fn settle_connect(
        &mut self,
        seat: usize,
        verdict: GameVerdict,
        now: i32,
        facts: &UserinfoFacts<'_>,
    ) -> ConnectOutcome {
        match verdict {
            GameVerdict::Refused(reason) => {
                // The seat stays `Free` with the prepared residue
                // in place (sv_client.c:712).
                let to = match self.seats[seat].occupant {
                    SeatOccupant::Client(peer) => peer,
                    _ => Peer::default(),
                };
                ConnectOutcome::Refused {
                    seat,
                    effects: alloc::vec![
                        SeatEffect::Reply {
                            to,
                            payload: joined(&[b"print\n", &reason, b"\n"]),
                        },
                        console(
                            true,
                            joined(&[b"Game rejected a connection: ", &reason, b".\n"]),
                        ),
                    ],
                }
            }
            GameVerdict::Accepted => match self.userinfo_changed(seat, facts) {
                UserinfoOutcome::Drop { reason, effects } => ConnectOutcome::DropThenFinish {
                    seat,
                    reason,
                    effects,
                },
                UserinfoOutcome::Updated { mut effects } => {
                    effects.extend(self.finish_accepted(seat, now));
                    ConnectOutcome::Connected { seat, effects }
                }
            },
        }
    }

    /// Finishes an accepted connect whose userinfo read dropped the
    /// seat: `connectResponse`, state back to `Connected`, clocks,
    /// heartbeat (sv_client.c:715). See
    /// [`ConnectOutcome::DropThenFinish`].
    pub fn finish_connect_after_drop(&mut self, seat: usize, now: i32) -> Vec<SeatEffect> {
        self.finish_accepted(seat, now)
    }

    /// The tail of an accepted connect (sv_client.c:709): reply,
    /// state, clocks, gamestate, and the first-or-last heartbeat.
    fn finish_accepted(&mut self, seat: usize, now: i32) -> Vec<SeatEffect> {
        let (to, challenge, name) = {
            let slot = &self.seats[seat];
            let to = match slot.occupant {
                SeatOccupant::Client(peer) => peer,
                _ => Peer::default(),
            };
            (to, slot.challenge, slot.name.clone())
        };
        let mut effects = alloc::vec![
            SeatEffect::Reply {
                to,
                payload: joined(&[b"connectResponse ", itoa(challenge).as_slice()]),
            },
            console(
                true,
                joined(&[b"Going from CS_FREE to CS_CONNECTED for ", &name, b"\n",]),
            ),
        ];
        let slot = &mut self.seats[seat];
        slot.state = SeatState::Connected;
        slot.timing.last_snapshot_at = 0;
        slot.timing.last_packet_at = now;
        slot.timing.connected_at = now;
        slot.reliable.gamestate_message = -1;
        let count = self
            .seats
            .iter()
            .filter(|slot| slot.state >= SeatState::Connected)
            .count();
        if count == 1 || count == self.seats.len() {
            effects.push(SeatEffect::Heartbeat);
        }
        effects
    }

    /// Allocates a bot seat (`SV_BotAllocateClient`, sv_bot.c:44):
    /// first free slot, state `Active` at once, rate 16384. `None`
    /// when no slot is free. No game consultation here; the game's
    /// bot connect flow is M3.7's trap surface.
    pub fn allocate_bot(&mut self, now: i32) -> Option<usize> {
        // C does not zero the slot: residue from the previous
        // occupant stays, only these fields are set (sv_bot.c:58).
        let seat = self
            .seats
            .iter()
            .position(|slot| slot.state == SeatState::Free)?;
        let slot = &mut self.seats[seat];
        slot.state = SeatState::Active;
        slot.timing.last_packet_at = now;
        slot.occupant = SeatOccupant::Bot;
        slot.settings.rate = 16384;
        Some(seat)
    }

    /// Frees a bot seat (`SV_BotFreeClient`, sv_bot.c:77): state
    /// free at once and the name cleared; userinfo and the rest
    /// of the slot stay as residue, as C leaves them. The guest
    /// `SVF_BOT` clear is the host's, through the located
    /// layout. Bounds are the caller's check, as the trap's
    /// bad-clientNum raise is dispatch's text.
    pub fn free_bot_client(&mut self, seat: usize) {
        self.seats[seat].state = SeatState::Free;
        self.seats[seat].name.clear();
    }

    /// Frees what a seat holds (`SV_FreeClient`, sv_client.c:743):
    /// download closed, netchan queue freed, as effects. Does not
    /// change the seat's state.
    pub fn free_client(&mut self, seat: usize) -> Vec<SeatEffect> {
        let handle = self.seats[seat].download.handle.take();
        self.seats[seat].download.name.clear();
        // The queued voice packets are freed with the seat
        // (`SV_FreeClient`, sv_client.c:745).
        self.seats[seat].voice.queue.clear();
        alloc::vec![
            SeatEffect::FreeNetchanQueue { seat },
            SeatEffect::CloseDownload { seat, handle },
        ]
    }

    /// Starts a drop (`SV_DropClient`, sv_client.c:771) up to the
    /// game consultation. `reason` is shown to everyone and to the
    /// dropped client, byte-exact.
    pub fn begin_drop(&mut self, seat: usize, reason: &[u8]) -> DropStep {
        if self.seats[seat].state == SeatState::Zombie {
            return DropStep::AlreadyZombie;
        }
        if let SeatOccupant::Client(peer) = self.seats[seat].occupant {
            self.lobby.forget(peer);
        }
        let mut effects = self.free_client(seat);
        let slot = &mut self.seats[seat];
        // Rewind the reliable sequence so the print and the
        // disconnect are guaranteed room (sv_client.c:810).
        slot.reliable.sequence = slot.reliable.acknowledge;
        slot.reliable.gamestate_message = -1;
        let name = slot.name.clone();
        effects.push(SeatEffect::Broadcast(joined(&[
            b"print \"",
            &name,
            b"^7 ",
            reason,
            b"\n\"",
        ])));
        DropStep::AskGame { seat, effects }
    }

    /// Finishes a drop after `GAME_CLIENT_DISCONNECT`
    /// (sv_client.c:822): disconnect command, zombie (or free at
    /// once for a bot), userinfo cleared, heartbeat if the server
    /// emptied.
    pub fn finish_drop(&mut self, seat: usize, reason: &[u8]) -> Vec<SeatEffect> {
        // The disconnect command posts here, before the seat
        // goes zombie, as C posts it while the client is
        // still primed (sv_client.c:824): as a returned
        // effect it would perform after the state settled
        // and the primed gate would refuse it, which the
        // M3.7 drop-inside-a-trap test caught. `begin_drop`
        // rewound the sequence, so the post cannot overflow.
        let command = joined(&[b"disconnect \"", reason, b"\""]);
        self.post_server_command(seat, &command);
        let mut effects = Vec::new();
        if self.seats[seat].is_bot() {
            // Bots do not go zombie (sv_client.c:826); the game-side
            // marks are the host's `BotFree` effect.
            effects.push(SeatEffect::BotFree { seat });
            self.seats[seat].state = SeatState::Free;
        } else {
            let name = self.seats[seat].name.clone();
            effects.push(console(
                true,
                joined(&[b"Going to CS_ZOMBIE for ", &name, b"\n"]),
            ));
            self.seats[seat].state = SeatState::Zombie;
        }
        // `SV_SetUserinfo(seat, "")` (sv_client.c:837): userinfo
        // and name are cleared.
        self.seats[seat].userinfo.clear();
        self.seats[seat].name.clear();
        effects.push(SeatEffect::ClearUserinfo { seat });
        if !self
            .seats
            .iter()
            .any(|slot| slot.state >= SeatState::Connected)
        {
            effects.push(SeatEffect::Heartbeat);
        }
        effects
    }

    /// Releases a zombie seat to `Free` (the timeout sweep's half,
    /// sv_main.c:1269; when is M3.6's silence judgment). Residue
    /// stays in the slot, as in C.
    pub fn release_zombie(&mut self, seat: usize) {
        if self.seats[seat].state == SeatState::Zombie {
            self.seats[seat].state = SeatState::Free;
        }
    }

    /// Enters the world (`SV_ClientEnterWorld`, sv_client.c:944):
    /// state `Active`, configstrings resent, delta reset, last
    /// usercmd taken from `cmd` (zeroed when `None`). Returns the
    /// effects to perform before the host calls
    /// `GAME_CLIENT_BEGIN`.
    pub fn enter_world(&mut self, seat: usize, cmd: Option<abi::UserCmd>) -> Vec<SeatEffect> {
        let name = self.seats[seat].name.clone();
        let slot = &mut self.seats[seat];
        slot.state = SeatState::Active;
        slot.snapshot.delta_message = -1;
        slot.timing.last_snapshot_at = 0;
        slot.last_usercmd = cmd.unwrap_or_default();
        alloc::vec![
            console(
                true,
                joined(&[b"Going from CS_PRIMED to CS_ACTIVE for ", &name, b"\n"]),
            ),
            SeatEffect::ResendConfigstrings { seat },
        ]
    }

    /// Reads the seat's current userinfo through the `settings`
    /// module and applies it (`SV_UserinfoChanged`,
    /// sv_client.c:1838): name, rate, snapshot interval (repacing
    /// zeroes the last snapshot time), voice, lost-correction
    /// lines, and the overlong drop.
    pub fn userinfo_changed(&mut self, seat: usize, facts: &UserinfoFacts<'_>) -> UserinfoOutcome {
        let slot = &mut self.seats[seat];
        let read = settings::read(
            &mut slot.userinfo,
            &SettingsLine {
                unthrottled: facts.unthrottled,
                legacy: slot.compat,
                address: facts.address_text,
                fps: facts.fps,
                interval: slot.settings.snapshot_msec,
            },
        );
        slot.name = read.name;
        slot.settings.rate = read.rate;
        slot.settings.voice = read.voice;
        if read.repace {
            slot.timing.last_snapshot_at = 0;
            slot.settings.snapshot_msec = read.interval;
        }
        let effects = (0..read.lost)
            .map(|_| console(false, b"Info string length exceeded\n".to_vec()))
            .collect();
        if read.overlong {
            UserinfoOutcome::Drop {
                reason: b"userinfo string length exceeded".to_vec(),
                effects,
            }
        } else {
            UserinfoOutcome::Updated { effects }
        }
    }

    /// Replaces the seat's userinfo and reads it
    /// (`SV_UpdateUserinfo_f`, sv_client.c:1885). The host calls
    /// `GAME_CLIENT_USERINFO_CHANGED` after this returns, whether
    /// or not the read dropped the seat, as C does.
    pub fn update_userinfo(
        &mut self,
        seat: usize,
        userinfo: &[u8],
        facts: &UserinfoFacts<'_>,
    ) -> UserinfoOutcome {
        // `Q_strncpyz` into `MAX_INFO_STRING` (sv_client.c:1889).
        let cut = userinfo.len().min(netcode::info::LIMIT - 1);
        self.seats[seat].userinfo = userinfo[..cut].to_vec();
        self.userinfo_changed(seat, facts)
    }
}

/// One console line as an effect.
fn console(developer: bool, text: Vec<u8>) -> SeatEffect {
    SeatEffect::Console(Line { developer, text })
}

/// Concatenates byte parts into one owned text.
fn joined(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(parts.iter().map(|part| part.len()).sum());
    for part in parts {
        out.extend_from_slice(part);
    }
    out
}

/// `NET_CompareBaseAdr` (net_ip.c:458): same kind, same address,
/// port ignored. Loopback always matches; other kinds never do.
fn base_match(a: Peer, b: Peer) -> bool {
    if a.kind != b.kind {
        return false;
    }
    match a.kind {
        crate::challenges::kind::LOOPBACK => true,
        crate::challenges::kind::IP => a.address[..4] == b.address[..4],
        crate::challenges::kind::IP6 => a.address == b.address,
        _ => false,
    }
}

/// A decimal integer as bytes, as `%d` prints it.
fn itoa(mut value: i32) -> Vec<u8> {
    if value == 0 {
        return b"0".to_vec();
    }
    let negative = value < 0;
    let mut digits = Vec::new();
    while value != 0 {
        digits.push(b'0' + (value % 10).unsigned_abs() as u8);
        value /= 10;
    }
    if negative {
        digits.push(b'-');
    }
    digits.reverse();
    digits
}

#[cfg(test)]
mod seat_tests {
    // M3.2 acceptance: names state the behavior; reason strings
    // are byte-exact against sv_client.c.

    use super::*;
    use alloc::vec;

    fn peer(port: u16) -> Peer {
        Peer {
            kind: crate::challenges::kind::IP,
            address: [127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            port,
            scope: 0,
        }
    }

    fn userinfo_facts() -> UserinfoFacts<'static> {
        UserinfoFacts {
            unthrottled: false,
            address_text: b"127.0.0.1:27960",
            fps: 20,
        }
    }

    fn facts(
        private_clients: i32,
        private_password: &'static [u8],
        local: bool,
    ) -> ConnectFacts<'static> {
        ConnectFacts {
            private_clients,
            private_password,
            local,
            from_text: b"127.0.0.1:27960",
            userinfo: userinfo_facts(),
        }
    }

    fn connect(userinfo: &[u8], qport: i32) -> Connect {
        Connect {
            userinfo: userinfo.to_vec(),
            qport,
            challenge: 4242,
            compat: false,
        }
    }

    fn sized(seats: usize) -> Server {
        let mut server = Server::new();
        server.resize(seats, 0);
        server
    }

    /// Connects and settles accepted; returns the seat.
    fn seated(server: &mut Server, from: Peer, userinfo: &[u8]) -> usize {
        let step = server.begin_connect(from, connect(userinfo, 1111), 1000, &facts(0, b"", false));
        let ConnectStep::AskGame { seat, .. } = step else {
            panic!("expected AskGame, got {step:?}");
        };
        let outcome = server.settle_connect(seat, GameVerdict::Accepted, 1000, &userinfo_facts());
        assert!(
            matches!(outcome, ConnectOutcome::Connected { .. }),
            "{outcome:?}"
        );
        seat
    }

    fn has_heartbeat(effects: &[SeatEffect]) -> bool {
        effects.contains(&SeatEffect::Heartbeat)
    }

    #[test]
    fn connect_accept_prepares_then_connects_the_seat() {
        let mut server = sized(4);
        let step = server.begin_connect(
            peer(27960),
            connect(b"\\name\\Tester\\rate\\25000", 1111),
            1000,
            &facts(0, b"", false),
        );
        assert_eq!(
            step,
            ConnectStep::AskGame {
                seat: 0,
                reconnect: false
            }
        );
        // Prepared but still Free until the game accepts.
        assert_eq!(server.seats()[0].state, SeatState::Free);
        assert_eq!(server.seats()[0].challenge, 4242);
        let outcome = server.settle_connect(0, GameVerdict::Accepted, 1000, &userinfo_facts());
        let ConnectOutcome::Connected { seat, effects } = outcome else {
            panic!("expected Connected, got {outcome:?}");
        };
        assert_eq!(seat, 0);
        assert!(effects.contains(&SeatEffect::Reply {
            to: peer(27960),
            payload: b"connectResponse 4242".to_vec(),
        }));
        assert!(has_heartbeat(&effects), "first client arms heartbeat");
        let slot = &server.seats()[0];
        assert_eq!(slot.state, SeatState::Connected);
        assert_eq!(slot.name, b"Tester");
        assert_eq!(slot.settings.rate, 25000);
        assert_eq!(slot.timing.connected_at, 1000);
        assert_eq!(slot.timing.last_packet_at, 1000);
        assert_eq!(slot.timing.last_snapshot_at, 0);
        assert_eq!(slot.reliable.gamestate_message, -1);
    }

    #[test]
    fn connect_refused_by_game_replies_reason_and_leaves_seat_free() {
        let mut server = sized(2);
        server.begin_connect(
            peer(27960),
            connect(b"\\name\\Tester", 1111),
            1000,
            &facts(0, b"", false),
        );
        let outcome = server.settle_connect(
            0,
            GameVerdict::Refused(b"no room for testers".to_vec()),
            1000,
            &userinfo_facts(),
        );
        let ConnectOutcome::Refused { seat, effects } = outcome else {
            panic!("expected Refused, got {outcome:?}");
        };
        assert_eq!(seat, 0);
        assert_eq!(
            effects,
            vec![
                SeatEffect::Reply {
                    to: peer(27960),
                    payload: b"print\nno room for testers\n".to_vec(),
                },
                SeatEffect::Console(Line {
                    developer: true,
                    text: b"Game rejected a connection: no room for testers.\n".to_vec(),
                }),
            ]
        );
        // Free, with the prepared residue in place.
        let slot = &server.seats()[0];
        assert_eq!(slot.state, SeatState::Free);
        assert_eq!(slot.occupant, SeatOccupant::Client(peer(27960)));
        assert_eq!(slot.userinfo, b"\\name\\Tester");
    }

    #[test]
    fn connect_to_a_full_server_is_refused_with_server_is_full() {
        let mut server = sized(1);
        seated(&mut server, peer(27960), b"\\name\\Tester");
        let step = server.begin_connect(
            peer(27961),
            connect(b"\\name\\Late", 2222),
            2000,
            &facts(0, b"", false),
        );
        assert_eq!(
            step,
            ConnectStep::Refused {
                effects: vec![
                    SeatEffect::Reply {
                        to: peer(27961),
                        payload: b"print\nServer is full\n".to_vec(),
                    },
                    SeatEffect::Console(Line {
                        developer: true,
                        text: b"Rejected a connection.\n".to_vec(),
                    }),
                ],
            }
        );
    }

    #[test]
    fn local_connect_to_a_full_server_of_clients_is_fatal() {
        let mut server = sized(1);
        seated(&mut server, peer(27960), b"\\name\\Tester");
        let step = server.begin_connect(
            peer(27961),
            connect(b"\\name\\Local", 2222),
            2000,
            &facts(0, b"", true),
        );
        assert_eq!(
            step,
            ConnectStep::FatalLocal {
                message: b"server is full on local connect".to_vec(),
            }
        );
    }

    #[test]
    fn local_connect_evicts_the_last_bot_when_only_bots_hold_seats() {
        let mut server = sized(2);
        assert_eq!(server.allocate_bot(1000), Some(0));
        assert_eq!(server.allocate_bot(1000), Some(1));
        assert_eq!(server.allocate_bot(1000), None);
        let step = server.begin_connect(
            peer(27960),
            connect(b"\\name\\Local", 1111),
            2000,
            &facts(0, b"", true),
        );
        assert_eq!(step, ConnectStep::EvictBot { seat: 1 });
        // The host drops the bot, then retries the same connect.
        let DropStep::AskGame { .. } = server.begin_drop(1, b"only bots on server") else {
            panic!("bot drop");
        };
        server.finish_drop(1, b"only bots on server");
        assert_eq!(server.seats()[1].state, SeatState::Free);
        let step = server.begin_connect(
            peer(27960),
            connect(b"\\name\\Local", 1111),
            2000,
            &facts(0, b"", true),
        );
        assert_eq!(
            step,
            ConnectStep::AskGame {
                seat: 1,
                reconnect: false
            }
        );
    }

    #[test]
    fn private_slots_are_skipped_without_the_password_and_open_with_it() {
        let mut server = sized(4);
        // No password: the two reserved slots are skipped.
        let step = server.begin_connect(
            peer(27960),
            connect(b"\\name\\Tester", 1111),
            1000,
            &facts(2, b"secret", false),
        );
        assert_eq!(
            step,
            ConnectStep::AskGame {
                seat: 2,
                reconnect: false
            }
        );
        server.settle_connect(2, GameVerdict::Accepted, 1000, &userinfo_facts());
        // The password opens the reserved slots.
        let step = server.begin_connect(
            peer(27961),
            connect(b"\\name\\Vip\\password\\secret", 2222),
            1000,
            &facts(2, b"secret", false),
        );
        assert_eq!(
            step,
            ConnectStep::AskGame {
                seat: 0,
                reconnect: false
            }
        );
        // An empty private password never opens them: a connect
        // with no password, and one with an empty password, are
        // both kept out of the reserved slots.
        let mut server = sized(2);
        let step = server.begin_connect(
            peer(27960),
            connect(b"\\name\\Tester", 1111),
            1000,
            &facts(1, b"", false),
        );
        assert_eq!(
            step,
            ConnectStep::AskGame {
                seat: 1,
                reconnect: false
            }
        );
        let mut server = sized(2);
        let step = server.begin_connect(
            peer(27960),
            connect(b"\\name\\Tester\\password\\", 1111),
            1000,
            &facts(1, b"", false),
        );
        assert_eq!(
            step,
            ConnectStep::AskGame {
                seat: 1,
                reconnect: false
            }
        );
    }

    #[test]
    fn reconnect_from_the_same_address_reuses_the_seat_without_a_disconnect() {
        let mut server = sized(4);
        let seat = seated(&mut server, peer(27960), b"\\name\\Tester");
        server.seats_mut()[seat].state = SeatState::Active;
        // Same address, same qport: the seat is reused and zeroed,
        // with no game disconnect for the previous occupant (the
        // domain returns straight to AskGame).
        let mut again = connect(b"\\name\\Tester", 1111);
        again.challenge = 7777;
        let step = server.begin_connect(peer(27961), again, 2000, &facts(0, b"", false));
        assert_eq!(
            step,
            ConnectStep::AskGame {
                seat,
                reconnect: true
            }
        );
        let slot = &server.seats()[seat];
        assert_eq!(slot.state, SeatState::Free);
        assert_eq!(slot.challenge, 7777);
        assert!(slot.name.is_empty(), "slot zeroed: {:?}", slot.name);
        assert_eq!(slot.occupant, SeatOccupant::Client(peer(27961)));
        // Same address but neither qport nor port matches: a fresh
        // seat is chosen instead.
        server.settle_connect(seat, GameVerdict::Accepted, 2000, &userinfo_facts());
        let step = server.begin_connect(
            peer(27962),
            connect(b"\\name\\Other", 9999),
            3000,
            &facts(0, b"", false),
        );
        assert_eq!(
            step,
            ConnectStep::AskGame {
                seat: 1,
                reconnect: false
            }
        );
    }

    #[test]
    fn drop_broadcasts_the_reason_then_zombies_the_seat() {
        let mut server = sized(2);
        let seat = seated(&mut server, peer(27960), b"\\name\\Tester");
        server.seats_mut()[seat].state = SeatState::Active;
        server.seats_mut()[seat].reliable.sequence = 5;
        server.seats_mut()[seat].reliable.acknowledge = 3;
        let DropStep::AskGame {
            seat: dropped,
            effects,
        } = server.begin_drop(seat, b"disconnected")
        else {
            panic!("expected AskGame");
        };
        assert_eq!(dropped, seat);
        // The broadcast print precedes the game call.
        assert_eq!(
            effects.last(),
            Some(&SeatEffect::Broadcast(
                b"print \"Tester^7 disconnected\n\"".to_vec()
            ))
        );
        assert_eq!(server.seats()[seat].reliable.sequence, 3);
        assert_eq!(server.seats()[seat].reliable.gamestate_message, -1);
        let effects = server.finish_drop(seat, b"disconnected");
        // Posted before the zombie transition, under the
        // rewound sequence (acknowledge 3, so number 4).
        assert_eq!(
            server.outbox().read(seat, 4),
            b"disconnect \"disconnected\""
        );
        assert!(has_heartbeat(&effects), "server emptied");
        let slot = &server.seats()[seat];
        assert_eq!(slot.state, SeatState::Zombie);
        assert!(slot.userinfo.is_empty());
        assert!(slot.name.is_empty());
    }

    #[test]
    fn dropping_a_zombie_does_nothing() {
        let mut server = sized(1);
        let seat = seated(&mut server, peer(27960), b"\\name\\Tester");
        server.begin_drop(seat, b"disconnected");
        server.finish_drop(seat, b"disconnected");
        assert_eq!(server.seats()[seat].state, SeatState::Zombie);
        assert_eq!(server.begin_drop(seat, b"again"), DropStep::AlreadyZombie);
    }

    #[test]
    fn dropping_a_bot_frees_the_seat_without_a_zombie() {
        let mut server = sized(2);
        let seat = server.allocate_bot(1000).expect("free slot");
        server.seats_mut()[seat].name = b"Botty".to_vec();
        let DropStep::AskGame { effects, .. } = server.begin_drop(seat, b"kicked") else {
            panic!("expected AskGame");
        };
        assert_eq!(
            effects.last(),
            Some(&SeatEffect::Broadcast(
                b"print \"Botty^7 kicked\n\"".to_vec()
            ))
        );
        let effects = server.finish_drop(seat, b"kicked");
        assert!(effects.contains(&SeatEffect::BotFree { seat }));
        assert_eq!(server.seats()[seat].state, SeatState::Free);
        assert!(server.seats()[seat].name.is_empty());
    }

    #[test]
    fn zombie_seat_is_released_to_free() {
        let mut server = sized(1);
        let seat = seated(&mut server, peer(27960), b"\\name\\Tester");
        server.begin_drop(seat, b"disconnected");
        server.finish_drop(seat, b"disconnected");
        server.release_zombie(seat);
        assert_eq!(server.seats()[seat].state, SeatState::Free);
        // Residue stays in the slot.
        assert_eq!(
            server.seats()[seat].occupant,
            SeatOccupant::Client(peer(27960))
        );
    }

    #[test]
    fn enter_world_takes_a_primed_seat_active_and_resends_configstrings() {
        let mut server = sized(2);
        let seat = seated(&mut server, peer(27960), b"\\name\\Tester");
        server.seats_mut()[seat].state = SeatState::Primed;
        server.seats_mut()[seat].snapshot.delta_message = 9;
        server.seats_mut()[seat].timing.last_snapshot_at = 500;
        let cmd = abi::UserCmd {
            server_time: 1234,
            ..Default::default()
        };
        let effects = server.enter_world(seat, Some(cmd));
        assert_eq!(
            effects,
            vec![
                SeatEffect::Console(Line {
                    developer: true,
                    text: b"Going from CS_PRIMED to CS_ACTIVE for Tester\n".to_vec(),
                }),
                SeatEffect::ResendConfigstrings { seat },
            ]
        );
        let slot = &server.seats()[seat];
        assert_eq!(slot.state, SeatState::Active);
        assert_eq!(slot.snapshot.delta_message, -1);
        assert_eq!(slot.timing.last_snapshot_at, 0);
        assert_eq!(slot.last_usercmd, cmd);
        // No command zeroes the last usercmd.
        server.enter_world(seat, None);
        assert_eq!(server.seats()[seat].last_usercmd, abi::UserCmd::default());
    }

    #[test]
    fn userinfo_change_rereads_name_rate_and_interval() {
        let mut server = sized(2);
        let seat = seated(&mut server, peer(27960), b"\\name\\Tester\\rate\\25000");
        server.seats_mut()[seat].timing.last_snapshot_at = 500;
        let outcome = server.update_userinfo(
            seat,
            b"\\name\\Renamed\\rate\\10000\\snaps\\10",
            &userinfo_facts(),
        );
        assert!(
            matches!(outcome, UserinfoOutcome::Updated { .. }),
            "{outcome:?}"
        );
        let slot = &server.seats()[seat];
        assert_eq!(slot.name, b"Renamed");
        assert_eq!(slot.settings.rate, 10000);
        assert_eq!(slot.settings.snapshot_msec, 100);
        // Repacing zeroes the last snapshot time.
        assert_eq!(slot.timing.last_snapshot_at, 0);
        // The address stamp is written back.
        assert_eq!(
            netcode::info::value(&slot.userinfo, b"ip"),
            b"127.0.0.1:27960"
        );
    }

    #[test]
    fn overlong_userinfo_drops_with_userinfo_string_length_exceeded() {
        let mut server = sized(2);
        let seat = seated(&mut server, peer(27960), b"\\name\\Tester");
        // A userinfo the address stamp cannot fit into.
        let mut userinfo = b"\\name\\Tester\\pad\\".to_vec();
        userinfo.resize(1010, b'x');
        let outcome = server.update_userinfo(seat, &userinfo, &userinfo_facts());
        let UserinfoOutcome::Drop { reason, .. } = outcome else {
            panic!("expected Drop, got {outcome:?}");
        };
        assert_eq!(reason, b"userinfo string length exceeded");
    }

    #[test]
    fn first_and_last_connect_and_last_drop_arm_the_heartbeat() {
        let mut server = sized(2);
        // First connect: heartbeat. Second (the last seat): also.
        let first = seated(&mut server, peer(27960), b"\\name\\One");
        let step = server.begin_connect(
            peer(27961),
            connect(b"\\name\\Two", 2222),
            1000,
            &facts(0, b"", false),
        );
        let ConnectStep::AskGame { seat: second, .. } = step else {
            panic!("expected AskGame, got {step:?}");
        };
        let outcome = server.settle_connect(second, GameVerdict::Accepted, 1000, &userinfo_facts());
        let ConnectOutcome::Connected { effects, .. } = outcome else {
            panic!("expected Connected, got {outcome:?}");
        };
        assert!(has_heartbeat(&effects), "last seat filled");
        // Dropping one of two: no heartbeat. Dropping the last: yes.
        server.begin_drop(first, b"disconnected");
        let effects = server.finish_drop(first, b"disconnected");
        assert!(!has_heartbeat(&effects), "one client remains");
        server.begin_drop(second, b"disconnected");
        let effects = server.finish_drop(second, b"disconnected");
        assert!(has_heartbeat(&effects), "server emptied");
    }
}
