//! The wire between a seat and its client (M3.4 scaffold): the
//! netchan wrapper (legacy XOR encode/decode and the queued-message
//! queue of `sv_net_chan.c`), client packet intake
//! (`SV_ExecuteClientMessage`), reliable server commands
//! (`SV_UpdateServerCommandsToClient`, the overflow drop of
//! `SV_AddServerCommand`), and the gamestate message
//! (`SV_SendClientGameState`).
//!
//! Interface only: signatures are binding, bodies are `todo!()`
//! naming M3.4, and the acceptance tests at the bottom are ignored
//! until the fill. The fill may land as two commits (netchan and
//! gamestate, then message and move intake) against this one
//! scaffold.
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

use abi::UserCmd;
use netcode::{Framing, Reader, Writer};

use crate::intake::Generation;
use crate::lobby::Line;
use crate::outbox::Posted;
use crate::server::{SeatEffect, Server};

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
}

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
}

impl Default for SeatNetchan {
    fn default() -> Self {
        SeatNetchan {
            outgoing_sequence: 1,
            fragmenting: false,
            queue: VecDeque::new(),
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
        let _ = (challenge, client_command, message);
        todo!("M3.4: SV_Netchan_Encode")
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
        let _ = (challenge, acked_command, message);
        todo!("M3.4: SV_Netchan_Decode")
    }

    /// The mirror after a message of `length` bytes was handed
    /// to `Netchan_Transmit`: an unfragmented message advances
    /// the sequence; a fragmented one (at least
    /// `netcode::channel::FRAGMENT_SIZE`) sets `fragmenting`
    /// and keeps its sequence until the last fragment goes.
    pub fn note_transmitted(&mut self, length: usize) {
        let _ = length;
        todo!("M3.4: outgoing sequence mirror")
    }

    /// The mirror after one `Netchan_TransmitNextFragment`:
    /// `remains` is whether unsent fragments are left. The
    /// fragment that finishes the message clears `fragmenting`
    /// and advances the sequence, including the empty final
    /// fragment of a message that ended on a fragment boundary.
    pub fn note_fragment_sent(&mut self, remains: bool) {
        let _ = remains;
        todo!("M3.4: outgoing sequence mirror")
    }

    /// Drops every queued message (`SV_Netchan_FreeQueue`,
    /// sv_net_chan.c:149). The fragmenting state is the
    /// channel's, not the queue's, and is left alone, as C
    /// leaves `unsentFragments`.
    pub fn free_queue(&mut self) {
        todo!("M3.4: SV_Netchan_FreeQueue")
    }
}

/// A server-to-client message under composition: a
/// [`MAX_MESSAGE`] buffer and the compressed-framing bit state
/// the `netcode` codec writes through. Gamestate (M3.4) and
/// snapshots (M3.6) compose into one of these; the length the
/// wrapper checks is [`Outgoing::size`].
#[derive(Clone, Debug)]
pub struct Outgoing {
    data: Vec<u8>,
    // Read by  once the fill lands.
    #[allow(dead_code)]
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
        let _ = write;
        todo!("M3.4: Outgoing writer state")
    }

    /// `MSG_WriteByte`.
    pub fn byte(&mut self, value: i32) {
        let _ = value;
        todo!("M3.4: Outgoing byte")
    }

    /// `MSG_WriteShort`.
    pub fn short(&mut self, value: i32) {
        let _ = value;
        todo!("M3.4: Outgoing short")
    }

    /// `MSG_WriteLong`.
    pub fn long(&mut self, value: i32) {
        let _ = value;
        todo!("M3.4: Outgoing long")
    }

    /// `MSG_WriteString` (msg.c:314): portable bytes and a
    /// terminator; a text of `MAX_STRING_CHARS` (1024) or more
    /// writes the empty string instead and the console line C
    /// prints (`MSG_WriteString: MAX_STRING_CHARS`, no newline)
    /// comes back for the host to print.
    pub fn text(&mut self, text: &[u8]) -> Option<Line> {
        let _ = text;
        todo!("M3.4: MSG_WriteString")
    }

    /// `MSG_WriteBigString` (msg.c:340): as
    /// [`Outgoing::text`] with the `BIG_INFO_STRING` (8192)
    /// limit, for configstring entries in the gamestate.
    pub fn big_text(&mut self, text: &[u8]) -> Option<Line> {
        let _ = text;
        todo!("M3.4: MSG_WriteBigString")
    }
}

/// Where reading a client packet stands: the codec reader's
/// bit and byte position, carried between intake steps because
/// the host consults the game between items and no reference
/// into the packet is held across that call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MessageCursor {
    pub bit: usize,
    pub position: usize,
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
    /// A command byte that is none of the above, voip bytes
    /// included in a build without `USE_VOIP`: the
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
    pub fn prepare_transmit(&mut self, seat: usize, message: Vec<u8>) -> TransmitStep {
        let _ = (seat, message);
        todo!("M3.4: SV_Netchan_Transmit")
    }

    /// The next piece to send for the seat: a fragment while
    /// one is unfinished, else the oldest queued message
    /// encoded at pop time, else idle
    /// (`SV_Netchan_TransmitNextFragment`).
    pub fn next_transmit(&mut self, seat: usize) -> NextTransmit {
        let _ = seat;
        todo!("M3.4: SV_Netchan_TransmitNextFragment")
    }

    /// Records one engine fragment send in the seat's mirror;
    /// see [`SeatNetchan::note_fragment_sent`].
    pub fn note_fragment_sent(&mut self, seat: usize, remains: bool) {
        let _ = (seat, remains);
        todo!("M3.4: outgoing sequence mirror")
    }

    /// Frees the seat's queued messages
    /// (`SV_Netchan_FreeQueue`), the `FreeNetchanQueue` effect
    /// M3.2 left named.
    pub fn free_netchan_queue(&mut self, seat: usize) {
        let _ = seat;
        todo!("M3.4: SV_Netchan_FreeQueue")
    }

    /// Legacy-decodes a client packet payload in place for a
    /// `compat` seat (`SV_Netchan_Process`'s decode half,
    /// sv_net_chan.c:270): the acknowledged command text is
    /// read from the outbox under the packet's
    /// `reliableAcknowledge`. A non-compat seat's packet is
    /// left byte-identical.
    pub fn decode_client_packet(&mut self, seat: usize, message: &mut [u8]) {
        let _ = (seat, message);
        todo!("M3.4: SV_Netchan_Decode")
    }

    /// Posts one reliable server command to a seat, moving
    /// its sequence and surfacing the overflow drop the host
    /// performs. Broadcast is the host posting to every seat
    /// in order, as `SV_SendServerCommand(NULL, ...)` does.
    pub fn post_server_command(&mut self, seat: usize, text: &[u8]) -> PostStep {
        let _ = (seat, text);
        todo!("M3.4: SV_AddServerCommand overflow")
    }

    /// Writes every unacknowledged reliable server command
    /// into `out`, oldest first, and marks them sent
    /// (`SV_UpdateServerCommandsToClient`, sv_snapshot.c:291).
    /// Gamestate and snapshot composition call this after the
    /// `lastClientCommand` long.
    pub fn write_server_commands(&mut self, seat: usize, out: &mut Outgoing) {
        let _ = (seat, out);
        todo!("M3.4: SV_UpdateServerCommandsToClient")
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
        let _ = (seat, hides_server_info);
        todo!("M3.4: SV_UpdateConfigstrings")
    }

    /// Composes the gamestate for a seat: reliable commands
    /// first, then `svc_gamestate` and the reliable sequence,
    /// every nonempty configstring, every baseline with a
    /// number, `svc_EOF`, the seat number, and the checksum
    /// feed (`SV_SendClientGameState`). Baselines delta
    /// against the null state through `netcode::entity::write`
    /// with `always` set.
    pub fn build_gamestate(&mut self, seat: usize, checksum_feed: i32) -> Gamestate {
        let _ = (seat, checksum_feed);
        todo!("M3.4: SV_SendClientGameState")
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
        let _ = (seat, message, facts);
        todo!("M3.4: SV_ExecuteClientMessage head")
    }

    /// Reads the next item of a client packet from `cursor`:
    /// reliable commands (sequence and flood judged through
    /// `intake::Commands`, text read with the codec), then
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
        let _ = (seat, message, cursor, facts);
        todo!("M3.4: SV_ClientCommand and SV_UserMove")
    }

    /// Records a reliable client command as run, after the
    /// host executed it: sequence and text, the text cut as
    /// C's `Com_sprintf` into `lastClientCommandString` cuts
    /// it.
    pub fn finish_client_command(&mut self, seat: usize, sequence: i32, text: &[u8]) {
        let _ = (seat, sequence, text);
        todo!("M3.4: lastClientCommand recording")
    }

    /// Records a move as the seat's last usercmd before the
    /// game thinks with it (`SV_ClientThink`,
    /// sv_client.c:2084): set even when the seat is no longer
    /// active, and the harness usercmd observer is named in
    /// effects for the host to feed.
    pub fn note_think(&mut self, seat: usize, cmd: UserCmd) -> Vec<SeatEffect> {
        let _ = (seat, cmd);
        todo!("M3.4: SV_ClientThink recording")
    }
}

#[cfg(test)]
mod wire_tests {
    // M3.4 acceptance: names state the behavior; byte streams
    // and reason strings are exact against sv_net_chan.c and
    // sv_client.c. Ignored until the fill removes `#[ignore]`
    // and writes the bodies; the assertions sketched in each
    // comment are the contract.
    //
    // Golden provenance (netchan round-trip): the expected
    // bytes are recorded from the C reference, never derived
    // from the Rust under test. Fill-session plan: compile
    // `sv_net_chan.c`'s encode/decode arms standalone against
    // stub `client_t`/`msg_t` shapes in a throwaway driver
    // (the functions are static and self-contained apart from
    // `MSG_ReadLong`), feed the fixed challenge, sequence,
    // command string, and message the test names, and commit
    // the driver's output bytes as the fixture with the
    // driver invocation recorded here. Until that recording
    // exists the test stays ignored with this TODO; no byte
    // stream is invented in the scaffold.

    #[test]
    #[ignore = "M3.4 fill: golden recorded from C encode/decode, see provenance above"]
    fn netchan_encode_decode_round_trip_against_c_golden() {
        todo!("M3.4: encode then decode restores the message; both match the C recording")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn encode_key_uses_challenge_outgoing_sequence_and_last_client_command() {
        todo!("M3.4: byte 4 onward XORs; header long plain; portable bytes and shift parity")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn decode_key_uses_challenge_server_id_message_ack_and_acked_command() {
        todo!("M3.4: acked text from outbox under reliableAcknowledge; XOR from byte 12")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn short_messages_are_not_encoded() {
        todo!("M3.4: under ENCODE_START bytes pass through untouched")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn queued_messages_wait_for_fragments_and_keep_order() {
        todo!("M3.4: transmit while fragmenting queues; next_transmit pops oldest first")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn queued_encode_uses_command_snapshot_from_queue_time() {
        todo!("M3.4: lastClientCommandString copied at queue time, not pop time")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn oversize_message_is_refused_before_transmit() {
        todo!("M3.4: MAX_MESSAGE with EOF appended is Oversize; nothing queued or sent")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn fragment_mirror_advances_sequence_only_after_last_fragment() {
        todo!("M3.4: mirror matches netcode Sending across fragmented and whole messages")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn reliable_commands_resend_until_acknowledged() {
        todo!("M3.4: write_server_commands sends ack+1..=sequence and marks sent")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn reliable_overflow_posts_pending_list_and_drops() {
        todo!("M3.4: window full gives pending list lines and Server command overflow")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn illegible_acknowledgements_drop_or_ignore_the_packet() {
        todo!("M3.4: negative messageAck and out-of-window reliableAck, debug drop vs ignore")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn stale_gamestate_packet_resends_gamestate() {
        todo!("M3.4: other serverId, not active, ack past gamestate message resends")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn client_command_seen_lost_and_flood_judgment() {
        todo!("M3.4: seen skipped, lost drops with reported count, flood unheeds")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn unbelievable_move_count_is_ignored_with_warning() {
        todo!("M3.4: count 0 and 33 warn cmdCount lines and run nothing")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn pure_gate_resends_drops_or_ignores_moves() {
        todo!("M3.4: no cp active resends, primed enters then drops, waiting ignores")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn due_moves_run_oldest_first_and_skip_duplicates() {
        todo!("M3.4: due mask through moves::due; enter move counts as run")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn gamestate_composition_reliable_configstrings_baselines() {
        todo!("M3.4: order and bytes decode back through netcode Reader; seat Primed")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn owed_configstrings_settle_on_entering_world() {
        todo!("M3.4: bulletin settle lines posted once; serverinfo hidden when flagged")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn bad_command_byte_warns_and_ends_packet() {
        todo!("M3.4: WARNING line byte-exact; voip bytes warn without USE_VOIP")
    }

    #[test]
    #[ignore = "M3.4 fill"]
    fn reconnect_scan_over_bot_seats_prints_no_complaint() {
        // M3.2 open item (b), closed by reading: the complaint
        // in NET_CompareBaseAdrMask (net_ip.c:426) prints only
        // when both address types are equal and neither is
        // loopback, IP, or IP6. A connect arrives from a
        // socket, so `from` is IP, IP6, or loopback, and a bot
        // seat is NA_BOT: the types differ and the comparison
        // returns false at net_ip.c:402 before any print. The
        // scan therefore prints nothing per bot seat, and the
        // domain reproducing nothing is exact. The fill
        // asserts a reconnect past bot seats yields AskGame
        // with no console effect.
        todo!("M3.4: reconnect past bot seats is silent, as C is")
    }
}
