//! [`ClientHost`]: the typed client host in core. It owns the one
//! application-lifetime `Box<dyn ClientGame>`, the phase machine
//! (no game / shell / loading / session / faulted), the loading
//! steps, and the host console fallback; it drives the game only
//! through `contracts::ClientGame`. S3 scaffold (#199): phase
//! order, fault handling and the fallback are real and seeded by
//! tests; frame order against transport/renderer/audio and the
//! deletion of the legacy `runtime::ClientHost` leg are the fill.
//! Nothing in the product constructs this yet: host-web still runs
//! the old client path.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use contracts::{
    ClientCtx, ClientGame, GameFault, KeyEvent, PointerEvent, SessionBeginInfo, SessionCtx,
    SessionEndInfo, SessionEndReason, SessionFrame, ShellCtx, ShellFrame, ShellOutcome,
    ShellRequest,
};

use super::loading::LoadingState;
use super::state::ClientState;
use crate::Composition;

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

pub struct ClientHost {
    composition: Composition,
    game: Option<Box<dyn ClientGame>>,
    phase: ClientPhase,
    loading: Option<LoadingState>,
    state: ClientState,
}

impl ClientHost {
    pub fn new(composition: Composition) -> Self {
        ClientHost {
            composition,
            game: None,
            phase: ClientPhase::NoGame,
            loading: None,
            state: ClientState::new(),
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
    pub fn build_game(&mut self) -> Result<(), GameFault> {
        let Some(constructor) = self.composition.client else {
            self.phase = ClientPhase::NoGame;
            return Ok(());
        };
        let mut game = constructor();
        let result = game.init(&mut ShellCtx::new(&mut self.state));
        match result {
            Ok(()) => {
                self.game = Some(game);
                self.phase = ClientPhase::Shell;
                Ok(())
            }
            Err(fault) => {
                self.phase = ClientPhase::Faulted;
                Err(fault)
            }
        }
    }

    /// One shell frame. During loading the frame carries the
    /// loading progress; the host advances loading steps between
    /// frames (`advance_loading`), never inside the call.
    pub fn shell_frame(&mut self, time_ms: i32) -> Result<ShellOutcome, GameFault> {
        if !matches!(self.phase, ClientPhase::Shell | ClientPhase::Loading) {
            return Err(self.phase_fault("shell frame"));
        }
        let frame = ShellFrame {
            time_ms,
            loading: self.loading.as_ref().map(|l| l.progress()),
        };
        let game = self.game.as_mut().expect("shell phase holds a game");
        let result = game.shell_frame(&mut ShellCtx::new(&mut self.state), frame);
        self.settle(result)
    }

    /// Starts host-stepped loading from the shell.
    pub fn begin_loading(&mut self) -> Result<(), GameFault> {
        if self.phase != ClientPhase::Shell {
            return Err(self.phase_fault("begin loading"));
        }
        self.loading = Some(LoadingState::new());
        self.phase = ClientPhase::Loading;
        Ok(())
    }

    /// Advances one loading step. The fill performs the step's
    /// work (connect, gamestate, assets) here; the shell draws
    /// progress via `shell_frame` between steps. When the machine
    /// is done the caller begins the session.
    pub fn advance_loading(&mut self) -> Result<bool, GameFault> {
        if self.phase != ClientPhase::Loading {
            return Err(self.phase_fault("advance loading"));
        }
        let loading = self.loading.as_mut().expect("loading phase holds state");
        loading.advance();
        Ok(loading.done())
    }

    /// Begins the session (from loading, or directly from the
    /// shell for a local/demo session).
    pub fn session_begin(&mut self, info: SessionBeginInfo) -> Result<(), GameFault> {
        if !matches!(self.phase, ClientPhase::Shell | ClientPhase::Loading) {
            return Err(self.phase_fault("session begin"));
        }
        self.loading = None;
        let game = self.game.as_mut().expect("shell phase holds a game");
        let result = game.session_begin(&mut SessionCtx::new(&mut self.state), info);
        match result {
            Ok(()) => {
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
        let game = self.game.as_mut().expect("session phase holds a game");
        let result = game.session_frame(&mut SessionCtx::new(&mut self.state), frame);
        self.settle(result)
    }

    /// Ends the session: the game discards session-only state,
    /// the host clears its snapshot ring, shell state is
    /// preserved on both sides.
    pub fn session_end(&mut self, reason: SessionEndReason) -> Result<(), GameFault> {
        if self.phase != ClientPhase::Session {
            return Err(self.phase_fault("session end"));
        }
        let game = self.game.as_mut().expect("session phase holds a game");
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

    pub fn key_event(&mut self, event: KeyEvent) -> Result<(), GameFault> {
        let Some(game) = self.game.as_mut() else {
            return Ok(()); // console fallback owns keys without a game
        };
        let result = game.key_event(&mut ClientCtx::new(&mut self.state), event);
        self.settle(result)
    }

    pub fn pointer_event(&mut self, event: PointerEvent) -> Result<(), GameFault> {
        let Some(game) = self.game.as_mut() else {
            return Ok(());
        };
        let result = game.pointer_event(&mut ClientCtx::new(&mut self.state), event);
        self.settle(result)
    }

    pub fn shell_request(&mut self, request: ShellRequest) -> Result<(), GameFault> {
        if !matches!(self.phase, ClientPhase::Shell | ClientPhase::Loading) {
            return Err(self.phase_fault("shell request"));
        }
        let game = self.game.as_mut().expect("shell phase holds a game");
        let result = game.shell_request(&mut ShellCtx::new(&mut self.state), request);
        self.settle(result)
    }

    /// A console command: host commands first (fill), then the
    /// game, then the host console fallback when no game is
    /// registered or after a fault. The fallback is host
    /// behavior, not a third game slot.
    pub fn console_command(&mut self, argv: Vec<Vec<u8>>) -> Result<ConsoleOutcome, GameFault> {
        let Some(game) = self.game.as_mut() else {
            return Ok(ConsoleOutcome::HostFallback);
        };
        self.state.set_argv(argv);
        let result = game.console_command(&mut ClientCtx::new(&mut self.state));
        match self.settle(result)? {
            true => Ok(ConsoleOutcome::GameClaimed),
            false => Ok(ConsoleOutcome::Unclaimed),
        }
    }

    /// Shuts the game down after the final session and drops it.
    pub fn shutdown(&mut self) -> Result<(), GameFault> {
        let Some(mut game) = self.game.take() else {
            self.phase = ClientPhase::NoGame;
            return Ok(());
        };
        let result = game.shutdown(&mut ShellCtx::new(&mut self.state));
        self.phase = ClientPhase::NoGame;
        self.loading = None;
        result
    }

    /// Settles an entry point result: a session `Drop` ends the
    /// session and returns to the shell with the game kept; a
    /// `Fatal` drops the game into the console fallback.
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
            GameFault::Drop(_) => {
                // A shell drop keeps the game in the shell; the
                // fill decides which shell state resets.
            }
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
        GameFault::Drop(String::from(alloc::format!(
            "client host: {what} outside its phase ({:?})",
            self.phase
        )))
    }
}
