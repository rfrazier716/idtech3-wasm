//! The server contract's shape, pinned through the typed host: a
//! trivial in-test `ServerGame`, registered by a non-capturing
//! constructor, driven only through `ServerHost`.

use std::cell::RefCell;

use collision::{Scratch, Space};
use contracts::{
    Admission, Audience, ConnectInfo, Entity, EntityNum, FrameStep, GameFault, InitInfo, Seat,
    ServerCtx, ServerGame, TraceRequest, Word,
};
use engine::Composition;
use engine::output::Fault;
use engine::server::{NoServices, ServerHost, ServerState};
use server::SeatState;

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

fn host_with(server: fn() -> Box<dyn ServerGame>) -> ServerHost {
    let mut host = ServerHost::new(
        Composition {
            name: "test",
            server: Some(server),
            client: None,
        },
        Box::new(NoServices),
    );
    host.server_mut().resize(8, 64);
    host
}

fn host() -> ServerHost {
    host_with(probe)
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
        Err(Fault::Drop(_))
    ));
}

#[test]
fn spawn_builds_the_game_from_the_registered_constructor() {
    let mut host = host();
    host.spawn_game(SPAWN).unwrap();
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
    host.spawn_game(SPAWN).unwrap();
    host.frame_step(FrameStep::Tick { time: 50 }).unwrap();
    assert_eq!(
        host.frame_step(FrameStep::Tick { time: -1 }),
        Err(Fault::Drop("negative time".into()))
    );
}

#[test]
fn entry_points_carry_their_answers() {
    let mut host = host();
    host.spawn_game(SPAWN).unwrap();
    host.state_mut().take_printed();
    let human = ConnectInfo {
        first_time: true,
        is_bot: false,
    };
    let bot = ConnectInfo {
        first_time: true,
        is_bot: true,
    };
    assert_eq!(host.client_connect_game(0, human), Ok(Admission::Admit));
    assert_eq!(
        host.client_connect_game(0, bot),
        Ok(Admission::Refuse(b"no bots".to_vec()))
    );
    host.client_command_game(0, &[b"say", b"hello"]).unwrap();
    assert_eq!(host.state_mut().take_printed(), vec![b"hello".to_vec()]);
    assert_eq!(host.console_command_game(&[b"probe"]), Ok(true));
    assert_eq!(host.console_command_game(&[b"other"]), Ok(false));
    // A seat the host does not own never reaches the game.
    assert!(matches!(
        host.client_connect_game(8, human),
        Err(Fault::Drop(_))
    ));
}

#[test]
fn queued_commands_wait_for_the_host() {
    let mut host = host();
    host.spawn_game(SPAWN).unwrap();
    host.spawn_game(InitInfo {
        restart: true,
        ..SPAWN
    })
    .unwrap();
    assert_eq!(
        host.state_mut().take_queued_commands(),
        vec![b"restarted".to_vec()]
    );
}

#[test]
fn final_shutdown_drops_the_game() {
    let mut host = host();
    host.spawn_game(SPAWN).unwrap();
    host.shutdown_game(true).unwrap();
    assert!(host.game_loaded());
    host.shutdown_game(false).unwrap();
    assert!(!host.game_loaded());
}

/// A box entity in a 4096-unit box world: everything a native game
/// does goes through the context and lands in core.
struct Linker;

fn linker() -> Box<dyn ServerGame> {
    Box::new(Linker)
}

const CONTENTS_BODY: i32 = 0x0200_0000;

fn box_entity(number: i32) -> Entity {
    let mut entity = Entity::default();
    entity.state.set_word(0, Word::from_i32(number));
    entity.shared.mins = [-8.0; 3];
    entity.shared.maxs = [8.0; 3];
    entity.shared.contents = CONTENTS_BODY;
    // In the box world's cluster-0 leaf.
    entity.shared.current_origin = [64.0, 0.0, 0.0];
    entity
}

impl ServerGame for Linker {
    fn init(&mut self, ctx: &mut ServerCtx<'_>, _info: InitInfo) -> Result<(), GameFault> {
        ctx.world().set_entity_count(2)?;
        let one = EntityNum::new(1, 1024).unwrap();
        ctx.world().set_entity(one, &box_entity(1))?;
        ctx.world().link(one)?;
        ctx.net().set_configstring(5, b"hello")?;
        ctx.cvars().set(b"probe_cvar", Some(b"7"))?;
        Ok(())
    }
    fn frame(&mut self, ctx: &mut ServerCtx<'_>, _step: FrameStep) -> Result<(), GameFault> {
        let hit = ctx.world().trace(&TraceRequest {
            start: [0.0, 0.0, 0.0],
            end: [128.0, 0.0, 0.0],
            mins: [0.0; 3],
            maxs: [0.0; 3],
            pass_entity: EntityNum::NONE.get() as i32,
            content_mask: CONTENTS_BODY,
            capsule: false,
        })?;
        let found = ctx
            .world()
            .entities_in_box([0.0, -16.0, -16.0], [128.0, 16.0, 16.0], 16);
        let line = format!(
            "hit {} at {:.3}, {} in box, probe_cvar {}",
            hit.entity.word(),
            hit.fraction,
            found.len(),
            ctx.cvars().integer(b"probe_cvar")
        );
        ctx.log().print(line.as_bytes());
        ctx.net()
            .send_command(Audience::Seat(Seat::new(0, 8).unwrap()), b"print \"hi\"")?;
        Ok(())
    }
    fn client_connect(
        &mut self,
        _ctx: &mut ServerCtx<'_>,
        _seat: Seat,
        _info: ConnectInfo,
    ) -> Result<Admission, GameFault> {
        Ok(Admission::Admit)
    }
    fn client_begin(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        Ok(())
    }
    fn client_command(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        Ok(())
    }
    fn client_think(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        Ok(())
    }
    fn client_disconnect(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        DISCONNECTS.with(|log| log.borrow_mut().push(seat.index()));
        ctx.log().print(b"disconnect\n");
        Ok(())
    }
    fn console_command(&mut self, ctx: &mut ServerCtx<'_>) -> Result<bool, GameFault> {
        // `flood`: post until seat 0's reliable queue overflows.
        if ctx.commands().argv(0) != b"flood" {
            return Ok(false);
        }
        let seat = Seat::new(0, 8).unwrap();
        for _ in 0..80 {
            ctx.net()
                .send_command(Audience::Seat(seat), b"print \"x\"")?;
        }
        ctx.log().print(b"flooded\n");
        Ok(true)
    }
    fn shutdown(&mut self, _ctx: &mut ServerCtx<'_>, _restart: bool) -> Result<(), GameFault> {
        Ok(())
    }
}

std::thread_local! {
    static DISCONNECTS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// A one-leaf box world 8192 units across (the dispatch tests'
/// synthetic map).
fn box_world() -> Space {
    let mut lumps: [Vec<u8>; 17] = core::array::from_fn(|_| Vec::new());
    lumps[0] = b"{\"classname\" \"worldspawn\"}\n\0".to_vec();
    lumps[1].extend_from_slice(&[0u8; 64]);
    lumps[1].extend_from_slice(&0_i32.to_le_bytes());
    lumps[1].extend_from_slice(&1_i32.to_le_bytes());
    for dist in [128.0_f32, 0.0, 256.0] {
        for f in [1.0_f32, 0.0, 0.0, dist] {
            lumps[2].extend_from_slice(&f.to_le_bytes());
        }
    }
    for (plane, front, back) in [(0_i32, 2_i32, 1_i32), (1, -2, -1), (2, -4, -3)] {
        for v in [plane, front, back] {
            lumps[3].extend_from_slice(&v.to_le_bytes());
        }
        lumps[3].extend_from_slice(&[0u8; 24]);
    }
    for (cluster, area) in [(-1_i32, -1_i32), (0, 0), (1, 1), (2, 1)] {
        lumps[4].extend_from_slice(&cluster.to_le_bytes());
        lumps[4].extend_from_slice(&area.to_le_bytes());
        lumps[4].extend_from_slice(&[0u8; 40]);
    }
    for f in [-4096.0_f32, -4096.0, -4096.0, 4096.0, 4096.0, 4096.0] {
        lumps[7].extend_from_slice(&f.to_le_bytes());
    }
    lumps[7].extend_from_slice(&[0u8; 16]);
    let mut out = Vec::new();
    out.extend_from_slice(b"IBSP");
    out.extend_from_slice(&46_i32.to_le_bytes());
    let mut offset = 8 + 17 * 8;
    for lump in &lumps {
        out.extend_from_slice(&(offset as i32).to_le_bytes());
        out.extend_from_slice(&(lump.len() as i32).to_le_bytes());
        offset += lump.len();
    }
    for lump in &lumps {
        out.extend_from_slice(lump);
    }
    let mut space = Space::default();
    space.load(&out, &mut Scratch::default()).unwrap();
    space
}

fn linker_host() -> ServerHost {
    let mut host = host_with(linker);
    let space = box_world();
    host.server_mut().clear_world(&space).unwrap();
    host.set_space(space);
    host
}

#[test]
fn capability_calls_reach_core() {
    let mut host = linker_host();
    host.spawn_game(SPAWN).unwrap();
    // Linked into the host's sectors through the store.
    let stored = host
        .state()
        .entity(EntityNum::new(1, 1024).unwrap())
        .unwrap();
    assert!(stored.shared.linked, "link wrote r.linked into the store");
    assert_eq!(
        stored.shared.absmin,
        [55.0, -9.0, -9.0],
        "link computed absmin"
    );
    // Net and cvars landed in the domain and the console.
    assert_eq!(host.server().bulletin().entry(5), Ok(&b"hello"[..]));
    assert_eq!(host.console().cvars.integer(b"probe_cvar"), 7);
    // World queries see the linked entity.
    host.server_mut().seats_mut()[0].state = SeatState::Active;
    host.frame_step(FrameStep::Tick { time: 50 }).unwrap();
    assert_eq!(
        host.state_mut().take_printed(),
        vec![b"hit 1 at 0.437, 1 in box, probe_cvar 7".to_vec()]
    );
    assert_eq!(host.server().outbox().read(0, 1), b"print \"hi\"");
}

#[test]
fn a_drop_caused_by_a_post_disconnects_after_the_call_returns() {
    DISCONNECTS.with(|log| log.borrow_mut().clear());
    let mut host = linker_host();
    host.spawn_game(SPAWN).unwrap();
    host.state_mut().take_printed();
    host.server_mut().seats_mut()[0].state = SeatState::Active;
    host.server_mut().seats_mut()[0].name = b"Flood".to_vec();
    assert_eq!(host.console_command_game(&[b"flood"]), Ok(true));
    // The game finished its entry (its last print is in order
    // before the drop's), then the host dropped the seat and the
    // game heard the disconnect as its own entry.
    let printed = host.state_mut().take_printed();
    let flooded = printed.iter().position(|line| line == b"flooded\n");
    let disconnect = printed.iter().position(|line| line == b"disconnect\n");
    assert!(flooded.is_some() && disconnect.is_some(), "{printed:?}");
    assert!(flooded < disconnect, "{printed:?}");
    assert_eq!(DISCONNECTS.with(|log| log.borrow().clone()), vec![0]);
    assert_eq!(host.server().seats()[0].state, SeatState::Zombie);
}

#[test]
fn a_fault_drops_scheduled_work_with_the_entry() {
    DISCONNECTS.with(|log| log.borrow_mut().clear());
    let mut host = host();
    host.spawn_game(SPAWN).unwrap();
    host.server_mut().seats_mut()[0].state = SeatState::Active;
    // An overflow drop scheduled before a fault never runs.
    host.state_mut()
        .core
        .overflow_drops
        .push((0, b"overflow".to_vec()));
    assert!(host.frame_step(FrameStep::Tick { time: -1 }).is_err());
    assert!(host.state().core.overflow_drops.is_empty());
    assert_eq!(host.server().seats()[0].state, SeatState::Active);
}

std::thread_local! {
    static STEPS: RefCell<Vec<FrameStep>> = const { RefCell::new(Vec::new()) };
}

/// Records the frame steps it is given.
struct Stepper;

fn stepper() -> Box<dyn ServerGame> {
    Box::new(Stepper)
}

impl ServerGame for Stepper {
    fn init(&mut self, _ctx: &mut ServerCtx<'_>, _info: InitInfo) -> Result<(), GameFault> {
        Ok(())
    }
    fn frame(&mut self, _ctx: &mut ServerCtx<'_>, step: FrameStep) -> Result<(), GameFault> {
        STEPS.with(|steps| steps.borrow_mut().push(step));
        Ok(())
    }
    fn client_connect(
        &mut self,
        _ctx: &mut ServerCtx<'_>,
        _seat: Seat,
        _info: ConnectInfo,
    ) -> Result<Admission, GameFault> {
        Ok(Admission::Admit)
    }
    fn client_begin(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        Ok(())
    }
    fn client_command(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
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
    fn console_command(&mut self, _ctx: &mut ServerCtx<'_>) -> Result<bool, GameFault> {
        Ok(false)
    }
    fn shutdown(&mut self, _ctx: &mut ServerCtx<'_>, _restart: bool) -> Result<(), GameFault> {
        Ok(())
    }
}

#[test]
fn frame_runs_begin_once_then_one_tick_per_due_tick() {
    STEPS.with(|steps| steps.borrow_mut().clear());
    let mut host = host_with(stepper);
    host.spawn_game(SPAWN).unwrap();
    host.server_mut().clocks_mut().server_time = 10_000;
    host.server_mut().clocks_mut().map_time = 5_000;
    let facts = server::FrameFacts {
        snapshot: server::SnapshotFacts {
            now_ms: 10_000,
            pad_packets: 0,
            server_flags: 0,
            no_areas: false,
            game_running: true,
            rate: server::RateFacts {
                max_rate: 0,
                min_rate: 0,
                timescale: 1.0,
                lan_force_rate: true,
            },
            lan: &[],
        },
        killserver: false,
        running: true,
        cl_paused: false,
        sv_paused: false,
        fps: 20,
        fps_value: 20.0,
        dedicated: true,
        bot_enable: true,
        timeout_secs: 200,
        zombie_secs: 2,
        serverinfo: None,
        systeminfo: None,
        heartbeat: server::HeartbeatFacts {
            public: false,
            masters: &[],
            master_names: &[],
            message: b"QuakeArena-1",
        },
    };
    // 150ms at sv_fps 20: three ticks, the dedicated bot frame
    // once before them at the map time the frame began.
    let outcome = host.frame(150, &facts, None).unwrap();
    assert_eq!(outcome.ticks, 3);
    assert_eq!(
        STEPS.with(|steps| steps.borrow().clone()),
        vec![
            FrameStep::Begin { time: 5_000 },
            FrameStep::Tick { time: 5_050 },
            FrameStep::Tick { time: 5_100 },
            FrameStep::Tick { time: 5_150 },
        ]
    );
    // Not yet due: a dedicated server still runs its bot frame
    // (`SV_BotFrame` before the residual check), and no tick.
    STEPS.with(|steps| steps.borrow_mut().clear());
    let outcome = host.frame(10, &facts, None).unwrap();
    assert_eq!(outcome.ticks, 0);
    assert_eq!(
        STEPS.with(|steps| steps.borrow().clone()),
        vec![FrameStep::Begin { time: 5_150 }]
    );
}

/// S5 (#213): a composition with no server game registered is
/// legal; building is a no-op and a spawn attempt faults with
/// the boot verdict instead of entering a game.
#[test]
fn no_game_registered_spawn_faults() {
    let mut host = ServerHost::new(
        Composition {
            name: "test",
            server: None,
            client: None,
        },
        Box::new(NoServices),
    );
    host.build_game();
    let fault = host.spawn_game(SPAWN).unwrap_err();
    assert!(
        matches!(&fault, Fault::Drop(message) if message == "no game registered"),
        "{fault:?}"
    );
}

/// Calls `World::set_brush_model` from a console command and prints
/// what came back, bounds or the fault text (#127 review 1,
/// advisory g).
struct Brusher;

fn brusher() -> Box<dyn ServerGame> {
    Box::new(Brusher)
}

impl ServerGame for Brusher {
    fn init(&mut self, ctx: &mut ServerCtx<'_>, _info: InitInfo) -> Result<(), GameFault> {
        ctx.world().set_entity_count(3)?;
        Ok(())
    }
    fn frame(&mut self, _ctx: &mut ServerCtx<'_>, _step: FrameStep) -> Result<(), GameFault> {
        Ok(())
    }
    fn client_connect(
        &mut self,
        _ctx: &mut ServerCtx<'_>,
        _seat: Seat,
        _info: ConnectInfo,
    ) -> Result<Admission, GameFault> {
        Ok(Admission::Admit)
    }
    fn client_begin(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        Ok(())
    }
    fn client_command(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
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
        if ctx.commands().argv(0) != b"brush" {
            return Ok(false);
        }
        let entity: i32 = String::from_utf8_lossy(ctx.commands().argv(1))
            .parse()
            .unwrap();
        let name = ctx.commands().argv(2).to_vec();
        let line = match ctx
            .world()
            .set_brush_model(EntityNum::new(entity, 1024).unwrap(), &name)
        {
            Ok((mins, maxs)) => format!("bounds {mins:?} {maxs:?}"),
            Err(GameFault::Drop(text)) => format!("drop {text}"),
            Err(GameFault::Fatal(text)) => format!("fatal {text}"),
        };
        ctx.log().print(line.as_bytes());
        Ok(true)
    }
    fn shutdown(&mut self, _ctx: &mut ServerCtx<'_>, _restart: bool) -> Result<(), GameFault> {
        Ok(())
    }
}

#[test]
fn set_brush_model_returns_bounds_and_drops_bad_models_before_writing() {
    let mut host = host_with(brusher);
    let space = box_world();
    host.server_mut().clear_world(&space).unwrap();
    host.set_space(space);
    host.spawn_game(SPAWN).unwrap();
    host.state_mut().take_printed();

    // The box world's one inline model is the world, *0: its
    // bounds come back (CM_LoadSubmodels spreads them a unit past
    // the lump's +-4096), and the entity is linked with them.
    assert_eq!(
        host.console_command_game(&[b"brush", b"1", b"*0"]),
        Ok(true)
    );
    assert_eq!(
        host.state_mut().take_printed(),
        vec![b"bounds [-4097.0, -4097.0, -4097.0] [4097.0, 4097.0, 4097.0]".to_vec()]
    );
    let stored = host
        .state()
        .entity(EntityNum::new(1, 1024).unwrap())
        .unwrap();
    assert!(stored.shared.linked);
    // SV_LinkEntity's abs box is the bounds plus one more unit.
    assert_eq!(stored.shared.absmin[0], -4098.0, "linked with the bounds");

    // A number the map lacks is CM_InlineModel's drop, raised
    // before anything is written: entity 2 stays unlinked.
    assert_eq!(
        host.console_command_game(&[b"brush", b"2", b"*1"]),
        Ok(true)
    );
    assert_eq!(
        host.state_mut().take_printed(),
        vec![b"drop CM_InlineModel: bad number".to_vec()]
    );
    let stored = host
        .state()
        .entity(EntityNum::new(2, 1024).unwrap())
        .unwrap();
    assert!(!stored.shared.linked, "a bad model writes nothing");

    // A name that is not "*N" is SV_SetBrushModel's own drop.
    assert_eq!(
        host.console_command_game(&[b"brush", b"2", b"models/box.md3"]),
        Ok(true)
    );
    assert_eq!(
        host.state_mut().take_printed(),
        vec![b"drop SV_SetBrushModel: models/box.md3 isn't a brush model".to_vec()]
    );
}

#[test]
fn frame_sends_begin_only_while_bot_enable_is_set() {
    // FrameStep::Begin is the bot frame (`SV_BotFrame`): the
    // contract documents it as sent only with bot_enable set.
    STEPS.with(|steps| steps.borrow_mut().clear());
    let mut host = host_with(stepper);
    host.spawn_game(SPAWN).unwrap();
    host.server_mut().clocks_mut().server_time = 10_000;
    host.server_mut().clocks_mut().map_time = 5_000;
    let facts = server::FrameFacts {
        snapshot: server::SnapshotFacts {
            now_ms: 10_000,
            pad_packets: 0,
            server_flags: 0,
            no_areas: false,
            game_running: true,
            rate: server::RateFacts {
                max_rate: 0,
                min_rate: 0,
                timescale: 1.0,
                lan_force_rate: true,
            },
            lan: &[],
        },
        killserver: false,
        running: true,
        cl_paused: false,
        sv_paused: false,
        fps: 20,
        fps_value: 20.0,
        dedicated: true,
        bot_enable: false,
        timeout_secs: 200,
        zombie_secs: 2,
        serverinfo: None,
        systeminfo: None,
        heartbeat: server::HeartbeatFacts {
            public: false,
            masters: &[],
            master_names: &[],
            message: b"QuakeArena-1",
        },
    };
    let outcome = host.frame(100, &facts, None).unwrap();
    assert_eq!(outcome.ticks, 2);
    assert_eq!(
        STEPS.with(|steps| steps.borrow().clone()),
        vec![
            FrameStep::Tick { time: 5_050 },
            FrameStep::Tick { time: 5_100 },
        ]
    );
}

#[test]
fn legacy_slot_is_some_only_with_legacy_qvm() {
    // The contracts document `None` from hosts without legacy
    // support; the typed host lends its state only when the
    // `legacy-qvm` feature compiles the legacy set in.
    let mut state = ServerState::new();
    let mut ctx = ServerCtx::new(&mut state);
    assert_eq!(ctx.legacy().is_some(), cfg!(feature = "legacy-qvm"));
}
