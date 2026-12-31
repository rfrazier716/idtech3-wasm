//! [`ClientHost`]: the typed client host in core. It owns the one
//! application-lifetime `Box<dyn ClientGame>`, the shell/loading/
//! session phase machine, the host-stepped loading steps, the
//! host console fallback, and the client mechanism (transport
//! intake, frame order, screen order) that drives the game only
//! through `contracts::ClientGame`. S3 fill (#199): the mechanism
//! moved here from the legacy `runtime::ClientHost` leg, which is
//! deleted; frame order against transport/renderer/audio is the
//! order that leg ran, unchanged.
//!
//! Entry-point outcomes (effects, requests, cinematic legs) the
//! adapter queues on [`ClientState`] drain into the [`HostStep`]
//! the calling host method returns, so the app settles them in
//! the same order it settled the legacy leg's steps. Commands a
//! module queues run after the entry point returns (they ride
//! the step as `RunCommand` requests); no capability call
//! re-enters the module. Nested screen refresh and `EXEC_NOW`
//! stay inside the adapter's legacy set.

use alloc::boxed::Box;
use alloc::vec::Vec;

use client::{
    BrowserEntry, BrowserList, ClientCore, Effect, Effects, InputAction, LifecycleCall, PakFacts,
    RedirectTarget, ScreenCall, SessionState, Step, UserCmd,
};
use contracts::{
    ClientCtx, ClientGame, ClientQuery, GameFault, KeyEvent, Menu, PointerEvent, SessionBeginInfo,
    SessionCtx, SessionEndInfo, SessionEndReason, SessionFrame, ShellCtx, ShellFrame, ShellOutcome,
    ShellRequest, StereoEye,
};
use netcode::transport::{EndpointFacts, EndpointId, Inbound, SendOutcome, Transport};

use super::loading::LoadingState;
use super::services::{
    FrameArgs, HostAction, HostStep, InputService, Request, Resume, RetainedServices,
};
use super::state::ClientState;
use crate::Composition;
use crate::output::Fault;

/// Which phase the client is in. Snapshot access exists only in
/// `Session`, stated again in the context types the game sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientPhase {
    /// No client game registered (or not yet built): the host
    /// console fallback answers.
    NoGame,
    /// Shell: menus, settings, browsing.
    Shell,
    /// Host-stepped loading between shell and session.
    Loading,
    /// In session: snapshots, prediction, scene and HUD.
    Session,
    /// The game faulted fatally and was dropped: host console
    /// fallback until a new game is built.
    Faulted,
}

/// Who answered a console command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleOutcome {
    /// The host fallback answered (no game, or after a fault).
    /// Host behavior, not a third game slot.
    HostFallback,
    /// The game claimed it.
    GameClaimed,
    /// Nobody claimed it.
    Unclaimed,
}

/// Which module a console command routes to, staged on the state
/// for the adapter (native games ignore it): the host command
/// table decides cgame vs ui in stock order, as it did when it
/// called the two guests directly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConsoleRoute {
    #[default]
    Auto,
    Session,
    Shell,
}

pub struct ClientHost {
    composition: Composition,
    game: Option<Box<dyn ClientGame>>,
    phase: ClientPhase,
    loading: Option<LoadingState>,
    /// Loading entered from core session state (packet legs)
    /// rather than explicit : only core-driven
    /// loading syncs back out when the core leaves it.
    loading_from_core: bool,
    pub state: ClientState,
}

impl ClientHost {
    pub fn new(
        composition: Composition,
        core: ClientCore,
        transport: Box<dyn Transport>,
        services: Box<dyn RetainedServices>,
        input: Box<dyn InputService>,
    ) -> Self {
        ClientHost {
            composition,
            game: None,
            phase: ClientPhase::NoGame,
            loading: None,
            loading_from_core: false,
            state: ClientState::new(core, transport, services, input),
        }
    }

    pub fn phase(&self) -> ClientPhase {
        self.phase
    }

    pub fn game_loaded(&self) -> bool {
        self.game.is_some()
    }

    pub fn state(&self) -> &ClientState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut ClientState {
        &mut self.state
    }

    /// Builds the one application-lifetime game from the
    /// registered constructor and runs `init` in the shell phase.
    /// With no client registered the host stays in the console
    /// fallback (`NoGame`).
    ///
    /// Idempotent: with a game already built it does nothing, so
    /// the one application-lifetime game is never rebuilt by a
    /// later leg (the shell leg after a session began first, a
    /// renderer reopen). A game that faulted fatally is gone, and
    /// a later build constructs its replacement.
    pub fn build_game(&mut self) -> Result<HostStep, Fault> {
        if self.game.is_some() {
            return Ok(HostStep::default());
        }
        let Some(constructor) = self.composition.client else {
            self.phase = ClientPhase::NoGame;
            return Ok(HostStep::default());
        };
        let mut game = constructor();
        let result = game.init(&mut ShellCtx::new(&mut self.state));
        match result {
            Ok(()) => {
                self.game = Some(game);
                if self.phase == ClientPhase::NoGame || self.phase == ClientPhase::Faulted {
                    self.phase = ClientPhase::Shell;
                }
                Ok(self.drain_step(Vec::new()))
            }
            Err(fault) => {
                self.phase = ClientPhase::Faulted;
                Err(Self::fault(fault))
            }
        }
    }

    /// Installs a scripted game directly (harness drivers, the
    /// `ServerHost::build_game_with` shape): runs `init` and
    /// keeps the game as the application-lifetime client.
    pub fn build_game_with(&mut self, mut game: Box<dyn ClientGame>) -> Result<HostStep, Fault> {
        let result = game.init(&mut ShellCtx::new(&mut self.state));
        match result {
            Ok(()) => {
                self.game = Some(game);
                if self.phase == ClientPhase::NoGame || self.phase == ClientPhase::Faulted {
                    self.phase = ClientPhase::Shell;
                }
                Ok(self.drain_step(Vec::new()))
            }
            Err(fault) => {
                self.phase = ClientPhase::Faulted;
                Err(Self::fault(fault))
            }
        }
    }

    /// The renderer was replaced (a map load's renderer reopen,
    /// `vid_restart`): the game re-registers its assets through
    /// [`ClientGame::renderer_restarted`]. The game is not rebuilt
    /// and the phase does not change; with no game built this does
    /// nothing. A fatal fault drops the game to the console
    /// fallback, as from any entry point.
    pub fn renderer_restarted(&mut self) -> Result<HostStep, Fault> {
        let Some(game) = self.game.as_mut() else {
            return Ok(HostStep::default());
        };
        let result = game.renderer_restarted(&mut ShellCtx::new(&mut self.state));
        self.entry_step(result)
    }

    /// The composed game's name, for host logs only.
    pub fn game_name(&self) -> &'static str {
        self.composition.name
    }

    /// Shuts the game down and drops it (the final shutdown).
    pub fn shutdown_game(&mut self) -> Result<HostStep, Fault> {
        let Some(mut game) = self.game.take() else {
            self.phase = ClientPhase::NoGame;
            return Ok(HostStep::default());
        };
        let result = game.shutdown(&mut ShellCtx::new(&mut self.state));
        self.phase = ClientPhase::NoGame;
        self.loading = None;
        match result {
            Ok(()) => Ok(self.drain_step(Vec::new())),
            Err(fault) => Err(Self::fault(fault)),
        }
    }

    /// Scaffold-shaped shutdown: `shutdown_game` as a fault value.
    pub fn shutdown(&mut self) -> Result<(), GameFault> {
        self.shutdown_game().map(|_| ()).map_err(Self::game_fault)
    }

    /// One shell frame. During loading the frame carries the
    /// loading progress; the host advances loading steps between
    /// frames, never inside the call. With no game built the
    /// console fallback draws nothing and answers not-fullscreen.
    pub fn shell_frame(&mut self, time_ms: i32) -> Result<ShellOutcome, GameFault> {
        if self.game.is_none() {
            return Ok(ShellOutcome::default());
        }
        if !matches!(
            self.phase,
            ClientPhase::Shell | ClientPhase::Loading | ClientPhase::Session
        ) {
            return Err(self.phase_fault("shell frame"));
        }
        // The loading machine tracks the core session state; the
        // shell draws progress between the host's steps.
        self.sync_loading();
        let frame = ShellFrame {
            time_ms,
            loading: self.loading.as_ref().map(|l| l.progress()),
        };
        let game = self.game.as_mut().expect("checked");
        let result = game.shell_frame(&mut ShellCtx::new(&mut self.state), frame);
        self.settle(result)
    }

    /// Shell frame as a step for the app settlement path.
    pub fn shell_frame_step(&mut self, time_ms: i32) -> Result<HostStep, Fault> {
        self.shell_frame(time_ms).map_err(Self::fault)?;
        Ok(self.drain_step(Vec::new()))
    }

    /// Starts host-stepped loading from the shell.
    pub fn begin_loading(&mut self) -> Result<(), GameFault> {
        if self.phase != ClientPhase::Shell {
            return Err(self.phase_fault("begin loading"));
        }
        self.loading = Some(LoadingState::new());
        self.loading_from_core = false;
        self.phase = ClientPhase::Loading;
        Ok(())
    }

    /// Advances one loading step. The mechanism work (connect,
    /// gamestate, assets) happens in the packet/frame legs
    /// between shell frames; this advances the named machine the
    /// shell reads progress from.
    pub fn advance_loading(&mut self) -> Result<bool, GameFault> {
        if self.phase != ClientPhase::Loading {
            return Err(self.phase_fault("advance loading"));
        }
        let loading = self.loading.as_mut().expect("loading phase holds state");
        loading.advance();
        Ok(loading.done())
    }

    fn sync_loading(&mut self) {
        // Loading follows the core session state the packet legs
        // drive: connecting/challenging, loading, primed.
        let stage = match self.state.core.state {
            SessionState::Connecting | SessionState::Challenging => {
                Some(contracts::LoadingStage::Connecting)
            }
            SessionState::Connected | SessionState::Loading => {
                Some(contracts::LoadingStage::Loading)
            }
            SessionState::Primed => Some(contracts::LoadingStage::Primed),
            _ => None,
        };
        match stage {
            Some(stage) => {
                if self.phase == ClientPhase::Shell {
                    self.phase = ClientPhase::Loading;
                    self.loading_from_core = true;
                }
                if self.phase == ClientPhase::Loading {
                    self.loading = Some(LoadingState::at(stage));
                }
            }
            None => {
                if self.phase == ClientPhase::Loading && self.loading_from_core {
                    self.loading = None;
                    self.phase = if self.state.core.state == SessionState::Active {
                        ClientPhase::Session
                    } else {
                        ClientPhase::Shell
                    };
                }
            }
        }
    }

    /// Begins the session from mechanism state (the
    /// `CL_InitCGame` leg): derives the session info from the
    /// core, drives `session_begin`, and returns the step the
    /// app settles (pure checksums and packet writes ride the
    /// effects, in stock order). Builds the game first when the
    /// app has not (a session can start before the shell leg
    /// runs; the adapter's init tolerates a missing shell
    /// module and the shell leg restarts it when packs land).
    pub fn begin_session(&mut self) -> Result<HostStep, Fault> {
        if self.game.is_none() {
            self.build_game()?;
        }
        let info = SessionBeginInfo {
            server_message_num: self.state.core.server_message_sequence,
            last_executed_server_command: self.state.core.last_executed_server_command,
            client_num: self.state.core.client_num,
            demo_playing: self.state.core.demo_playing,
        };
        self.session_begin(info).map_err(Self::fault)?;
        Ok(self.drain_step(Vec::new()))
    }

    /// Scaffold-shaped session begin with explicit info.
    pub fn session_begin(&mut self, info: SessionBeginInfo) -> Result<(), GameFault> {
        if self.game.is_none() {
            return Err(self.phase_fault("session begin"));
        }
        self.loading = None;
        // The core session legs are mechanism, not game policy:
        // CL_InitCGame puts the core in Loading before the game
        // initializes and Primed after (cl_cgame.c:808), which is
        // what lets usercmds flow and the seat enter the world.
        // The QVM adapter repeats these inside its session_begin
        // around CG_INIT, so its order is unchanged; a native
        // game cannot reach the core and relies on the host.
        // S4 (#203) wired this; without it the native proof sat
        // in Loading forever.
        self.state.core.begin_cgame_init();
        let game = self.game.as_mut().expect("checked");
        let result = game.session_begin(&mut SessionCtx::new(&mut self.state), info);
        match result {
            Ok(()) => {
                self.state.core.finish_cgame_init();
                self.phase = ClientPhase::Session;
                Ok(())
            }
            Err(fault) => Err(self.faulted(fault)),
        }
    }

    pub fn session_frame(&mut self, frame: SessionFrame) -> Result<(), GameFault> {
        if self.phase != ClientPhase::Session {
            return Err(self.phase_fault("session frame"));
        }
        let Some(game) = self.game.as_mut() else {
            return Err(self.phase_fault("session frame"));
        };
        let result = game.session_frame(&mut SessionCtx::new(&mut self.state), frame);
        self.settle(result)
    }

    /// Session draw as a step (the `CL_CGameRendering` leg).
    pub fn draw_session(&mut self, stereo: StereoEye) -> Result<HostStep, Fault> {
        let frame = SessionFrame {
            server_time_ms: self.state.core.server_time_ms,
            stereo,
            demo_playing: self.state.core.demo_playing,
        };
        self.draw_session_frame(frame)
    }

    fn draw_session_frame(&mut self, frame: SessionFrame) -> Result<HostStep, Fault> {
        let Some(game) = self.game.as_mut() else {
            // No game to draw the session: a phase fault in the
            // host's own words (a QVM adapter with no cgame module
            // answers its stock "VM_Create on cgame failed" itself).
            return Err(Self::fault(self.phase_fault("session draw")));
        };
        let result = game.session_frame(&mut SessionCtx::new(&mut self.state), frame);
        match result {
            Ok(()) => Ok(self.drain_step(Vec::new())),
            Err(fault) => {
                // Mechanism faults surface to app settlement as
                // they did from the legacy leg; the phase machine
                // moves only on explicit transitions, except a
                // fatal fault drops the game to the fallback.
                if matches!(fault, GameFault::Fatal(_)) {
                    self.game = None;
                    self.phase = ClientPhase::Faulted;
                }
                Err(Self::fault(fault))
            }
        }
    }

    /// Ends the session: the game discards session-only state,
    /// shell state is preserved on both sides.
    pub fn end_session(&mut self, reason: SessionEndReason) -> Result<HostStep, Fault> {
        self.session_end(reason).map_err(Self::fault)?;
        Ok(self.drain_step(Vec::new()))
    }

    pub fn session_end(&mut self, reason: SessionEndReason) -> Result<(), GameFault> {
        if self.phase != ClientPhase::Session {
            return Err(self.phase_fault("session end"));
        }
        let Some(game) = self.game.as_mut() else {
            return Err(self.phase_fault("session end"));
        };
        let result = game.session_end(
            &mut ShellCtx::new(&mut self.state),
            SessionEndInfo { reason },
        );
        self.state.clear_session();
        match result {
            Ok(()) => {
                self.phase = ClientPhase::Shell;
                Ok(())
            }
            Err(fault) => Err(self.faulted(fault)),
        }
    }

    pub fn key_event(&mut self, event: KeyEvent) -> Result<HostStep, Fault> {
        let Some(game) = self.game.as_mut() else {
            return Ok(HostStep::default());
        };
        let result = game.key_event(&mut ClientCtx::new(&mut self.state), event);
        self.entry_step(result)
    }

    pub fn pointer_event(&mut self, event: PointerEvent) -> Result<HostStep, Fault> {
        let Some(game) = self.game.as_mut() else {
            return Ok(HostStep::default());
        };
        let result = game.pointer_event(&mut ClientCtx::new(&mut self.state), event);
        self.entry_step(result)
    }

    /// Host asks the shell to show a menu (`UI_SET_ACTIVE_MENU`).
    pub fn shell_request(&mut self, request: ShellRequest) -> Result<HostStep, Fault> {
        let Some(game) = self.game.as_mut() else {
            return Ok(HostStep::default());
        };
        let result = game.shell_request(&mut ShellCtx::new(&mut self.state), request);
        self.entry_step(result)
    }

    pub fn set_active_menu(&mut self, menu: Menu) -> Result<HostStep, Fault> {
        self.shell_request(ShellRequest::SetActiveMenu(menu))
    }

    /// A legacy-shaped query the host needs answered (crosshair
    /// player, last attacker, cgame event handling).
    pub fn query(&mut self, query: ClientQuery) -> Result<(Option<i32>, HostStep), Fault> {
        let Some(game) = self.game.as_mut() else {
            return Ok((None, HostStep::default()));
        };
        let result = game.query(&mut ClientCtx::new(&mut self.state), query);
        match result {
            Ok(value) => Ok((value, self.drain_step(Vec::new()))),
            Err(fault) => Err(Self::fault(fault)),
        }
    }

    /// A console command routed to the session side (cgame
    /// registered commands), as the host command table decides.
    pub fn session_console_command(
        &mut self,
        argv: Vec<Vec<u8>>,
    ) -> Result<(bool, HostStep), Fault> {
        self.console_command_routed(argv, ConsoleRoute::Session)
    }

    /// A console command routed to the shell side (ui console).
    pub fn shell_console_command(&mut self, argv: Vec<Vec<u8>>) -> Result<(bool, HostStep), Fault> {
        self.console_command_routed(argv, ConsoleRoute::Shell)
    }

    fn console_command_routed(
        &mut self,
        argv: Vec<Vec<u8>>,
        route: ConsoleRoute,
    ) -> Result<(bool, HostStep), Fault> {
        if self.game.is_none() {
            return Ok((false, HostStep::default()));
        }
        self.state.console_route = route;
        self.state.set_argv(argv);
        let game = self.game.as_mut().expect("checked");
        let result = game.console_command(&mut ClientCtx::new(&mut self.state));
        self.state.console_route = ConsoleRoute::Auto;
        match result {
            Ok(claimed) => Ok((claimed, self.drain_step(Vec::new()))),
            Err(fault) => Err(Self::fault(fault)),
        }
    }

    /// Scaffold-shaped console command: host fallback with no
    /// game, else the game's claim.
    pub fn console_command(&mut self, argv: Vec<Vec<u8>>) -> Result<ConsoleOutcome, GameFault> {
        if self.game.is_none() {
            return Ok(ConsoleOutcome::HostFallback);
        }
        self.state.set_argv(argv);
        let game = self.game.as_mut().expect("checked");
        let result = game.console_command(&mut ClientCtx::new(&mut self.state));
        match self.settle(result)? {
            true => Ok(ConsoleOutcome::GameClaimed),
            false => Ok(ConsoleOutcome::Unclaimed),
        }
    }

    fn entry_step(&mut self, result: Result<(), GameFault>) -> Result<HostStep, Fault> {
        match result {
            Ok(()) => Ok(self.drain_step(Vec::new())),
            Err(fault) => {
                if matches!(fault, GameFault::Fatal(_)) {
                    self.game = None;
                    self.phase = ClientPhase::Faulted;
                }
                Err(Self::fault(fault))
            }
        }
    }

    /// Drains entry-point outcomes into a step: effects, requests
    /// and actions in queued order. Console text a game queued
    /// rides the requests as appends (run after the entry point
    /// returned); reliable text already joined the core's queue.
    pub fn drain_step(&mut self, mut effects: Vec<Effect>) -> HostStep {
        effects.extend(core::mem::take(&mut self.state.pending_effects));
        let mut requests = core::mem::take(&mut self.state.pending_requests);
        requests.extend(core::mem::take(&mut self.state.requests));
        let actions = core::mem::take(&mut self.state.pending_actions);
        HostStep {
            effects: Effects {
                effects,
                step: Some(Step::Done),
            },
            requests,
            actions,
        }
    }

    /// SCR_UpdateScreen through the typed host: ordered screen
    /// calls, session draw at its field position, retained
    /// UI/console order. The order is the legacy leg's.
    pub fn update_screen(&mut self) -> Result<HostStep, Fault> {
        if self.state.screen_suppressed {
            return Ok(HostStep::default());
        }
        let mut effects = Vec::new();
        if self.state.screen_facts.ui_present && !self.state.defer_host_actions {
            self.state.screen_facts.ui_fullscreen = self.state.services.ui_is_fullscreen();
        }
        let (calls, screen_effects) = self.state.core.update_screen(&self.state.screen_facts);
        effects.extend(screen_effects.effects);
        for call in calls {
            if self.state.defer_host_actions {
                if let ScreenCall::CgameDrawActiveFrame(stereo) = call {
                    self.state.pending_actions.push(HostAction::DrawCgame {
                        stereo,
                        server_time_ms: self.state.core.server_time_ms,
                    });
                } else {
                    self.state.pending_actions.push(HostAction::Screen(
                        call,
                        FrameArgs {
                            now_ms: self.state.core.realtime_ms,
                            server_time_ms: self.state.core.server_time_ms,
                            ..FrameArgs::default()
                        },
                    ));
                }
                continue;
            }
            match call {
                ScreenCall::CgameDrawActiveFrame(stereo) => {
                    let frame = SessionFrame {
                        server_time_ms: self.state.core.server_time_ms,
                        stereo: match stereo {
                            client::StereoFrame::Center => StereoEye::Center,
                            client::StereoFrame::Left => StereoEye::Left,
                            client::StereoFrame::Right => StereoEye::Right,
                        },
                        demo_playing: self.state.core.demo_playing,
                    };
                    let step = self.draw_session_frame(frame)?;
                    effects.extend(step.effects.effects);
                    self.state.pending_requests.extend(step.requests);
                    self.state.pending_actions.extend(step.actions);
                }
                ScreenCall::UiIsFullscreen => {
                    self.state.screen_facts.ui_fullscreen = self.state.services.ui_is_fullscreen();
                    self.state.services.screen_call(
                        call,
                        FrameArgs {
                            now_ms: self.state.core.realtime_ms,
                            ..FrameArgs::default()
                        },
                    );
                }
                other => {
                    self.state.services.screen_call(
                        other,
                        FrameArgs {
                            now_ms: self.state.core.realtime_ms,
                            server_time_ms: self.state.core.server_time_ms,
                            ..FrameArgs::default()
                        },
                    );
                }
            }
        }
        Ok(self.drain_step(effects))
    }

    fn settle<T>(&mut self, result: Result<T, GameFault>) -> Result<T, GameFault> {
        match result {
            Ok(value) => Ok(value),
            Err(fault) => Err(self.faulted(fault)),
        }
    }

    fn faulted(&mut self, fault: GameFault) -> GameFault {
        match fault {
            GameFault::Drop(_) if self.phase == ClientPhase::Session => {
                self.state.clear_session();
                self.phase = ClientPhase::Shell;
            }
            GameFault::Drop(_) => {}
            GameFault::Fatal(_) => {
                self.game = None;
                self.loading = None;
                self.state.clear_session();
                self.phase = ClientPhase::Faulted;
            }
        }
        fault
    }

    fn phase_fault(&self, what: &str) -> GameFault {
        GameFault::Drop(alloc::format!(
            "client host: {what} outside its phase ({:?})",
            self.phase
        ))
    }

    fn fault(fault: GameFault) -> Fault {
        match fault {
            GameFault::Drop(text) => Fault::Drop(text),
            GameFault::Fatal(text) => Fault::Fatal(text),
        }
    }

    fn game_fault(fault: Fault) -> GameFault {
        match fault {
            Fault::Drop(text) => GameFault::Drop(text),
            Fault::Fatal(text) => GameFault::Fatal(text),
        }
    }

    // ---- mechanism (moved from the legacy leg, order kept) ----

    /// Settle core effects through the typed game and
    /// services (the app frame legs compose these).
    pub fn perform(&mut self, effects: Effects) -> HostStep {
        if self.state.defer_host_actions {
            let mut actions = Vec::new();
            let mut after_load = false;
            for effect in &effects.effects {
                if matches!(effect, Effect::LoadLevel { .. }) {
                    after_load = true;
                    actions.push(HostAction::Effect(effect.clone()));
                    continue;
                }
                if after_load && matches!(effect, Effect::Send { .. }) {
                    continue;
                }
                if let Effect::Lifecycle { call } = effect {
                    self.state.lifecycle_transcript.record(|| call.clone());
                    match call {
                        LifecycleCall::LoadMap { mapname } => {
                            actions.push(HostAction::Request(Request::LoadMap {
                                mapname: mapname.clone(),
                            }))
                        }
                        LifecycleCall::LocalServerStart { mapname } => {
                            actions.push(HostAction::Request(Request::LocalServer {
                                start: true,
                                mapname: mapname.clone(),
                            }))
                        }
                        LifecycleCall::LocalServerStop { .. } => {
                            actions.push(HostAction::Request(Request::LocalServer {
                                start: false,
                                mapname: Vec::new(),
                            }))
                        }
                        LifecycleCall::RestartRenderer => {
                            actions.push(HostAction::Request(Request::RestartRenderer))
                        }
                        LifecycleCall::RestartSound => {
                            actions.push(HostAction::Request(Request::RestartSound))
                        }
                        LifecycleCall::RunCommand {
                            command,
                            execute_now,
                        } => actions.push(HostAction::Request(Request::RunCommand {
                            command: command.clone(),
                            redirect: RedirectTarget::None,
                            capture: false,
                            execute_now: *execute_now,
                            insert: false,
                        })),
                        _ => actions.push(HostAction::Effect(effect.clone())),
                    }
                } else {
                    actions.push(HostAction::Effect(effect.clone()));
                }
            }
            return HostStep {
                effects,
                requests: Vec::new(),
                actions,
            };
        }
        let mut requests = Vec::new();
        // C order CL_DownloadsComplete (cl_main.c:2154-2165):
        // InitCGame, then cp, then three writes. Sends after a
        // LoadLevel effect in the same step are those writes;
        // the binder performs them after LoadLevel + fresh cp.
        let mut after_load = false;
        for effect in &effects.effects {
            if matches!(effect, client::Effect::LoadLevel { .. }) {
                after_load = true;
            }
            if let client::Effect::Lifecycle { call } = effect {
                self.state.lifecycle_transcript.record(|| call.clone());
                match call {
                    LifecycleCall::LoadMap { mapname } => requests.push(Request::LoadMap {
                        mapname: mapname.clone(),
                    }),
                    LifecycleCall::LocalServerStart { mapname } => {
                        requests.push(Request::LocalServer {
                            start: true,
                            mapname: mapname.clone(),
                        })
                    }
                    LifecycleCall::LocalServerStop { .. } => requests.push(Request::LocalServer {
                        start: false,
                        mapname: Vec::new(),
                    }),
                    LifecycleCall::RestartRenderer | LifecycleCall::VidRestartPrimitive => {
                        requests.push(Request::RestartRenderer)
                    }
                    LifecycleCall::RestartSound | LifecycleCall::SndShutdownPrimitive => {
                        requests.push(Request::RestartSound)
                    }
                    LifecycleCall::RunCommand {
                        command,
                        execute_now,
                    } => requests.push(Request::RunCommand {
                        command: command.clone(),
                        redirect: RedirectTarget::None,
                        capture: false,
                        execute_now: *execute_now,
                        insert: false,
                    }),
                    _ => {}
                }
                self.state.services.lifecycle_call(
                    call,
                    FrameArgs {
                        now_ms: self.state.core.realtime_ms,
                        ..FrameArgs::default()
                    },
                );
            }
            if let client::Effect::Send { to, bytes } = effect {
                if after_load {
                    continue;
                }
                // Explicit outcomes stay visible to caller through
                // send_datagram; session sends are best-effort
                // datagrams exactly as C NET_OutOfBandPrint.
                let _ = self.state.transport.send(*to, bytes);
            }
        }
        HostStep {
            effects,
            requests,
            actions: Vec::new(),
        }
    }

    /// Host resolution boundary: authorize/MOTD names resolve
    /// through the adapter; failure stays `None` so the domain
    /// prints C's resolving/failure lines and sends nothing.
    fn resolve_services(&mut self) {
        if self.state.core.settings.authorize_facts.is_none() {
            let name = self.state.core.settings.authorize_name.clone();
            self.state.core.settings.authorize_facts = self.state.transport.resolve(&name).ok();
        }
        if self.state.core.settings.motd_facts.is_none()
            && !self.state.core.settings.motd_resolve_failed
        {
            let name = self.state.core.settings.motd_name.clone();
            self.state.core.settings.motd_facts = self.state.transport.resolve(&name).ok();
        }
    }

    /// M6.1 connection/session over transport intake.
    pub fn connect(&mut self, server: EndpointId, now_ms: i32) -> HostStep {
        self.resolve_services();
        let effects = match self.state.transport.endpoint_facts(server) {
            Some(facts) => self.state.core.connect_to(facts, now_ms),
            None => self.state.core.connect(server, now_ms),
        };
        self.perform(effects)
    }

    pub fn connect_to(&mut self, facts: EndpointFacts, now_ms: i32) -> HostStep {
        self.resolve_services();
        let effects = self.state.core.connect_to(facts, now_ms);
        self.perform(effects)
    }

    /// Bad-address connect (cl_main.c:1742-1764): MOTD request,
    /// full disconnect legs, Bad server address line.
    pub fn connect_failed(&mut self) -> HostStep {
        self.resolve_services();
        let mut effects = Vec::new();
        if self.state.core.settings.motd_enabled {
            effects.extend(self.state.core.request_motd().effects);
        }
        self.state.core.server_message.clear();
        if self.state.core.lifecycle.running {
            effects.extend(self.state.core.drop_to_menu(true).effects);
        }
        effects.push(Effect::Console {
            line: b"Bad server address\n".to_vec(),
            developer: false,
        });
        self.perform(Effects {
            effects,
            step: Some(Step::Done),
        })
    }

    pub fn disconnect(&mut self, reason: &[u8]) -> HostStep {
        // The session ends through the contract before the core
        // disconnect legs run: a native game discards session
        // state and keeps shell state, and the QVM adapter drives
        // CG_SHUTDOWN and unloads cgame (CL_ShutdownCGame). S4
        // (#203) wired this; S3 left session_end uncalled, which
        // only the native proof could notice.
        let mut step = HostStep::default();
        if self.phase == ClientPhase::Session {
            match self.end_session(SessionEndReason::Disconnect) {
                Ok(ended) => step = ended,
                Err(fault) => {
                    step.effects.effects.push(Effect::Console {
                        line: alloc::format!(
                            "session end failed: {fault:?}
"
                        )
                        .into_bytes(),
                        developer: false,
                    });
                }
            }
        }
        let effects = self.state.core.disconnect(reason);
        let performed = self.perform(effects);
        step.effects.effects.extend(performed.effects.effects);
        step.requests.extend(performed.requests);
        step.actions.extend(performed.actions);
        step
    }

    pub fn reconnect(&mut self, now_ms: i32, fresh_client_challenge: i32) -> HostStep {
        self.resolve_services();
        let effects = self.state.core.reconnect(now_ms, fresh_client_challenge);
        self.perform(effects)
    }

    pub fn local_servers_scan(&mut self) -> HostStep {
        let effects = self.state.core.local_servers_scan();
        self.perform(effects)
    }

    pub fn global_servers_request(
        &mut self,
        master_num: i32,
        protocol_arg: &[u8],
        keywords: &[&[u8]],
    ) -> HostStep {
        let resolved: Vec<Option<EndpointFacts>> = self
            .state
            .core
            .settings
            .master_servers
            .clone()
            .iter()
            .map(|name| {
                if name.is_empty() {
                    None
                } else {
                    self.state.transport.resolve(name).ok()
                }
            })
            .collect();
        let effects =
            self.state
                .core
                .global_servers_request(master_num, protocol_arg, keywords, &resolved);
        self.perform(effects)
    }

    pub fn refresh_favorites(&mut self, now_ms: i32) -> (bool, HostStep) {
        let (status, effects) = self.state.core.refresh_favorites(now_ms);
        (status, self.perform(effects))
    }

    pub fn update_visible_pings(&mut self, list: BrowserList, now_ms: i32) -> (bool, HostStep) {
        let (status, effects) = self.state.core.update_visible_pings(list, now_ms);
        (status, self.perform(effects))
    }

    pub fn add_favorite(&mut self, server: EndpointId) -> i32 {
        match self.state.transport.endpoint_facts(server) {
            Some(facts) => self.state.core.add_favorite(facts),
            None => -1,
        }
    }

    pub fn rcon(&mut self, command: &[u8]) -> HostStep {
        {
            let effects = self.state.core.rcon(command);
            self.perform(effects)
        }
    }

    pub fn ping(&mut self, server: EndpointId, now_ms: i32) -> HostStep {
        match self.state.transport.endpoint_facts(server) {
            Some(facts) => {
                let effects = self.state.core.ping(facts, now_ms);
                self.perform(effects)
            }
            None => Effects::default().into(),
        }
    }

    pub fn request_status(&mut self, server: EndpointId, now_ms: i32) -> HostStep {
        let effects = match self.state.transport.endpoint_facts(server) {
            Some(facts) => self.state.core.request_status_facts(facts, now_ms),
            None => self.state.core.request_status(server, now_ms),
        };
        self.perform(effects)
    }

    /// Connectionless intake (M6.1) plus sequenced gamestate/
    /// snapshot/download intake (M6.2, CL_PacketEvent shape).
    pub fn packet(&mut self, inbound: Inbound, now_ms: i32, paks: &PakFacts) -> HostStep {
        self.state.last_paks = Some(paks.clone());
        // Arrival reading observed monotonically into the domain
        // clock; realtime itself accumulates by frametime in
        // frame() (cl_main.c:3087), never assigned from a caller.
        let now_ms = self.state.core.observe_time(now_ms);
        if inbound.bytes.starts_with(&[0xff, 0xff, 0xff, 0xff]) {
            let effects = self
                .state
                .core
                .connectionless(&inbound.from, &inbound.bytes, now_ms);
            // Register master-listed addresses with the adapter so
            // browser entries carry adapter endpoint identity.
            let mut resolved_any = false;
            for entry in &mut self.state.core.global_servers {
                if let Ok(facts) = self
                    .state
                    .transport
                    .resolve(&entry.endpoint.display.clone())
                {
                    entry.endpoint = facts;
                    resolved_any = true;
                }
            }
            if resolved_any {
                self.state.core.browser_generation =
                    self.state.core.browser_generation.wrapping_add(1);
            }
            for facts in &mut self.state.core.global_overflow {
                if let Ok(resolved) = self.state.transport.resolve(&facts.display.clone()) {
                    *facts = resolved;
                }
            }
            // No cp here: C sends pure checksums only from
            // CL_DownloadsComplete and vid-restart
            // (cl_main.c:1914,2003,2161), never on connectionless
            // packets. Queuing here sent cp 0 (pak facts carry no
            // server id on this path) and reset the sent marker.
            let _ = paks;
            return self.perform(effects);
        }
        // Sequenced packet (cl_main.c CL_PacketEvent).
        use client::SessionState;
        if matches!(
            self.state.core.state,
            SessionState::Disconnected | SessionState::Connecting | SessionState::Challenging
        ) {
            return Effects::default().into();
        }
        if inbound.bytes.len() < 4 {
            let mut line = inbound.from.display.clone();
            line.extend_from_slice(b": Runt packet\n");
            return Effects {
                effects: alloc::vec![Effect::Console {
                    line,
                    developer: false
                }],
                step: Some(Step::Done),
            }
            .into();
        }
        if self.state.core.server != Some(inbound.from.id) {
            let mut line = inbound.from.display.clone();
            line.extend_from_slice(b":sequenced packet without connection\n");
            return Effects {
                effects: alloc::vec![Effect::Console {
                    line,
                    developer: true
                }],
                step: Some(Step::Done),
            }
            .into();
        }
        let link = netcode::channel::Link {
            // We are the client: server packets carry no qport.
            client: true,
            port: self.state.core.settings.qport,
            challenge: self.state.core.challenge,
            checksummed: !self.state.core.compat,
        };
        let mut packet = inbound.bytes.clone();
        packet.resize(16384 + 16, 0);
        let arrival = self.state.core.incoming.arrive(
            &link,
            &mut packet,
            inbound.bytes.len(),
            &mut self.state.fragment_pieces,
        );
        use netcode::channel::Verdict;
        let message: Vec<u8> = match arrival.verdict {
            Verdict::Whole => packet[arrival.position..arrival.size].to_vec(),
            Verdict::Assembled => packet[arrival.position..arrival.size].to_vec(),
            _ => return Effects::default().into(),
        };
        if self.state.core.compat {
            // CL_Netchan_Decode (cl_net_chan.c): xor from byte 4 with
            // key seeded by challenge ^ sequence, acked command text.
            let mut message = message;
            if message.len() > 4 {
                let ack = i32::from_le_bytes(message[0..4].try_into().unwrap());
                let acked = self
                    .state
                    .core
                    .reliable_out
                    .iter()
                    .find(|(seq, _)| seq & 63 == ack & 63)
                    .map(|(_, t)| t.clone())
                    .unwrap_or_default();
                let mut key = (self.state.core.challenge ^ arrival.sequence) as u8;
                let mut index = 0usize;
                for (i, slot) in message.iter_mut().enumerate().skip(4) {
                    if index >= acked.len() {
                        index = 0;
                    }
                    let byte = acked.get(index).copied().unwrap_or(0);
                    let shown = if byte > 127 || byte == b'%' {
                        b'.'
                    } else {
                        byte
                    };
                    key ^= shown << (i & 1);
                    index += 1;
                    *slot ^= key;
                }
            }
            self.state.core.server_message_sequence = arrival.sequence;
            self.state.core.last_packet_ms = now_ms;
            let mut effects = self.state.core.parse_server_message(&message, paks);
            effects
                .effects
                .extend(self.state.core.record_demo_message(&message).effects);
            return self.perform(effects);
        }
        self.state.core.server_message_sequence = arrival.sequence;
        self.state.core.last_packet_ms = now_ms;
        let mut effects = self.state.core.parse_server_message(&message, paks);
        effects
            .effects
            .extend(self.state.core.record_demo_message(&message).effects);
        self.perform(effects)
    }

    /// Demo playback feed / record controls (M6.2).
    pub fn feed_demo(&mut self, bytes: &[u8], eof: bool, now_ms: i32, paks: &PakFacts) -> HostStep {
        let now_ms = self.state.core.observe_time(now_ms);
        let effects = self.state.core.feed_demo(bytes, eof, now_ms, paks);
        self.perform(effects)
    }
    pub fn start_record(&mut self, name: Option<&[u8]>, paks: &PakFacts) -> HostStep {
        let effects = self.state.core.start_record(name, paks);
        self.perform(effects)
    }
    pub fn stop_record(&mut self) -> HostStep {
        let effects = self.state.core.stop_record();
        self.perform(effects)
    }

    /// Drain transport intake (browser peer / UDP / in-memory alike).
    pub fn poll_transport(&mut self, now_ms: i32, paks: &PakFacts) -> HostStep {
        let mut all = Effects::default();
        let mut actions = Vec::new();
        let mut requests = Vec::new();
        while let Ok(Some(inbound)) = self.state.transport.recv() {
            let step = self.packet(inbound, now_ms, paks);
            all.effects.extend(step.effects.effects);
            actions.extend(step.actions);
            requests.extend(step.requests);
        }
        all.step = Some(Step::Done);
        HostStep {
            effects: all,
            requests,
            actions,
        }
    }

    /// Resume after the shim performs a raising request.
    pub fn resume(&mut self, resume: Resume) -> HostStep {
        match resume {
            Resume::Captured { target, bytes } => Effects {
                effects: alloc::vec![client::Effect::RedirectOutput { target, bytes }],
                step: Some(Step::Done),
            }
            .into(),
            Resume::Done => Effects {
                effects: Vec::new(),
                step: Some(Step::Done),
            }
            .into(),
            Resume::Failed { reason } => Effects {
                effects: alloc::vec![client::Effect::Error { code: 1, reason }],
                step: Some(Step::Done),
            }
            .into(),
        }
    }

    /// M6.3 usercmd generation and packet writing, including cbot
    /// injection through the client core.
    pub fn usercmd(&mut self, now_ms: i32) -> Result<UserCmd, Step> {
        self.state.core.make_usercmd(now_ms)
    }

    pub fn inject_usercmd(&mut self, cmd: UserCmd) -> Step {
        self.state.core.inject_usercmd(cmd)
    }

    /// Cbot interlace (M7.3): queue the instrument's intent for
    /// the next generated usercmd, or clear it when the
    /// instrument is off. Distribution builds never call this.
    pub fn queue_injected_usercmd(&mut self, injected: Option<client::InjectedCmd>) {
        self.state.core.queue_injected_usercmd(injected)
    }

    /// Platform input intake (Phase 9 SDL shape): key/mouse/joystick
    /// events enter domain state; bound non-button commands return
    /// as `Effect::Command` for the host command buffer.
    pub fn input_key_event(&mut self, key: i32, down: bool, time_ms: u32) -> HostStep {
        let effects = self.state.core.key_event(key, down, time_ms);
        self.perform(effects)
    }
    pub fn input_action(
        &mut self,
        action: InputAction,
        down: bool,
        key: Option<i32>,
        time_ms: u32,
    ) -> HostStep {
        let effects = if down {
            self.state.core.input_action_down(action, key, time_ms)
        } else {
            self.state.core.input_action_up(action, key, time_ms)
        };
        self.perform(effects)
    }
    pub fn mouse_event(&mut self, dx: i32, dy: i32) -> bool {
        self.state.core.mouse_event(dx, dy)
    }
    pub fn joystick_event(&mut self, axis: i32, value: i32) -> HostStep {
        let effects = self.state.core.joystick_event(axis, value);
        self.perform(effects)
    }
    pub fn set_binding(&mut self, key: i32, binding: &[u8]) {
        self.state.core.set_binding(key, binding);
    }
    pub fn binding(&self, key: i32) -> &[u8] {
        self.state.core.binding(key)
    }
    pub fn key_is_down(&self, key: i32) -> bool {
        self.state.core.key_is_down(key)
    }
    pub fn key_for_binding(&self, binding: &[u8]) -> i32 {
        self.state.core.key_for_binding(binding)
    }
    pub fn unbind_all(&mut self) {
        self.state.core.unbind_all();
    }
    pub fn key_catcher(&self) -> i32 {
        self.state.core.input.catcher
    }
    /// `Key_WriteBindings` text over the Rust-owned bindings.
    pub fn write_bindings(&self) -> Vec<u8> {
        let mut out = b"unbindall\n".to_vec();
        for (key, binding) in self.state.core.binding_entries() {
            out.extend_from_slice(b"bind ");
            out.extend_from_slice(&client::keynum_to_string(key));
            out.extend_from_slice(b" \"");
            out.extend_from_slice(&binding);
            out.extend_from_slice(b"\"\n");
        }
        out
    }
    /// `bindlist` text over the Rust-owned bindings.
    pub fn bind_list(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (key, binding) in self.state.core.binding_entries() {
            out.extend_from_slice(&client::keynum_to_string(key));
            out.extend_from_slice(b" \"");
            out.extend_from_slice(&binding);
            out.extend_from_slice(b"\"\n");
        }
        out
    }
    /// CL_SendCmd leg: create, maxpackets/rate gate, write packet
    /// with reliable piggyback and packetdup usercmds.
    pub fn send_cmd(&mut self, now_ms: i32) -> HostStep {
        let effects = self.state.core.send_cmd(now_ms);
        self.perform(effects)
    }
    pub fn prediction_server_time(&mut self, now_ms: i32) -> HostStep {
        let effects = self.state.core.prediction_server_time(now_ms);
        self.perform(effects)
    }

    pub fn client_init(&mut self) -> HostStep {
        let effects = self.state.core.client_init();
        self.perform(effects)
    }
    pub fn client_shutdown(&mut self, final_msg: &[u8], disconnect: bool) -> HostStep {
        let effects = self.state.core.client_shutdown(final_msg, disconnect);
        self.perform(effects)
    }
    pub fn drop_to_menu(&mut self, show_main_menu: bool) -> HostStep {
        let effects = self.state.core.drop_to_menu(show_main_menu);
        self.perform(effects)
    }
    pub fn error_drop(&mut self, message: &[u8]) -> HostStep {
        let effects = self.state.core.error_drop(message);
        self.perform(effects)
    }
    pub fn map_loading(&mut self, mapname: &[u8], now_ms: i32) -> HostStep {
        let effects = self.state.core.map_loading(mapname, now_ms);
        self.perform(effects)
    }
    pub fn local_server(&mut self, start: bool, mapname: &[u8], now_ms: i32) -> HostStep {
        let effects = self.state.core.local_server(start, mapname, now_ms);
        self.perform(effects)
    }
    pub fn vid_restart(&mut self, fs_restarted: bool, paks: &PakFacts) -> HostStep {
        let effects = self.state.core.vid_restart(fs_restarted, paks);
        self.perform(effects)
    }
    pub fn snd_restart(&mut self, fs_restarted: bool, paks: &PakFacts) -> HostStep {
        let effects = self.state.core.snd_restart(fs_restarted, paks);
        self.perform(effects)
    }

    /// Com_Frame + CL_Frame order (common.c:3290, cl_main.c:2981):
    /// input poll, event-loop intake, server frame, second intake
    /// (no frame of latency for server packets), then client frame:
    /// menu/AVI head, auto-record start/stop, realtime accumulation
    /// by `msec`, timeout, sendcmd, resend, cgame time, screen,
    /// audio, voice, cinematic, console, framecount. Raising work
    /// returns as requests; error-drop aborts via effects, no
    /// longjmp. `server_frame` is the Rust ServerHost leg supplied
    /// by the composition root (listen server); remote-only passes
    /// a no-op. `_now_ms` is the caller's intake clock reading: it
    /// is not assigned to realtime (packet/connect legs observe
    /// readings monotonically outside the frame); intake packets
    /// stamp the pre-advance realtime, as in C, and the frame legs
    /// read the accumulated realtime.
    pub fn frame_with_server(
        &mut self,
        msec: i32,
        _now_ms: i32,
        paks: &PakFacts,
        server_frame: &mut dyn FnMut(i32) -> Effects,
    ) -> Result<HostStep, Fault> {
        let mut step = self.frame_head(msec, paks, server_frame)?;
        let tail = self.frame_tail()?;
        step.effects.effects.extend(tail.effects.effects);
        step.requests.extend(tail.requests);
        step.actions.extend(tail.actions);
        step.effects.step = Some(Step::Done);
        Ok(step)
    }

    /// Frame legs through CL_SetCGameTime. Split from the screen
    /// tail so the demo host can feed records after timedemo
    /// serverTime is set and before draw, as CL_SetCGameTime does
    /// (cl_cgame.c:1195-1205).
    pub fn frame_head(
        &mut self,
        msec: i32,
        paks: &PakFacts,
        server_frame: &mut dyn FnMut(i32) -> Effects,
    ) -> Result<HostStep, Fault> {
        let mut all = Effects::default();
        let mut requests = Vec::new();
        let mut actions = Vec::new();
        let merge = |step: HostStep,
                     all: &mut Effects,
                     requests: &mut Vec<Request>,
                     actions: &mut Vec<HostAction>| {
            all.effects.extend(step.effects.effects);
            requests.extend(step.requests);
            actions.extend(step.actions);
        };
        if !self.state.core.lifecycle.running {
            return Ok(HostStep::default());
        }
        self.state.input.poll(&mut self.state.core);
        let step = self.poll_transport(self.state.core.realtime_ms, paks);
        merge(step, &mut all, &mut requests, &mut actions);
        if self.state.core.lifecycle.local_server_running {
            let effects = server_frame(msec);
            let step = self.perform(effects);
            merge(step, &mut all, &mut requests, &mut actions);
        }
        let step = self.poll_transport(self.state.core.realtime_ms, paks);
        merge(step, &mut all, &mut requests, &mut actions);
        // CL_Frame (cl_main.c:2981): menu/AVI head, auto-record,
        // then cls.realtime += cls.frametime; every leg below reads
        // the accumulated realtime.
        for call in self.state.core.frame_retained_calls(msec) {
            let step = self.perform(Effects {
                effects: alloc::vec![Effect::Lifecycle { call }],
                step: Some(Step::Done),
            });
            merge(step, &mut all, &mut requests, &mut actions);
        }
        let effects = self.state.core.frame_auto_record(paks);
        let step = self.perform(effects);
        merge(step, &mut all, &mut requests, &mut actions);
        let now_ms = self.state.core.advance_frame_time(msec);
        let effects = self.state.core.check_timeout(now_ms);
        let step = self.perform(effects);
        merge(step, &mut all, &mut requests, &mut actions);
        let effects = self.state.core.send_cmd(now_ms);
        let step = self.perform(effects);
        merge(step, &mut all, &mut requests, &mut actions);
        let effects = self.state.core.check_for_resend(now_ms);
        let step = self.perform(effects);
        merge(step, &mut all, &mut requests, &mut actions);
        let effects = self.state.core.set_cgame_time(now_ms);
        let step = self.perform(effects);
        merge(step, &mut all, &mut requests, &mut actions);
        all.step = Some(Step::Done);
        Ok(HostStep {
            effects: all,
            requests,
            actions,
        })
    }

    /// Screen and frame tail after CL_SetCGameTime.
    pub fn frame_tail(&mut self) -> Result<HostStep, Fault> {
        let mut all = Effects::default();
        let mut requests = Vec::new();
        let mut actions = Vec::new();
        let merge = |step: HostStep,
                     all: &mut Effects,
                     requests: &mut Vec<Request>,
                     actions: &mut Vec<HostAction>| {
            all.effects.extend(step.effects.effects);
            requests.extend(step.requests);
            actions.extend(step.actions);
        };
        if !self.state.core.lifecycle.running {
            return Ok(HostStep::default());
        }
        // Screen through cgame host, then audio/voice/cinematic/console.
        let step = self.update_screen()?;
        merge(step, &mut all, &mut requests, &mut actions);
        for call in self.state.core.frame_tail_calls().into_iter().skip(1) {
            let step = self.perform(Effects {
                effects: alloc::vec![Effect::Lifecycle { call }],
                step: Some(Step::Done),
            });
            merge(step, &mut all, &mut requests, &mut actions);
        }
        self.state.core.lifecycle.frame_count += 1;
        all.step = Some(Step::Done);
        Ok(HostStep {
            effects: all,
            requests,
            actions,
        })
    }

    pub fn frame(&mut self, msec: i32, now_ms: i32, paks: &PakFacts) -> Result<HostStep, Fault> {
        self.frame_with_server(msec, now_ms, paks, &mut |_| Effects::default())
    }

    /// Send one datagram through the transport contract. Send failure
    /// and backpressure stay explicit outcomes.
    pub fn send_destination(
        &mut self,
        dst: netcode::transport::Destination,
        bytes: &[u8],
    ) -> SendOutcome {
        self.state.transport.send(dst, bytes)
    }

    pub fn send_datagram(&mut self, dst: EndpointId, bytes: &[u8]) -> SendOutcome {
        self.state
            .transport
            .send(netcode::transport::Destination::Endpoint(dst), bytes)
    }

    pub fn ping_facts(&mut self, facts: EndpointFacts, now_ms: i32) -> HostStep {
        let e = self.state.core.ping(facts, now_ms);
        self.perform(e)
    }
    pub fn poll_status_facts(
        &mut self,
        facts: EndpointFacts,
        now_ms: i32,
    ) -> (bool, Vec<u8>, HostStep) {
        let (ok, text, e) = self.state.core.poll_status(facts, now_ms);
        (ok, text, self.perform(e))
    }
    pub fn add_server(&mut self, list: BrowserList, name: &[u8], facts: EndpointFacts) -> i32 {
        self.state.core.add_server(list, name, facts)
    }
    pub fn remove_server(&mut self, list: BrowserList, facts: &EndpointFacts) {
        self.state.core.remove_server(list, facts)
    }
    pub fn seed_browser_cache(&mut self, global: Vec<BrowserEntry>, favorites: Vec<BrowserEntry>) {
        self.state.core.seed_browser_cache(global, favorites)
    }
    pub fn init_downloads(&mut self, paks: &PakFacts) -> HostStep {
        let e = self.state.core.init_downloads_now(paks);
        self.perform(e)
    }
    pub fn next_download(&mut self, paks: &PakFacts) -> HostStep {
        let e = self.state.core.next_download_now(paks);
        self.perform(e)
    }
    pub fn download_create_failed(&mut self, paks: &PakFacts) -> HostStep {
        let e = self.state.core.download_create_failed(paks);
        self.perform(e)
    }
    pub fn demo_create_failed(&mut self) -> HostStep {
        let e = self.state.core.demo_create_failed();
        self.perform(e)
    }
    pub fn next_demo(&mut self) -> HostStep {
        let e = self.state.core.next_demo();
        self.perform(e)
    }
    pub fn start_demo_loop(&mut self) -> HostStep {
        let e = self.state.core.start_demo_loop();
        self.perform(e)
    }
    pub fn vid_restart_begin(&mut self) -> HostStep {
        let e = self.state.core.vid_restart_begin();
        self.perform(e)
    }
    pub fn vid_restart_finish(&mut self, fs_restarted: bool, paks: &PakFacts) -> HostStep {
        let e = self.state.core.vid_restart_finish(fs_restarted, paks);
        self.perform(e)
    }
    pub fn snd_restart_begin(&mut self) -> HostStep {
        let e = self.state.core.snd_restart_begin();
        self.perform(e)
    }
    /// Retained UI server-browser read surface (8.1).
    pub fn browser_entries(&self, list: BrowserList) -> Vec<&BrowserEntry> {
        self.state.core.browser_entries(list)
    }
}
