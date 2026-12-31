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
    ClientCtx, ClientGame, ClientQuery, GameFault, KeyEvent, PointerEvent, SceneEntity,
    SceneVertex, SceneView, SessionBeginInfo, SessionCtx, SessionEndInfo, SessionEndReason,
    SessionFrame, ShellCtx, ShellFrame, ShellOutcome, ShellRequest, StereoEye,
};
use engine::Composition;
use engine::client::services::{NoInput, NoServices, NoTransport};
use engine::client::{ClientHost, ClientPhase, ClientState, ConsoleOutcome, SnapshotRecord};

/// Shell visits and session visits the probe has seen. The probe
/// itself is rebuilt per host, so counts that must survive across
/// sessions live in the game; the statics only let the test read
/// them back.
static SHELL_FRAMES: AtomicI32 = AtomicI32::new(0);
static LOADING_FRAMES: AtomicI32 = AtomicI32::new(0);
static SNAPSHOT_NUMBER: AtomicI32 = AtomicI32::new(-99);
/// Constructor calls and renderer-restart notices across the
/// renderer-restart test (its own constructor, so the other
/// tests' builds do not count).
static RESTART_BUILDS: AtomicI32 = AtomicI32::new(0);
static RESTART_NOTICES: AtomicI32 = AtomicI32::new(0);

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
        // A shell frame over a session is the menu-over-game
        // draw; snapshot access stays session-context only.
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
        // Native capability surface over the no-platform
        // services: registration answers the no-renderer
        // shape, scene/draw/sound submissions drop, cvars
        // and files answer empty, input reads core state.
        let client = ctx.client();
        let model = client.assets().register_model(b"models/probe.md3");
        let skin = client.assets().register_skin(b"models/probe.skin");
        let shader = client.assets().register_shader(b"probe", false)?;
        let _nomip = client.assets().register_shader(b"probe", true)?;
        assert!(client.assets().register_font(b"probe", 16).is_none());
        let sound = client.assets().register_sound(b"sound/probe.wav");
        let _ = client.assets().model_bounds(model);
        let _ = client.assets().tag_transform(model, 0, 0, 0.0, b"tag_head");
        client.assets().remap_shader(b"old", b"new", b"0")?;
        client.assets().load_world(b"maps/probe.bsp").unwrap();
        let scene = client.scene();
        scene.clear();
        scene.add_entity(&SceneEntity {
            model,
            custom_skin: skin,
            custom_shader: shader,
            ..SceneEntity::default()
        });
        scene.add_poly(
            shader,
            &[SceneVertex {
                xyz: [0.0; 3],
                st: [0.0; 2],
                modulate: [255; 4],
            }],
        );
        scene.add_light([0.0; 3], 100.0, [1.0; 3], false);
        scene.add_light([0.0; 3], 100.0, [1.0; 3], true);
        scene.render(&SceneView::default())?;
        assert!(scene.light_for_point([0.0; 3]).is_none());
        assert!(scene.in_pvs([0.0; 3], [0.0; 3]));
        let draw = client.draw2d();
        draw.set_color(Some([1.0; 4]));
        draw.draw_pic(0.0, 0.0, 8.0, 8.0, [0.0, 0.0, 1.0, 1.0], shader);
        draw.set_color(None);
        let _ = draw.display();
        let audio = client.sound();
        audio.start_sound(Some([0.0; 3]), 0, 0, sound);
        audio.start_local_sound(sound, 0);
        audio.clear_looping(true);
        audio.clear_looping(false);
        audio.add_looping(0, [0.0; 3], [0.0; 3], sound, false);
        audio.add_looping(0, [0.0; 3], [0.0; 3], sound, true);
        audio.stop_looping(0);
        audio.update_entity_position(0, [0.0; 3]);
        audio.respatialize(
            0,
            [0.0; 3],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        );
        audio.start_background_track(b"music/intro", b"music/loop");
        audio.stop_background_track();
        let input = client.input();
        input.set_binding(119, b"+forward");
        assert_eq!(input.binding(119), b"+forward");
        assert!(!input.is_down(119));
        let _ = input.key_name(119);
        let _ = input.key_for_binding(b"+forward");
        let _ = input.catcher();
        input.set_catcher(contracts::KeyCatcher(0));
        input.set_cursor_mode(contracts::CursorMode::Locked);
        input.clear_states();
        input.set_usercmd_value(1, 1.0);
        let cvars = client.cvars();
        let handle = cvars
            .register(b"probe_cvar", b"1", contracts::CvarFlags(0))
            .unwrap();
        let _ = cvars.read(handle);
        cvars.set(b"probe_cvar", Some(b"2")).unwrap();
        let _ = cvars.integer(b"probe_cvar");
        let _ = cvars.string(b"probe_cvar");
        let _ = cvars.serverinfo();
        let _ = cvars.value(b"probe_cvar");
        cvars.reset(b"probe_cvar");
        let _ = cvars.info(contracts::CvarFlags(4));
        assert!(client.vfs().read(b"probe.txt").is_none());
        assert!(client.vfs().list(b"", b".txt").is_empty());
        let _ = client.clock().milliseconds();
        client.commands().add(b"probe_cmd");
        client.commands().remove(b"probe_cmd");
        let _ = client.commands().argc();
        let _ = client.commands().args();
        client.commands().queue(b"echo probe");
        client.commands().send_to_server(b"say hi");
        client.log().print(b"probe frame\n");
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
    fn renderer_restarted(&mut self, _ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        Ok(())
    }
    fn shutdown(&mut self, _ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        Ok(())
    }
    fn query(
        &mut self,
        _ctx: &mut ClientCtx<'_>,
        query: ClientQuery,
    ) -> Result<Option<i32>, GameFault> {
        Ok(match query {
            ClientQuery::CrosshairPlayer => Some(3),
            _ => None,
        })
    }
}

fn probe() -> Box<dyn ClientGame> {
    Box::new(Probe::default())
}

fn host() -> ClientHost {
    ClientHost::new(
        Composition {
            name: "test",
            server: None,
            client: Some(probe),
        },
        client::ClientCore::new(client::ClientSettings::default()),
        Box::new(NoTransport),
        Box::new(NoServices),
        Box::new(NoInput),
    )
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
    host.shell_frame(0).unwrap(); // menu over game

    assert_eq!(host.query(ClientQuery::CrosshairPlayer).unwrap().0, Some(3));
    assert_eq!(host.query(ClientQuery::CrosshairPlayer).unwrap().0, Some(3));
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
    let mut bare = ClientHost::new(
        Composition {
            name: "test",
            server: None,
            client: None,
        },
        client::ClientCore::new(client::ClientSettings::default()),
        Box::new(NoTransport),
        Box::new(NoServices),
        Box::new(NoInput),
    );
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

/// A generic native client game for the renderer-restart proof
/// (#127 review 1, B3): it is not push-cube and nothing in the host
/// knows it. Each instance takes a fresh id from the constructor,
/// keeps shell state (`shell_visits`, `restarts`) and session state.
struct Restartable {
    id: i32,
    shell_visits: i32,
    restarts: i32,
    in_session: bool,
}

fn restartable() -> Box<dyn ClientGame> {
    let id = RESTART_BUILDS.fetch_add(1, Ordering::SeqCst) + 1;
    Box::new(Restartable {
        id,
        shell_visits: 0,
        restarts: 0,
        in_session: false,
    })
}

impl ClientGame for Restartable {
    fn init(&mut self, _ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        Ok(())
    }
    fn shell_frame(
        &mut self,
        _ctx: &mut ShellCtx<'_>,
        _frame: ShellFrame,
    ) -> Result<ShellOutcome, GameFault> {
        self.shell_visits += 1;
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
        _ctx: &mut SessionCtx<'_>,
        _frame: SessionFrame,
    ) -> Result<(), GameFault> {
        assert!(self.in_session, "session state kept across the restart");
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
    fn key_event(&mut self, _ctx: &mut ClientCtx<'_>, _event: KeyEvent) -> Result<(), GameFault> {
        Ok(())
    }
    fn pointer_event(
        &mut self,
        _ctx: &mut ClientCtx<'_>,
        _event: PointerEvent,
    ) -> Result<(), GameFault> {
        Ok(())
    }
    fn console_command(&mut self, _ctx: &mut ClientCtx<'_>) -> Result<bool, GameFault> {
        Ok(false)
    }
    fn shell_request(
        &mut self,
        _ctx: &mut ShellCtx<'_>,
        _request: ShellRequest,
    ) -> Result<(), GameFault> {
        Ok(())
    }
    fn renderer_restarted(&mut self, _ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        self.restarts += 1;
        RESTART_NOTICES.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn shutdown(&mut self, _ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        Ok(())
    }
    fn query(
        &mut self,
        _ctx: &mut ClientCtx<'_>,
        query: ClientQuery,
    ) -> Result<Option<i32>, GameFault> {
        // Read back the instance and its shell state through the
        // host (test-only use of the query door).
        Ok(match query {
            ClientQuery::CrosshairPlayer => Some(self.id),
            ClientQuery::LastAttacker => Some(self.shell_visits * 100 + self.restarts),
            _ => None,
        })
    }
}

fn restart_host() -> ClientHost {
    ClientHost::new(
        Composition {
            name: "restartable",
            server: None,
            client: Some(restartable),
        },
        client::ClientCore::new(client::ClientSettings::default()),
        Box::new(NoTransport),
        Box::new(NoServices),
        Box::new(NoInput),
    )
}

/// Instance id and packed shell state (`visits * 100 + restarts`).
fn identity(host: &mut ClientHost) -> (i32, i32) {
    let id = host.query(ClientQuery::CrosshairPlayer).unwrap().0.unwrap();
    let state = host.query(ClientQuery::LastAttacker).unwrap().0.unwrap();
    (id, state)
}

#[test]
fn renderer_restart_keeps_the_one_instance_and_its_state() {
    RESTART_BUILDS.store(0, Ordering::SeqCst);
    RESTART_NOTICES.store(0, Ordering::SeqCst);
    let mut host = restart_host();

    // No game built yet: the notice is a no-op, nothing constructed.
    host.renderer_restarted().unwrap();
    assert_eq!(RESTART_BUILDS.load(Ordering::SeqCst), 0);
    assert_eq!(RESTART_NOTICES.load(Ordering::SeqCst), 0);
    assert_eq!(host.phase(), ClientPhase::NoGame);

    host.build_game().unwrap();
    host.shell_frame(0).unwrap();
    host.shell_frame(0).unwrap();
    assert_eq!(identity(&mut host), (1, 200));

    // Shell-phase restart: same instance, shell state kept, notice
    // delivered once, phase unchanged.
    host.renderer_restarted().unwrap();
    assert_eq!(host.phase(), ClientPhase::Shell);
    assert_eq!(identity(&mut host), (1, 201));

    // A later shell leg asking for the game again does not rebuild.
    host.build_game().unwrap();
    assert_eq!(RESTART_BUILDS.load(Ordering::SeqCst), 1);

    // Session-phase restart (a map load's renderer reopen): the
    // session survives and the phase is restored as it was.
    host.session_begin(begin_info()).unwrap();
    host.renderer_restarted().unwrap();
    assert_eq!(host.phase(), ClientPhase::Session);
    host.session_frame(frame(0)).unwrap();
    host.session_end(SessionEndReason::Disconnect).unwrap();
    assert_eq!(host.phase(), ClientPhase::Shell);
    host.shell_frame(0).unwrap();

    // One construction for the application: shell visits (3) and
    // restarts (2) accumulated on that one instance.
    assert_eq!(identity(&mut host), (1, 302));
    assert_eq!(RESTART_BUILDS.load(Ordering::SeqCst), 1);
    assert_eq!(RESTART_NOTICES.load(Ordering::SeqCst), 2);
    host.shutdown().unwrap();
}

#[test]
fn legacy_slot_is_some_only_with_legacy_qvm() {
    // The contracts document `None` from hosts without legacy
    // support; the typed host lends its state only when the
    // `legacy-qvm` feature compiles the legacy set in.
    let mut state = ClientState::new(
        client::ClientCore::new(client::ClientSettings::default()),
        Box::new(NoTransport),
        Box::new(NoServices),
        Box::new(NoInput),
    );
    let mut ctx = ClientCtx::new(&mut state);
    assert_eq!(ctx.legacy().is_some(), cfg!(feature = "legacy-qvm"));
}
