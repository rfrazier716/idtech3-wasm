//! The `call_game` boundary: what the host asks the game module, and
//! how the game calls back. The scripted fake game sits behind this
//! in the dry run; the real QVM ([`QvmGame`](super::QvmGame)) sits
//! behind it from M3.7.
//!
//! Reentrancy (M3.7 design, the slice's core risk): a trap can
//! need a nested game call before it can be answered —
//! `G_DROP_CLIENT` runs `GAME_CLIENT_DISCONNECT` inside
//! `SV_DropClient` (sv_game.c:355, sv_client.c:771),
//! `BOTLIB_USER_COMMAND` runs `GAME_CLIENT_THINK` inside
//! `SV_ClientThink` (sv_game.c:478, sv_client.c:2084), and a
//! botlib `BotClientCommand` captured during an `EA_*` trap runs
//! `GAME_CLIENT_COMMAND`. The borrow shape that makes this safe:
//!
//! - The game is borrowed only by [`Game::call`]. Trap dispatch
//!   ([`TrapSink`]) holds split borrows of everything else
//!   (domain, engine, console, world) and never the game.
//! - Dispatch therefore cannot call the game itself. When a trap
//!   needs a nested call it returns [`TrapStep::Nested`]; the
//!   game implementation runs that call (for the QVM, a second
//!   [`Activation`](qvm::Activation) entered below the suspended
//!   trap's stack top) and then reports the outcome through
//!   [`TrapSink::nested_done`], which finishes the trap — settle
//!   the drop, perform effects in C's order — and answers it, or
//!   asks for another nested call. The pending-trap state lives
//!   in the sink between the two calls, named by seat index.
//! - Traps dispatched by the nested call go to the same sink, so
//!   nesting composes to any depth C reached. `G_ERROR` at any
//!   depth is [`Fault::Drop`]; it unwinds every activation
//!   (dropping them is the cleanup) and becomes `RaiseDrop` only
//!   at the host entry.
//!
//! Guest memory reaches dispatch as [`GuestAccess`]: the QVM
//! implementation masks addresses exactly as `VMA` does
//! (`dataBase + (value & dataMask)`, vm.c:784), so a guest
//! pointer argument is a masked offset, never validated further.

use alloc::vec::Vec;

use crate::output::Fault;

/// One entry into the game module (`vmMain` commands the host makes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameCall {
    /// `GAME_INIT`.
    Init {
        level_time: i32,
        random_seed: i32,
        restart: bool,
    },
    /// `GAME_CLIENT_CONNECT`; a refusal comes back as
    /// [`GameAnswer::Refused`] with the denial text.
    ClientConnect {
        seat: usize,
        first_time: bool,
        is_bot: bool,
    },
    /// `GAME_CLIENT_BEGIN`.
    ClientBegin { seat: usize },
    /// `GAME_CLIENT_USERINFO_CHANGED` (added M3.2: the M3.1 table
    /// missed it; `SV_UpdateUserinfo_f` calls it after every
    /// userinfo replacement, drop or not).
    ClientUserinfoChanged { seat: usize },
    /// `GAME_CLIENT_DISCONNECT`.
    ClientDisconnect { seat: usize },
    /// `GAME_CLIENT_THINK` (M3.4): the move is already recorded
    /// as the seat's last usercmd, where the usercmd trap
    /// reads it (M3.7).
    ClientThink { seat: usize },
    /// `GAME_CLIENT_COMMAND` (M3.4): an unknown reliable
    /// client command the game heeds. The tokenized argv is
    /// host state set before the call
    /// (`ServerHost::command_argv`), where the argv traps read
    /// it (M3.7), as C tokenizes into `Cmd_Argv` first.
    ClientCommand { seat: usize },
    /// `GAME_RUN_FRAME`.
    RunFrame { time: i32 },
    /// `GAME_SHUTDOWN`.
    Shutdown { restart: bool },
    /// `GAME_CONSOLE_COMMAND` (M3.7): `SV_GameCommand`
    /// (sv_game.c:967). The argv traps read the host's
    /// tokenized command, as for `ClientCommand`. Answered
    /// [`GameAnswer::Claimed`] with the game's verdict.
    ConsoleCommand,
    /// `BOTAI_START_FRAME` (M3.7): `SV_BotFrame` (sv_bot.c:434)
    /// is a game call, not a botlib call. The M3.6 frame body
    /// reaches it through `Engine::bot_frame`; the fill
    /// re-routes that step here and deletes the service, which
    /// the architecture's crossing count never included.
    BotAiStartFrame { time: i32 },
}

impl GameCall {
    /// Export id, argument words, and arity as vmMain
    /// receives them (g_public.h gameExport_t), for the
    /// transcript observer.
    pub fn export(self) -> (i32, [i32; 3], usize) {
        match self {
            GameCall::Init {
                level_time,
                random_seed,
                restart,
            } => (0, [level_time, random_seed, restart as i32], 3),
            GameCall::Shutdown { restart } => (1, [restart as i32, 0, 0], 1),
            GameCall::ClientConnect {
                seat,
                first_time,
                is_bot,
            } => (2, [seat as i32, first_time as i32, is_bot as i32], 3),
            GameCall::ClientBegin { seat } => (3, [seat as i32, 0, 0], 1),
            GameCall::ClientUserinfoChanged { seat } => (4, [seat as i32, 0, 0], 1),
            GameCall::ClientDisconnect { seat } => (5, [seat as i32, 0, 0], 1),
            GameCall::ClientCommand { seat } => (6, [seat as i32, 0, 0], 1),
            GameCall::ClientThink { seat } => (7, [seat as i32, 0, 0], 1),
            GameCall::RunFrame { time } => (8, [time, 0, 0], 1),
            GameCall::ConsoleCommand => (9, [0, 0, 0], 0),
            GameCall::BotAiStartFrame { time } => (10, [time, 0, 0], 1),
        }
    }
}

/// What a game call answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameAnswer {
    Done,
    /// `GAME_CLIENT_CONNECT` refused the seat, with the reason text
    /// the client is shown.
    Refused(Vec<u8>),
    /// `GAME_CONSOLE_COMMAND`'s verdict: whether the game
    /// claimed the command (sv_game.c:972).
    Claimed(bool),
}

/// Arguments a trap carries past its number: the VM hands every
/// trap at least 10 words (`TRAP_HASH_ARGS`, sv_harness.c:31) and
/// the widest case reads `args[13]`
/// (`BOTLIB_AAS_PREDICT_CLIENT_MOVEMENT`, sv_game.c:538);
/// `abi::TRAP_ARGS` is 16 including the number.
pub const TRAP_ARG_WORDS: usize = 15;

/// One trap the game dispatched into the host: its number
/// (`gameImport_t`, g_public.h:105) and argument words
/// `args[1..]` of the C switch, in order. Pointer arguments are
/// guest offsets, masked by [`GuestAccess`] on use, as `VMA`
/// masks them; float arguments are bit patterns (`VMF`).
/// Recorded by the host so trap order and arguments are
/// assertable, and hashed by the harness observer exactly as
/// `TrapAdd` hashes `args[0..10]` plus the return value
/// (sv_harness.c:250).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trap {
    pub number: i32,
    pub args: [i32; TRAP_ARG_WORDS],
}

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

/// How trap dispatch settles one trap: answered, or suspended
/// until a nested game call completes (see module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrapStep {
    /// The trap's return value, as the C case returns it.
    Answer(i32),
    /// Run this game call first, then report through
    /// [`TrapSink::nested_done`]. The trap stays unanswered
    /// across the nested call, as in C.
    Nested(GameCall),
}

/// How a guest string buffer is written. The difference is
/// observable in guest memory and in the ledger's guest hash,
/// so each trap names its rule (plan §2.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BufferFill {
    /// `Q_strncpyz`: copy, terminate, and zero-fill the rest of
    /// the buffer (strncpy padding).
    Strncpyz,
    /// Only `*buf = 0`: the empty-answer paths that touch one
    /// byte (`Cvar_VariableStringBuffer` on a missing cvar,
    /// `SV_GetConfigstring` on an unset entry sv_init.c:166,
    /// `FS_GetFileList`'s initial `*listbuf = 0` files.c:2418).
    /// The text argument is ignored; callers pass empty.
    FirstByteOnly,
}

/// The guest's memory as trap dispatch may touch it. Addresses
/// are masked to the guest size on every access, as `VMA` masks
/// the pointer; a contiguous read or write then runs to the end
/// of the allocation (size plus guard) and stops, where C would
/// read into the heap — a divergence only where C is undefined.
/// Strings read to the first NUL or the allocation end.
pub trait GuestAccess {
    /// Addressable guest size, a power of two.
    fn size(&self) -> u32;
    fn byte(&self, address: u32) -> u8;
    fn set_byte(&mut self, address: u32, value: u8);

    /// The addressable guest bytes as one slice (M3.7 fill
    /// amendment: the scaffold's byte-wise surface could not
    /// feed `server::GuestEntities`, which borrows the guest
    /// slice the world domain was built over; copying the
    /// entity array out and back per world trap would have
    /// been the alternative). Offsets into the slice are
    /// already masked, as `VMA` masks a guest pointer.
    fn data_mut(&mut self) -> &mut [u8];
    /// Readable guest bytes for the harness observer, which
    /// reads bot goal state out of the guest (M3.11: the C
    /// observer takes base+mask). Empty when no module is
    /// loaded.
    fn data(&self) -> &[u8] {
        &[]
    }

    fn word(&self, address: u32) -> i32 {
        let mut bytes = [0u8; 4];
        self.bytes(address, &mut bytes);
        i32::from_le_bytes(bytes)
    }

    fn set_word(&mut self, address: u32, value: i32) {
        self.write_bytes(address, &value.to_le_bytes());
    }

    fn float(&self, address: u32) -> f32 {
        f32::from_bits(self.word(address) as u32)
    }

    fn set_float(&mut self, address: u32, value: f32) {
        self.set_word(address, value.to_bits() as i32);
    }

    fn vec3(&self, address: u32) -> [f32; 3] {
        [
            self.float(address),
            self.float(address.wrapping_add(4)),
            self.float(address.wrapping_add(8)),
        ]
    }

    fn set_vec3(&mut self, address: u32, value: [f32; 3]) {
        for (i, component) in value.iter().enumerate() {
            self.set_float(address.wrapping_add(4 * i as u32), *component);
        }
    }

    fn bytes(&self, address: u32, out: &mut [u8]) {
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = self.byte(address.wrapping_add(i as u32));
        }
    }

    fn write_bytes(&mut self, address: u32, bytes: &[u8]) {
        for (i, value) in bytes.iter().enumerate() {
            self.set_byte(address.wrapping_add(i as u32), *value);
        }
    }

    /// A NUL-terminated guest string, without the terminator.
    fn string(&self, address: u32) -> Vec<u8> {
        let mut text = Vec::new();
        loop {
            let byte = self.byte(address.wrapping_add(text.len() as u32));
            if byte == 0 || text.len() as u32 >= self.size() {
                return text;
            }
            text.push(byte);
        }
    }

    /// Writes `text` into a guest buffer of `bufsize` bytes
    /// under the named fill rule. `bufsize < 1` is the caller's
    /// error to raise first, as each C case does; here it
    /// writes nothing.
    fn write_buffer(&mut self, address: u32, bufsize: i32, text: &[u8], fill: BufferFill) {
        if bufsize < 1 {
            return;
        }
        let bufsize = bufsize as usize;
        match fill {
            BufferFill::FirstByteOnly => self.set_byte(address, 0),
            BufferFill::Strncpyz => {
                let n = text.len().min(bufsize - 1);
                self.write_bytes(address, &text[..n]);
                for i in n..bufsize {
                    self.set_byte(address.wrapping_add(i as u32), 0);
                }
            }
        }
    }
}

/// An owned guest allocation behind [`GuestAccess`], for the
/// fake game in the dry run. The real game uses
/// `qvm::GuestMemory`, which implements the same trait with the
/// same masking.
pub struct GuestBytes {
    data: Vec<u8>,
    mask: u32,
}

impl GuestBytes {
    /// `size` addressable bytes (a power of two) plus guard.
    pub fn new(size: u32) -> Self {
        debug_assert!(size.is_power_of_two());
        GuestBytes {
            data: alloc::vec![0; size as usize + 4],
            mask: size - 1,
        }
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }
}

impl GuestAccess for GuestBytes {
    fn size(&self) -> u32 {
        self.mask + 1
    }

    fn byte(&self, address: u32) -> u8 {
        let at = (address & self.mask) as usize;
        self.data.get(at).copied().unwrap_or(0)
    }

    fn set_byte(&mut self, address: u32, value: u8) {
        let at = (address & self.mask) as usize;
        if let Some(slot) = self.data.get_mut(at) {
            *slot = value;
        }
    }

    fn data_mut(&mut self) -> &mut [u8] {
        let size = self.size() as usize;
        &mut self.data[..size]
    }

    fn data(&self) -> &[u8] {
        let size = self.size() as usize;
        &self.data[..size]
    }
}

impl GuestAccess for qvm::GuestMemory<'_> {
    fn size(&self) -> u32 {
        self.host_size()
    }

    fn byte(&self, address: u32) -> u8 {
        self.host_byte(address)
    }

    fn set_byte(&mut self, address: u32, value: u8) {
        self.set_host_byte(address, value);
    }

    fn data_mut(&mut self) -> &mut [u8] {
        self.host_data_mut()
    }

    fn data(&self) -> &[u8] {
        // Without this the trait default empty slice gave
        // the harness observer mask 0 and move lines never
        // emitted (M3.12 corpus coverage).
        self.host_data()
    }
}

/// The host side of a game call: traps arrive here while the game
/// is suspended inside [`Game::call`].
pub trait TrapSink {
    fn dispatch(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault>;

    /// The nested call a [`TrapStep::Nested`] asked for has
    /// completed; finish the suspended trap. A `Fault` answer
    /// is `G_ERROR` inside the nested call: dispatch may
    /// propagate it (the usual path) or settle first, as C's
    /// longjmp would skip the settling.
    /// A nested game call is about to enter / has returned
    /// (transcript observer; depth is the activation depth,
    /// outermost 1).
    fn nested_enter(&mut self, _call: GameCall, _depth: usize, _guest: &dyn GuestAccess) {}
    fn nested_exit(
        &mut self,
        _call: GameCall,
        _value: i32,
        _depth: usize,
        _guest: &dyn GuestAccess,
    ) {
    }

    /// The outermost call has returned its raw vmMain word
    /// (transcript observer, depth 1). C's VM_Call hands the
    /// actual return to VM_Transcript_AfterCall (vm.c:902-907);
    /// synthesizing 0 here recorded BOTAI_START_FRAME's qtrue
    /// as 0 and would flatten a connect refusal's denial
    /// pointer and a non-bool console verdict the same way
    /// (M4.1 qvm-runtime). A faulting call never reaches this:
    /// C's longjmp records no ret, and neither does the host.
    fn top_exit(&mut self, _call: GameCall, _value: i32, _guest: &dyn GuestAccess) {}

    fn nested_done(
        &mut self,
        _call: GameCall,
        _answer: Result<GameAnswer, Fault>,
        _guest: &mut dyn GuestAccess,
    ) -> Result<TrapStep, Fault> {
        todo!("M3.7 fill: nested completion in trap dispatch")
    }
}

/// The host side of a game call, both faces: the trap
/// sink a QVM guest dispatches word frames into, and the
/// typed [`game_api::GameHost`] a native SDK module calls.
/// One dispatch value implements both over the same server
/// domain, engine services, and console, so the two module
/// kinds execute against identical host state; neither face
/// is encoded into the other.
pub trait GameSink: TrapSink {
    fn game_host(&mut self) -> &mut dyn game_api::GameHost;
    /// Nested calls queued by typed host methods whose
    /// contract return cannot carry a step (a configstring
    /// post overflowing a seat). The native slot dispatches
    /// these after the current call answers and resumes
    /// each in order.
    fn take_deferred(&mut self) -> Vec<game_api::GameCall> {
        Vec::new()
    }
}

/// The game module, fake or real. `G_ERROR` comes back as
/// [`Fault::Drop`]; the host turns it into `RaiseDrop` only after
/// unwinding to the host entry.
pub trait Game {
    fn call(&mut self, sink: &mut dyn GameSink, call: GameCall) -> Result<GameAnswer, Fault>;

    /// Whether spawn must read a module image
    /// (`vm/qagame.qvm`) before `load`. A native SDK module
    /// is linked into the binary and names no image; spawn
    /// calls `load` with empty bytes instead of failing on
    /// a pack that deliberately carries no module code.
    fn needs_image(&self) -> bool {
        true
    }
    /// Whether this slot is a native SDK module. The host
    /// gates world reads on it: a QVM game without located
    /// data has no world to read, a native module always
    /// lends its vectors.
    fn is_native(&self) -> bool {
        false
    }

    /// Lend the shared world between calls, for snapshot
    /// building, baselines, and ping calculation. The QVM
    /// form views guest memory at the located layout; a
    /// native module lends its dense vectors and ignores
    /// the layout. Before locate (or with no guest) the
    /// world reads empty.
    fn with_world(
        &mut self,
        located: Option<super::traps::LocatedData>,
        f: &mut dyn FnMut(&mut dyn game_api::WorldEntities),
    ) {
        match (located, self.guest_mut()) {
            (Some(located), Some(guest)) => {
                let mut view = server::GuestEntities::new(guest.data_mut(), located.entities)
                    .with_players(located.players);
                f(&mut view);
            }
            _ => {
                let mut empty = game_api::NativeWorld::default();
                f(&mut empty);
            }
        }
    }

    /// The guest memory between calls, when the game owns one
    /// (M3.7 fill amendment): the host clears a dropped bot's
    /// `SVF_BOT` mark and builds the harness tick's guest
    /// hashes outside any game call, where C read `gvm`
    /// directly. The scripted fake answers with its guest
    /// bytes; a game with no guest answers `None` and those
    /// marks and hashes are skipped, as they are before spawn.
    fn guest_mut(&mut self) -> Option<&mut dyn GuestAccess> {
        None
    }
    fn code_length(&self) -> i32 {
        0
    }

    /// Loads the game module from its image bytes
    /// (`VM_Create("qagame", ...)`, sv_game.c:951; the
    /// host reads `vm/qagame.qvm` through the fs service
    /// after the FS restart request). Failure is
    /// `Fault::Fatal` with C's text (`VM_Create on game
    /// failed`, sv_game.c:953). The default is the
    /// scripted fake's no-op success; the real QVM
    /// overrides it (M3.10 fill).
    fn load(&mut self, _image: &[u8]) -> Result<(), Fault> {
        Ok(())
    }

    /// Restarts the loaded module in place
    /// (`VM_Restart(gvm, qtrue)`, sv_game.c:920).
    /// Failure is `Fault::Fatal` (`VM_Restart on game
    /// failed`, sv_game.c:923). The image is the one
    /// `load` kept, as C re-reads the same module file;
    /// a changed allocation size refuses, as
    /// `VM_Restart` refuses it.
    fn restart(&mut self) -> Result<(), Fault> {
        Ok(())
    }

    /// Frees the module (`VM_Free`, sv_game.c:874);
    /// unloading with nothing loaded is a no-op, as
    /// `SV_ShutdownGameProgs` returns early on no `gvm`.
    fn unload(&mut self) {}
}

/// A typed host that answers nothing, for test sinks that
/// drive the QVM guest face only. A native module driven
/// through it sees an empty world: no files, no cvars, a
/// clear trace. Product dispatch implements the real
/// host over the server domain.
#[derive(Default)]
pub struct NullGameHost;

impl game_api::LegacyBotlib for NullGameHost {}

impl game_api::GameHost for NullGameHost {
    fn print(&mut self, _message: &str) {}
    fn milliseconds(&mut self) -> i32 {
        0
    }
    fn cvar_register(&mut self, _name: &str, default: &str, _flags: u32) -> sdk_types::CvarValue {
        sdk_types::CvarValue {
            value: 0.0,
            integer: 0,
            string: alloc::string::String::from(default),
        }
    }
    fn cvar_update(&mut self, _name: &str) -> sdk_types::CvarValue {
        sdk_types::CvarValue::default()
    }
    fn cvar_set(&mut self, _name: &str, _value: &str) {}
    fn configstring(&mut self, _index: usize) -> alloc::string::String {
        alloc::string::String::new()
    }
    fn set_configstring(&mut self, _index: usize, _value: &str) {}
    fn userinfo(&mut self, _seat: sdk_types::Seat) -> alloc::string::String {
        alloc::string::String::new()
    }
    fn set_userinfo(&mut self, _seat: sdk_types::Seat, _value: &str) {}
    fn send_console_command(&mut self, _command: &str) {}
    fn send_server_command(
        &mut self,
        _seat: Option<sdk_types::Seat>,
        _command: &str,
    ) -> Result<game_api::GameStep, sdk_types::ModuleFault> {
        Ok(sdk_types::HostStep::Done(()))
    }
    fn drop_client(
        &mut self,
        _seat: sdk_types::Seat,
        _reason: &str,
    ) -> Result<game_api::GameStep, sdk_types::ModuleFault> {
        Ok(sdk_types::HostStep::Done(()))
    }
    fn link_entity(&mut self, _world: &mut dyn game_api::WorldEntities, _number: usize) {}
    fn unlink_entity(&mut self, _world: &mut dyn game_api::WorldEntities, _number: usize) {}
    fn entities_in_box(
        &mut self,
        _world: &dyn game_api::WorldEntities,
        _mins: sdk_types::Vec3,
        _maxs: sdk_types::Vec3,
        _list: &mut [i32],
    ) -> usize {
        0
    }
    fn trace(
        &mut self,
        _world: &dyn game_api::WorldEntities,
        _start: sdk_types::Vec3,
        _mins: sdk_types::Vec3,
        _maxs: sdk_types::Vec3,
        end: sdk_types::Vec3,
        _pass_entity: i32,
        _content_mask: i32,
    ) -> sdk_types::Trace {
        sdk_types::Trace {
            end,
            ..sdk_types::Trace::default()
        }
    }
    fn trace_hits(
        &mut self,
        _world: &dyn game_api::WorldEntities,
        _query: &sdk_types::TraceQuery,
        out: &mut sdk_types::HitList,
    ) {
        out.clear();
    }
    fn point_contents(
        &mut self,
        _world: &dyn game_api::WorldEntities,
        _point: sdk_types::Vec3,
        _pass_entity: i32,
    ) -> i32 {
        0
    }
    fn in_pvs(&mut self, _eye: sdk_types::Vec3, _target: sdk_types::Vec3) -> bool {
        true
    }
    fn set_brush_model(
        &mut self,
        _world: &mut dyn game_api::WorldEntities,
        _number: usize,
        _name: &str,
    ) {
    }
    fn user_cmd(&mut self, _seat: sdk_types::Seat) -> Option<sdk_types::UserCmd> {
        None
    }
    fn read_file(&mut self, _name: &str) -> Option<Vec<u8>> {
        None
    }
    fn argv(&mut self) -> Vec<alloc::string::String> {
        Vec::new()
    }
    fn resume(
        &mut self,
        _call: game_api::GameCall,
        _answer: game_api::GameAnswer,
    ) -> Result<game_api::GameStep, sdk_types::ModuleFault> {
        Ok(sdk_types::HostStep::Done(()))
    }
}
