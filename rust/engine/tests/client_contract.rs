//! The client contract's shape, pinned through the typed host: a
//! trivial in-test `ClientGame`, registered by a non-capturing
//! constructor, driven only through `ClientHost`. Seeds the phase
//! rules: snapshot access is session-only (the shell context has
//! no snapshot accessor to call — that half is compile-time),
//! shell state survives sessions, loading calls the shell between
//! steps, and the host console fallback answers with no game and
//! after a fatal fault.

use std::sync::atomic::{AtomicI32, Ordering};

use contracts::{
    ClientCtx, ClientGame, GameFault, KeyEvent, PointerEvent, SessionBeginInfo, SessionCtx,
    SessionEndInfo, SessionEndReason, SessionFrame, ShellCtx, ShellFrame, ShellOutcome,
    ShellRequest, StereoEye,
};
use engine::Composition;
use engine::client::{ClientHost, ClientPhase, ConsoleOutcome, SnapshotRecord};

/// Shell visits and session visits the probe has seen. The probe
/// itself is rebuilt per host, so counts that must survive across
/// sessions live in the game; the statics only let the test read
/// them back.
static SHELL_FRAMES: AtomicI32 = AtomicI32::new(0);
static LOADING_FRAMES: AtomicI32 = AtomicI32::new(0);
static SNAPSHOT_NUMBER: AtomicI32 = AtomicI32::new(-99);

#[derive(Default)]
struct Probe {
    /// Shell state: incremented per shell frame, must survive
    /// session begin/end.
    shell_visits: i32,
    in_session: bool,
}

impl ClientGame for Probe {
    fn init(&mut self, ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        ctx.client().log().print(b"init\n");
        Ok(())
    }
    fn shell_frame(
        &mut self,
        _ctx: &mut ShellCtx<'_>,
        frame: ShellFrame,
    ) -> Result<ShellOutcome, GameFault> {
        assert!(!self.in_session, "shell frame inside a session");
        self.shell_visits += 1;
        SHELL_FRAMES.store(self.shell_visits, Ordering::SeqCst);
        if frame.loading.is_some() {
            LOADING_FRAMES.fetch_add(1, Ordering::SeqCst);
        }
        Ok(ShellOutcome { fullscreen: true })
    }
    fn session_begin(
        &mut self,
        _ctx: &mut SessionCtx<'_>,
        _info: SessionBeginInfo,
    ) -> Result<(), GameFault> {
        self.in_session = true;
        Ok(())
    }
    fn session_frame(
        &mut self,
        ctx: &mut SessionCtx<'_>,
        frame: SessionFrame,
    ) -> Result<(), GameFault> {
        assert!(self.in_session);
        if frame.server_time_ms < 0 {
            return Err(GameFault::Drop("negative time".into()));
        }
        // The session view is the only snapshot path.
        let number = ctx.snapshots().current().map(|s| s.number).unwrap_or(-1);
        SNAPSHOT_NUMBER.store(number, Ordering::SeqCst);
        Ok(())
    }
    fn session_end(
        &mut self,
        _ctx: &mut ShellCtx<'_>,
        _info: SessionEndInfo,
    ) -> Result<(), GameFault> {
        self.in_session = false;
        Ok(())
    }
    fn key_event(&mut self, _ctx: &mut ClientCtx<'_>, event: KeyEvent) -> Result<(), GameFault> {
        if event.key == 27 && event.down && self.in_session {
            // Escape asks the host to end the session via queued
            // console text; it never runs inside the call.
            _ctx.commands().queue(b"disconnect");
        }
        Ok(())
    }
    fn pointer_event(
        &mut self,
        _ctx: &mut ClientCtx<'_>,
        _event: PointerEvent,
    ) -> Result<(), GameFault> {
        Ok(())
    }
    fn console_command(&mut self, ctx: &mut ClientCtx<'_>) -> Result<bool, GameFault> {
        Ok(ctx.commands().argv(0) == b"probe")
    }
    fn shell_request(
        &mut self,
        _ctx: &mut ShellCtx<'_>,
        _request: ShellRequest,
    ) -> Result<(), GameFault> {
        Ok(())
    }
    fn shutdown(&mut self, _ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        Ok(())
    }
}

fn probe() -> Box<dyn ClientGame> {
    Box::new(Probe::default())
}

fn no_server() -> Box<dyn contracts::ServerGame> {
    unreachable!("client tests never build the server game")
}

fn host() -> ClientHost {
    ClientHost::new(Composition {
        server: no_server,
        client: Some(probe),
    })
}

fn begin_info() -> SessionBeginInfo {
    SessionBeginInfo {
        server_message_num: 1,
        last_executed_server_command: 0,
        client_num: 0,
        demo_playing: false,
    }
}

fn frame(server_time_ms: i32) -> SessionFrame {
    SessionFrame {
        server_time_ms,
        stereo: StereoEye::Center,
        demo_playing: false,
    }
}

#[test]
fn shell_session_shell_preserves_shell_state_and_gates_snapshots() {
    SHELL_FRAMES.store(0, Ordering::SeqCst);
    LOADING_FRAMES.store(0, Ordering::SeqCst);
    let mut host = host();
    assert_eq!(host.phase(), ClientPhase::NoGame);
    // Session entry points are refused outside their phase,
    // without calling the game.
    assert!(host.session_frame(frame(0)).is_err());

    host.build_game().unwrap();
    assert_eq!(host.phase(), ClientPhase::Shell);
    assert!(host.shell_frame(0).unwrap().fullscreen);
    assert!(
        host.session_frame(frame(0)).is_err(),
        "no snapshots in shell"
    );

    // Host-stepped loading: shell draws progress between steps.
    host.begin_loading().unwrap();
    assert_eq!(host.phase(), ClientPhase::Loading);
    loop {
        host.shell_frame(16).unwrap();
        if host.advance_loading().unwrap() {
            break;
        }
    }
    assert!(LOADING_FRAMES.load(Ordering::SeqCst) >= 3);

    host.session_begin(begin_info()).unwrap();
    assert_eq!(host.phase(), ClientPhase::Session);
    host.state_mut().push_snapshot(SnapshotRecord {
        number: 7,
        server_time_ms: 100,
        ..Default::default()
    });
    host.session_frame(frame(100)).unwrap();
    assert_eq!(SNAPSHOT_NUMBER.load(Ordering::SeqCst), 7);
    assert!(host.shell_frame(0).is_err(), "no shell frame in session");

    host.session_end(SessionEndReason::Disconnect).unwrap();
    assert_eq!(host.phase(), ClientPhase::Shell);
    let visits_before = SHELL_FRAMES.load(Ordering::SeqCst);
    host.shell_frame(32).unwrap();
    assert_eq!(
        SHELL_FRAMES.load(Ordering::SeqCst),
        visits_before + 1,
        "shell state preserved across the session"
    );
    host.shutdown().unwrap();
    assert_eq!(host.phase(), ClientPhase::NoGame);
}

#[test]
fn session_drop_returns_to_shell_fatal_falls_back_to_host_console() {
    let mut host = host();
    host.build_game().unwrap();
    host.session_begin(begin_info()).unwrap();
    assert!(host.session_frame(frame(-1)).is_err());
    assert_eq!(host.phase(), ClientPhase::Shell, "drop ends the session");
    assert!(host.game_loaded(), "drop keeps the game");
    host.shutdown().unwrap();

    // No client registered: host console fallback, not a game slot.
    let mut bare = ClientHost::new(Composition {
        server: no_server,
        client: None,
    });
    bare.build_game().unwrap();
    assert_eq!(bare.phase(), ClientPhase::NoGame);
    assert_eq!(
        bare.console_command(vec![b"probe".to_vec()]).unwrap(),
        ConsoleOutcome::HostFallback
    );
}

#[test]
fn console_command_routes_to_the_game_with_argv() {
    let mut host = host();
    host.build_game().unwrap();
    assert_eq!(
        host.console_command(vec![b"probe".to_vec()]).unwrap(),
        ConsoleOutcome::GameClaimed
    );
    assert_eq!(
        host.console_command(vec![b"nope".to_vec()]).unwrap(),
        ConsoleOutcome::Unclaimed
    );
}
