//! The server host. So far snapshot selection (which entities a client is
//! sent, which areas it may see), snapshot pacing (when it is sent one) and
//! entity sectors (where linked entities are filed, which a box query finds)
//! entity clipping (what a trace or contents probe hits), entity linking
//! (size, box, areas and clusters of a linked entity) and the game's line of
//! sight (whether one point may see another) and the snapshot message
//! (what the chosen frame is written against and how) and the configstrings
//! (what a client is told when one changes, and what it is owed on entering)
//! and liveness (the ping shown for a seat, when silence costs it) and
//! flood control (how often an address may ask a connectionless question,
//! and which bucket it is held to) and the remote console (whether an rcon
//! packet is obeyed, and which command it runs)
//! and client packet intake (whether a packet is current, which reliable
//! commands it carries are run) and client moves (whether a packet's moves
//! are read, whether the client may be moved, which of them run) and the
//! tick schedule (how long a tick is, how many a frame runs, what holds
//! them back, how long until the next) and the client settings (what a
//! userinfo means to the server, what it writes back into it) and the
//! reliable server commands (which a client is given, when they cost it its
//! seat, what each sequence number reads back) and the challenge book (which
//! number an address asking to connect is given, whether a connect quoting
//! it is let in) and the browser answers (what a server list is told about
//! the server and its players when it asks) and pure clients (whether a
//! client's pk3 report proves it runs what a pure server expects) and
//! download requests (which pk3s a client may fetch and how a refusal is worded)
//! and the status table (what the operator's `status` command prints)
//! and the ban list (who is turned away, and how the operator's ban commands change it)
//! and the ban file (how the ban list is saved and read back)
//! and seat lookup (which player an operator's handle or number names)
//! and console chat (what the operator's say, tell and sayto put in front of players)
//! and operator commands (status, info, dumpuser, chat, sectorlist, heartbeat, killserver)
//! and kicks (which seats the operator's kick, kickall and kickbots drop)
//! and map orders (what map, devmap, spmap and spdevmap ask for besides the level)
//! and map restarts (whether map_restart waits, restarts in place or respawns)
//! and packet routing (which seat a datagram belongs to, which question a
//! connectionless one asks) and the connectionless lobby (what a
//! connectionless datagram is answered with, through one owner of the flood,
//! outbound, challenge and rcon state).
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod banfile;
mod bans;
#[cfg(test)]
mod body_tests;
mod bulletin;
mod challenges;
mod clip;
mod console;
mod download;
mod flood;
mod frame;
mod intake;
mod kicks;
mod lifecycle;
mod link;
mod listing;
mod liveness;
pub mod lobby;
mod moves;
mod operator;
mod orders;
mod outbox;
mod pacing;
mod purity;
mod rcon;
mod report;
mod route;
mod schedule;
mod seats;
mod sectors;
mod server;
mod settings;
mod sight;
mod status;
mod ucmds;
mod vantage;
mod wire;
mod world;

pub use console::{Address as Chat, LINE as CHAT_LINE, console_line, sayto_seat};
pub use kicks::{Kick, Kicked, Link, Seat as KickSeat, kick};

pub use seats::{Named, by_handle, by_number, plain_name};

pub use banfile::{SAVED_BANS, SavedBan, listing, read_saved_bans, saved_subnet, write_saved_ban};
pub use bans::{
    Address, Ban, BanVerdict, Family, is_banned, judge, lifted, nth, same_network, swept,
};

pub use bulletin::{
    BadEntry, Bulletin, ENTRIES, Kind, Notice, Notices, Owed, Reader, SERVER_INFO, SLOTS, Slots,
    Standing,
};

pub use challenges::{
    Admission, BOOK, Challenges, Issued, PER_ADDRESS, Peer, PingLimits, Ticket, kind as peer_kind,
};

pub use clip::{
    BoxTrace, ClipError, MAX_ENTITIES, NO_ENTITY, Scene, Shape, Solid, Tally, WORLD_ENTITY,
    hit_order, settle_hits,
};

pub use flood::{Asker, AskerFamily, Bucket, FLOOD_BUCKETS, FloodBook};

pub use intake::{
    Arrival, COMMAND_SPACING, Commands, Generation, Guard, Packet, RELIABLE_WINDOW,
    Verdict as Intake,
};

pub use link::{
    Body, BodyCopy, Home, KEPT_CLUSTERS, LinkedBody, LinkedBox, MAX_LEAVES, Placement,
    SOLID_BMODEL, box_axes, copy_body, home, place, settle, widen,
};

pub use listing::{
    Answer, CHALLENGE_LIMIT, Facts, ROSTER_ROOM, Sitter, answer_getinfo, answer_getstatus,
};
pub use liveness::{NO_PING, Occupant, PATIENCE, Round, Seat, Silence, Verdict, ping};
pub use lobby::Lobby;

pub use moves::{Gate, MOST_MOVES, Standing as Mover, count_is_believable, due};

pub use status::{
    ADDRESS_COLUMN, NAME_COLUMN, PING_SHOWN, Presence, Sitting, status_head, status_line,
    visible_letters,
};

pub use operator::{
    OperatorEffect, OperatorFacts, OperatorOutcome, OrderEffect, OrderFacts, OrderOutcome,
    PlayerLookup, map_file_name,
};

pub use orders::{
    FREE_FOR_ALL, MapOrder, Restart, RestartAsk, SINGLE_PLAYER, map_order, map_restart,
    restart_delay,
};
pub use outbox::{KEPT_LENGTH, Outbox, Posted, Stream};

pub use schedule::{
    CLOCK_LIMIT, Clocks, FALLBACK_FPS, Hold, Pace, RING_LIMIT, Run, Tick, spend, wait as tick_wait,
};

pub use download::{
    Denial, ID_PAKS, NAME_LIMIT as DOWNLOAD_NAME_LIMIT, Paks, Policy as DownloadPolicy,
    judge as judge_download, words as download_words,
};

pub use route::{Occupancy, Question, Route, question, route, squeezed};

pub use rcon::{Rcon, RemoteConsole, command as rcon_command};

pub use purity::{Expectation, LOADED_LIMIT, Purity, judge as judge_purity};

pub use pacing::{Client, Line, Turn, UDP_IP4_HEADER, UDP_IP6_HEADER};

pub use report::{
    BadNumber, Basis, Client as Recipient, Frame, Header, KEPT_FRAMES, Ring, Span,
    write as write_snapshot,
};

pub use sectors::{Bounds, Found, SECTOR_DEPTH, Sectors};

pub use settings::{Line as Userline, NAME_LIMIT, Settings, UNTHROTTLED, read as read_userinfo};

pub use sight::{
    Audience, Entity, Footprint, LISTED_CLUSTERS, Picked, Picker, Portal, Refusal, Viewer,
};

pub use vantage::{Blind, Doors, Glance, glance};

pub use frame::{
    AREA_BYTES, BuiltSnapshot, ComposedSnapshot, FinishPlan, FrameAction, FrameEffect, FrameFacts,
    FramePlan, HeartbeatFacts, MAX_SNAPSHOT_ENTITIES, RateFacts, RateWait, SeatTurn, SendPlan,
    SnapshotFacts, SnapshotFault, SnapshotWorld, TimeoutOutcome,
};

pub use server::{
    ConnectFacts, ConnectOutcome, ConnectStep, DOWNLOAD_BLOCK_SIZE, DOWNLOAD_PATH_LIMIT,
    DOWNLOAD_WINDOW, DownloadBlock, DropStep, EntityData, EntityRing, GameVerdict, SeatDownload,
    SeatEffect, SeatOccupant, SeatPurity, SeatReliable, SeatSettings, SeatSlot, SeatSnapshot,
    SeatState, SeatTiming, SeatVoice, Server, ServerClocks, SnapshotFrame, SnapshotRing,
    UserinfoFacts, UserinfoOutcome, VOICE_DATA_LIMIT, VOICE_QUEUE, VOICE_SEATS, VoicePacket,
};

pub use lifecycle::BoundMaxClients;
pub use ucmds::{DownloadOpen, DownloadWrite, UcmdStep};

/// The usercmd type seats and intake carry (`usercmd_t`),
/// re-exported so the host names it without a new crate edge.
pub use abi::UserCmd;

pub use wire::{
    CommandItem, DECODE_START, ENCODE_START, Gamestate, IntakeFacts, ItemStep, MAX_MESSAGE,
    MessageCursor, MessageStep, MoveStep, NextTransmit, Outgoing, PostStep, QueuedMessage,
    SeatNetchan, TransmitStep, VOICE_DIRECT, VOICE_SPATIAL, clc, svc,
};

pub use world::{
    Collision, EntityFields, GuestEntities, GuestEntity, GuestEntityMut, GuestLayout, LinkReport,
    PlayerLayout, Probe, SVF_CAPSULE, WorldError,
};

/// The world split server queries borrow, re-exported so the
/// host names the native and QVM forms without a new crate edge.
pub use game_api::{NativeWorld, SharedEntity, WorldEntities};

/// The collision world snapshot choice borrows, re-exported
/// so the host names it without a new crate edge.
pub use collision::Space;
