//! The server contract's shape, pinned through the typed host: a
//! trivial in-test `ServerGame`, registered by a non-capturing
//! constructor, driven only through `ServerHost`.

use contracts::{
    Admission, ConnectInfo, Entity, EntityNum, FrameStep, GameFault, InitInfo, Seat, ServerCtx,
    ServerGame, Word,
};
use engine::Composition;
use engine::server::ServerHost;

/// Records nothing outside itself: everything observable goes through
/// the context, as a native game's must.
#[derive(Default)]
struct Probe {
    ticks: i32,
}

impl ServerGame for Probe {
    fn init(&mut self, ctx: &mut ServerCtx<'_>, info: InitInfo) -> Result<(), GameFault> {
        ctx.log().print(b"init\n");
        ctx.world().set_entity_count(2)?;
        let mut entity = Entity::default();
        entity.state.set_word(0, Word::from_i32(1));
        ctx.world()
            .set_entity(EntityNum::new(1, 1024).unwrap(), &entity)?;
        if info.restart {
            ctx.commands().queue(b"restarted");
        }
        Ok(())
    }

    fn frame(&mut self, ctx: &mut ServerCtx<'_>, step: FrameStep) -> Result<(), GameFault> {
        match step {
            FrameStep::Begin { .. } => Ok(()),
            FrameStep::Tick { time } if time < 0 => Err(GameFault::Drop("negative time".into())),
            FrameStep::Tick { .. } => {
                self.ticks += 1;
                ctx.log().print(b"tick\n");
                Ok(())
            }
        }
    }

    fn client_connect(
        &mut self,
        _ctx: &mut ServerCtx<'_>,
        _seat: Seat,
        info: ConnectInfo,
    ) -> Result<Admission, GameFault> {
        Ok(if info.is_bot {
            Admission::Refuse(b"no bots".to_vec())
        } else {
            Admission::Admit
        })
    }

    fn client_begin(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        Ok(())
    }

    fn client_command(&mut self, ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        let echo = ctx.commands().argv(1).to_vec();
        ctx.log().print(&echo);
        Ok(())
    }

    fn client_think(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        Ok(())
    }

    fn client_disconnect(
        &mut self,
        _ctx: &mut ServerCtx<'_>,
        _seat: Seat,
    ) -> Result<(), GameFault> {
        Ok(())
    }

    fn console_command(&mut self, ctx: &mut ServerCtx<'_>) -> Result<bool, GameFault> {
        Ok(ctx.commands().argv(0) == b"probe")
    }

    fn shutdown(&mut self, _ctx: &mut ServerCtx<'_>, _restart: bool) -> Result<(), GameFault> {
        Ok(())
    }
}

fn probe() -> Box<dyn ServerGame> {
    Box::new(Probe::default())
}

fn host() -> ServerHost {
    ServerHost::new(Composition { server: probe })
}

const SPAWN: InitInfo = InitInfo {
    level_time: 0,
    random_seed: 1337,
    restart: false,
};

#[test]
fn entering_before_spawn_is_a_fault_not_a_panic() {
    let mut host = host();
    assert!(!host.game_loaded());
    assert!(matches!(
        host.frame_step(FrameStep::Tick { time: 50 }),
        Err(GameFault::Drop(_))
    ));
}

#[test]
fn spawn_builds_the_game_from_the_registered_constructor() {
    let mut host = host();
    host.spawn(SPAWN).unwrap();
    assert!(host.game_loaded());
    assert_eq!(host.state_mut().take_printed(), vec![b"init\n".to_vec()]);
    assert_eq!(host.state().entity_count(), 2);
    let stored = host
        .state()
        .entity(EntityNum::new(1, 1024).unwrap())
        .unwrap();
    assert_eq!(stored.state.word(0).map(Word::as_i32), Some(1));
}

#[test]
fn faults_come_back_as_values() {
    let mut host = host();
    host.spawn(SPAWN).unwrap();
    host.frame_step(FrameStep::Tick { time: 50 }).unwrap();
    assert_eq!(
        host.frame_step(FrameStep::Tick { time: -1 }),
        Err(GameFault::Drop("negative time".into()))
    );
}

#[test]
fn entry_points_carry_their_answers() {
    let mut host = host();
    host.spawn(SPAWN).unwrap();
    host.state_mut().take_printed();
    let seat = Seat::new(0, 8).unwrap();
    let human = ConnectInfo {
        first_time: true,
        is_bot: false,
    };
    let bot = ConnectInfo {
        first_time: true,
        is_bot: true,
    };
    assert_eq!(host.client_connect(seat, human), Ok(Admission::Admit));
    assert_eq!(
        host.client_connect(seat, bot),
        Ok(Admission::Refuse(b"no bots".to_vec()))
    );
    host.client_command(seat, &[b"say", b"hello"]).unwrap();
    assert_eq!(host.state_mut().take_printed(), vec![b"hello".to_vec()]);
    assert_eq!(host.console_command(&[b"probe"]), Ok(true));
    assert_eq!(host.console_command(&[b"other"]), Ok(false));
}

#[test]
fn queued_commands_wait_for_the_host() {
    let mut host = host();
    host.spawn(SPAWN).unwrap();
    host.spawn(InitInfo {
        restart: true,
        ..SPAWN
    })
    .unwrap();
    assert_eq!(
        host.state_mut().take_queued_commands(),
        b"restarted\n".to_vec()
    );
}

#[test]
fn final_shutdown_drops_the_game() {
    let mut host = host();
    host.spawn(SPAWN).unwrap();
    host.shutdown(true).unwrap();
    assert!(host.game_loaded());
    host.shutdown(false).unwrap();
    assert!(!host.game_loaded());
}

#[test]
#[ignore = "S2 fill: World::link/trace and Net bodies are todo! in the scaffold"]
fn capability_calls_reach_core() {}

#[test]
#[ignore = "S2 fill: overflow drops schedule deferred disconnects after the entry point"]
fn a_drop_caused_by_a_post_disconnects_after_the_call_returns() {}

#[test]
#[ignore = "S2 fill: ServerHost::frame is todo! in the scaffold"]
fn frame_runs_begin_once_then_one_tick_per_due_tick() {}
