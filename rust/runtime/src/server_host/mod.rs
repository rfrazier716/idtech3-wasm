//! The server host composition root (M3 cutover): owns the domain
//! state ([`server::Server`]), the game module, and the engine
//! services, and will own frame order, trap routing, the spawn/packet
//! state machine, and operator commands as console commands.
//!
//! This is the M3.1 skeleton: the shapes are binding, the bodies are
//! `todo!()` naming their owning slices (M3.2-M3.10), and nothing is
//! wired to the product. Design: `docs/architecture.md`, Server host.

mod engine;
mod game;

use alloc::string::String;
use alloc::vec::Vec;

use server::lobby::{Connect, Line};
use server::{
    ConnectFacts, ConnectOutcome, ConnectStep, DropStep, GameVerdict, Peer, Posted, SeatEffect,
    SeatState, Server, Stream, UserinfoFacts, UserinfoOutcome,
};

use crate::output::Fault;

pub use engine::{Address, AddressKind, Engine, FileHandle, PakChecksums};
pub use game::{Game, GameAnswer, GameCall, Trap, TrapAnswer, TrapSink};

/// How a seat operation settled at the host: the seat it concerned
/// (when one was chosen), the step for the shim (a fatal local
/// connect comes back as `RaiseFatal`), and the console lines the
/// operation printed, in order. Send and outbox effects are
/// performed by the host as they arise, interleaved with game calls
/// in C's order; console lines are returned because printing them
/// is the caller's console, not an engine service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeatOutcome {
    pub seat: Option<usize>,
    pub step: Step,
    pub console: Vec<Line>,
}

/// Where a command's output is redirected (`redirect_t`): nowhere, to
/// a seat's console, or back to the packet's sender (rcon).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redirect {
    None,
    Client(usize),
    Packet(Address),
}

/// A C operation that may raise, or that re-enters the server at the
/// top level. The state machine returns it as a request and no Rust
/// frame is live while the shim performs it; the shim then calls
/// [`ServerHost::resume`] with the result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineRequest {
    /// `CL_MapLoading`: may drop to menu.
    ClientMapLoading,
    /// `FS_Restart` / `FS_ConditionalRestart`.
    FsRestart,
    /// `CM_LoadMap`: raises on a bad map.
    CmLoadMap,
    /// `Hunk_Clear`: frees under live pointers.
    HunkClear,
    /// Rcon / operator command execution under a redirect.
    RunCommand { redirect: Redirect },
    /// `Com_Error(ERR_DROP)` after Rust has unwound.
    RaiseDrop(String),
    /// `Com_Error(ERR_FATAL)` after Rust has unwound.
    RaiseFatal(String),
}

/// How far a host entry got: finished, or stopped at a request for
/// the shim to perform. The shim loops on `Request` until `Done`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Done,
    Request(EngineRequest),
}

/// What the shim reports back after performing an [`EngineRequest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResumeResult {
    Completed,
    /// The request failed in a way the state machine must hear about
    /// as a value rather than a raise, with the reason text.
    Failed(Vec<u8>),
}

/// Trap dispatch while a game call is suspended: records every trap
/// so order and arguments are assertable, and answers zero until
/// M3.7/M3.8 implement the trap surface. Holds split borrows of the
/// host's fields, never the game itself.
struct Dispatch<'a, E: Engine> {
    #[allow(dead_code)]
    server: &'a mut Server,
    #[allow(dead_code)]
    engine: &'a mut E,
    traps: &'a mut Vec<Trap>,
}

impl<E: Engine> TrapSink for Dispatch<'_, E> {
    fn dispatch(&mut self, trap: Trap) -> Result<TrapAnswer, Fault> {
        self.traps.push(trap);
        Ok(TrapAnswer { value: 0 })
    }
}

/// The composition root. Fields are separate so borrows split across
/// a game call: the game is borrowed while [`Dispatch`] holds the
/// server, the engine, and the trap log.
pub struct ServerHost<E: Engine, G: Game> {
    server: Server,
    engine: E,
    game: G,
    /// Every trap dispatched since construction, in order. The dry
    /// run asserts on this; the harness observer (M3.7) is the
    /// product's version of the same record.
    traps: Vec<Trap>,
    /// When the next master heartbeat is due (`svs.nextHeartbeatTime`);
    /// seat lifecycle effects arm it (M3.2), the frame sends it
    /// (M3.6), spawn initializes it (M3.10).
    next_heartbeat: i32,
}

impl<E: Engine, G: Game> ServerHost<E, G> {
    pub fn new(engine: E, game: G) -> Self {
        ServerHost {
            server: Server::new(),
            engine,
            game,
            traps: Vec::new(),
            next_heartbeat: 0,
        }
    }

    pub fn server(&self) -> &Server {
        &self.server
    }

    pub fn server_mut(&mut self) -> &mut Server {
        &mut self.server
    }

    pub fn engine(&self) -> &E {
        &self.engine
    }

    pub fn engine_mut(&mut self) -> &mut E {
        &mut self.engine
    }

    pub fn game(&self) -> &G {
        &self.game
    }

    pub fn game_mut(&mut self) -> &mut G {
        &mut self.game
    }

    /// Traps dispatched so far, in order.
    pub fn traps(&self) -> &[Trap] {
        &self.traps
    }

    /// Enters the game module. Nested calls from trap dispatch (a
    /// trap dropping a client) land with the QVM activation machinery
    /// in M3.7; the split-field borrow shape they need is this one.
    pub fn call_game(&mut self, call: GameCall) -> Result<GameAnswer, Fault> {
        let ServerHost {
            server,
            engine,
            game,
            traps,
            next_heartbeat: _,
        } = self;
        let mut dispatch = Dispatch {
            server,
            engine,
            traps,
        };
        game.call(&mut dispatch, call)
    }

    /// When the next master heartbeat is due.
    pub fn next_heartbeat(&self) -> i32 {
        self.next_heartbeat
    }

    // Seat lifecycle orchestration (M3.2 scaffold): the domain runs
    // to each game consultation, this host makes the call naming the
    // seat by index (no reference held across it), performs effects
    // in C's order, and settles. A `Fault` from the game (G_ERROR)
    // propagates for the entry to raise after unwinding.

    /// Connects a client the lobby let in: seat choice, the
    /// only-bots eviction drop when it arises, `GAME_CLIENT_CONNECT`
    /// (first time, not a bot), and settling, including the
    /// overlong-userinfo drop-then-finish path. `now` is `svs.time`.
    pub fn connect_client(
        &mut self,
        from: Peer,
        connect: Connect,
        now: i32,
        facts: &ConnectFacts<'_>,
    ) -> Result<SeatOutcome, Fault> {
        let mut console = Vec::new();
        loop {
            match self.server.begin_connect(from, connect.clone(), now, facts) {
                ConnectStep::Refused { effects } => {
                    self.perform(effects, &mut console);
                    return Ok(SeatOutcome {
                        seat: None,
                        step: Step::Done,
                        console,
                    });
                }
                ConnectStep::FatalLocal { message } => {
                    return Ok(SeatOutcome {
                        seat: None,
                        step: Step::Request(EngineRequest::RaiseFatal(
                            String::from_utf8_lossy(&message).into_owned(),
                        )),
                        console,
                    });
                }
                ConnectStep::EvictBot { seat } => {
                    let outcome = self.drop_client(seat, b"only bots on server")?;
                    console.extend(outcome.console);
                }
                ConnectStep::AskGame { seat, reconnect } => {
                    if reconnect {
                        // `Com_Printf("%s:reconnect\n", ...)`
                        // (sv_client.c:595); the address spelling
                        // the host supplied is the one available.
                        let mut text = facts.userinfo.address_text.to_vec();
                        text.extend_from_slice(b":reconnect\n");
                        console.push(Line {
                            developer: false,
                            text,
                        });
                    }
                    let answer = self.call_game(GameCall::ClientConnect {
                        seat,
                        first_time: true,
                        is_bot: false,
                    })?;
                    let verdict = match answer {
                        GameAnswer::Done => GameVerdict::Accepted,
                        GameAnswer::Refused(reason) => GameVerdict::Refused(reason),
                    };
                    match self
                        .server
                        .settle_connect(seat, verdict, now, &facts.userinfo)
                    {
                        ConnectOutcome::Refused { effects, .. }
                        | ConnectOutcome::Connected { effects, .. } => {
                            self.perform(effects, &mut console);
                        }
                        ConnectOutcome::DropThenFinish {
                            reason, effects, ..
                        } => {
                            self.perform(effects, &mut console);
                            let outcome = self.drop_client(seat, &reason)?;
                            console.extend(outcome.console);
                            let effects = self.server.finish_connect_after_drop(seat, now);
                            self.perform(effects, &mut console);
                        }
                    }
                    return Ok(SeatOutcome {
                        seat: Some(seat),
                        step: Step::Done,
                        console,
                    });
                }
            }
        }
    }

    /// Drops a seat with `reason`: effects before the game call,
    /// `GAME_CLIENT_DISCONNECT`, then finishing effects. Dropping a
    /// zombie is a no-op outcome.
    pub fn drop_client(&mut self, seat: usize, reason: &[u8]) -> Result<SeatOutcome, Fault> {
        let mut console = Vec::new();
        match self.server.begin_drop(seat, reason) {
            DropStep::AlreadyZombie => Ok(SeatOutcome {
                seat: Some(seat),
                step: Step::Done,
                console,
            }),
            DropStep::AskGame { effects, .. } => {
                // The broadcast print precedes the game call, as in
                // C (sv_client.c:817).
                self.perform(effects, &mut console);
                self.call_game(GameCall::ClientDisconnect { seat })?;
                let effects = self.server.finish_drop(seat, reason);
                self.perform(effects, &mut console);
                Ok(SeatOutcome {
                    seat: Some(seat),
                    step: Step::Done,
                    console,
                })
            }
        }
    }

    /// Enters a primed seat into the world, then calls
    /// `GAME_CLIENT_BEGIN`.
    pub fn enter_world(&mut self, seat: usize, cmd: Option<&[u8]>) -> Result<SeatOutcome, Fault> {
        let mut console = Vec::new();
        let effects = self.server.enter_world(seat, cmd);
        self.perform(effects, &mut console);
        self.call_game(GameCall::ClientBegin { seat })?;
        Ok(SeatOutcome {
            seat: Some(seat),
            step: Step::Done,
            console,
        })
    }

    /// Replaces a seat's userinfo, drops it first if the read says
    /// so, and calls `GAME_CLIENT_USERINFO_CHANGED` either way, as
    /// C does (sv_client.c:1885).
    pub fn update_userinfo(
        &mut self,
        seat: usize,
        userinfo: &[u8],
        facts: &UserinfoFacts<'_>,
    ) -> Result<SeatOutcome, Fault> {
        let mut console = Vec::new();
        match self.server.update_userinfo(seat, userinfo, facts) {
            UserinfoOutcome::Updated { effects } => self.perform(effects, &mut console),
            UserinfoOutcome::Drop { reason, effects } => {
                self.perform(effects, &mut console);
                let outcome = self.drop_client(seat, &reason)?;
                console.extend(outcome.console);
            }
        }
        self.call_game(GameCall::ClientUserinfoChanged { seat })?;
        Ok(SeatOutcome {
            seat: Some(seat),
            step: Step::Done,
            console,
        })
    }

    /// Performs domain effects in C's order. Console lines are
    /// collected for the outcome; sends and outbox posts happen as
    /// they arise. Effects whose service lands in a later slice
    /// (download close M3.5, netchan queue M3.4, configstring
    /// resend M3.4, bot guest marks M3.7) are named no-ops until
    /// then; the domain state they concern is already settled.
    fn perform(&mut self, effects: Vec<SeatEffect>, console: &mut Vec<Line>) {
        for effect in effects {
            match effect {
                SeatEffect::Console(line) => console.push(line),
                SeatEffect::Reply { to, payload } => {
                    self.engine.send_packet(&address_of(to), &payload);
                }
                SeatEffect::Broadcast(command) => {
                    for seat in 0..self.server.seats().len() {
                        self.post(seat, &command);
                    }
                }
                SeatEffect::ToSeat { seat, command } => self.post(seat, &command),
                SeatEffect::Heartbeat => {
                    // `SV_Heartbeat_f` only arms the clock
                    // (sv_ccmds.c:2004); the frame sends it (M3.6).
                    self.next_heartbeat = -9999999;
                }
                SeatEffect::CloseDownload { .. }
                | SeatEffect::FreeNetchanQueue { .. }
                | SeatEffect::ClearUserinfo { .. }
                | SeatEffect::ResendConfigstrings { .. }
                | SeatEffect::BotFree { .. } => {}
            }
        }
    }

    /// Posts one reliable command to a seat through the outbox,
    /// moving its sequence as `SV_AddServerCommand` does. The
    /// overflow drop is M3.4's sequencing surface; the sequence
    /// still moves here so the disconnect that follows is kept.
    fn post(&mut self, seat: usize, command: &[u8]) {
        let stream = {
            let slot = &self.server.seats()[seat];
            Stream {
                primed: slot.state >= SeatState::Primed,
                sequence: slot.reliable.sequence,
                acknowledged: slot.reliable.acknowledge,
                gamestate_lost: slot.reliable.gamestate_message == -1,
            }
        };
        let posted = self.server.outbox_mut().post(seat, stream, command);
        if let Posted::Kept(sequence) | Posted::Overflow(sequence) | Posted::Lost(sequence) = posted
        {
            self.server.seats_mut()[seat].reliable.sequence = sequence;
        }
    }

    // Host entries: the shapes `binder/src/server_host.rs` will call
    // from M3.11. Bodies name their owning slices.

    /// `SV_Init` (M3.10).
    pub fn init(&mut self) -> Step {
        todo!("M3.10: spawn and lifecycle state machine")
    }

    /// `SV_Shutdown` (M3.10).
    pub fn shutdown(&mut self) -> Step {
        todo!("M3.10: spawn and lifecycle state machine")
    }

    /// `SV_Frame` (M3.6 frame body, M3.10 sequencing).
    pub fn frame(&mut self, _msec: i32) -> Step {
        todo!("M3.6: snapshots, rate, schedule, liveness, the frame body")
    }

    /// `SV_FrameMsec` (M3.6).
    pub fn frame_msec(&self) -> i32 {
        todo!("M3.6: schedule owns the frame interval")
    }

    /// `SV_PacketEvent` (M3.4 intake; connectionless routing already
    /// lives in the lobby).
    pub fn packet_event(&mut self, _from: &Address, _packet: &[u8]) -> Step {
        todo!("M3.4: client intake")
    }

    /// `SV_SendQueuedPackets`: drains the packet-delay queue. The
    /// queue lives on the C side of `NET_SendPacket` today, so what
    /// this entry asks the engine for is an M3.4/M3.11 decision; the
    /// shape is fixed here, the body is not improvised.
    pub fn send_queued(&mut self) {
        todo!("M3.4/M3.11: packet-delay queue ownership")
    }

    /// `SV_GameCommand`: a console command forwarded to the game
    /// (M3.7 trap/command surface, M3.9 operator commands).
    pub fn game_command(&mut self, _command: &[u8]) -> Step {
        todo!("M3.7: game VM ownership and trap dispatch core")
    }

    /// `SV_ShutdownGameProgs` (M3.10).
    pub fn shutdown_game_progs(&mut self) -> Step {
        todo!("M3.10: spawn and lifecycle state machine")
    }

    /// Continues the state machine after the shim performed an
    /// [`EngineRequest`] (M3.10 owns the sequences).
    pub fn resume(&mut self, _result: ResumeResult) -> Step {
        todo!("M3.10: spawn and lifecycle state machine")
    }
}

/// A lobby peer as an engine address. Peer kinds are the engine's
/// numbers (challenges::kind); anything else is not a sendable
/// address and reads as loopback, which the send path handles in C.
fn address_of(peer: Peer) -> Address {
    let kind = match peer.kind {
        server::peer_kind::IP => AddressKind::Ip,
        server::peer_kind::IP6 => AddressKind::Ip6,
        _ => AddressKind::Loopback,
    };
    Address {
        kind,
        bytes: peer.address,
        port: peer.port,
        scope: peer.scope,
    }
}
