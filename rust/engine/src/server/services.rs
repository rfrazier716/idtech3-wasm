//! The engine services the host may call directly: every method must
//! be unable to raise under its stated precondition. The precondition
//! is part of the contract: the host establishes it in Rust before the
//! call, and the binder shim asserts it in debug builds (M3.11). A C
//! operation that may raise is never here; it is an
//! [`EngineRequest`](super::EngineRequest) the shim performs while no
//! Rust frame is live.
//!
//! Design: `docs/architecture.md`, Server host, Engine services. Each
//! method becomes one `idt3_c_sv_*` seam at the flip, with the
//! cannot-raise justification copied into `seams.toml`.

use alloc::vec::Vec;
use core::any::Any;

/// One trap a QVM module dispatched into the host: its number
/// (`gameImport_t`, g_public.h:105) and argument words
/// `args[1..]` of the C switch, in order. Pointer arguments are
/// guest offsets, masked on use as `VMA` masks them; float
/// arguments are bit patterns (`VMF`). Core names it because the
/// botlib service ([`Engine::bot_trap`]) and the transcript
/// observers take it whole; only the qagame adapter builds one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trap {
    pub number: i32,
    pub args: [i32; TRAP_ARG_WORDS],
}

/// Arguments a trap carries past its number: the VM hands every
/// trap at least 10 words (`TRAP_HASH_ARGS`, sv_harness.c:31) and
/// the widest case reads `args[13]`
/// (`BOTLIB_AAS_PREDICT_CLIENT_MOVEMENT`, sv_game.c:538);
/// `abi::TRAP_ARGS` is 16 including the number.
pub const TRAP_ARG_WORDS: usize = 15;

impl Trap {
    pub fn new(number: i32, args: &[i32]) -> Self {
        let mut words = [0; TRAP_ARG_WORDS];
        let n = args.len().min(TRAP_ARG_WORDS);
        words[..n].copy_from_slice(&args[..n]);
        Trap {
            number,
            args: words,
        }
    }

    /// Argument `n` as the C switch names it: `arg(1)` is
    /// `args[1]`. Past the carried words reads zero, as the
    /// VM's argument block does for a short call.
    pub fn arg(&self, n: usize) -> i32 {
        if n == 0 {
            self.number
        } else {
            self.args.get(n - 1).copied().unwrap_or(0)
        }
    }

    /// Argument `n` as a float (`VMF(n)`).
    pub fn float_arg(&self, n: usize) -> f32 {
        f32::from_bits(self.arg(n) as u32)
    }
}

/// One `vmMain` entry as the transcript observer records it: the
/// `gameExport_t` id and its argument words (`arity` of them used).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmExport {
    pub id: i32,
    pub args: [i32; 3],
    pub arity: usize,
}

/// The kinds of address the host holds. `NA_BAD` is deliberately not
/// representable: it is the kind whose send path can raise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressKind {
    Ip,
    Ip6,
    Broadcast,
    Multicast6,
    Loopback,
    Bot,
}

/// A network address as the host holds it: kind, address bytes (IPv4
/// uses the first four, the rest zero), port, and IPv6 link scope.
/// Rust never parses or formats addresses; spelling stays C's job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Address {
    pub kind: AddressKind,
    pub bytes: [u8; 16],
    pub port: u16,
    pub scope: u32,
}

/// An open file, opaque to the host: the value is the engine's handle
/// and only the engine interprets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileHandle(u32);

impl FileHandle {
    pub const fn new(raw: u32) -> Self {
        FileHandle(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// The mounted paks' checksum strings, copied out before returning.
/// `FS_ComparePaks` and `FS_FileIsInPAK` are answered in Rust from
/// these (the purity module's job, M3.5), so the one checksums service
/// covers the four C queries the architecture lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PakChecksums {
    pub loaded: Vec<u8>,
    pub referenced: Vec<u8>,
    /// `FS_LoadedPakNames` / `FS_ReferencedPakNames`
    /// (M3.10 fill amendment: spawn's PublishInfo stage
    /// writes `sv_pakNames`/`sv_referencedPakNames` from
    /// these, and the M3.7 shape carried only checksums,
    /// so the names had nowhere to arrive. Same service,
    /// wider answer; no new crossing.)
    pub loaded_names: Vec<u8>,
    pub referenced_names: Vec<u8>,
    /// `FS_LoadedPakPureChecksums`: the cp judge compares
    /// the report against pure checksums, not the loaded
    /// list publish writes to sv_paks.
    pub loaded_pure: Vec<u8>,
}

/// Services that cannot raise, under each method's precondition.
pub trait Engine: Any {
    /// The concrete services, for the app that composed them
    /// (host-web reads its own clock, channels and packs between
    /// entries). Implementations answer `self`.
    fn as_any_mut(&mut self) -> &mut dyn Any;

    /// `Sys_Milliseconds`. Cannot raise: reads the virtual clock or
    /// `gettimeofday` only; no error path.
    fn milliseconds(&mut self) -> i32;

    /// `NET_SendPacket`. Cannot raise for the address kinds the host
    /// holds: `NA_BAD`/`NA_BOT` return early and loopback is handled
    /// in C, so the bad-address `Com_Error` is unreachable.
    /// Precondition: `to.kind` is one of [`AddressKind`]'s arms, which
    /// the type already guarantees. The packet-delay queue's zone
    /// allocation raise is the accepted allocator class.
    fn send_packet(&mut self, to: &Address, packet: &[u8]);

    /// `Netchan_Transmit` on seat `seat`'s channel. Its only raise is
    /// an oversize message. Precondition: the host checks the length
    /// in Rust first and turns an oversize message into `RaiseDrop`
    /// itself, preserving the `ERR_DROP` semantics without the
    /// longjmp (M3.4 owns the check).
    fn netchan_transmit(&mut self, seat: usize, message: &[u8]);

    /// `Netchan_Setup(NS_SERVER, &cl->netchan, from, qport,
    /// challenge, compat)` (sv_client.c:685): the C channel for
    /// a seat the game just accepted. Added at the M3.11
    /// scaffold: the flip audit found no service carried the
    /// setup, and the shim's per-seat `netchan_t` array cannot
    /// be initialized from transmit/process alone (peer, qport,
    /// and challenge are host state at settle). Cannot raise:
    /// setup only zeroes and stamps the channel. The host calls
    /// it when a connect settles connected (and on reconnect
    /// reuse), before any transmit or process for the seat;
    /// bot seats never get a channel. Default is the dry-run
    /// fakes' no-op; the binder overrides it.
    fn netchan_setup(
        &mut self,
        _seat: usize,
        _peer: &server::Peer,
        _qport: i32,
        _challenge: i32,
        _compat: bool,
    ) {
    }

    /// `Netchan_TransmitNextFragment` on seat `seat`'s channel.
    /// Cannot raise: no raise in the body; sends under the same
    /// address precondition as [`Engine::send_packet`]. Returns
    /// whether unsent fragments remain and the packet size
    /// sent, which the rate mirror stamps (M3.6 scaffold: the
    /// M3.4 shape returned only the flag, and `SV_RateMsec`
    /// reads `lastSentSize` after a fragment send).
    fn netchan_transmit_next_fragment(&mut self, seat: usize) -> (bool, usize);

    /// `Netchan_Process` on seat `seat`'s channel. Cannot raise:
    /// verdicts are return values; the body only prints (the
    /// showpackets/showdrop log stays on the C side). Returns
    /// whether the packet was accepted as current; when it was,
    /// `message` holds the payload after the netchan header
    /// (starting at `serverId`), assembled across fragments
    /// when the packet completed one. The binder shim
    /// normalizes C's in-place assembly to that shape at M3.11.
    /// (M3.4 scaffold amendment: the M3.1 shape returned only
    /// the verdict and lost the message intake reads.)
    fn netchan_process(&mut self, seat: usize, packet: &[u8], message: &mut Vec<u8>) -> bool;

    /// `FS_FOpenFileRead`. Raises only on a NULL filename, an
    /// uninitialized filesystem, or reopening a pak for `uniqueFILE`.
    /// Preconditions: `name` is a real name from Rust, the host runs
    /// only after FS init, and `uniqueFILE` is always false;
    /// downloads read through the shared handle in chunks. Returns
    /// the handle and the file's length, or `None` when absent.
    /// One divergence to settle at the flip: the game trap's
    /// read open passes `uniqueFILE=qtrue`
    /// (`FS_FOpenFileByMode` read arm, files.c), so a game
    /// file and a download of the same pak entry do not
    /// share a position in C; through this service they
    /// would. The binder either opens unique for the trap
    /// path or the divergence is accepted and recorded.
    fn fs_open_read(&mut self, name: &[u8]) -> Option<(FileHandle, usize)>;

    /// `FS_Read` (files.c:1528). Cannot raise: reads into a
    /// Rust-owned buffer through a handle from
    /// [`Engine::fs_open_read`]; the count is signed because
    /// the packed arm returns `unzReadCurrentFile`'s negative
    /// error verbatim (files.c:1571), and C's download loop
    /// stores that negative block size (sv_client.c:1373).
    /// Clamping it to zero here hid the EOF shape from the
    /// domain, which already judges it (punch 3).
    fn fs_read(&mut self, file: FileHandle, buffer: &mut [u8]) -> i32;

    /// `FS_Write`. Cannot raise: writes from a Rust-owned buffer
    /// through a valid handle; needed by the game FS traps and the
    /// ban file. The opener is [`Engine::fs_open_write`]
    /// (M3.7 scaffold decision, closing the M3.1b finding).
    fn fs_write(&mut self, file: FileHandle, bytes: &[u8]) -> usize;

    /// `FS_FOpenFileWrite_HomeData` / `FS_FOpenFileAppend_HomeData`
    /// (files.c:905, :926), the write arms of
    /// `FS_FOpenFileByMode` (files.c:4331). Needed by the game
    /// `G_FS_FOPEN_FILE` trap in write modes and by the ban
    /// file write (M3.9b); nothing else covers them, so this
    /// service is added at M3.7 and the crossing count rises
    /// by one (architecture.md, Crossing count). Cannot raise
    /// under the initialized precondition: failure is a zero
    /// handle, returned as `None`. Path refusal
    /// (`FS_CreatePath`, files.c:594) raises `ERR_FATAL` on a
    /// path the game chose; the host checks the name against
    /// the same refusal rules in Rust first and turns a
    /// refused name into `Fault::Fatal` itself, preserving
    /// the semantics without the longjmp.
    fn fs_open_write(&mut self, name: &[u8], mode: FsWriteMode) -> Option<FileHandle>;

    /// `FS_Seek` (files.c:1650). Its raises are the
    /// uninitialized filesystem and a bad origin
    /// (`ERR_FATAL`, files.c:1713); preconditions: initialized,
    /// and the host validates `origin` first, turning a bad
    /// one into `Fault::Fatal` with C's text. Returns C's
    /// return value (`fseek` result, or the offset on the pak
    /// path).
    fn fs_seek(&mut self, file: FileHandle, offset: i32, origin: FsSeek) -> i32;

    /// `FS_GetFileList` (files.c:2413): names under `path`
    /// matching `extension`, copied out. Cannot raise under
    /// the initialized precondition; the guest buffer packing
    /// (names that fit, count truncated at the first that does
    /// not, files.c:2426) is dispatch's job over this list.
    /// The binder special-cases path `"$modlist"` to
    /// `FS_GetModList`, as `FS_GetFileList` does; dispatch
    /// passes the path through unchanged.
    fn fs_file_list(&mut self, path: &[u8], extension: &[u8]) -> Vec<Vec<u8>>;

    /// `FS_FCloseFile`. Cannot raise: closing a handle the host owns;
    /// no error path.
    fn fs_close(&mut self, file: FileHandle);

    /// `FS_LoadedPakChecksums` and `FS_ReferencedPakChecksums`, copied
    /// out as owned strings. Cannot raise: pure queries over the
    /// mounted search paths under the same initialized precondition
    /// as [`Engine::fs_open_read`].
    fn fs_checksums(&mut self) -> PakChecksums;

    /// One botlib-range game trap through the adapter seam
    /// `idt3_c_bot_trap(n, args, guest_base, mask)`
    /// (architecture.md, Botlib; `sv_bot_rust.c` written in
    /// the M3.7 fill). The adapter rebuilds the C argument
    /// block from `trap`, masking guest pointers with the
    /// guest slice `world` lends it
    /// ([`BotWorld::guest_data`]; M3.7 fill amendment: the
    /// scaffold passed the guest beside the world, but the
    /// world view already borrows the guest slice, so the
    /// two could not be lent at once), and calls the
    /// `botlib_export` entry the number names. Read-only world queries botlib makes
    /// during the call go to `world`, the shared view the host
    /// passes in; they mutate nothing. Cannot raise under the
    /// capture rule: `PRT_EXIT` is captured into
    /// [`BotTrapAnswer::exit`] instead of raising
    /// (sv_bot.c:163), `BotClientCommand` calls are captured
    /// into [`BotTrapAnswer::client_commands`] for the host
    /// to run before answering the trap, and `HunkAlloc`'s
    /// raise is unreachable because no hunk marks are set
    /// while botlib runs (M3.10 sequencing; the adapter
    /// asserts it).
    fn bot_trap(&mut self, world: &mut dyn BotWorld, trap: &Trap) -> BotTrapAnswer;

    /// `SV_BotLibSetup` (sv_bot.c:446) through
    /// `idt3_c_bot_setup`: basegame libvar, then
    /// `BotLibSetup`. Same capture rule as
    /// [`Engine::bot_trap`]. The answer's value is C's return.
    fn bot_setup(&mut self, world: &mut dyn BotWorld) -> BotTrapAnswer;

    /// Seed the bot RNG stream from `harness_seed` before
    /// setup (M5 product wiring). Default: no stream to seed.
    fn set_bot_seed(&mut self, _seed: i32) {}

    /// `SV_BotLibShutdown` (sv_bot.c:467) through
    /// `idt3_c_bot_shutdown`.
    fn bot_shutdown(&mut self, world: &mut dyn BotWorld) -> BotTrapAnswer;

    /// `BotLibLoadMap` through `idt3_c_bot_load_map`: the map
    /// name the game passed `BOTLIB_LOAD_MAP`, or the spawn
    /// sequence's. Same capture rule.
    fn bot_load_map(&mut self, world: &mut dyn BotWorld, name: &[u8]) -> BotTrapAnswer;

    /// Harness observer for one dispatched game trap, called
    /// after dispatch with the return value
    /// (`Harness_MatchGameTrap`, sv_harness.c:255). The C
    /// observer hashes `args[0..10]` and the return, then
    /// reads guest structs for the bot lines; `guest` is that
    /// read access. Returns the goal-spoil fault action when
    /// the ledger's fault injection fires on this trap
    /// (`SpoilGoal`, sv_harness.c:236), which the host
    /// performs through [`Engine::bot_spoil_goal`] before
    /// the trap answers — C spoils between dispatch and
    /// hashing, and the hash does not cover the goal, so the
    /// observable order is the same. Off (no ledger) this is
    /// a no-op returning `None`, as `On()` gates C's.
    fn harness_game_trap(&mut self, trap: &Trap, ret: i32, guest: &mut [u8]) -> Option<i32>;

    /// Performs the goal-spoil fault in the adapter
    /// (`SpoilGoal`'s botlib calls, sv_harness.c:236): the
    /// bot goes for what the last bot chose instead. Observer
    /// surface only; removed with the ledger at 7.2.
    fn bot_spoil_goal(&mut self, handle: i32);

    /// Harness observer for one usercmd about to be thought
    /// (`Harness_MatchUsercmd`, sv_harness.c:150), called
    /// where `SV_ClientThink` calls it: before the seat's
    /// last usercmd is recorded. The fault injection mutates
    /// `cmd` in place (one degree of yaw), as C does; the
    /// caller records the mutated cmd. This is the one
    /// observer that feeds back, by design of the fault
    /// checks.
    /// `loopback` is the seat occupant's peer kind: the
    /// network-schedule predict fault is a loopback-seat
    /// fault and must not reach a remote or bot seat
    /// (punch 3); the bot usercmd fault and the ledger
    /// recording apply regardless.
    fn harness_usercmd(&mut self, seat: usize, loopback: bool, cmd: &mut server::UserCmd);

    /// Which bot seat the entity fault spoils this tick, if
    /// any (`FAULT_ENTITY`, sv_harness.c:408): the observer
    /// decides from its fault state, the host applies
    /// `velocity[0] += 8` in guest memory before building
    /// the tick arguments, as C mutates before hashing.
    /// `bots_in_play` is the host's `BotInPlay` list
    /// (sv_harness.c:134: active bot seat, `PM_NORMAL`).
    fn harness_entity_fault(&mut self, bots_in_play: &[usize]) -> Option<usize>;

    /// Harness observer for one finished server tick
    /// (`Harness_MatchTick`, sv_harness.c:399): the ledger
    /// line and, every 20 ticks, the snapshot line. Everything
    /// C read from `svs`/`sv`/`gvm` arrives in `tick`; the
    /// packet/cgame/ref-entity streams stay C-side, fed by
    /// their existing observers. Setup (opening the ledger)
    /// is not a service: it happens C-side during spawn,
    /// where its raise crosses no Rust frame
    /// (architecture.md, Harness observers).
    /// Ledger tick; returns the network-schedule fault to
    /// apply to the loopback seat (0 none, 1 delta basis,
    /// 2 reliable acknowledge) and its value, as the C
    /// harness applied it to the client record.
    fn harness_tick(&mut self, tick: &HarnessTick) -> (i32, i32) {
        let _ = tick;
        (0, 0)
    }

    /// QVM trap transcript observer (vm_transcript.c),
    /// fed from the Rust QVM/host boundaries flag-on;
    /// inactive unless harness_transcript names qagame.
    /// Default no-op for fakes.
    fn transcript_load(&mut self, _guest: &[u8], _restart: bool, _code_len: i32, _stack: i32) {}
    fn transcript_free(&mut self, _guest: &[u8]) {}
    fn transcript_before_call(&mut self, _call: VmExport, _depth: usize, _guest: &[u8]) {}
    fn transcript_after_call(
        &mut self,
        _call: VmExport,
        _value: i32,
        _depth: usize,
        _guest: &[u8],
    ) {
    }
    fn transcript_before_trap(&mut self, _trap: &Trap, _guest: &[u8]) {}
    fn transcript_after_trap(&mut self, _trap: &Trap, _value: i32, _guest: &[u8]) {}

    /// `BotImport_DebugPolygonCreate` in the adapter
    /// (`idt3_c_bot_debug_polygon_create`, sv_bot_rust.c):
    /// debug-draw state only, answers the polygon id or 0.
    /// Pulled forward with the remainder traps in M3.7
    /// commit 2; whether it is its own crossing or rides
    /// the adapter count settles at the flip audit.
    fn bot_debug_polygon_create(&mut self, color: i32, points: &[[f32; 3]]) -> i32;

    /// `BotImport_DebugPolygonDelete` in the adapter.
    fn bot_debug_polygon_delete(&mut self, id: i32);

    /// `NET_AdrToString` spelling plus `Sys_IsLANAddress` /
    /// `NET_IsLocalAddress` for one peer (`idt3_c_sv_classify`,
    /// M3.11 scaffold crossing): operator addresses and
    /// per-seat LAN flags name seats only Rust can see, so
    /// the host asks per seat when building entry facts.
    /// Pure formatting/classification, cannot raise.
    /// Default is the dry-run fakes' empty answer; the
    /// binder overrides it.
    /// `NET_StringToAdr` then `NET_AdrToString` for a ban
    /// command's address argument (the existing
    /// `idt3_c_sv_spell` seam; M3.11 wiring). `None` when
    /// the text does not read.
    fn spell(&mut self, _text: &[u8]) -> Option<server::lobby::Spelled> {
        None
    }
    fn classify(&mut self, _peer: &server::Peer) -> (Vec<u8>, bool, bool) {
        (Vec::new(), false, false)
    }
}

/// Write modes of `FS_FOpenFileByMode` (`fsMode_t`,
/// q_shared.h:786); read mode is [`Engine::fs_open_read`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsWriteMode {
    Write,
    Append,
    AppendSync,
}

/// Seek origins (`FS_SEEK_*`); validated by the host before
/// the service call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsSeek {
    Set,
    Cur,
    End,
}

/// What one botlib call answered, captures included. The host
/// settles captures before answering the trap: `exit` becomes
/// `Fault::Drop` with the captured text (`Exit: %s` with the
/// color prefix, sv_bot.c:163), each client command runs as
/// a nested game call in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BotTrapAnswer {
    pub value: i32,
    pub exit: Option<Vec<u8>>,
    pub client_commands: Vec<(usize, Vec<u8>)>,
}

/// The read-only world botlib queries during a call
/// (`BotImport_*`, sv_bot.c:175-258), implemented by trap
/// dispatch over the domain world and the guest layout.
/// Nothing here mutates host state; the trace tally settles
/// into the dispatch counters as `SV_SettleClip` settles it.
pub trait BotWorld {
    /// `BotImport_Trace`: `SV_Trace` with capsule off.
    fn trace(
        &mut self,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        pass_entity: i32,
        content_mask: i32,
    ) -> BspTrace;

    /// `BotImport_EntityTrace`: `SV_ClipToEntity`.
    fn entity_trace(
        &mut self,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        entity: i32,
        content_mask: i32,
    ) -> BspTrace;

    /// `BotImport_PointContents`: `SV_PointContents(point, -1)`.
    fn point_contents(&mut self, point: [f32; 3]) -> i32;

    /// `BotImport_inPVS`.
    fn in_pvs(&mut self, p1: [f32; 3], p2: [f32; 3]) -> bool;

    /// `BotImport_BSPEntityData`: the map entity string
    /// (`CM_EntityString`), copied out; the adapter keeps it
    /// alive for botlib's pointer.
    fn bsp_entity_data(&mut self) -> Vec<u8>;

    /// `BotImport_BSPModelMinsMaxsOrigin`: inline model
    /// bounds, expanded to a cube when rotated (sv_bot.c:237).
    fn model_bounds(&mut self, model: i32, angles: [f32; 3]) -> ([f32; 3], [f32; 3], [f32; 3]);

    /// The addressable guest bytes, for the adapter's
    /// `guest_base` and mask (`dataMask` is the length less
    /// one). Botlib reads and writes guest structs through
    /// the masked pointers the trap arguments name.
    fn guest_data(&mut self) -> &mut [u8];
}

/// `bsp_trace_t` as botlib reads it (sv_bot.c:178): the fields
/// `BotImport_Trace` copies, with the zeroed ones named so
/// the adapter writes them explicitly.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BspTrace {
    pub all_solid: bool,
    pub start_solid: bool,
    pub fraction: f32,
    pub end_pos: [f32; 3],
    pub plane_dist: f32,
    pub plane_normal: [f32; 3],
    pub plane_sign_bits: u8,
    pub plane_type: u8,
    pub surface_flags: i32,
    pub entity: i32,
}

/// One tick as the ledger observer reads it
/// (`Harness_MatchTick` + `Snapshot`, sv_harness.c:355-454).
/// Hashes are computed by the host over the same bytes C
/// hashes: player states of connected seats in seat order,
/// linked entities' `s` then `r` in entity order, and the
/// whole addressable guest memory by word (`HashGuest`,
/// sv_harness.c:80). `players`/`entities` are the snapshot
/// line's rows, present every tick and printed every 20th,
/// as C builds them only then — the fill may build them
/// lazily on the same cadence.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HarnessTick {
    /// `sv.time`.
    pub time: i32,
    pub players_hash: u64,
    pub entities_hash: u64,
    pub game_memory_hash: u64,
    pub players: Vec<HarnessPlayer>,
    pub entities: Vec<HarnessEntity>,
    /// The loopback seat's network half (network-schedule
    /// ledger), absent when no loopback seat is connected.
    pub net: HarnessNet,
}

/// The server half of one network-schedule ledger line: the
/// loopback seat's state, its retained snapshot frames (count
/// and entity hash per ring slot, so the C side can pick the
/// frame the client's snapNumber names), the configstring
/// hash, and the reliable counters C read from the client
/// record (sv_net_harness.c Harness_NetTick).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HarnessNet {
    pub present: bool,
    pub seat: usize,
    pub state: i32,
    pub frame_counts: [i32; 32],
    pub frame_hashes: [u64; 32],
    pub strings_hash: u64,
    pub incoming_sequence: i32,
    pub outgoing_sequence: i32,
    pub reliable_sequence: i32,
    pub reliable_acknowledge: i32,
    pub last_client_command: i32,
}

/// One `PlayerLine` row (sv_harness.c:327).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HarnessPlayer {
    pub seat: usize,
    pub bot: bool,
    pub state: i32,
    pub ping: i32,
    pub command_time: i32,
    pub viewheight: i32,
    pub origin: [f32; 3],
    pub velocity: [f32; 3],
    pub angles: [f32; 3],
    pub pm_type: i32,
    pub pm_flags: i32,
    pub ground_entity: i32,
    pub weapon: i32,
    pub weapon_state: i32,
    pub e_flags: i32,
    pub stats: [i32; 16],
    pub persistant: [i32; 16],
    pub ammo: [i32; 16],
    pub powerups: [i32; 16],
}

/// One snapshot entity row (sv_harness.c:377).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HarnessEntity {
    pub id: usize,
    pub e_type: i32,
    pub e_flags: i32,
    pub origin: [f32; 3],
    pub tr_type: i32,
    pub tr_time: i32,
    pub tr_base: [f32; 3],
    pub tr_delta: [f32; 3],
    pub other_entity: i32,
    pub other_entity2: i32,
    pub model_index: i32,
    pub model_index2: i32,
    pub client_num: i32,
    pub event: i32,
    pub event_parm: i32,
    pub weapon: i32,
    pub powerups: i32,
    pub sv_flags: i32,
    pub contents: i32,
    pub owner: i32,
}

/// Services for a host with no platform behind it (contract tests,
/// tools): no clock, no network, no files, no botlib.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoServices;

impl Engine for NoServices {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn milliseconds(&mut self) -> i32 {
        0
    }
    fn send_packet(&mut self, _to: &Address, _packet: &[u8]) {}
    fn netchan_transmit(&mut self, _seat: usize, _message: &[u8]) {}
    fn netchan_transmit_next_fragment(&mut self, _seat: usize) -> (bool, usize) {
        (false, 0)
    }
    fn netchan_process(&mut self, _seat: usize, _packet: &[u8], _message: &mut Vec<u8>) -> bool {
        false
    }
    fn fs_open_read(&mut self, _name: &[u8]) -> Option<(FileHandle, usize)> {
        None
    }
    fn fs_read(&mut self, _file: FileHandle, _buffer: &mut [u8]) -> i32 {
        0
    }
    fn fs_write(&mut self, _file: FileHandle, _bytes: &[u8]) -> usize {
        0
    }
    fn fs_open_write(&mut self, _name: &[u8], _mode: FsWriteMode) -> Option<FileHandle> {
        None
    }
    fn fs_seek(&mut self, _file: FileHandle, _offset: i32, _origin: FsSeek) -> i32 {
        -1
    }
    fn fs_file_list(&mut self, _path: &[u8], _extension: &[u8]) -> Vec<Vec<u8>> {
        Vec::new()
    }
    fn fs_close(&mut self, _file: FileHandle) {}
    fn fs_checksums(&mut self) -> PakChecksums {
        PakChecksums::default()
    }
    fn bot_trap(&mut self, _world: &mut dyn BotWorld, _trap: &Trap) -> BotTrapAnswer {
        BotTrapAnswer::default()
    }
    fn bot_setup(&mut self, _world: &mut dyn BotWorld) -> BotTrapAnswer {
        BotTrapAnswer::default()
    }
    fn bot_shutdown(&mut self, _world: &mut dyn BotWorld) -> BotTrapAnswer {
        BotTrapAnswer::default()
    }
    fn bot_load_map(&mut self, _world: &mut dyn BotWorld, _name: &[u8]) -> BotTrapAnswer {
        BotTrapAnswer::default()
    }
    fn harness_game_trap(&mut self, _trap: &Trap, _ret: i32, _guest: &mut [u8]) -> Option<i32> {
        None
    }
    fn bot_spoil_goal(&mut self, _handle: i32) {}
    fn harness_usercmd(&mut self, _seat: usize, _loopback: bool, _cmd: &mut server::UserCmd) {}
    fn harness_entity_fault(&mut self, _bots_in_play: &[usize]) -> Option<usize> {
        None
    }
    fn bot_debug_polygon_create(&mut self, _color: i32, _points: &[[f32; 3]]) -> i32 {
        0
    }
    fn bot_debug_polygon_delete(&mut self, _id: i32) {}
}
