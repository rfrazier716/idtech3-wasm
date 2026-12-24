//! The wire between a seat and its client (M3.4 scaffold): the
//! netchan wrapper (legacy XOR encode/decode and the queued-message
//! queue of `sv_net_chan.c`), client packet intake
//! (`SV_ExecuteClientMessage`), reliable server commands
//! (`SV_UpdateServerCommandsToClient`, the overflow drop of
//! `SV_AddServerCommand`), and the gamestate message
//! (`SV_SendClientGameState`).
//!
//! Signatures are binding. Filled by M3.4: the netchan wrapper,
//! reliable posting, and gamestate (commit 1), and message and
//! move intake (commit 2).
//!
//! Ownership, decided here:
//!
//! - The queued whole messages live in [`SeatNetchan::queue`]
//!   (C's `netchan_start_queue` list). Unsent *fragments* of the
//!   message being sent stay on the C side of the
//!   `Engine::netchan_transmit` service (C's `unsentBuffer` until
//!   7.2); the wrapper mirrors only what it must decide with:
//!   `outgoing_sequence` (the encode key and
//!   `gamestateMessageNum` read it before any transmit call could
//!   report it) and `fragmenting` (whether a transmit must queue).
//!   The mirror advances by the `netcode::channel::Sending` rules,
//!   which are the rules the C channel already runs.
//! - Reliable sequence numbers live on the seat
//!   ([`SeatReliable`](crate::server::SeatReliable)); the command
//!   texts live in [`Outbox`](crate::outbox::Outbox). This module
//!   owns the sequencing rules that move the numbers.
//! - Message bytes are composed and parsed with the `netcode`
//!   codec (`Writer`/`Reader`, `command`, `entity`); this module
//!   owns which values go in which order, never the bit layout.
//! - The domain never calls the game or the engine. Intake runs
//!   to each consultation and returns a step; the host
//!   orchestrates `call_game` and the `Engine` services between
//!   steps, performing effects in C's order, as in M3.2.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use abi::{DEFAULT_ENTITY_CAPACITY, EntityNum, UserCmd};
use netcode::{Framing, Reader, Writer, entity};

use crate::bulletin::{Reader as BulletinReader, Standing};
use crate::intake::{Arrival, Commands, Generation, Guard, Packet, Verdict};
use crate::lobby::Line;
use crate::outbox::{Posted, Stream};
use crate::server::{SeatEffect, SeatState, Server, VOICE_DATA_LIMIT, VOICE_QUEUE, VoicePacket};

/// Longest message a channel carries (`MAX_MSGLEN`,
/// qcommon.h:184). `Netchan_Transmit` raises `ERR_DROP` past it;
/// the wrapper checks first and the host raises `RaiseDrop`
/// itself, so no longjmp crosses Rust (architecture, Engine
/// services).
pub const MAX_MESSAGE: usize = 16384;

/// First byte the legacy encode XORs (`SV_ENCODE_START`,
/// qcommon.h:1229): the leading `reliableAcknowledge` long stays
/// plain.
pub const ENCODE_START: usize = 4;

/// Bytes of plain header before the legacy decode XORs
/// (`SV_DECODE_START`, qcommon.h:1230): `serverId`,
/// `messageAcknowledge`, `reliableAcknowledge`.
pub const DECODE_START: usize = 12;

/// Server-to-client message ops (`svc_ops_e`, qcommon.h:284).
pub mod svc {
    pub const GAMESTATE: i32 = 2;
    pub const CONFIGSTRING: i32 = 3;
    pub const BASELINE: i32 = 4;
    pub const SERVER_COMMAND: i32 = 5;
    pub const DOWNLOAD: i32 = 6;
    pub const SNAPSHOT: i32 = 7;
    pub const EOF: i32 = 8;
    pub const VOIP_SPEEX: i32 = 9;
    pub const VOIP_OPUS: i32 = 10;
}

/// Voice packet flags (`VOIP_SPATIAL` / `VOIP_DIRECT`,
/// q_shared.h:965): spatialized, or addressed to the
/// recipient by name in the packet's recipient bits.
pub const VOICE_SPATIAL: i32 = 0x01;
pub const VOICE_DIRECT: i32 = 0x02;

/// Client-to-server message ops (`clc_ops_e`, qcommon.h:306).
pub mod clc {
    pub const MOVE: i32 = 2;
    pub const MOVE_NO_DELTA: i32 = 3;
    pub const CLIENT_COMMAND: i32 = 4;
    pub const EOF: i32 = 5;
    pub const VOIP_SPEEX: i32 = 6;
    pub const VOIP_OPUS: i32 = 7;
}

/// One whole message waiting behind unsent fragments
/// (`netchan_buffer_t`, server.h:128). The message is stored
/// unencoded, because the encode key depends on the outgoing
/// sequence it will finally carry; the client command text is
/// the snapshot from queue time, because C copies
/// `lastClientCommandString` into the buffer then
/// (sv_net_chan.c:248) and encodes against that copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedMessage {
    /// The message bytes, `svc_EOF` already appended
    /// (sv_net_chan.c:234).
    pub message: Vec<u8>,
    /// `lastClientCommandString` as it read when the message
    /// queued; the encode key walks it.
    pub client_command: Vec<u8>,
}

/// A seat's netchan wrapper state: what C kept in `client_t`
/// beside `netchan_t`. The channel's sequencing and fragment
/// buffers stay behind the `Engine` netchan services; this is
/// the mirror the wrapper decides with, plus the queue C kept
/// in the seat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeatNetchan {
    /// Mirror of `netchan.outgoingSequence`: 1 at setup
    /// (net_chan.c:95), the sequence the next unfragmented
    /// message carries, and the sequence every fragment of a
    /// fragmented message carries until the last one is sent.
    /// The legacy encode key and `gamestateMessageNum` read it.
    pub outgoing_sequence: i32,
    /// Mirror of `netchan.unsentFragments`: a fragmented message
    /// is partly sent, so a new transmit queues behind it
    /// (sv_net_chan.c:236).
    pub fragmenting: bool,
    /// Whole messages waiting, oldest first
    /// (`netchan_start_queue`).
    pub queue: VecDeque<QueuedMessage>,
    /// Mirror of `netchan.lastSentSize`: bytes of the last
    /// packet handed to the channel, fragments included.
    /// Rate metering reads it (M3.6).
    pub last_sent_size: i32,
    /// Mirror of `netchan.lastSentTime`: `Sys_Milliseconds`
    /// when that packet went out.
    pub last_sent_at: i32,
}

impl Default for SeatNetchan {
    fn default() -> Self {
        SeatNetchan {
            outgoing_sequence: 1,
            fragmenting: false,
            queue: VecDeque::new(),
            last_sent_size: 0,
            last_sent_at: 0,
        }
    }
}

impl SeatNetchan {
    /// A fresh channel, as `Netchan_Setup` leaves it.
    pub fn new() -> Self {
        Self::default()
    }

    /// Legacy encode in place (`SV_Netchan_Encode`,
    /// sv_net_chan.c:37), for a `compat` seat only; the caller
    /// checks `compat`. A message shorter than [`ENCODE_START`]
    /// is left alone. The key starts as the low byte of
    /// `challenge ^ outgoing_sequence` and evolves per byte:
    /// XOR with the client command string's byte (portable
    /// form: above 127 or `%` reads as `.`), shifted left by
    /// `i & 1`, the string index wrapping at its terminator.
    /// The `reliableAcknowledge` long C reads at the head is
    /// not part of the key in this version, whatever the
    /// comment says.
    pub fn encode(&self, challenge: i32, client_command: &[u8], message: &mut [u8]) {
        if message.len() < ENCODE_START {
            return;
        }
        let key = (challenge ^ self.outgoing_sequence) as u8;
        xor_from(message, ENCODE_START, key, client_command);
    }

    /// Legacy decode in place (`SV_Netchan_Decode`,
    /// sv_net_chan.c:93), for a `compat` seat only. `message`
    /// is the payload after the netchan header, so the plain
    /// header longs are `serverId`, `messageAcknowledge`,
    /// `reliableAcknowledge` at bytes 0, 4, 8 and the XOR runs
    /// from [`DECODE_START`]. The key starts as the low byte of
    /// `challenge ^ serverId ^ messageAcknowledge` and evolves
    /// over `acked_command`, the reliable server command text
    /// the client last acknowledged
    /// (`reliableCommands[reliableAcknowledge & 63]`, read from
    /// the outbox by the caller), with the same portable-byte
    /// and shift rules as [`SeatNetchan::encode`].
    pub fn decode(&self, challenge: i32, acked_command: &[u8], message: &mut [u8]) {
        if message.len() < DECODE_START {
            return;
        }
        let server_id = long_at(message, 0);
        let message_acknowledge = long_at(message, 4);
        let key = (challenge ^ server_id ^ message_acknowledge) as u8;
        xor_from(message, DECODE_START, key, acked_command);
    }

    /// The mirror after a message of `length` bytes was handed
    /// to `Netchan_Transmit`: an unfragmented message advances
    /// the sequence; a fragmented one (at least
    /// `netcode::channel::FRAGMENT_SIZE`) sets `fragmenting`
    /// and keeps its sequence until the last fragment goes.
    pub fn note_transmitted(&mut self, length: usize, now_ms: i32) {
        self.last_sent_size = length as i32;
        self.last_sent_at = now_ms;
        if length >= netcode::channel::FRAGMENT_SIZE {
            self.fragmenting = true;
        } else {
            self.outgoing_sequence = self.outgoing_sequence.wrapping_add(1);
        }
    }

    /// The mirror after one `Netchan_TransmitNextFragment`:
    /// `remains` is whether unsent fragments are left. The
    /// fragment that finishes the message clears `fragmenting`
    /// and advances the sequence, including the empty final
    /// fragment of a message that ended on a fragment boundary.
    pub fn note_fragment_sent(&mut self, remains: bool, size: usize, now_ms: i32) {
        self.last_sent_size = size as i32;
        self.last_sent_at = now_ms;
        if !remains {
            self.fragmenting = false;
            self.outgoing_sequence = self.outgoing_sequence.wrapping_add(1);
        }
    }

    /// Drops every queued message (`SV_Netchan_FreeQueue`,
    /// sv_net_chan.c:149). The fragmenting state is the
    /// channel's, not the queue's, and is left alone, as C
    /// leaves `unsentFragments`.
    pub fn free_queue(&mut self) {
        self.queue.clear();
    }
}

/// The legacy XOR walk both directions share: from `start`, the
/// key evolves over `text` (portable bytes, shifted by `i & 1`,
/// index wrapping at the terminator; an empty text leaves the
/// key alone, as C's terminator byte XORs zero).
fn xor_from(message: &mut [u8], start: usize, mut key: u8, text: &[u8]) {
    for i in start..message.len() {
        let byte = if text.is_empty() {
            0
        } else {
            text[(i - start) % text.len()]
        };
        let portable = if byte > 127 || byte == b'%' {
            b'.'
        } else {
            byte
        };
        key ^= portable << (i & 1);
        message[i] ^= key;
    }
}

/// A plain little-endian long at `at`, as the normalized packet
/// header carries it.
fn long_at(message: &[u8], at: usize) -> i32 {
    i32::from_le_bytes([
        message[at],
        message[at + 1],
        message[at + 2],
        message[at + 3],
    ])
}

/// A server-to-client message under composition: a
/// [`MAX_MESSAGE`] buffer and the compressed-framing bit state
/// the `netcode` codec writes through. Gamestate (M3.4) and
/// snapshots (M3.6) compose into one of these; the length the
/// wrapper checks is [`Outgoing::size`].
#[derive(Clone, Debug)]
pub struct Outgoing {
    data: Vec<u8>,
    bit: usize,
    size: usize,
    overflowed: bool,
}

impl Default for Outgoing {
    fn default() -> Self {
        Self::new()
    }
}

impl Outgoing {
    /// An empty message, `MSG_Init` on a `MAX_MSGLEN` buffer.
    pub fn new() -> Self {
        Outgoing {
            data: alloc::vec![0; MAX_MESSAGE],
            bit: 0,
            size: 0,
            overflowed: false,
        }
    }

    /// Bytes the message carries so far (`msg.cursize`).
    pub fn size(&self) -> usize {
        self.size
    }

    /// A write did not fit; nothing more is written
    /// (`msg.overflowed`).
    pub fn overflowed(&self) -> bool {
        self.overflowed
    }

    /// The composed bytes, ready for the wrapper.
    pub fn bytes(&self) -> &[u8] {
        &self.data[..self.size]
    }

    /// Runs `write` against the codec writer at the current
    /// bit position and keeps the state it leaves. This is the
    /// seam snapshot writing (M3.6, `report::write`) composes
    /// through.
    pub fn with_writer(&mut self, write: impl FnOnce(&mut Writer<'_>)) {
        let mut writer = Writer {
            data: &mut self.data,
            framing: Framing::Compressed,
            bit: self.bit,
            size: self.size,
            overflowed: self.overflowed,
        };
        write(&mut writer);
        self.bit = writer.bit;
        self.size = writer.size;
        self.overflowed = writer.overflowed;
    }

    /// `MSG_WriteData`: raw bytes at the current bit position
    /// (download blocks, M3.5).
    pub fn data(&mut self, bytes: &[u8]) {
        self.with_writer(|writer| writer.bytes(bytes));
    }

    /// `MSG_WriteByte`.
    pub fn byte(&mut self, value: i32) {
        self.with_writer(|writer| writer.put(value as u32, 8));
    }

    /// `MSG_WriteShort`.
    pub fn short(&mut self, value: i32) {
        self.with_writer(|writer| writer.put(value as u32, 16));
    }

    /// `MSG_WriteLong`.
    pub fn long(&mut self, value: i32) {
        self.with_writer(|writer| writer.put(value as u32, 32));
    }

    /// `MSG_WriteString` (msg.c:314): portable bytes and a
    /// terminator; a text of `MAX_STRING_CHARS` (1024) or more
    /// writes the empty string instead and the console line C
    /// prints (`MSG_WriteString: MAX_STRING_CHARS`, no newline)
    /// comes back for the host to print.
    pub fn text(&mut self, text: &[u8]) -> Option<Line> {
        self.string(text, 1024, b"MSG_WriteString: MAX_STRING_CHARS")
    }

    /// `MSG_WriteBigString` (msg.c:340): as
    /// [`Outgoing::text`] with the `BIG_INFO_STRING` (8192)
    /// limit, for configstring entries in the gamestate.
    pub fn big_text(&mut self, text: &[u8]) -> Option<Line> {
        self.string(text, 8192, b"MSG_WriteString: BIG_INFO_STRING")
    }

    /// `MSG_WriteString`/`MSG_WriteBigString` (msg.c:314, :340):
    /// at the limit or past it, the empty string goes out and
    /// C's console line (no newline) comes back.
    fn string(&mut self, text: &[u8], limit: usize, complaint: &[u8]) -> Option<Line> {
        if text.len() >= limit {
            self.with_writer(|writer| writer.text(b""));
            return Some(Line {
                developer: false,
                text: complaint.to_vec(),
            });
        }
        self.with_writer(|writer| writer.text(text));
        None
    }
}

/// Where reading a client packet stands: the codec reader's
/// bit and byte position, carried between intake steps because
/// the host consults the game between items and no reference
/// into the packet is held across that call. `stage` is where
/// in `SV_ExecuteClientMessage`'s fixed order the packet
/// stands: 0 while reliable commands may still come, 1 after
/// the legacy speex voice packet was skipped, 2 after the
/// opus voice packet was relayed; past stage 0 only the
/// moves, `clc_EOF`, or a bad byte may follow
/// (sv_client.c:2562).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MessageCursor {
    pub bit: usize,
    pub position: usize,
    pub stage: u8,
}

impl MessageCursor {
    /// The codec reader over `message` at this cursor,
    /// compressed framing (`MSG_Bitstream`).
    pub fn reader<'a>(&self, message: &'a [u8]) -> Reader<'a> {
        Reader {
            data: message,
            framing: Framing::Compressed,
            bit: self.bit,
            position: self.position,
        }
    }

    /// Keeps where `reader` stopped.
    pub fn keep(&mut self, reader: &Reader<'_>) {
        self.bit = reader.bit;
        self.position = reader.position;
    }
}

/// Plain values client intake is judged with, read by the host
/// from the runtime console and the spawn state. Never cvar
/// pointers.
#[derive(Clone, Copy, Debug)]
pub struct IntakeFacts {
    /// `svs.time`.
    pub now: i32,
    /// The gamestate generations in play (`sv.serverId`,
    /// `sv.restartedServerId`).
    pub generation: Generation,
    /// `sv.checksumFeed`: part of the usercmd key.
    pub checksum_feed: i32,
    /// `sv_pure != 0`.
    pub pure: bool,
    /// `sv_floodProtect`.
    pub flood_protect: bool,
    /// A local client is running (`com_cl_running`): no flood
    /// protection on a listen server.
    pub listen: bool,
    /// The game is running (`sv.state == SS_GAME`): unknown
    /// client commands reach it.
    pub game_running: bool,
    /// Illegible packets drop the client (`#ifndef NDEBUG` in
    /// `SV_ExecuteClientMessage`); a release build only ignores
    /// them.
    pub drop_illegible: bool,
    /// `sv_allowDownload` (M3.5 downloads).
    pub allow_download: i32,
    /// `sv.checksumFeedServerId`: the generation the checksum
    /// feed was made for (M3.5 purity).
    pub feed_server_id: i32,
    /// The pure checksums of the pk3s holding `vm/cgame.qvm`
    /// and `vm/ui.qvm` (`FS_FileIsInPAK`, sv_client.c:1688);
    /// `None` when either is not in a pk3. The caller supplies
    /// them: the engine's checksums service carries only the
    /// loaded and referenced lists, which cannot answer which
    /// pk3 holds a file (M3.5 scaffold finding).
    pub purity_game: Option<(i32, i32)>,
    /// The game's own id paks (`BASEGAME`, `NUM_ID_PAKS`;
    /// build constants, M3.5 downloads).
    pub game_dir: &'static [u8],
    pub game_paks: usize,
    /// The Team Arena paks (`BASETA`, `NUM_TA_PAKS`); `None`
    /// in a STANDALONE build.
    pub mission_paks: Option<(&'static [u8], usize)>,
    /// Voice is enabled on this server (`sv_voip != 0`):
    /// relayed voice packets are queued only then
    /// (`SV_ShouldIgnoreVoipSender`, sv_client.c:2293).
    pub voip: bool,
}

/// How a client packet's head settled
/// (`SV_ExecuteClientMessage`, sv_client.c:2427, through the
/// `intake::Packet` judgment). Acknowledgement fields on the
/// seat are already updated as C updates them, including the
/// reliable acknowledgement being forced to the sequence on
/// the illegible path and `oldServerTime` clearing when the
/// gamestate is acknowledged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageStep {
    /// Dropped unread: illegible acknowledgement, a late
    /// pre-restart packet, or another gamestate's traffic.
    /// Effects carry the developer lines C prints.
    Ignored { effects: Vec<SeatEffect> },
    /// Illegible in a debug build: drop the seat with
    /// `reason` (`DEBUG: illegible client message`).
    Drop {
        reason: Vec<u8>,
        effects: Vec<SeatEffect>,
    },
    /// The client lost the gamestate it was sent: send it
    /// again (`SV_SendClientGameState`) and drop the packet.
    ResendGamestate { effects: Vec<SeatEffect> },
    /// Current: read the items with
    /// [`Server::next_client_item`] from `cursor`, which
    /// stands after the three header longs.
    Read {
        cursor: MessageCursor,
        effects: Vec<SeatEffect>,
    },
}

/// One reliable client command, judged runnable
/// (`SV_ClientCommand`, sv_client.c:2042). The host executes
/// it, then calls [`Server::finish_client_command`]: C records
/// the sequence and text only after execution, so a gamestate
/// sent by the handler still acknowledges the previous
/// command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandItem {
    /// The command's sequence number.
    pub sequence: i32,
    /// The command text as read (`MSG_ReadString`: portable
    /// bytes, cut at `MAX_STRING_CHARS`).
    pub text: Vec<u8>,
    /// Flood protection lets the game heed it; an unheeded
    /// command still runs the engine's own commands, and an
    /// unknown one is ignored with a developer line
    /// (`SV_ExecuteClientCommand`, sv_client.c:1958).
    pub heeded: bool,
}

/// How a packet's moves settled (`SV_UserMove`,
/// sv_client.c:2208, through `moves::Standing::gate` and
/// `moves::due`). The delta base and the frame
/// acknowledgement are already recorded on the seat and in
/// effects, in C's order, whatever the gate says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MoveStep {
    /// Pure server, no `cp` yet, already in the game: send the
    /// gamestate again and run nothing.
    ResendGamestate { effects: Vec<SeatEffect> },
    /// Run nothing: no `cp` yet and not in the game, or the
    /// move count was not believable (the warning line is in
    /// effects).
    Ignore { effects: Vec<SeatEffect> },
    /// Drop the seat with `reason` (`Cannot validate pure
    /// client!`). `enter` is the first move when a primed
    /// client is brought into the world before the drop, as C
    /// enters first and drops second.
    Drop {
        enter: Option<UserCmd>,
        reason: Vec<u8>,
        effects: Vec<SeatEffect>,
    },
    /// Not in the game: run nothing, delta base cleared.
    Idle { effects: Vec<SeatEffect> },
    /// Run the due moves oldest first. `enter` is the first
    /// move when it brings a primed client into the world
    /// (the host enters, then thinks); each `think` move is
    /// recorded with [`Server::note_think`] and consulted
    /// with `GAME_CLIENT_THINK` in order.
    Run {
        enter: Option<UserCmd>,
        think: Vec<UserCmd>,
        effects: Vec<SeatEffect>,
    },
}

/// The next thing a client packet asks for, in packet order:
/// reliable commands first, then the moves, exactly as
/// `SV_ExecuteClientMessage` reads them. Commands already run
/// are skipped inside the step; a zombie seat ends the packet
/// (the disconnect command's aftermath, sv_client.c:2562).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemStep {
    /// `clc_EOF`, or the packet is exhausted: nothing more.
    End { effects: Vec<SeatEffect> },
    /// A reliable command to execute.
    Command(CommandItem),
    /// The moves, judged. The packet ends after them.
    Moves(MoveStep),
    /// Reliable commands were lost: drop the seat with
    /// `reason` (`Lost reliable commands`); effects carry the
    /// `Client %s lost %i clientCommands` line with the
    /// reported count the intake module keeps.
    Drop {
        reason: Vec<u8>,
        effects: Vec<SeatEffect>,
    },
    /// A command byte that is none of the above at this
    /// point in the packet's fixed order (a second voice
    /// packet, a command after voice): the
    /// `WARNING: bad command byte for client %i` line is in
    /// effects and the packet ends.
    BadByte { effects: Vec<SeatEffect> },
}

/// What preparing a message for a seat decided
/// (`SV_Netchan_Transmit`, sv_net_chan.c:232).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransmitStep {
    /// Hand `bytes` to `Engine::netchan_transmit` now. The
    /// `svc_EOF` is appended and, for a `compat` seat, the
    /// legacy encode is applied against the current outgoing
    /// sequence and last client command. The mirror already
    /// advanced.
    Send { bytes: Vec<u8> },
    /// Unsent fragments or a nonempty queue: the message
    /// waits in the seat's queue, unencoded, behind them.
    Queued,
    /// Longer than [`MAX_MESSAGE`] with the `svc_EOF`
    /// appended: the host raises `RaiseDrop` with C's
    /// `Netchan_Transmit: length = %i` text and sends nothing.
    /// Nothing queued, mirror untouched.
    Oversize { length: usize },
}

/// What sending the next piece for a seat decided
/// (`SV_Netchan_TransmitNextFragment`, sv_net_chan.c:204).
/// Rate pacing (`SV_RateMsec`) is M3.6's; this only says what
/// goes out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NextTransmit {
    /// Unsent fragments remain: call
    /// `Engine::netchan_transmit_next_fragment`, then
    /// [`Server::note_fragment_sent`] with what it reports.
    Fragment,
    /// The oldest queued message, encoded now against the
    /// outgoing sequence it carries and the client command
    /// snapshot from its queue time: hand `bytes` to
    /// `Engine::netchan_transmit`. The mirror already
    /// advanced.
    Send { bytes: Vec<u8> },
    /// Nothing fragmenting, nothing queued: C returns -1.
    Idle,
}

/// What posting a reliable server command decided
/// (`SV_AddServerCommand`, sv_main.c:197).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PostStep {
    /// The outbox verdict; the seat's sequence already moved
    /// as it says. `Posted::Overflow` does not arise here: it
    /// is the `Overflow` arm below.
    Posted(Posted),
    /// The window filled with unacknowledged commands: the
    /// command was not kept, the sequence moved, and the host
    /// drops the seat with `reason` (`Server command
    /// overflow`) after printing `console`, the pending list
    /// C prints (sv_main.c:214). The drop's own print and
    /// `disconnect` post past the edge and are kept, as the
    /// outbox rules keep them.
    Overflow { console: Vec<Line>, reason: Vec<u8> },
}

/// A composed gamestate message (`SV_SendClientGameState`,
/// sv_client.c:865): the seat is `Primed`, purity is reset,
/// and `gamestateMessageNum` holds the outgoing sequence the
/// message will carry. The host sends it through
/// `SV_SendMessageToClient`'s shape: record the frame, then
/// the wrapper, which appends its own `svc_EOF` after the one
/// already in the message, as C does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gamestate {
    pub message: Vec<u8>,
    /// Developer lines (`SV_SendClientGameState() for %s`,
    /// `Going from CS_CONNECTED to CS_PRIMED for %s`) and any
    /// string-limit lines, in order.
    pub effects: Vec<SeatEffect>,
}

impl Server {
    /// Prepares `message` for the seat's channel
    /// (`SV_Netchan_Transmit`): appends `svc_EOF`, checks the
    /// length against [`MAX_MESSAGE`] before anything is
    /// queued or sent, queues behind unsent fragments, or
    /// encodes and returns it ready for the engine service.
    pub fn prepare_transmit(
        &mut self,
        seat: usize,
        mut message: Vec<u8>,
        now_ms: i32,
    ) -> TransmitStep {
        // The wrapper `svc_EOF` is already in `message`,
        // written through the composing bitstream by the
        // producer (`MSG_WriteByte` in `SV_Netchan_Transmit`,
        // sv_net_chan.c:259): a raw byte appended here would
        // sit past the bit position and read back as garbage
        // (M3.11 live defect: snapshot EOF read as 208).
        if message.len() > MAX_MESSAGE {
            return TransmitStep::Oversize {
                length: message.len(),
            };
        }
        let slot = &mut self.seats_mut()[seat];
        if slot.netchan.fragmenting || !slot.netchan.queue.is_empty() {
            // C copies the command string only for a compat seat
            // (sv_net_chan.c:248); the queue buffer is otherwise
            // zeroed.
            let client_command = if slot.compat {
                slot.reliable.last_client_command_text.clone()
            } else {
                Vec::new()
            };
            slot.netchan.queue.push_back(QueuedMessage {
                message,
                client_command,
            });
            return TransmitStep::Queued;
        }
        if slot.compat {
            let challenge = slot.challenge;
            let command = slot.reliable.last_client_command_text.clone();
            slot.netchan.encode(challenge, &command, &mut message);
        }
        slot.netchan.note_transmitted(message.len(), now_ms);
        TransmitStep::Send { bytes: message }
    }

    /// The next piece to send for the seat: a fragment while
    /// one is unfinished, else the oldest queued message
    /// encoded at pop time, else idle
    /// (`SV_Netchan_TransmitNextFragment`).
    pub fn next_transmit(&mut self, seat: usize, now_ms: i32) -> NextTransmit {
        let slot = &mut self.seats_mut()[seat];
        if slot.netchan.fragmenting {
            return NextTransmit::Fragment;
        }
        let Some(queued) = slot.netchan.queue.pop_front() else {
            return NextTransmit::Idle;
        };
        let mut message = queued.message;
        if slot.compat {
            let challenge = slot.challenge;
            slot.netchan
                .encode(challenge, &queued.client_command, &mut message);
        }
        slot.netchan.note_transmitted(message.len(), now_ms);
        NextTransmit::Send { bytes: message }
    }

    /// Records one engine fragment send in the seat's mirror;
    /// see [`SeatNetchan::note_fragment_sent`].
    pub fn note_fragment_sent(&mut self, seat: usize, remains: bool, size: usize, now_ms: i32) {
        self.seats_mut()[seat]
            .netchan
            .note_fragment_sent(remains, size, now_ms);
    }

    /// Frees the seat's queued messages
    /// (`SV_Netchan_FreeQueue`), the `FreeNetchanQueue` effect
    /// M3.2 left named.
    pub fn free_netchan_queue(&mut self, seat: usize) {
        self.seats_mut()[seat].netchan.free_queue();
    }

    /// Legacy-decodes a client packet payload in place for a
    /// `compat` seat (`SV_Netchan_Process`'s decode half,
    /// sv_net_chan.c:270): the acknowledged command text is
    /// read from the outbox under the packet's
    /// `reliableAcknowledge`. A non-compat seat's packet is
    /// left byte-identical.
    pub fn decode_client_packet(&mut self, seat: usize, message: &mut [u8]) {
        let slot = &self.seats()[seat];
        if !slot.compat || message.len() < DECODE_START {
            return;
        }
        let challenge = slot.challenge;
        let netchan = slot.netchan.clone();
        let reliable_acknowledge = long_at(message, 8);
        let acked = self.outbox().read(seat, reliable_acknowledge).to_vec();
        netchan.decode(challenge, &acked, message);
    }

    /// Posts one reliable server command to a seat, moving
    /// its sequence and surfacing the overflow drop the host
    /// performs. Broadcast is the host posting to every seat
    /// in order, as `SV_SendServerCommand(NULL, ...)` does.
    pub fn post_server_command(&mut self, seat: usize, text: &[u8]) -> PostStep {
        let stream = {
            let slot = &self.seats()[seat];
            Stream {
                primed: slot.state >= SeatState::Primed,
                sequence: slot.reliable.sequence,
                acknowledged: slot.reliable.acknowledge,
                gamestate_lost: slot.reliable.gamestate_message == -1,
            }
        };
        let posted = self.outbox_mut().post(seat, stream, text);
        let sequence = match posted {
            Posted::Unprimed => return PostStep::Posted(posted),
            Posted::Kept(sequence) | Posted::Overflow(sequence) | Posted::Lost(sequence) => {
                sequence
            }
        };
        self.seats_mut()[seat].reliable.sequence = sequence;
        if !matches!(posted, Posted::Overflow(_)) {
            return PostStep::Posted(posted);
        }
        // The pending list C prints before dropping
        // (sv_main.c:214): every number from acknowledged+1
        // through the new sequence reads its kept text (the
        // overflowing number reads the older command in its
        // place), then the refused command under the next
        // number.
        let acknowledged = self.seats()[seat].reliable.acknowledge;
        let mut console = alloc::vec![Line {
            developer: false,
            text: b"===== pending server commands =====\n".to_vec(),
        }];
        let count = sequence.wrapping_sub(acknowledged);
        for step in 1..=count {
            let number = acknowledged.wrapping_add(step);
            console.push(pending_line(number, self.outbox().read(seat, number)));
        }
        console.push(pending_line(sequence.wrapping_add(1), text));
        PostStep::Overflow {
            console,
            reason: b"Server command overflow".to_vec(),
        }
    }

    /// Writes every unacknowledged reliable server command
    /// into `out`, oldest first, and marks them sent
    /// (`SV_UpdateServerCommandsToClient`, sv_snapshot.c:291).
    /// Gamestate and snapshot composition call this after the
    /// `lastClientCommand` long.
    pub fn write_server_commands(&mut self, seat: usize, out: &mut Outgoing) {
        let (acknowledged, sequence) = {
            let reliable = &self.seats()[seat].reliable;
            (reliable.acknowledge, reliable.sequence)
        };
        let count = sequence.wrapping_sub(acknowledged);
        for step in 1..=count {
            let number = acknowledged.wrapping_add(step);
            out.byte(svc::SERVER_COMMAND);
            out.long(number);
            // Kept texts are cut to 1023 bytes, so the string
            // limit line cannot arise here.
            let _ = out.text(self.outbox().read(seat, number));
        }
        self.seats_mut()[seat].reliable.sent = sequence;
    }

    /// The configstring commands a seat entering the world is
    /// owed, in entry order (`SV_UpdateConfigstrings`,
    /// sv_init.c:215, through the bulletin): each text is one
    /// `cs`/`bcs*` command line for the host to post through
    /// [`Server::post_server_command`]. `hides_server_info`
    /// is the guest entity's `SVF_NOSERVERINFO`, read by the
    /// host.
    pub fn owed_configstring_commands(
        &mut self,
        seat: usize,
        hides_server_info: bool,
    ) -> Vec<Vec<u8>> {
        let due = self.bulletin_mut().settle(
            seat,
            BulletinReader {
                standing: Standing::Present,
                hides_server_info,
            },
        );
        let mut commands = Vec::new();
        for entry in due.iter() {
            if let Ok(notices) = self.bulletin().notices(entry) {
                commands.extend(notices.map(|notice| notice.line()));
            }
        }
        commands
    }

    /// Composes the gamestate for a seat: reliable commands
    /// first, then `svc_gamestate` and the reliable sequence,
    /// every nonempty configstring, every baseline with a
    /// number, `svc_EOF`, the seat number, and the checksum
    /// feed (`SV_SendClientGameState`). Baselines delta
    /// against the null state through `netcode::entity::write`
    /// with `always` set.
    pub fn build_gamestate(&mut self, seat: usize, checksum_feed: i32) -> Gamestate {
        let name = self.seats()[seat].name.clone();
        let mut effects = alloc::vec![
            SeatEffect::Console(Line {
                developer: true,
                text: joined(&[b"SV_SendClientGameState() for ", &name, b"\n"]),
            }),
            SeatEffect::Console(Line {
                developer: true,
                text: joined(&[b"Going from CS_CONNECTED to CS_PRIMED for ", &name, b"\n"]),
            }),
        ];
        {
            let slot = &mut self.seats_mut()[seat];
            slot.state = SeatState::Primed;
            slot.purity.authentic = 0;
            slot.purity.got_cp = false;
            slot.reliable.gamestate_message = slot.netchan.outgoing_sequence;
        }
        let mut out = Outgoing::new();
        out.long(self.seats()[seat].reliable.last_client_command);
        self.write_server_commands(seat, &mut out);
        out.byte(svc::GAMESTATE);
        out.long(self.seats()[seat].reliable.sequence);
        for entry in 0..crate::bulletin::ENTRIES {
            let Ok(text) = self.bulletin().entry(entry) else {
                continue;
            };
            if text.is_empty() {
                continue;
            }
            let text = text.to_vec();
            out.byte(svc::CONFIGSTRING);
            out.short(entry as i32);
            if let Some(line) = out.big_text(&text) {
                effects.push(SeatEffect::Console(line));
            }
        }
        let null_state = [abi::Word::default(); 52];
        for index in 0..self.entities().len() {
            let baseline = self.entities()[index].baseline;
            let number = baseline[0].as_i32();
            if number == 0 {
                continue;
            }
            // A baseline number outside the entity capacity is
            // C's ERR_DROP (msg.c:844); the domain has no raise
            // channel here, and spawn (M3.10) only ever records
            // in-capacity baselines, so an impossible number is
            // skipped rather than invented around.
            let Some(number) = EntityNum::new(number, DEFAULT_ENTITY_CAPACITY) else {
                continue;
            };
            out.byte(svc::BASELINE);
            out.with_writer(|writer| {
                entity::write(writer, number, &null_state, &baseline, true);
            });
        }
        out.byte(svc::EOF);
        out.long(seat as i32);
        out.long(checksum_feed);
        // The wrapper's own EOF, through the bitstream.
        out.byte(svc::EOF);
        Gamestate {
            message: out.bytes().to_vec(),
            effects,
        }
    }

    /// Judges a client packet's head and records its
    /// acknowledgements (`SV_ExecuteClientMessage` through
    /// the header longs). `message` is the decoded payload
    /// after the netchan header.
    pub fn begin_client_message(
        &mut self,
        seat: usize,
        message: &[u8],
        facts: &IntakeFacts,
    ) -> MessageStep {
        let mut reader = MessageCursor::default().reader(message);
        // `MSG_ReadLong` past the end reads -1 (msg.c).
        let server_id = reader.long().unwrap_or(-1);
        let message_ack = reader.long().unwrap_or(-1);
        // Recorded before any judgment, as C records it
        // (sv_client.c:2439), even on the paths that drop the
        // packet unread.
        self.seats_mut()[seat].snapshot.message_acknowledge = message_ack;
        // A negative message acknowledgement never reads the
        // reliable one (the product arm substitutes 0 and does
        // not record it, sv_client.c:2504).
        let reliable_ack = if message_ack < 0 {
            0
        } else {
            let ack = reader.long().unwrap_or(-1);
            self.seats_mut()[seat].reliable.acknowledge = ack;
            ack
        };
        let slot = &self.seats()[seat];
        let verdict = Packet {
            server_id,
            message_ack,
            reliable_ack,
            reliable_sent: slot.reliable.sequence,
            downloading: slot.download.is_open(),
            last_command: &slot.reliable.last_client_command_text,
            active: slot.state == SeatState::Active,
            gamestate_message: slot.reliable.gamestate_message,
            awaiting_gamestate_ack: slot.timing.old_server_time != 0,
        }
        .judge(facts.generation);
        let name = slot.name.clone();
        match verdict {
            Verdict::BadMessageAck | Verdict::BadReliableAck => {
                if matches!(verdict, Verdict::BadReliableAck) {
                    // Taken to have acknowledged everything, so
                    // the resend loop cannot run away
                    // (sv_client.c:2462). C sets this after the
                    // debug drop returns; the drop rewinds the
                    // sequence to the acknowledgement it finds,
                    // so the host drops first and this value is
                    // what the seat keeps either way.
                    let sequence = self.seats()[seat].reliable.sequence;
                    self.seats_mut()[seat].reliable.acknowledge = sequence;
                }
                if facts.drop_illegible {
                    MessageStep::Drop {
                        reason: b"DEBUG: illegible client message".to_vec(),
                        effects: Vec::new(),
                    }
                } else {
                    MessageStep::Ignored {
                        effects: Vec::new(),
                    }
                }
            }
            Verdict::Late => MessageStep::Ignored {
                effects: alloc::vec![console(
                    true,
                    joined(&[
                        &name,
                        b" : ignoring pre map_restart / outdated client message\n",
                    ]),
                )],
            },
            Verdict::Resend => MessageStep::ResendGamestate {
                effects: alloc::vec![console(
                    true,
                    joined(&[&name, b" : dropped gamestate, resending\n"]),
                )],
            },
            Verdict::Stale => MessageStep::Ignored {
                effects: Vec::new(),
            },
            Verdict::Current { gamestate_acked } => {
                let mut effects = Vec::new();
                if gamestate_acked {
                    self.seats_mut()[seat].timing.old_server_time = 0;
                    effects.push(console(
                        true,
                        joined(&[&name, b" acknowledged gamestate\n"]),
                    ));
                }
                let mut cursor = MessageCursor::default();
                cursor.keep(&reader);
                MessageStep::Read { cursor, effects }
            }
        }
    }

    /// Reads the next item of a client packet from `cursor`:
    /// reliable commands (sequence and flood judged through
    /// `intake::Commands`, text read with the codec), then
    /// the voice packets (legacy speex skipped, opus relayed
    /// to the recipients' queues, `SV_UserVoip`), then
    /// the moves (count, key, delta decode through
    /// `netcode::command::read`, gate and due through the
    /// moves module). The usercmd key is the checksum feed
    /// XOR the message acknowledgement XOR the acknowledged
    /// command's `text_key` (sv_client.c:2240).
    pub fn next_client_item(
        &mut self,
        seat: usize,
        message: &[u8],
        cursor: &mut MessageCursor,
        facts: &IntakeFacts,
    ) -> ItemStep {
        // A zombie seat ends the packet: the disconnect
        // command's aftermath (sv_client.c:2562). The host
        // stops calling then; this keeps the step total.
        if self.seats()[seat].state == SeatState::Zombie {
            return ItemStep::End {
                effects: Vec::new(),
            };
        }
        let mut reader = cursor.reader(message);
        // Console lines a voice relay produced, carried into
        // the next step's effects in C's order.
        let mut pending: Vec<SeatEffect> = Vec::new();
        loop {
            // `MSG_ReadByte` past the end reads -1, which C's
            // loop treats as neither EOF nor a command and
            // falls through to the bad-byte warning only when
            // it is not EOF; an exhausted packet here is the
            // codec's end, and the packet simply ends.
            let Some(byte) = reader.byte() else {
                cursor.keep(&reader);
                return ItemStep::End { effects: pending };
            };
            match i32::from(byte) {
                clc::EOF => {
                    cursor.keep(&reader);
                    return ItemStep::End { effects: pending };
                }
                // Legacy speex voice is skipped whole, then
                // opus voice is relayed, each at most once
                // and only after the reliable commands, in
                // C's fixed order (sv_client.c:2562). The
                // relay's console lines ride the next step's
                // effects, in order.
                clc::VOIP_SPEEX if cursor.stage == 0 => {
                    cursor.stage = 1;
                    pending.extend(self.read_voice(seat, &mut reader, true, facts));
                    continue;
                }
                clc::VOIP_OPUS if cursor.stage <= 1 => {
                    cursor.stage = 2;
                    pending.extend(self.read_voice(seat, &mut reader, false, facts));
                    continue;
                }
                clc::CLIENT_COMMAND if cursor.stage == 0 => {
                    let sequence = reader.long().unwrap_or(-1);
                    let text = read_string(&mut reader);
                    let slot = &self.seats()[seat];
                    let mut commands = Commands {
                        last_run: slot.reliable.last_client_command,
                        quiet_until: slot.reliable.next_at,
                    };
                    let arrival = commands.arrive(
                        sequence,
                        facts.now,
                        Guard {
                            listen: facts.listen,
                            active: slot.state >= SeatState::Active,
                            enabled: facts.flood_protect,
                        },
                    );
                    match arrival {
                        // Already run: skipped inside the step,
                        // no developer line (the product arm
                        // returns before printing,
                        // sv_client.c:2056).
                        Arrival::Seen => continue,
                        Arrival::Lost { reported } => {
                            cursor.keep(&reader);
                            let name = self.seats()[seat].name.clone();
                            return ItemStep::Drop {
                                reason: b"Lost reliable commands".to_vec(),
                                effects: alloc::vec![
                                    console(
                                        true,
                                        joined(&[
                                            b"clientCommand: ",
                                            &name,
                                            b" : ",
                                            itoa(sequence).as_slice(),
                                            b" : ",
                                            &text,
                                            b"\n",
                                        ]),
                                    ),
                                    console(
                                        false,
                                        joined(&[
                                            b"Client ",
                                            &name,
                                            b" lost ",
                                            itoa(reported).as_slice(),
                                            b" clientCommands\n",
                                        ]),
                                    ),
                                ],
                            };
                        }
                        Arrival::Run { heeded } => {
                            // Every run command restarts the
                            // flood second, heeded or not
                            // (sv_client.c:2062); the sequence
                            // and text record only after
                            // execution, in
                            // `finish_client_command`.
                            self.seats_mut()[seat].reliable.next_at = commands.quiet_until;
                            cursor.keep(&reader);
                            return ItemStep::Command(CommandItem {
                                sequence,
                                text,
                                heeded,
                            });
                        }
                    }
                }
                clc::MOVE | clc::MOVE_NO_DELTA => {
                    let mut step =
                        self.read_moves(seat, &mut reader, byte as i32 == clc::MOVE, facts);
                    if !pending.is_empty() {
                        let effects = match &mut step {
                            MoveStep::ResendGamestate { effects }
                            | MoveStep::Ignore { effects }
                            | MoveStep::Idle { effects }
                            | MoveStep::Drop { effects, .. }
                            | MoveStep::Run { effects, .. } => effects,
                        };
                        pending.append(effects);
                        *effects = pending;
                    }
                    cursor.keep(&reader);
                    return ItemStep::Moves(step);
                }
                // Anything else at this stage: the warning
                // is the whole answer (sv_client.c:2583).
                _ => {
                    cursor.keep(&reader);
                    pending.push(console(
                        false,
                        joined(&[
                            b"WARNING: bad command byte for client ",
                            itoa(seat as i32).as_slice(),
                            b"\n",
                        ]),
                    ));
                    return ItemStep::BadByte { effects: pending };
                }
            }
        }
    }

    /// One voice packet (`SV_UserVoip`, sv_client.c:2304):
    /// the header and payload are read whatever happens to
    /// them, so the packet stays in step. Legacy speex
    /// (`ignore_data`) is skipped whole. Opus is relayed to
    /// every active seat that takes voice, is not the
    /// sender, has not muted or ignored the sender, and is
    /// addressed spatially or by the recipient bits, while
    /// the sender is not downloading; a full queue prints
    /// C's line and the packet is dropped for that seat. The
    /// queued packets are values on the recipients' seats;
    /// the snapshot writer sends them through the wrapper
    /// with the snapshot message (M3.6), as C does.
    fn read_voice(
        &mut self,
        seat: usize,
        reader: &mut Reader<'_>,
        ignore_data: bool,
        facts: &IntakeFacts,
    ) -> Vec<SeatEffect> {
        let generation = reader.byte().map(i32::from).unwrap_or(-1);
        let sequence = reader.long().unwrap_or(-1);
        let frames = reader.byte().map(i32::from).unwrap_or(-1);
        let mut recips = [0u8; 8];
        for byte in &mut recips {
            *byte = reader.byte().unwrap_or(0);
        }
        let flags = reader.byte().map(i32::from).unwrap_or(-1);
        let packetsize = reader.short().map(i32::from).unwrap_or(-1);
        if reader.exhausted() {
            return Vec::new(); // short/invalid packet, bail
        }
        if packetsize > VOICE_DATA_LIMIT as i32 {
            // Overlarge: skipped whole, then bail, so the
            // rest of the packet still reads in step.
            for _ in 0..packetsize {
                let _ = reader.byte();
            }
            return Vec::new();
        }
        if packetsize < 0 {
            // C would memcpy a negative length; that is
            // undefined, so the packet is dropped instead.
            return Vec::new();
        }
        let mut data = Vec::with_capacity(packetsize as usize);
        for _ in 0..packetsize {
            data.push(reader.byte().unwrap_or(0));
        }
        if ignore_data || !facts.voip || !self.seats()[seat].settings.voice {
            return Vec::new();
        }
        if !self.seats()[seat].download.name.is_empty() {
            // No voice while the sender downloads, for anyone
            // (the check sits in C's recipient loop; the
            // answer is the same for every recipient).
            return Vec::new();
        }
        let mut effects = Vec::new();
        for recipient in 0..self.seats().len() {
            let slot = &self.seats()[recipient];
            if slot.state != SeatState::Active
                || recipient == seat
                || !slot.settings.voice
                || slot.voice.muted_all
                || slot.voice.ignore.get(seat).copied().unwrap_or(false)
            {
                continue;
            }
            let mut flags = flags;
            if recips[recipient >> 3] & (1 << (recipient & 7)) != 0 {
                flags |= VOICE_DIRECT;
            } else {
                flags &= !VOICE_DIRECT;
            }
            if flags & (VOICE_SPATIAL | VOICE_DIRECT) == 0 {
                continue;
            }
            if slot.voice.queue.len() >= VOICE_QUEUE {
                effects.push(console(
                    false,
                    joined(&[
                        b"Too many VoIP packets queued for client #",
                        itoa(recipient as i32).as_slice(),
                        b"\n",
                    ]),
                ));
                continue;
            }
            self.seats_mut()[recipient]
                .voice
                .queue
                .push_back(VoicePacket {
                    sender: seat,
                    generation,
                    sequence,
                    frames,
                    flags,
                    data: data.clone(),
                });
        }
        effects
    }

    /// Writes the seat's queued voice packets into a
    /// snapshot message under composition
    /// (`SV_WriteVoipToClient`, sv_snapshot.c:715), oldest
    /// first, while their payloads fit in half the message
    /// room left. A downloading seat's queue is drained
    /// unsent, as C frees it. The snapshot body (M3.6)
    /// calls this; the message then transmits through the
    /// M3.4 wrapper like every other.
    pub fn write_voice(&mut self, seat: usize, out: &mut Outgoing) {
        let downloading = !self.seats()[seat].download.name.is_empty();
        let mut total = 0usize;
        while let Some(packet) = self.seats()[seat].voice.queue.front().cloned() {
            if !downloading {
                total += packet.data.len();
                if total > (MAX_MESSAGE - out.size()) / 2 {
                    break;
                }
                out.byte(svc::VOIP_OPUS);
                out.short(packet.sender as i32);
                out.byte(packet.generation);
                out.long(packet.sequence);
                out.byte(packet.frames);
                out.short(packet.data.len() as i32);
                out.with_writer(|writer| writer.put(packet.flags as u32, 2));
                out.data(&packet.data);
            }
            self.seats_mut()[seat].voice.queue.pop_front();
        }
    }

    /// The moves half of a packet (`SV_UserMove`,
    /// sv_client.c:2208): delta base recorded, count judged,
    /// moves delta-decoded under the key, frame
    /// acknowledgement named, then the pure gate and the due
    /// mask through the moves module.
    fn read_moves(
        &mut self,
        seat: usize,
        reader: &mut Reader<'_>,
        delta: bool,
        facts: &IntakeFacts,
    ) -> MoveStep {
        let message_ack = self.seats()[seat].snapshot.message_acknowledge;
        self.seats_mut()[seat].snapshot.delta_message = if delta { message_ack } else { -1 };
        // `MSG_ReadByte` past the end reads -1: not believable,
        // warned as `cmdCount < 1`.
        let count = reader.byte().map(i32::from).unwrap_or(-1);
        if !crate::moves::count_is_believable(count) {
            return MoveStep::Ignore {
                effects: alloc::vec![console(
                    false,
                    if count < 1 {
                        b"cmdCount < 1\n".to_vec()
                    } else {
                        b"cmdCount > MAX_PACKET_USERCMDS\n".to_vec()
                    },
                )],
            };
        }
        let acknowledge = self.seats()[seat].reliable.acknowledge;
        let key = facts.checksum_feed
            ^ message_ack
            ^ netcode::command::text_key(self.outbox().read(seat, acknowledge));
        let mut cmds = Vec::with_capacity(count as usize);
        let mut old = UserCmd::default();
        for _ in 0..count {
            let cmd = netcode::command::read(reader, key, &old);
            cmds.push(cmd);
            old = cmd;
        }
        // The frame acknowledgement is recorded whatever the
        // gate says (sv_client.c:2248).
        let acked = SeatEffect::MessageAcked {
            seat,
            message: message_ack,
            now: facts.now,
        };
        let slot = &self.seats()[seat];
        let gate = crate::moves::Standing {
            pure_server: facts.pure,
            authentic: slot.purity.authentic != 0,
            sent_checksums: slot.purity.got_cp,
            active: slot.state == SeatState::Active,
            primed: slot.state == SeatState::Primed,
        }
        .gate();
        match gate {
            crate::moves::Gate::Resend => MoveStep::ResendGamestate {
                effects: alloc::vec![
                    acked,
                    console(
                        true,
                        joined(&[
                            &slot.name.clone(),
                            b": didn't get cp command, resending gamestate\n",
                        ]),
                    ),
                ],
            },
            crate::moves::Gate::Ignore => MoveStep::Ignore {
                effects: alloc::vec![acked],
            },
            crate::moves::Gate::Drop { enter } => MoveStep::Drop {
                enter: enter.then(|| cmds[0]),
                reason: b"Cannot validate pure client!".to_vec(),
                effects: alloc::vec![acked],
            },
            crate::moves::Gate::Idle => {
                self.seats_mut()[seat].snapshot.delta_message = -1;
                MoveStep::Idle {
                    effects: alloc::vec![acked],
                }
            }
            crate::moves::Gate::Run { enter } => {
                let times: Vec<i32> = cmds.iter().map(|cmd| cmd.server_time).collect();
                let due =
                    crate::moves::due(&times, self.seats()[seat].last_usercmd.server_time, enter);
                let think = cmds
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| due & (1 << i) != 0)
                    .map(|(_, cmd)| *cmd)
                    .collect();
                MoveStep::Run {
                    enter: enter.then(|| cmds[0]),
                    think,
                    effects: alloc::vec![acked],
                }
            }
        }
    }

    /// Records a reliable client command as run, after the
    /// host executed it: sequence and text, the text cut as
    /// C's `Com_sprintf` into `lastClientCommandString` cuts
    /// it.
    pub fn finish_client_command(&mut self, seat: usize, sequence: i32, text: &[u8]) {
        let slot = &mut self.seats_mut()[seat];
        slot.reliable.last_client_command = sequence;
        // `Com_sprintf` into `lastClientCommandString`
        // (`MAX_STRING_CHARS`, server.h:153).
        slot.reliable.last_client_command_text = text[..text.len().min(1023)].to_vec();
    }

    /// Records a move as the seat's last usercmd before the
    /// game thinks with it (`SV_ClientThink`,
    /// sv_client.c:2084): set even when the seat is no longer
    /// active, and the harness usercmd observer is named in
    /// effects for the host to feed.
    pub fn note_think(&mut self, seat: usize, cmd: UserCmd) -> Vec<SeatEffect> {
        // The observer is named before the recording, as C
        // calls `Harness_MatchUsercmd` first
        // (sv_client.c:2085); the recording itself is
        // unconditional, the game call is the host's state
        // check.
        self.seats_mut()[seat].last_usercmd = cmd;
        alloc::vec![SeatEffect::UsercmdObserved { seat, cmd }]
    }
}

/// One console line as an effect.
fn console(developer: bool, text: Vec<u8>) -> SeatEffect {
    SeatEffect::Console(Line { developer, text })
}

/// A decimal integer as bytes, as `%i` prints it.
fn itoa(value: i32) -> Vec<u8> {
    alloc::format!("{value}").into_bytes()
}

/// `MSG_ReadString` (msg.c:447): portable bytes to the
/// terminator or the message end, cut at 1023 kept; the
/// byte that crosses the cut is consumed and
/// the rest of the string is left unread, as C leaves it.
fn read_string(reader: &mut Reader<'_>) -> Vec<u8> {
    let mut text = Vec::new();
    while let Some(byte) = reader.byte() {
        if byte == 0 {
            break;
        }
        if text.len() >= 1023 {
            break;
        }
        text.push(if byte > 127 || byte == b'%' {
            b'.'
        } else {
            byte
        });
    }
    text
}

/// One pending-list line, `cmd %5d: %s\n` (sv_main.c:216).
fn pending_line(number: i32, text: &[u8]) -> Line {
    let mut line = alloc::vec![b'c', b'm', b'd', b' '];
    let digits = alloc::format!("{number:5}");
    line.extend_from_slice(digits.as_bytes());
    line.extend_from_slice(b": ");
    line.extend_from_slice(text);
    line.push(b'\n');
    Line {
        developer: false,
        text: line,
    }
}

/// Concatenates byte parts into one owned text.
fn joined(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(parts.iter().map(|part| part.len()).sum());
    for part in parts {
        out.extend_from_slice(part);
    }
    out
}

#[cfg(test)]
mod wire_tests {
    use super::*;
    use crate::bulletin::Reader as BulletinReader;
    use crate::outbox::Stream;
    use alloc::vec;
    use netcode::TextEnd;

    // Golden provenance (netchan round-trip): recorded 2026-12-24
    // on the campaign host with cc (Debian 14.2.0-19) 14.2.0,
    // `cc -std=c99 -Wall`, from a standalone driver whose
    // SV_Netchan_Encode (sv_net_chan.c:37-80) and
    // SV_Netchan_Decode (sv_net_chan.c:93-139, IDT3_C_OUTBOX
    // reference arm) bodies were extracted verbatim from the
    // tree at cfe49e5, against stub client_t/msg_t shapes and a
    // plain little-endian MSG_ReadLong (the scaffold's
    // normalized payload: header longs plain, XOR from byte
    // 12). Inputs: challenge 0x1a2b3c4d; encode outgoing
    // sequence 7, client command "cp 4242 %\x80end", message a
    // reliableAcknowledge long of 99 then 36 bytes (i*7+3);
    // decode serverId 12345, messageAcknowledge 678,
    // reliableAcknowledge 42, acked command
    // "print \"hello %\x80\"\n", payload 36 bytes (i*11+5).
    // The byte arrays below are the driver's output, verbatim.
    const ENCODE_GOLDEN: [u8; 40] = [
        0x63, 0x00, 0x00, 0x00, 0x2a, 0xc3, 0xf8, 0x99, 0xac, 0xfd, 0xc4, 0x9d, 0xbc, 0x99, 0xf7,
        0x32, 0x51, 0x9e, 0xd5, 0x9c, 0xb7, 0xda, 0x15, 0x78, 0x5f, 0x1a, 0x3f, 0xcc, 0xad, 0x7c,
        0x14, 0x8d, 0xaa, 0xcb, 0xe2, 0x83, 0x8e, 0xc7, 0xf2, 0xa7,
    ];
    const DECODE_GOLDEN: [u8; 48] = [
        0x39, 0x30, 0x00, 0x00, 0xa6, 0x02, 0x00, 0x00, 0x2a, 0x00, 0x00, 0x00, 0xa7, 0x56, 0x34,
        0xd5, 0xb6, 0xfb, 0xa2, 0x67, 0x0d, 0xe0, 0x97, 0x44, 0x93, 0xd2, 0xf7, 0x86, 0x93, 0x06,
        0x7f, 0xb0, 0xe9, 0x0c, 0x37, 0x86, 0xe1, 0x3e, 0x69, 0xbc, 0xc4, 0xf9, 0xdc, 0x95, 0x88,
        0x89, 0xf2, 0xeb,
    ];

    fn encode_input() -> Vec<u8> {
        let mut message = vec![99, 0, 0, 0];
        message.extend((0..36).map(|i| (i * 7 + 3) as u8));
        message
    }

    fn decode_input() -> Vec<u8> {
        let mut message = Vec::new();
        message.extend_from_slice(&12345i32.to_le_bytes());
        message.extend_from_slice(&678i32.to_le_bytes());
        message.extend_from_slice(&42i32.to_le_bytes());
        message.extend((0..36).map(|i| (i * 11 + 5) as u8));
        message
    }

    fn seat_server(compat: bool) -> Server {
        let mut server = Server::new();
        server.resize(4, 1024);
        let slot = &mut server.seats_mut()[1];
        slot.state = SeatState::Primed;
        slot.compat = compat;
        slot.challenge = 0x1a2b3c4d;
        slot.name = b"Tester".to_vec();
        server
    }

    #[test]
    fn netchan_encode_decode_round_trip_against_c_golden() {
        let mut netchan = SeatNetchan::new();
        netchan.outgoing_sequence = 7;
        let mut message = encode_input();
        netchan.encode(0x1a2b3c4d, b"cp 4242 %\x80end", &mut message);
        assert_eq!(message, ENCODE_GOLDEN);
        // XOR is its own inverse under the same key material.
        netchan.encode(0x1a2b3c4d, b"cp 4242 %\x80end", &mut message);
        assert_eq!(message, encode_input());

        let mut packet = decode_input();
        netchan.decode(0x1a2b3c4d, b"print \"hello %\x80\"\n", &mut packet);
        assert_eq!(packet, DECODE_GOLDEN);
    }

    #[test]
    fn encode_key_uses_challenge_outgoing_sequence_and_last_client_command() {
        // The golden pins the key; here the header long stays
        // plain and a different sequence changes every byte
        // from ENCODE_START on.
        let mut netchan = SeatNetchan::new();
        netchan.outgoing_sequence = 7;
        let mut message = encode_input();
        netchan.encode(0x1a2b3c4d, b"cp 4242 %\x80end", &mut message);
        assert_eq!(&message[..4], &[99, 0, 0, 0]);
        netchan.outgoing_sequence = 8;
        let mut other = encode_input();
        netchan.encode(0x1a2b3c4d, b"cp 4242 %\x80end", &mut other);
        assert!(message[4..].iter().zip(&other[4..]).all(|(a, b)| a != b));
        // An empty client command leaves the key at its start
        // value: every byte XORs the same key byte.
        let key = (0x1a2b3c4di32 ^ 8) as u8;
        let mut plain = vec![0u8; 12];
        netchan.encode(0x1a2b3c4d, b"", &mut plain);
        assert!(plain[4..].iter().all(|&byte| byte == key));
    }

    #[test]
    fn decode_key_uses_challenge_server_id_message_ack_and_acked_command() {
        // Through the server: the acked text is read from the
        // outbox under the packet's reliableAcknowledge (42).
        let mut server = seat_server(true);
        server.outbox_mut().post(
            1,
            Stream {
                primed: true,
                sequence: 41,
                acknowledged: 41,
                gamestate_lost: false,
            },
            b"print \"hello %\x80\"\n",
        );
        let mut packet = decode_input();
        server.decode_client_packet(1, &mut packet);
        assert_eq!(packet, DECODE_GOLDEN);
        // A non-compat seat's packet is byte-identical.
        let mut server = seat_server(false);
        let mut packet = decode_input();
        server.decode_client_packet(1, &mut packet);
        assert_eq!(packet, decode_input());
    }

    #[test]
    fn short_messages_are_not_encoded() {
        let netchan = SeatNetchan::new();
        let mut short = vec![1, 2, 3];
        netchan.encode(123, b"cp", &mut short);
        assert_eq!(short, [1, 2, 3]);
        let mut packet = vec![9u8; DECODE_START - 1];
        netchan.decode(123, b"print", &mut packet);
        assert_eq!(packet, [9u8; DECODE_START - 1]);
    }

    #[test]
    fn queued_messages_wait_for_fragments_and_keep_order() {
        let mut server = seat_server(false);
        server.seats_mut()[1].netchan.fragmenting = true;
        assert_eq!(
            server.prepare_transmit(1, b"first".to_vec(), 0),
            TransmitStep::Queued
        );
        assert_eq!(
            server.prepare_transmit(1, b"second".to_vec(), 0),
            TransmitStep::Queued
        );
        // Fragments first, then the queue oldest first, as
        // composed (the wrapper EOF is the producer's).
        assert_eq!(server.next_transmit(1, 0), NextTransmit::Fragment);
        server.note_fragment_sent(1, false, 0, 0);
        assert_eq!(
            server.next_transmit(1, 0),
            NextTransmit::Send {
                bytes: b"first".to_vec()
            }
        );
        assert_eq!(
            server.next_transmit(1, 0),
            NextTransmit::Send {
                bytes: b"second".to_vec()
            }
        );
        assert_eq!(server.next_transmit(1, 0), NextTransmit::Idle);
        // Freeing the queue drops what waits, fragmenting or not.
        server.seats_mut()[1].netchan.fragmenting = true;
        server.prepare_transmit(1, b"dropped".to_vec(), 0);
        server.free_netchan_queue(1);
        server.note_fragment_sent(1, false, 0, 0);
        assert_eq!(server.next_transmit(1, 0), NextTransmit::Idle);
    }

    #[test]
    fn queued_encode_uses_command_snapshot_from_queue_time() {
        let mut server = seat_server(true);
        server.seats_mut()[1].netchan.fragmenting = true;
        server.seats_mut()[1].reliable.last_client_command_text = b"first command".to_vec();
        let message = encode_input();
        assert_eq!(
            server.prepare_transmit(1, message.clone(), 0),
            TransmitStep::Queued
        );
        server.seats_mut()[1].reliable.last_client_command_text = b"second command".to_vec();
        server.note_fragment_sent(1, false, 0, 0);
        let NextTransmit::Send { bytes } = server.next_transmit(1, 0) else {
            panic!("queued message sends");
        };
        // Encoded against the snapshot, at the sequence the
        // fragment finish left (2: setup 1, advanced once).
        let mut expected = message;
        let mut netchan = SeatNetchan::new();
        netchan.outgoing_sequence = 2;
        netchan.encode(0x1a2b3c4d, b"first command", &mut expected);
        assert_eq!(bytes, expected);
    }

    #[test]
    fn oversize_message_is_refused_before_transmit() {
        let mut server = seat_server(false);
        // One past MAX_MESSAGE is more than Netchan_Transmit
        // carries.
        assert_eq!(
            server.prepare_transmit(1, vec![0u8; MAX_MESSAGE + 1], 0),
            TransmitStep::Oversize {
                length: MAX_MESSAGE + 1
            }
        );
        assert!(server.seats()[1].netchan.queue.is_empty());
        assert_eq!(server.seats()[1].netchan.outgoing_sequence, 1);
        // Exactly MAX_MESSAGE fits.
        match server.prepare_transmit(1, vec![0u8; MAX_MESSAGE], 0) {
            TransmitStep::Send { bytes } => assert_eq!(bytes.len(), MAX_MESSAGE),
            other => panic!("fits: {other:?}"),
        }
    }

    #[test]
    fn fragment_mirror_advances_sequence_only_after_last_fragment() {
        let mut netchan = SeatNetchan::new();
        assert_eq!(netchan.outgoing_sequence, 1);
        netchan.note_transmitted(netcode::channel::FRAGMENT_SIZE - 1, 0);
        assert_eq!(netchan.outgoing_sequence, 2);
        assert!(!netchan.fragmenting);
        // A fragmented message keeps its sequence across every
        // fragment, including the empty final one.
        netchan.note_transmitted(netcode::channel::FRAGMENT_SIZE, 0);
        assert!(netchan.fragmenting);
        assert_eq!(netchan.outgoing_sequence, 2);
        netchan.note_fragment_sent(true, 0, 0);
        assert!(netchan.fragmenting);
        assert_eq!(netchan.outgoing_sequence, 2);
        netchan.note_fragment_sent(false, 0, 0);
        assert!(!netchan.fragmenting);
        assert_eq!(netchan.outgoing_sequence, 3);
    }

    #[test]
    fn reliable_commands_resend_until_acknowledged() {
        let mut server = seat_server(false);
        for text in [&b"one"[..], b"two", b"three"] {
            assert!(matches!(
                server.post_server_command(1, text),
                PostStep::Posted(Posted::Kept(_))
            ));
        }
        server.seats_mut()[1].reliable.acknowledge = 1;
        let mut out = Outgoing::new();
        server.write_server_commands(1, &mut out);
        assert_eq!(server.seats()[1].reliable.sent, 3);
        let mut reader = Reader {
            data: out.bytes(),
            framing: Framing::Compressed,
            bit: 0,
            position: 0,
        };
        for (number, text) in [(2, &b"two"[..]), (3, b"three")] {
            assert_eq!(reader.byte(), Some(svc::SERVER_COMMAND as u8));
            assert_eq!(reader.long(), Some(number));
            let read: Vec<u8> = reader.text(TextEnd::Terminator).collect();
            assert_eq!(read, text);
        }
        // Acknowledged through the sequence: nothing resends.
        server.seats_mut()[1].reliable.acknowledge = 3;
        let mut out = Outgoing::new();
        server.write_server_commands(1, &mut out);
        assert_eq!(out.size(), 0);
    }

    #[test]
    fn reliable_overflow_posts_pending_list_and_drops() {
        let mut server = seat_server(false);
        for number in 1..=64 {
            let text = alloc::format!("cmd-text-{number}");
            assert!(matches!(
                server.post_server_command(1, text.as_bytes()),
                PostStep::Posted(Posted::Kept(_))
            ));
        }
        let PostStep::Overflow { console, reason } = server.post_server_command(1, b"one too many")
        else {
            panic!("65th unacknowledged overflows");
        };
        assert_eq!(reason, b"Server command overflow");
        assert_eq!(server.seats()[1].reliable.sequence, 65);
        // Header, 65 pending numbers, the refused command.
        assert_eq!(console.len(), 67);
        assert_eq!(console[0].text, b"===== pending server commands =====\n");
        assert!(!console[0].developer);
        assert_eq!(console[1].text, b"cmd     1: cmd-text-1\n");
        // The overflowing number reads the older command kept
        // in its place; the refused text prints under 66.
        assert_eq!(console[65].text, b"cmd    65: cmd-text-1\n");
        assert_eq!(console[66].text, b"cmd    66: one too many\n");
        // Past the edge the next post is kept again, which is
        // what the drop's print and disconnect rely on.
        assert!(matches!(
            server.post_server_command(1, b"disconnect \"Server command overflow\""),
            PostStep::Posted(Posted::Kept(66))
        ));
    }

    #[test]
    fn gamestate_composition_reliable_configstrings_baselines() {
        let mut server = seat_server(false);
        server.seats_mut()[1].state = SeatState::Connected;
        server.seats_mut()[1].purity.authentic = 5;
        server.seats_mut()[1].purity.got_cp = true;
        server.seats_mut()[1].reliable.last_client_command = 9;
        // One reliable command waiting, posted while primed.
        server.seats_mut()[1].state = SeatState::Primed;
        server.post_server_command(1, b"print \"hi\"\n");
        server.seats_mut()[1].state = SeatState::Connected;
        server
            .bulletin_mut()
            .post(0, b"\\sv_hostname\\test", false, &[])
            .unwrap();
        server
            .bulletin_mut()
            .post(1, b"aggressor", false, &[])
            .unwrap();
        server.entities_mut()[3].baseline[0] = abi::Word::from_i32(3);
        server.entities_mut()[3].baseline[1] = abi::Word::from_i32(7);

        let gamestate = server.build_gamestate(1, 777);
        let slot = &server.seats()[1];
        assert_eq!(slot.state, SeatState::Primed);
        assert_eq!(slot.purity.authentic, 0);
        assert!(!slot.purity.got_cp);
        assert_eq!(slot.reliable.gamestate_message, 1);
        assert_eq!(slot.reliable.sent, 1);
        assert_eq!(
            gamestate.effects,
            [
                SeatEffect::Console(Line {
                    developer: true,
                    text: b"SV_SendClientGameState() for Tester\n".to_vec(),
                }),
                SeatEffect::Console(Line {
                    developer: true,
                    text: b"Going from CS_CONNECTED to CS_PRIMED for Tester\n".to_vec(),
                }),
            ]
        );

        let mut reader = Reader {
            data: &gamestate.message,
            framing: Framing::Compressed,
            bit: 0,
            position: 0,
        };
        assert_eq!(reader.long(), Some(9));
        assert_eq!(reader.byte(), Some(svc::SERVER_COMMAND as u8));
        assert_eq!(reader.long(), Some(1));
        let text: Vec<u8> = reader.text(TextEnd::Terminator).collect();
        assert_eq!(text, b"print \"hi\"\n");
        assert_eq!(reader.byte(), Some(svc::GAMESTATE as u8));
        assert_eq!(reader.long(), Some(1));
        for (entry, text) in [(0, &b"\\sv_hostname\\test"[..]), (1, b"aggressor")] {
            assert_eq!(reader.byte(), Some(svc::CONFIGSTRING as u8));
            assert_eq!(reader.short(), Some(entry));
            let read: Vec<u8> = reader.text(TextEnd::Terminator).collect();
            assert_eq!(read, text);
        }
        assert_eq!(reader.byte(), Some(svc::BASELINE as u8));
        assert_eq!(reader.take(entity::NUMBER_BITS), 3);
        let mut state = [abi::Word::default(); 52];
        let update = entity::read(
            &mut reader,
            EntityNum::new(3, DEFAULT_ENTITY_CAPACITY).unwrap(),
            &mut state,
        )
        .unwrap();
        assert!(matches!(update, entity::Update::Changed { .. }));
        assert_eq!(state[1].as_i32(), 7);
        assert_eq!(reader.byte(), Some(svc::EOF as u8));
        assert_eq!(reader.long(), Some(1));
        assert_eq!(reader.long(), Some(777));
    }

    #[test]
    fn owed_configstrings_settle_on_entering_world() {
        let mut server = seat_server(false);
        let mut readers = [BulletinReader {
            standing: Standing::Away,
            hides_server_info: false,
        }; 2];
        readers[1].standing = Standing::Loading;
        server
            .bulletin_mut()
            .post(0, b"\\sv_hostname\\test", true, &readers)
            .unwrap();
        server
            .bulletin_mut()
            .post(5, b"scores", true, &readers)
            .unwrap();
        assert_eq!(
            server.owed_configstring_commands(1, false),
            [
                b"cs 0 \"\\sv_hostname\\test\"\n".to_vec(),
                b"cs 5 \"scores\"\n".to_vec(),
            ]
        );
        // Settled once: nothing is owed a second time.
        assert!(server.owed_configstring_commands(1, false).is_empty());
        // Hiding server info keeps entry 0 owed, not sent.
        server
            .bulletin_mut()
            .post(0, b"\\sv_hostname\\renamed", true, &readers)
            .unwrap();
        server
            .bulletin_mut()
            .post(6, b"timelimit", true, &readers)
            .unwrap();
        assert_eq!(
            server.owed_configstring_commands(1, true),
            [b"cs 6 \"timelimit\"\n".to_vec()]
        );
        assert_eq!(
            server.owed_configstring_commands(1, false),
            [b"cs 0 \"\\sv_hostname\\renamed\"\n".to_vec()]
        );
    }

    // M3.4 commit 2 acceptance (message and move intake).
    // Packets are composed with the netcode codec as a client
    // composes them; assertions are on the judged steps,
    // recorded state, and byte-exact console lines.

    fn intake_facts() -> IntakeFacts {
        IntakeFacts {
            now: 10_000,
            generation: Generation {
                current: 30,
                restarted: 20,
            },
            checksum_feed: 777,
            pure: false,
            flood_protect: true,
            listen: false,
            game_running: true,
            drop_illegible: false,
            allow_download: 1,
            feed_server_id: 30,
            purity_game: Some((111, -222)),
            game_dir: b"baseoa",
            game_paks: 9,
            mission_paks: Some((b"missionpack", 4)),
            voip: true,
        }
    }

    /// A client packet: the three header longs, then whatever
    /// `items` writes, compressed framing throughout.
    fn client_packet(
        server_id: i32,
        message_ack: i32,
        reliable_ack: i32,
        items: impl FnOnce(&mut Writer<'_>),
    ) -> Vec<u8> {
        let mut data = alloc::vec![0u8; 4096];
        let mut writer = Writer {
            data: &mut data,
            framing: Framing::Compressed,
            bit: 0,
            size: 0,
            overflowed: false,
        };
        writer.put(server_id as u32, 32);
        writer.put(message_ack as u32, 32);
        writer.put(reliable_ack as u32, 32);
        items(&mut writer);
        let size = writer.size;
        data.truncate(size);
        data
    }

    fn command_item(writer: &mut Writer<'_>, sequence: i32, text: &[u8]) {
        writer.put(clc::CLIENT_COMMAND as u32, 8);
        writer.put(sequence as u32, 32);
        writer.text(text);
    }

    /// Moves as a client writes them: delta key from the
    /// facts and acknowledgements the seat will record, delta
    /// chained from the null command.
    fn move_items(
        writer: &mut Writer<'_>,
        facts: &IntakeFacts,
        message_ack: i32,
        acked_text: &[u8],
        cmds: &[UserCmd],
    ) {
        writer.put(clc::MOVE as u32, 8);
        writer.put(cmds.len() as u32, 8);
        let key = facts.checksum_feed ^ message_ack ^ netcode::command::text_key(acked_text);
        let mut old = UserCmd::default();
        for cmd in cmds {
            netcode::command::write(writer, key, &old, cmd);
            old = *cmd;
        }
    }

    fn cmd_at(server_time: i32) -> UserCmd {
        UserCmd {
            server_time,
            ..UserCmd::default()
        }
    }

    fn begin(server: &mut Server, packet: &[u8], facts: &IntakeFacts) -> MessageCursor {
        match server.begin_client_message(1, packet, facts) {
            MessageStep::Read { cursor, .. } => cursor,
            other => panic!("packet reads on: {other:?}"),
        }
    }

    #[test]
    fn illegible_acknowledgements_drop_or_ignore_the_packet() {
        let facts = intake_facts();
        // Negative messageAck: ignored in release, the
        // reliable acknowledgement untouched; dropped in a
        // debug build with C's reason.
        let packet = client_packet(30, -1, 5, |_| {});
        let mut server = seat_server(false);
        server.seats_mut()[1].reliable.acknowledge = 3;
        assert_eq!(
            server.begin_client_message(1, &packet, &facts),
            MessageStep::Ignored { effects: vec![] }
        );
        assert_eq!(server.seats()[1].snapshot.message_acknowledge, -1);
        assert_eq!(server.seats()[1].reliable.acknowledge, 3);
        let debug = IntakeFacts {
            drop_illegible: true,
            ..facts
        };
        assert_eq!(
            server.begin_client_message(1, &packet, &debug),
            MessageStep::Drop {
                reason: b"DEBUG: illegible client message".to_vec(),
                effects: vec![],
            }
        );
        // Out-of-window reliableAck, ahead and a whole window
        // behind: ignored, acknowledgement forced to the
        // sequence.
        for ack in [101, 36] {
            let mut server = seat_server(false);
            server.seats_mut()[1].reliable.sequence = 100;
            let packet = client_packet(30, 50, ack, |_| {});
            assert_eq!(
                server.begin_client_message(1, &packet, &facts),
                MessageStep::Ignored { effects: vec![] }
            );
            assert_eq!(server.seats()[1].reliable.acknowledge, 100);
            assert_eq!(server.seats()[1].snapshot.message_acknowledge, 50);
        }
        // In-window edge reads on.
        let mut server = seat_server(false);
        server.seats_mut()[1].reliable.sequence = 100;
        let packet = client_packet(30, 50, 37, |w| w.put(clc::EOF as u32, 8));
        assert!(matches!(
            server.begin_client_message(1, &packet, &facts),
            MessageStep::Read { .. }
        ));
    }

    #[test]
    fn stale_gamestate_packet_resends_gamestate() {
        let facts = intake_facts();
        // Another generation, not active, acknowledged past
        // the gamestate message: resend, with the developer
        // line.
        let mut server = seat_server(false);
        server.seats_mut()[1].reliable.gamestate_message = 40;
        let packet = client_packet(5, 41, 0, |_| {});
        assert_eq!(
            server.begin_client_message(1, &packet, &facts),
            MessageStep::ResendGamestate {
                effects: vec![console(
                    true,
                    b"Tester : dropped gamestate, resending\n".to_vec(),
                )],
            }
        );
        // Not yet past it: stale, silent.
        let packet = client_packet(5, 40, 0, |_| {});
        assert_eq!(
            server.begin_client_message(1, &packet, &facts),
            MessageStep::Ignored { effects: vec![] }
        );
        // Active: stale even past it.
        server.seats_mut()[1].state = SeatState::Active;
        let packet = client_packet(5, 41, 0, |_| {});
        assert_eq!(
            server.begin_client_message(1, &packet, &facts),
            MessageStep::Ignored { effects: vec![] }
        );
        // Between the restart and now: late, with its line,
        // and late wins over resend.
        server.seats_mut()[1].state = SeatState::Primed;
        let packet = client_packet(25, 41, 0, |_| {});
        assert_eq!(
            server.begin_client_message(1, &packet, &facts),
            MessageStep::Ignored {
                effects: vec![console(
                    true,
                    b"Tester : ignoring pre map_restart / outdated client message\n".to_vec(),
                )],
            }
        );
        // Downloading reads on in any generation; the
        // gamestate acknowledgement clears old server time
        // only from the current one.
        server.seats_mut()[1].download.name = b"baseoa/map.pk3".to_vec();
        server.seats_mut()[1].timing.old_server_time = 9000;
        let packet = client_packet(5, 41, 0, |w| w.put(clc::EOF as u32, 8));
        assert!(matches!(
            server.begin_client_message(1, &packet, &facts),
            MessageStep::Read { .. }
        ));
        assert_eq!(server.seats()[1].timing.old_server_time, 9000);
        let packet = client_packet(30, 42, 0, |w| w.put(clc::EOF as u32, 8));
        match server.begin_client_message(1, &packet, &facts) {
            MessageStep::Read { effects, .. } => assert_eq!(
                effects,
                vec![console(true, b"Tester acknowledged gamestate\n".to_vec())]
            ),
            other => panic!("current reads on: {other:?}"),
        }
        assert_eq!(server.seats()[1].timing.old_server_time, 0);
    }

    #[test]
    fn client_command_seen_lost_and_flood_judgment() {
        let facts = intake_facts();
        let mut server = seat_server(false);
        server.seats_mut()[1].state = SeatState::Active;
        server.seats_mut()[1].reliable.last_client_command = 4;
        // Seen (4) skipped inside the step; the next (5) runs
        // heeded and restarts the flood second.
        let packet = client_packet(30, 50, 0, |w| {
            command_item(w, 4, b"say old");
            command_item(w, 5, b"say hi");
            w.put(clc::EOF as u32, 8);
        });
        let mut cursor = begin(&mut server, &packet, &facts);
        assert_eq!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::Command(CommandItem {
                sequence: 5,
                text: b"say hi".to_vec(),
                heeded: true,
            })
        );
        assert_eq!(server.seats()[1].reliable.next_at, facts.now + 1000);
        // Recording happens only on finish.
        assert_eq!(server.seats()[1].reliable.last_client_command, 4);
        server.finish_client_command(1, 5, b"say hi");
        assert_eq!(server.seats()[1].reliable.last_client_command, 5);
        assert_eq!(
            server.seats()[1].reliable.last_client_command_text,
            b"say hi"
        );
        // Inside the second, the next command runs unheeded
        // and restarts the second anyway.
        let packet = client_packet(30, 51, 0, |w| {
            command_item(w, 6, b"say again");
            w.put(clc::EOF as u32, 8);
        });
        let mut cursor = begin(&mut server, &packet, &facts);
        assert_eq!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::Command(CommandItem {
                sequence: 6,
                text: b"say again".to_vec(),
                heeded: false,
            })
        );
        assert_eq!(server.seats()[1].reliable.next_at, facts.now + 1000);
        server.finish_client_command(1, 6, b"say again");
        // A gap drops, with both lines byte-exact and the
        // reported count the gap plus two.
        let packet = client_packet(30, 52, 0, |w| {
            command_item(w, 9, b"say lost");
            w.put(clc::EOF as u32, 8);
        });
        let mut cursor = begin(&mut server, &packet, &facts);
        assert_eq!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::Drop {
                reason: b"Lost reliable commands".to_vec(),
                effects: vec![
                    console(true, b"clientCommand: Tester : 9 : say lost\n".to_vec()),
                    console(false, b"Client Tester lost 4 clientCommands\n".to_vec()),
                ],
            }
        );
        // Flood protection spares a listen server and a seat
        // not yet active.
        for (listen, state) in [(true, SeatState::Active), (false, SeatState::Primed)] {
            let mut server = seat_server(false);
            server.seats_mut()[1].state = state;
            server.seats_mut()[1].reliable.next_at = facts.now + 5000;
            let packet = client_packet(30, 50, 0, |w| {
                command_item(w, 1, b"say hi");
                w.put(clc::EOF as u32, 8);
            });
            let facts = IntakeFacts { listen, ..facts };
            let mut cursor = begin(&mut server, &packet, &facts);
            assert!(matches!(
                server.next_client_item(1, &packet, &mut cursor, &facts),
                ItemStep::Command(CommandItem { heeded: true, .. })
            ));
        }
    }

    #[test]
    fn unbelievable_move_count_is_ignored_with_warning() {
        let facts = intake_facts();
        for (count, line) in [
            (0u32, &b"cmdCount < 1\n"[..]),
            (33, b"cmdCount > MAX_PACKET_USERCMDS\n"),
        ] {
            let mut server = seat_server(false);
            server.seats_mut()[1].state = SeatState::Active;
            let packet = client_packet(30, 50, 0, |w| {
                w.put(clc::MOVE as u32, 8);
                w.put(count, 8);
            });
            let mut cursor = begin(&mut server, &packet, &facts);
            assert_eq!(
                server.next_client_item(1, &packet, &mut cursor, &facts),
                ItemStep::Moves(MoveStep::Ignore {
                    effects: vec![console(false, line.to_vec())],
                })
            );
            // The delta base was recorded before the count was
            // judged, as C records it.
            assert_eq!(server.seats()[1].snapshot.delta_message, 50);
        }
    }

    #[test]
    fn pure_gate_resends_drops_or_ignores_moves() {
        let facts = IntakeFacts {
            pure: true,
            ..intake_facts()
        };
        let packet = client_packet(30, 50, 0, |w| {
            move_items(w, &facts, 50, b"", &[cmd_at(100), cmd_at(150)])
        });
        // No cp yet, active: resend the gamestate, run
        // nothing, developer line after the frame ack.
        let mut server = seat_server(false);
        server.seats_mut()[1].state = SeatState::Active;
        let mut cursor = begin(&mut server, &packet, &facts);
        assert_eq!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::Moves(MoveStep::ResendGamestate {
                effects: vec![
                    SeatEffect::MessageAcked {
                        seat: 1,
                        message: 50,
                        now: facts.now,
                    },
                    console(
                        true,
                        b"Tester: didn't get cp command, resending gamestate\n".to_vec(),
                    ),
                ],
            })
        );
        // No cp yet, primed: ignored, no line.
        let mut server = seat_server(false);
        let mut cursor = begin(&mut server, &packet, &facts);
        assert_eq!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::Moves(MoveStep::Ignore {
                effects: vec![SeatEffect::MessageAcked {
                    seat: 1,
                    message: 50,
                    now: facts.now,
                }],
            })
        );
        // Cp sent and failed, primed: enters on the first
        // move, then drops.
        server.seats_mut()[1].purity.got_cp = true;
        let mut cursor = begin(&mut server, &packet, &facts);
        assert_eq!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::Moves(MoveStep::Drop {
                enter: Some(cmd_at(100)),
                reason: b"Cannot validate pure client!".to_vec(),
                effects: vec![SeatEffect::MessageAcked {
                    seat: 1,
                    message: 50,
                    now: facts.now,
                }],
            })
        );
        // Cp accepted: the moves run.
        server.seats_mut()[1].purity.authentic = 1;
        let mut cursor = begin(&mut server, &packet, &facts);
        assert!(matches!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::Moves(MoveStep::Run { .. })
        ));
        // Not pure, not in the game: idle, delta base
        // cleared.
        let facts = intake_facts();
        let mut server = seat_server(false);
        server.seats_mut()[1].state = SeatState::Connected;
        let packet = client_packet(30, 50, 0, |w| {
            move_items(w, &facts, 50, b"", &[cmd_at(100)])
        });
        let mut cursor = begin(&mut server, &packet, &facts);
        assert!(matches!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::Moves(MoveStep::Idle { .. })
        ));
        assert_eq!(server.seats()[1].snapshot.delta_message, -1);
    }

    #[test]
    fn due_moves_run_oldest_first_and_skip_duplicates() {
        let facts = intake_facts();
        // Primed: the first move enters and counts as run;
        // duplicates are skipped. (Pre-restart times are
        // `moves::due`'s own unit tests; a step back in time
        // does not survive the delta codec, in C either.)
        let mut server = seat_server(false);
        let cmds = [cmd_at(100), cmd_at(100), cmd_at(150), cmd_at(200)];
        let packet = client_packet(30, 50, 0, |w| move_items(w, &facts, 50, b"", &cmds));
        let mut cursor = begin(&mut server, &packet, &facts);
        assert_eq!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::Moves(MoveStep::Run {
                enter: Some(cmd_at(100)),
                think: vec![cmd_at(150), cmd_at(200)],
                effects: vec![SeatEffect::MessageAcked {
                    seat: 1,
                    message: 50,
                    now: facts.now,
                }],
            })
        );
        // Active with the last run at 150: only newer moves
        // are due, and note_think records each before the
        // game thinks.
        let mut server = seat_server(false);
        server.seats_mut()[1].state = SeatState::Active;
        server.seats_mut()[1].last_usercmd = cmd_at(150);
        let cmds = [cmd_at(100), cmd_at(150), cmd_at(200)];
        let packet = client_packet(30, 50, 0, |w| move_items(w, &facts, 50, b"", &cmds));
        let mut cursor = begin(&mut server, &packet, &facts);
        let ItemStep::Moves(MoveStep::Run { enter, think, .. }) =
            server.next_client_item(1, &packet, &mut cursor, &facts)
        else {
            panic!("moves run");
        };
        assert_eq!(enter, None);
        assert_eq!(think, vec![cmd_at(200)]);
        assert_eq!(
            server.note_think(1, think[0]),
            vec![SeatEffect::UsercmdObserved {
                seat: 1,
                cmd: cmd_at(200),
            }]
        );
        assert_eq!(server.seats()[1].last_usercmd, cmd_at(200));
        // The key carries the acknowledged command's text:
        // the same moves written against another acked text
        // do not decode to the same times.
        let mut server = seat_server(false);
        server.seats_mut()[1].state = SeatState::Active;
        server.outbox_mut().post(
            1,
            Stream {
                primed: true,
                sequence: 0,
                acknowledged: 0,
                gamestate_lost: false,
            },
            b"print \"hi\"\n",
        );
        server.seats_mut()[1].reliable.sequence = 1;
        server.seats_mut()[1].reliable.acknowledge = 1;
        let packet = client_packet(30, 50, 1, |w| {
            move_items(w, &facts, 50, b"print \"hi\"\n", &[cmd_at(100)])
        });
        let mut cursor = begin(&mut server, &packet, &facts);
        assert!(matches!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::Moves(MoveStep::Run { think, .. }) if think == vec![cmd_at(100)]
        ));
    }

    fn voice_item(writer: &mut Writer<'_>, op: i32, flags: u8, recips: [u8; 8], data: &[u8]) {
        writer.put(op as u32, 8);
        writer.put(3, 8); // generation
        writer.put(4242, 32); // sequence
        writer.put(2, 8); // frames
        for byte in recips {
            writer.put(u32::from(byte), 8);
        }
        writer.put(u32::from(flags), 8);
        writer.put(data.len() as u32, 16);
        for byte in data {
            writer.put(u32::from(*byte), 8);
        }
    }

    /// Sender seat 1 active with voice; seat 2 a recipient;
    /// seat 3 ignores the sender; seat 0 only primed.
    fn voice_server() -> Server {
        let mut server = seat_server(false);
        for seat in 0..4 {
            let slot = &mut server.seats_mut()[seat];
            slot.settings.voice = true;
            slot.state = SeatState::Active;
        }
        server.seats_mut()[0].state = SeatState::Primed;
        server.seats_mut()[3].voice.ignore[1] = true;
        server
    }

    #[test]
    fn opus_voice_relays_to_addressed_recipients_only() {
        let facts = intake_facts();
        let mut server = voice_server();
        // Direct to seat 2 by recipient bit; seat 3 ignores
        // the sender, seat 0 is not active, the sender never
        // hears itself.
        let packet = client_packet(30, 50, 0, |w| {
            voice_item(w, clc::VOIP_OPUS, 0, [0b100, 0, 0, 0, 0, 0, 0, 0], b"opus!");
            w.put(clc::EOF as u32, 8);
        });
        let mut cursor = begin(&mut server, &packet, &facts);
        assert_eq!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::End { effects: vec![] }
        );
        let queue = &server.seats()[2].voice.queue;
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].sender, 1);
        assert_eq!(queue[0].generation, 3);
        assert_eq!(queue[0].sequence, 4242);
        assert_eq!(queue[0].frames, 2);
        assert_eq!(queue[0].flags, VOICE_DIRECT);
        assert_eq!(queue[0].data, b"opus!");
        for seat in [0, 1, 3] {
            assert!(server.seats()[seat].voice.queue.is_empty(), "seat {seat}");
        }
        // Spatial reaches seat 2 without the direct bit;
        // unaddressed (no spatial, no recipient bit) reaches
        // nobody.
        for (flags, recips, want) in [(1u8, [0u8; 8], 2usize), (0, [0; 8], 2)] {
            let packet = client_packet(30, 50, 0, |w| {
                voice_item(w, clc::VOIP_OPUS, flags, recips, b"x");
                w.put(clc::EOF as u32, 8);
            });
            let mut cursor = begin(&mut server, &packet, &facts);
            server.next_client_item(1, &packet, &mut cursor, &facts);
            assert_eq!(server.seats()[2].voice.queue.len(), want);
        }
        assert_eq!(server.seats()[2].voice.queue[1].flags, VOICE_SPATIAL);
    }

    #[test]
    fn speex_is_skipped_and_voice_keeps_packet_order() {
        let facts = intake_facts();
        let mut server = voice_server();
        // Speex skipped whole, opus relayed, then the moves
        // still read: C's fixed order in one packet.
        let packet = client_packet(30, 50, 0, |w| {
            voice_item(w, clc::VOIP_SPEEX, 1, [0; 8], b"old");
            voice_item(w, clc::VOIP_OPUS, 1, [0; 8], b"new");
            move_items(w, &facts, 50, b"", &[cmd_at(100)]);
        });
        let mut cursor = begin(&mut server, &packet, &facts);
        assert!(matches!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::Moves(MoveStep::Run { .. })
        ));
        assert_eq!(server.seats()[2].voice.queue.len(), 1);
        assert_eq!(server.seats()[2].voice.queue[0].data, b"new");

        // A second opus, and a command after voice, are bad
        // bytes.
        for packet in [
            client_packet(30, 50, 0, |w| {
                voice_item(w, clc::VOIP_OPUS, 1, [0; 8], b"a");
                voice_item(w, clc::VOIP_OPUS, 1, [0; 8], b"b");
            }),
            client_packet(30, 50, 0, |w| {
                voice_item(w, clc::VOIP_OPUS, 1, [0; 8], b"a");
                command_item(w, 1, b"say hi");
            }),
        ] {
            let mut cursor = begin(&mut server, &packet, &facts);
            assert!(matches!(
                server.next_client_item(1, &packet, &mut cursor, &facts),
                ItemStep::BadByte { .. }
            ));
        }
    }

    #[test]
    fn voice_is_dropped_when_disabled_muted_downloading_or_overlarge() {
        let facts = intake_facts();
        let packet = client_packet(30, 50, 0, |w| {
            voice_item(w, clc::VOIP_OPUS, 1, [0; 8], b"hi");
            w.put(clc::EOF as u32, 8);
        });
        // Server voice off, sender without voice, sender
        // downloading: read and dropped, packet in step.
        for (facts, setup) in [
            (
                IntakeFacts {
                    voip: false,
                    ..facts
                },
                0,
            ),
            (facts, 1),
            (facts, 2),
        ] {
            let mut server = voice_server();
            match setup {
                1 => server.seats_mut()[1].settings.voice = false,
                2 => server.seats_mut()[1].download.name = b"map.pk3".to_vec(),
                _ => {}
            }
            let mut cursor = begin(&mut server, &packet, &facts);
            assert_eq!(
                server.next_client_item(1, &packet, &mut cursor, &facts),
                ItemStep::End { effects: vec![] }
            );
            assert!(server.seats()[2].voice.queue.is_empty(), "setup {setup}");
        }
        // Recipient muted all.
        let mut server = voice_server();
        server.seats_mut()[2].voice.muted_all = true;
        let mut cursor = begin(&mut server, &packet, &facts);
        server.next_client_item(1, &packet, &mut cursor, &facts);
        assert!(server.seats()[2].voice.queue.is_empty());
        // Overlarge: skipped whole, the EOF after it still
        // ends the packet cleanly.
        let mut server = voice_server();
        let big = alloc::vec![9u8; VOICE_DATA_LIMIT + 1];
        let packet = client_packet(30, 50, 0, |w| {
            voice_item(w, clc::VOIP_OPUS, 1, [0; 8], &big);
            w.put(clc::EOF as u32, 8);
        });
        let mut cursor = begin(&mut server, &packet, &facts);
        assert_eq!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::End { effects: vec![] }
        );
        assert!(server.seats()[2].voice.queue.is_empty());
        // A full queue prints C's line and drops the packet
        // for that seat; the line rides the step's effects.
        let mut server = voice_server();
        for _ in 0..VOICE_QUEUE {
            server.seats_mut()[2].voice.queue.push_back(VoicePacket {
                sender: 1,
                generation: 0,
                sequence: 0,
                frames: 0,
                flags: VOICE_SPATIAL,
                data: alloc::vec![1],
            });
        }
        let packet = client_packet(30, 50, 0, |w| {
            voice_item(w, clc::VOIP_OPUS, 1, [0; 8], b"hi");
            w.put(clc::EOF as u32, 8);
        });
        let mut cursor = begin(&mut server, &packet, &facts);
        assert_eq!(
            server.next_client_item(1, &packet, &mut cursor, &facts),
            ItemStep::End {
                effects: vec![console(
                    false,
                    b"Too many VoIP packets queued for client #2\n".to_vec(),
                )],
            }
        );
        assert_eq!(server.seats()[2].voice.queue.len(), VOICE_QUEUE);
    }

    #[test]
    fn write_voice_composes_queued_packets_and_drains_downloading() {
        let mut server = voice_server();
        server.seats_mut()[2].voice.queue.push_back(VoicePacket {
            sender: 1,
            generation: 3,
            sequence: 4242,
            frames: 2,
            flags: VOICE_DIRECT,
            data: b"opus!".to_vec(),
        });
        let mut out = Outgoing::new();
        server.write_voice(2, &mut out);
        assert!(server.seats()[2].voice.queue.is_empty());
        let mut reader = Reader {
            data: out.bytes(),
            framing: Framing::Compressed,
            bit: 0,
            position: 0,
        };
        assert_eq!(reader.byte(), Some(svc::VOIP_OPUS as u8));
        assert_eq!(reader.short(), Some(1));
        assert_eq!(reader.byte(), Some(3));
        assert_eq!(reader.long(), Some(4242));
        assert_eq!(reader.byte(), Some(2));
        assert_eq!(reader.short(), Some(5));
        assert_eq!(reader.take(2), VOICE_DIRECT as u32);
        let data: Vec<u8> = (0..5).map(|_| reader.byte().unwrap()).collect();
        assert_eq!(data, b"opus!");
        // Downloading: drained unsent.
        server.seats_mut()[2].download.name = b"map.pk3".to_vec();
        server.seats_mut()[2].voice.queue.push_back(VoicePacket {
            sender: 1,
            generation: 0,
            sequence: 0,
            frames: 0,
            flags: VOICE_SPATIAL,
            data: b"x".to_vec(),
        });
        let mut out = Outgoing::new();
        server.write_voice(2, &mut out);
        assert_eq!(out.size(), 0);
        assert!(server.seats()[2].voice.queue.is_empty());
    }

    #[test]
    fn bad_command_byte_warns_and_ends_packet() {
        let facts = intake_facts();
        // An unknown byte warns; the line names the seat.
        // (Voice bytes in their stage are read, not warned:
        // see the voice tests below.)
        for byte in [99, 0] {
            let mut server = seat_server(false);
            server.seats_mut()[1].state = SeatState::Active;
            let packet = client_packet(30, 50, 0, |w| w.put(byte as u32, 8));
            let mut cursor = begin(&mut server, &packet, &facts);
            assert_eq!(
                server.next_client_item(1, &packet, &mut cursor, &facts),
                ItemStep::BadByte {
                    effects: vec![console(
                        false,
                        b"WARNING: bad command byte for client 1\n".to_vec(),
                    )],
                }
            );
        }
        // EOF and an exhausted packet end silently.
        for packet in [
            client_packet(30, 50, 0, |w| w.put(clc::EOF as u32, 8)),
            client_packet(30, 50, 0, |_| {}),
        ] {
            let mut server = seat_server(false);
            let mut cursor = begin(&mut server, &packet, &facts);
            assert_eq!(
                server.next_client_item(1, &packet, &mut cursor, &facts),
                ItemStep::End { effects: vec![] }
            );
        }
    }

    #[test]
    fn reconnect_scan_over_bot_seats_prints_no_complaint() {
        // M3.2 open item (b), closed by reading: the complaint
        // in NET_CompareBaseAdrMask (net_ip.c:426) prints only
        // when both address types are equal and neither is
        // loopback, IP, or IP6. A connect arrives from a
        // socket, so `from` is IP, IP6, or loopback, and a bot
        // seat is NA_BOT: the types differ and the comparison
        // returns false at net_ip.c:402 before any print. The
        // scan therefore prints nothing per bot seat, and the
        // domain reproducing nothing is exact.
        let mut server = Server::new();
        server.resize(4, 0);
        let bot = server.allocate_bot(1000).expect("bot seat");
        assert!(server.seats()[bot].is_bot());
        let from = crate::challenges::Peer {
            kind: crate::challenges::kind::IP,
            address: [127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            port: 27960,
            scope: 0,
        };
        let connect = crate::lobby::Connect {
            userinfo: b"\\name\\Tester".to_vec(),
            qport: 1111,
            challenge: 4242,
            compat: false,
        };
        let facts = crate::server::ConnectFacts {
            private_clients: 0,
            private_password: b"",
            local: false,
            from_text: b"127.0.0.1:27960",
            userinfo: crate::server::UserinfoFacts {
                unthrottled: false,
                address_text: b"127.0.0.1:27960",
                fps: 20,
            },
        };
        // Past the bot seat, the connect is asked of the game
        // with no console effect anywhere in the step: the
        // AskGame step carries no effects at all, and no
        // complaint was recorded on any seat.
        match server.begin_connect(from, connect, 2000, &facts) {
            crate::server::ConnectStep::AskGame { seat, reconnect } => {
                assert_ne!(seat, bot);
                assert!(!reconnect);
            }
            other => panic!("connect asked of the game: {other:?}"),
        }
    }
}
