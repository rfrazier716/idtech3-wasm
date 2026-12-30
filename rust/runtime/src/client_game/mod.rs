//! The cgame.qvm + ui.qvm adapter: QVM OpenArena's client game as
//! one application-lifetime [`ClientGame`], so the typed host
//! (`engine::client::ClientHost`) drives it like any native game.
//! Legacy tier: it runs the QVMs. S3 fill (#199): the cutover is
//! complete and the legacy `runtime::ClientHost` leg is deleted;
//! trap dispatch (`cgame`, `ui`) is the adapter's legacy set,
//! reached through `ClientCtx::legacy` downcast to core
//! `ClientState`.
//!
//! Phase mapping, behavior preserved from the legacy leg:
//!
//! - `init` loads `vm/ui.qvm` through `vfs` and drives `UI_INIT`;
//!   a missing image leaves the shell unloaded (host console
//!   fallback) instead of faulting, so a session can begin before
//!   packs land and the shell leg restarts the game when they do.
//! - `shell_frame` drives `UI_REFRESH` (loading progress rides
//!   the frame for native games; the UI draws its connect screen
//!   from its own state, as before). The fullscreen answer is the
//!   host fact it was: the legacy leg never asked the guest.
//! - `session_begin` loads `vm/cgame.qvm`, drives `CG_INIT`, then
//!   the pure-checksum report and three packet writes in stock
//!   order. It does not re-init the UI: the legacy leg did not,
//!   and shell state persists across sessions in the ui module.
//! - `session_frame` drives `CG_DRAW_ACTIVE_FRAME`;
//!   `session_end` drives `CG_SHUTDOWN` and unloads cgame while
//!   the ui module persists.
//! - `key_event` / `pointer_event` route to ui when loaded, else
//!   to cgame under its catcher, as the host legs called them.
//!   `console_command` routes by the host command table's staged
//!   route (cgame registered commands vs ui console).
//! - `query` answers crosshair/last-attacker/event-handling.
//! - `shutdown` drives `UI_SHUTDOWN` and unloads ui; cgame is
//!   session state and is not touched (vid-restart in a session
//!   keeps it, as before).
//!
//! Re-entry stays inside the adapter: `CG_UPDATESCREEN` and
//! `UI_UPDATESCREEN` run their nested draw/refresh activation
//! below the suspended trap, and `EXEC_NOW` / `EXEC_INSERT`
//! console text queues as requests the app runs after the entry
//! point returns, in stock order. No native capability call
//! re-enters a module; commands a module issues queue on the
//! state and drain into the host step after it returns.

pub mod cgame;
pub mod legacy;
pub mod ui;

use alloc::boxed::Box;
use alloc::vec::Vec;

use client::Effect;
use contracts::{
    ClientCtx, ClientGame, ClientQuery, GameFault, KeyEvent, Menu, PointerEvent, SessionBeginInfo,
    SessionCtx, SessionEndInfo, SessionFrame, ShellCtx, ShellFrame, ShellOutcome, ShellRequest,
    StereoEye,
};
use engine::client::ClientState;
use engine::client::ConsoleRoute;
use engine::client::services::FrameArgs;
use engine::output::Fault;

pub use cgame::{
    CgameCall, CgameEvent, CgameGuest, CgameTrapSink, CgameTrapStep, Dispatch as CgameDispatch,
    QvmCgame, trap_name,
};
pub use ui::{
    QvmUi, UiCall, UiDispatch, UiEvent, UiGuest, UiTrapGroup, UiTrapRoute, UiTrapSink,
    classify as classify_ui_trap, key_for_name, keynum_to_string, ui_trap_name,
};

/// Where the adapter reads its modules (`VM_Create("cgame")`,
/// `VM_Create("ui")`).
pub const CGAME_MODULE_PATH: &[u8] = b"vm/cgame.qvm";
pub const UI_MODULE_PATH: &[u8] = b"vm/ui.qvm";

/// The composition constructor: `Composition { client:
/// Some(client_game::new), .. }`. Non-capturing; the images are
/// read through `vfs` at `init` (ui) and `session_begin` (cgame).
pub fn new() -> Box<dyn ClientGame> {
    Box::new(QvmClient::new())
}

/// The adapter's state: both modules inside the one client game.
/// The ui module is application-lifetime (shell state preserved
/// across sessions); the cgame module is session-lifetime.
pub struct QvmClient {
    ui: Box<dyn UiGuest>,
    cgame: Box<dyn CgameGuest>,
    staged_ui_image: Option<Vec<u8>>,
    staged_cgame_image: Option<Vec<u8>>,
    cgame_transcript: engine::observe::Record<CgameEvent>,
    ui_transcript: engine::observe::Record<UiEvent>,
}

impl QvmClient {
    pub fn new() -> Self {
        QvmClient {
            ui: Box::new(QvmUi::empty()),
            cgame: Box::new(QvmCgame::empty()),
            staged_ui_image: None,
            staged_cgame_image: None,
            cgame_transcript: engine::observe::Record::new(),
            ui_transcript: engine::observe::Record::new(),
        }
    }

    /// Scripted guests for harness drivers (the
    /// `build_game_with` shape): a fake or real cgame guest with
    /// its image staged, ui scripted or empty.
    pub fn with_guests(
        ui: Box<dyn UiGuest>,
        cgame: Box<dyn CgameGuest>,
        cgame_image: Option<Vec<u8>>,
    ) -> Self {
        QvmClient {
            ui,
            cgame,
            staged_ui_image: None,
            staged_cgame_image: cgame_image,
            cgame_transcript: engine::observe::Record::new(),
            ui_transcript: engine::observe::Record::new(),
        }
    }

    pub fn ui_loaded(&self) -> bool {
        self.ui.loaded()
    }

    pub fn cgame_loaded(&self) -> bool {
        self.cgame.loaded()
    }

    fn fault(fault: Fault) -> GameFault {
        match fault {
            Fault::Drop(text) => GameFault::Drop(text),
            Fault::Fatal(text) => GameFault::Fatal(text),
        }
    }

    fn frame_args(state: &ClientState) -> FrameArgs {
        FrameArgs {
            now_ms: state.core.realtime_ms,
            server_time_ms: state.core.server_time_ms,
            snapshot_num: state.core.snap.summary.message_num,
            usercmd_time_ms: state.core.cmd_at(state.core.cmd_number).server_time_ms,
        }
    }

    fn call_cgame(&mut self, state: &mut ClientState, call: CgameCall) -> Result<i32, GameFault> {
        state.cgame_events += 1;
        let frame = Self::frame_args(state);
        let mut effects = Vec::new();
        let mut requests = Vec::new();
        let mut actions = Vec::new();
        let result = {
            let mut dispatch = CgameDispatch {
                core: &mut state.core,
                services: &mut *state.services,
                effects: &mut effects,
                requests: &mut requests,
                transcript: &mut self.cgame_transcript,
                frame,
                screen_facts: state.screen_facts,
                pending_screen: Vec::new(),
                pending_trap: None,
                actions: &mut actions,
                defer: state.defer_host_actions,
            };
            self.cgame.call(&mut dispatch, call)
        };
        state.pending_effects.extend(effects);
        state.pending_requests.extend(requests);
        state.pending_actions.extend(actions);
        result.map_err(Self::fault)
    }

    fn call_ui(&mut self, state: &mut ClientState, call: UiCall) -> Result<i32, GameFault> {
        state.ui_events += 1;
        let frame = FrameArgs {
            now_ms: state.services.native_clock_ms(),
            server_time_ms: state.core.server_time_ms,
            snapshot_num: 0,
            usercmd_time_ms: 0,
        };
        let mut effects = Vec::new();
        let mut requests = Vec::new();
        let mut cin_requests = Vec::new();
        let mut cin_draws = Vec::new();
        // The app stages its cached pack snapshot as the file
        // loader; without one, PC/cinematic loads answer missing
        // rather than cloning pack bytes per trap.
        let mut staged = state.file_loader.take();
        let mut empty = EmptyLoader;
        let loader: &mut dyn script::FileLoader = match staged.as_mut() {
            Some(loader) => &mut **loader,
            None => &mut empty,
        };
        let result = {
            let mut dispatch = UiDispatch {
                core: &mut state.core,
                transport: &mut *state.transport,
                services: &mut *state.services,
                effects: &mut effects,
                requests: &mut requests,
                transcript: &mut self.ui_transcript,
                frame,
                console: &mut state.console,
                cinematics: &mut state.cinematics,
                cin_requests: &mut cin_requests,
                cin_draws: &mut cin_draws,
                script: &mut state.script,
                loader,
            };
            self.ui.call(&mut dispatch, call)
        };
        state.file_loader = staged;
        state.pending_effects.extend(effects);
        state.pending_requests.extend(requests);
        state.pending_cin_requests.extend(cin_requests);
        state.pending_cin_draws.extend(cin_draws);
        result.map_err(Self::fault)
    }
}

struct EmptyLoader;
impl script::FileLoader for EmptyLoader {
    fn load(&mut self, _filename: &str) -> Option<Vec<u8>> {
        None
    }
}

impl Default for QvmClient {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientGame for QvmClient {
    fn init(&mut self, ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        if self.ui.loaded() {
            return Ok(());
        }
        let image = match self.staged_ui_image.take() {
            Some(image) => Some(image),
            None => ctx.client().vfs().read(UI_MODULE_PATH),
        };
        let Some(image) = image else {
            // No shell module yet: host console fallback until
            // the shell leg restarts the game with packs landed.
            return Ok(());
        };
        let state = legacy::reach(ctx.client())?;
        self.ui.load(&image).map_err(Self::fault)?;
        let data = self.ui.guest_data().to_vec();
        let stack = data.len() as i32;
        state
            .services
            .guest_load_hook(1, &data, false, self.ui.code_length(), stack);
        state.ui_loaded = true;
        let in_game = state.shell_in_game
            || state.core.state != client::SessionState::Disconnected
            || state.core.demo_playing;
        self.call_ui(
            state,
            UiCall::Init {
                in_game_load: in_game,
            },
        )?;
        Ok(())
    }

    fn shell_frame(
        &mut self,
        ctx: &mut ShellCtx<'_>,
        frame: ShellFrame,
    ) -> Result<ShellOutcome, GameFault> {
        if !self.ui.loaded() {
            return Ok(ShellOutcome::default());
        }
        let state = legacy::reach(ctx.client())?;
        self.call_ui(
            state,
            UiCall::Refresh {
                time_ms: frame.time_ms,
            },
        )?;
        Ok(ShellOutcome { fullscreen: false })
    }

    fn session_begin(
        &mut self,
        ctx: &mut SessionCtx<'_>,
        _info: SessionBeginInfo,
    ) -> Result<(), GameFault> {
        let staged = self.staged_cgame_image.take();
        let image = match staged {
            Some(image) => Some(image),
            None if !self.cgame.loaded() => ctx.client().vfs().read(CGAME_MODULE_PATH),
            None => None,
        };
        let state = legacy::reach(ctx.client())?;
        if let Some(image) = image {
            self.cgame.load(&image).map_err(Self::fault)?;
            let data = self.cgame.guest_data().to_vec();
            let stack = data.len() as i32;
            state
                .services
                .guest_load_hook(0, &data, false, self.cgame.code_length(), stack);
        }
        state.cgame_loaded = self.cgame.loaded();
        let (message_num, last_command, client_num) = state.core.begin_cgame_init();
        self.call_cgame(
            state,
            CgameCall::Init {
                server_message_num: message_num,
                last_executed_server_command: last_command,
                client_num,
            },
        )?;
        state.core.finish_cgame_init();
        // CL_DownloadsComplete host leg: cp with fresh facts,
        // then three writes, sends performed as the legacy leg
        // performed them.
        let mut effects = Vec::new();
        if let Some(last) = state.last_paks.clone() {
            let mut paks = state.services.pak_facts().unwrap_or(last);
            paks.server_id = state.core.server_id;
            paks.checksum_feed = state.core.checksum_feed;
            effects.extend(state.core.send_pure_checksums(&paks).effects);
        }
        for _ in 0..3 {
            effects.extend(state.core.write_packet().effects);
        }
        for effect in &effects {
            if let Effect::Send { to, bytes } = effect {
                let _ = state.transport.send(*to, bytes);
            }
        }
        state.pending_effects.extend(effects);
        Ok(())
    }

    fn session_frame(
        &mut self,
        ctx: &mut SessionCtx<'_>,
        frame: SessionFrame,
    ) -> Result<(), GameFault> {
        let state = legacy::reach(ctx.client())?;
        self.call_cgame(
            state,
            CgameCall::DrawActiveFrame {
                server_time_ms: frame.server_time_ms,
                stereo: match frame.stereo {
                    StereoEye::Center => client::StereoFrame::Center,
                    StereoEye::Left => client::StereoFrame::Left,
                    StereoEye::Right => client::StereoFrame::Right,
                },
                demo_playing: frame.demo_playing,
            },
        )?;
        Ok(())
    }

    fn session_end(
        &mut self,
        ctx: &mut ShellCtx<'_>,
        _info: SessionEndInfo,
    ) -> Result<(), GameFault> {
        let state = legacy::reach(ctx.client())?;
        state.core.shutdown_cgame_state();
        if self.cgame.loaded() {
            self.call_cgame(state, CgameCall::Shutdown)?;
            let data = self.cgame.guest_data().to_vec();
            state.services.guest_free_hook(0, &data);
        }
        self.cgame.unload();
        state.cgame_loaded = false;
        Ok(())
    }

    fn key_event(&mut self, ctx: &mut ClientCtx<'_>, event: KeyEvent) -> Result<(), GameFault> {
        let state = legacy::reach(ctx)?;
        if self.ui.loaded() {
            self.call_ui(
                state,
                UiCall::KeyEvent {
                    key: event.key,
                    down: event.down,
                },
            )?;
        } else if self.cgame.loaded() && state.core.input.catcher & client::KEYCATCH_CGAME != 0 {
            self.call_cgame(
                state,
                CgameCall::KeyEvent {
                    key: event.key,
                    down: event.down,
                },
            )?;
        }
        Ok(())
    }

    fn pointer_event(
        &mut self,
        ctx: &mut ClientCtx<'_>,
        event: PointerEvent,
    ) -> Result<(), GameFault> {
        let state = legacy::reach(ctx)?;
        if self.ui.loaded() {
            self.call_ui(
                state,
                UiCall::MouseEvent {
                    dx: event.dx,
                    dy: event.dy,
                },
            )?;
        } else if self.cgame.loaded() && state.core.input.catcher & client::KEYCATCH_CGAME != 0 {
            self.call_cgame(
                state,
                CgameCall::MouseEvent {
                    dx: event.dx,
                    dy: event.dy,
                },
            )?;
        }
        Ok(())
    }

    fn console_command(&mut self, ctx: &mut ClientCtx<'_>) -> Result<bool, GameFault> {
        let state = legacy::reach(ctx)?;
        let route = match state.console_route {
            ConsoleRoute::Session => ConsoleRoute::Session,
            ConsoleRoute::Shell => ConsoleRoute::Shell,
            ConsoleRoute::Auto => {
                let argv0 = state.argv().first().cloned().unwrap_or_default();
                if self.cgame.loaded()
                    && (state.core.is_cgame_command(&argv0)
                        || argv0 == b"+scores"
                        || argv0 == b"-scores")
                {
                    ConsoleRoute::Session
                } else {
                    ConsoleRoute::Shell
                }
            }
        };
        match route {
            ConsoleRoute::Session => {
                if !self.cgame.loaded() {
                    return Ok(false);
                }
                let argv = state.argv().to_vec();
                state.core.set_command_argv(argv);
                let value = self.call_cgame(state, CgameCall::ConsoleCommand)?;
                Ok(value != 0)
            }
            _ => {
                if !self.ui.loaded() {
                    return Ok(false);
                }
                let argv = state.argv().to_vec();
                state.core.set_command_argv(argv);
                let real_time_ms = state.services.native_clock_ms();
                let value = self.call_ui(state, UiCall::ConsoleCommand { real_time_ms })?;
                Ok(value != 0)
            }
        }
    }

    fn shell_request(
        &mut self,
        ctx: &mut ShellCtx<'_>,
        request: ShellRequest,
    ) -> Result<(), GameFault> {
        if !self.ui.loaded() {
            return Ok(());
        }
        let ShellRequest::SetActiveMenu(menu) = request;
        let state = legacy::reach(ctx.client())?;
        self.call_ui(
            state,
            UiCall::SetActiveMenu {
                menu: match menu {
                    Menu::None => 0,
                    Menu::Main => 1,
                    Menu::InGame => 2,
                },
            },
        )?;
        Ok(())
    }

    fn shutdown(&mut self, ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        if !self.ui.loaded() {
            return Ok(());
        }
        let state = legacy::reach(ctx.client())?;
        self.call_ui(state, UiCall::Shutdown)?;
        let data = self.ui.guest_data().to_vec();
        state.services.guest_free_hook(1, &data);
        self.ui.unload();
        state.ui_loaded = false;
        Ok(())
    }

    fn query(
        &mut self,
        ctx: &mut ClientCtx<'_>,
        query: ClientQuery,
    ) -> Result<Option<i32>, GameFault> {
        if !self.cgame.loaded() {
            return Ok(None);
        }
        let state = legacy::reach(ctx)?;
        match query {
            ClientQuery::CrosshairPlayer => {
                let value = self.call_cgame(state, CgameCall::CrosshairPlayer)?;
                Ok((0..64).contains(&value).then_some(value))
            }
            ClientQuery::LastAttacker => {
                let value = self.call_cgame(state, CgameCall::LastAttacker)?;
                Ok((0..64).contains(&value).then_some(value))
            }
            ClientQuery::EventHandling { kind } => {
                self.call_cgame(state, CgameCall::EventHandling { kind })?;
                Ok(None)
            }
        }
    }
}
