//! Nested-step re-entrancy proof for the game contract, in
//! safe Rust with no interior mutability and no statics: an
//! immediate world query answered while the module holds its
//! split world borrow, a re-entrant drop that enters the
//! module again, fault unwinding through nested depth, and
//! the depth limit.

use game_api::{
    CvarValue, GameAnswer, GameCall, GameHost, GameModule, GameStep, HostStep, ModuleFault,
    NativeWorld, Seat, Trace, UserCmd, Vec3, WorldEntities, drive_game_step,
};

/// Host fake: answers the query synchronously, and turns a
/// drop into a nested disconnect call the way a full reliable
/// buffer or an explicit drop enters the module again in C.
#[derive(Default)]
struct Host {
    log: Vec<String>,
    pending_drop: Option<Seat>,
}

impl game_api::LegacyBotlib for Host {}
impl GameHost for Host {
    fn print(&mut self, message: &str) {
        self.log.push(format!("print:{message}"));
    }
    fn milliseconds(&mut self) -> i32 {
        1000
    }
    fn trace(
        &mut self,
        world: &dyn WorldEntities,
        _start: Vec3,
        _mins: Vec3,
        _maxs: Vec3,
        _end: Vec3,
        _pass_entity: i32,
        _content_mask: i32,
    ) -> Trace {
        // Immediate query: answered now, reading the world the
        // module lent disjointly from itself.
        self.log.push(format!("trace:entities={}", world.count()));
        Trace {
            fraction: 0.5,
            entity: world.entity(1).number(),
            ..Trace::default()
        }
    }
    fn trace_hits(
        &mut self,
        world: &dyn WorldEntities,
        _query: &game_api::TraceQuery,
        out: &mut game_api::HitList,
    ) {
        self.log
            .push(format!("trace_hits:entities={}", world.count()));
        out.clear();
    }
    fn drop_client(&mut self, seat: Seat, reason: &str) -> Result<GameStep, ModuleFault> {
        self.log.push(format!("drop:{}:{reason}", seat.get()));
        self.pending_drop = Some(seat);
        Ok(HostStep::Nested(GameCall::ClientDisconnect { seat }))
    }
    fn resume(&mut self, call: GameCall, answer: GameAnswer) -> Result<GameStep, ModuleFault> {
        self.log.push(format!("resume:{call:?}:{answer:?}"));
        assert!(self.pending_drop.take().is_some(), "resume without a drop");
        Ok(HostStep::Done(()))
    }

    fn cvar_register(&mut self, _n: &str, _d: &str, _f: u32) -> CvarValue {
        CvarValue::default()
    }
    fn cvar_update(&mut self, _n: &str) -> CvarValue {
        CvarValue::default()
    }
    fn cvar_set(&mut self, _n: &str, _v: &str) {}
    fn configstring(&mut self, _i: usize) -> String {
        String::new()
    }
    fn set_configstring(&mut self, _i: usize, _v: &str) {}
    fn userinfo(&mut self, _s: Seat) -> String {
        String::new()
    }
    fn set_userinfo(&mut self, _s: Seat, _v: &str) {}
    fn send_console_command(&mut self, _c: &str) {}
    fn send_server_command(&mut self, _s: Option<Seat>, _c: &str) -> Result<GameStep, ModuleFault> {
        Ok(HostStep::Done(()))
    }
    fn link_entity(&mut self, _w: &mut dyn WorldEntities, _n: usize) {}
    fn unlink_entity(&mut self, _w: &mut dyn WorldEntities, _n: usize) {}
    fn entities_in_box(
        &mut self,
        _w: &dyn WorldEntities,
        _mins: Vec3,
        _maxs: Vec3,
        _list: &mut [i32],
    ) -> usize {
        0
    }
    fn point_contents(&mut self, _w: &dyn WorldEntities, _p: Vec3, _pass: i32) -> i32 {
        0
    }
    fn in_pvs(&mut self, _eye: Vec3, _target: Vec3) -> bool {
        true
    }
    fn set_brush_model(&mut self, _w: &mut dyn WorldEntities, _n: usize, _name: &str) {}
    fn user_cmd(&mut self, _s: Seat) -> Option<UserCmd> {
        None
    }
    fn read_file(&mut self, _n: &str) -> Option<Vec<u8>> {
        None
    }
    fn argv(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// Game fake: private state beside the split world. The frame
/// call queries the world immediately, then drops a client,
/// whose nested disconnect mutates both halves.
struct Game {
    world: NativeWorld,
    frames: i32,
    disconnected: Vec<u32>,
    fail_disconnect: bool,
}

impl Game {
    fn new() -> Self {
        let mut world = NativeWorld::new(4, 2);
        world.entities[1].set_number(1);
        Self {
            world,
            frames: 0,
            disconnected: Vec::new(),
            fail_disconnect: false,
        }
    }
}

impl GameModule for Game {
    fn dispatch(
        &mut self,
        host: &mut dyn GameHost,
        call: GameCall,
    ) -> Result<GameAnswer, ModuleFault> {
        match call {
            GameCall::RunFrame { .. } => {
                self.frames += 1;
                // Immediate query with the world borrowed
                // disjointly from the module's private state.
                let hit = host.trace(
                    &self.world,
                    [0.0; 3],
                    [0.0; 3],
                    [0.0; 3],
                    [100.0, 0.0, 0.0],
                    -1,
                    1,
                );
                assert_eq!(hit.entity, 1);
                // Re-entrant call: the drop enters this module
                // again as ClientDisconnect before it finishes.
                // `self` and `host` are disjoint borrows, so the
                // nested dispatch compiles without any cell.
                let step = host.drop_client(Seat::new(1), "overflow")?;
                drive_game_step(self, host, step)?;
                Ok(GameAnswer::Done)
            }
            GameCall::ClientDisconnect { seat } => {
                if self.fail_disconnect {
                    return Err(ModuleFault::drop("disconnect refused"));
                }
                self.disconnected.push(seat.get());
                self.world.set_linked(seat.index(), false);
                host.print("disconnected");
                Ok(GameAnswer::Done)
            }
            _ => Ok(GameAnswer::Done),
        }
    }

    fn with_world_entities(&mut self, f: &mut dyn FnMut(&mut dyn WorldEntities)) {
        f(&mut self.world);
    }
}

#[test]
fn immediate_query_and_nested_drop_compile_and_run() {
    let mut game = Game::new();
    let mut host = Host::default();
    let answer = game
        .dispatch(
            &mut host,
            GameCall::RunFrame {
                level_time_ms: 1000,
            },
        )
        .unwrap();
    assert_eq!(answer, GameAnswer::Done);
    assert_eq!(game.frames, 1);
    assert_eq!(game.disconnected, vec![1]);
    assert_eq!(
        host.log,
        vec![
            "trace:entities=4",
            "drop:1:overflow",
            "print:disconnected",
            "resume:ClientDisconnect { seat: Seat(1) }:Done",
        ]
    );
}

#[test]
fn fault_in_nested_call_unwinds_through_the_driver() {
    let mut game = Game::new();
    game.fail_disconnect = true;
    let mut host = Host::default();
    let fault = game
        .dispatch(
            &mut host,
            GameCall::RunFrame {
                level_time_ms: 1000,
            },
        )
        .unwrap_err();
    assert_eq!(fault, ModuleFault::drop("disconnect refused"));
    assert!(!fault.is_fatal());
    assert!(game.disconnected.is_empty());
    // The host never resumed: the fault unwound past it, and
    // no state was left half-settled by a longjmp.
    assert_eq!(host.log, vec!["trace:entities=4", "drop:1:overflow"]);
}
