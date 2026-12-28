//! Nested-step re-entrancy proof for the game contract, in
//! safe Rust with no interior mutability and no statics:
//! immediate world queries under disjoint borrows (including
//! during nested steps), multi-depth stacked drops, configstring
//! overflow chains clearing `SVF_BOT` in `resume`, fault
//! unwinding through nested depth, and both driver and host
//! recursion depth bounds.

use game_api::{
    CvarValue, ExecMode, GameAnswer, GameCall, GameHost, GameModule, GameStep, HostStep,
    ModuleFault, NativeWorld, RealTime, Seat, Trace, UserCmd, Vec3, WorldEntities, drive_game_step,
    sv_flags,
};

/// One suspended host call on the LIFO stack.
#[derive(Clone, Debug)]
enum Pending {
    Drop {
        seat: Seat,
    },
    ConfigstringOverflow {
        remaining_seats: Vec<Seat>,
        current: Seat,
    },
    InfiniteChain,
}

/// Host fake: answers world queries synchronously, stacks
/// suspended re-entrant calls cleanly (no single-slot clobber),
/// and enforces `MAX_NESTED_DEPTH` with a fault instead of a
/// panic.
#[derive(Default)]
struct Host {
    log: Vec<String>,
    pending: Vec<Pending>,
    overflow_seats: Vec<Seat>,
    infinite_chain: bool,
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
            entity: world.entity_clip(1).number,
            ..Trace::default()
        }
    }
    fn set_configstring(
        &mut self,
        world: &dyn WorldEntities,
        index: usize,
        value: &str,
    ) -> Result<GameStep, ModuleFault> {
        if index >= 1024 {
            return Err(ModuleFault::drop(format!(
                "SV_SetConfigstring: bad index {index}"
            )));
        }
        self.log.push(format!("cs:{index}:{value}"));
        let mut drops = Vec::new();
        for &seat in &self.overflow_seats {
            if index == 0 && (world.sv_flags(seat.index()) & sv_flags::NOSERVERINFO) != 0 {
                continue;
            }
            drops.push(seat);
        }
        if let Some(first) = drops.first().copied() {
            if self.pending.len() >= game_api::sdk_types::MAX_NESTED_DEPTH {
                return Err(ModuleFault::fatal("nested game call depth exceeded"));
            }
            let remaining_seats = drops[1..].to_vec();
            self.pending.push(Pending::ConfigstringOverflow {
                remaining_seats,
                current: first,
            });
            return Ok(HostStep::Nested(GameCall::ClientDisconnect { seat: first }));
        }
        Ok(HostStep::Done(()))
    }
    fn drop_client(&mut self, seat: Seat, reason: &str) -> Result<GameStep, ModuleFault> {
        if self.pending.len() >= game_api::sdk_types::MAX_NESTED_DEPTH {
            return Err(ModuleFault::fatal("nested game call depth exceeded"));
        }
        self.log.push(format!("drop:{}:{reason}", seat.get()));
        if self.infinite_chain {
            self.pending.push(Pending::InfiniteChain);
        } else {
            self.pending.push(Pending::Drop { seat });
        }
        Ok(HostStep::Nested(GameCall::ClientDisconnect { seat }))
    }
    fn resume(
        &mut self,
        world: &mut dyn WorldEntities,
        call: GameCall,
        answer: GameAnswer,
    ) -> Result<GameStep, ModuleFault> {
        self.log.push(format!("resume:{call:?}:{answer:?}"));
        let Some(top) = self.pending.pop() else {
            return Err(ModuleFault::fatal("resume with empty pending stack"));
        };
        match top {
            Pending::Drop { seat } => {
                let flags = world.sv_flags(seat.index());
                if flags & sv_flags::BOT != 0 {
                    world.set_sv_flags(seat.index(), flags & !sv_flags::BOT);
                }
                Ok(HostStep::Done(()))
            }
            Pending::ConfigstringOverflow {
                mut remaining_seats,
                current,
            } => {
                let flags = world.sv_flags(current.index());
                if flags & sv_flags::BOT != 0 {
                    world.set_sv_flags(current.index(), flags & !sv_flags::BOT);
                }
                if !remaining_seats.is_empty() {
                    let next = remaining_seats.remove(0);
                    self.pending.push(Pending::ConfigstringOverflow {
                        remaining_seats,
                        current: next,
                    });
                    return Ok(HostStep::Nested(GameCall::ClientDisconnect { seat: next }));
                }
                Ok(HostStep::Done(()))
            }
            Pending::InfiniteChain => {
                self.pending.push(Pending::InfiniteChain);
                Ok(HostStep::Nested(call))
            }
        }
    }

    fn cvar_register(&mut self, _n: &str, _d: &str, _f: u32) -> CvarValue {
        CvarValue::default()
    }
    fn cvar_update(&mut self, _n: &str) -> CvarValue {
        CvarValue::default()
    }
    fn cvar_set(&mut self, name: &str, _value: &str) -> Result<(), ModuleFault> {
        if name == "rconPassword" {
            return Err(ModuleFault::drop("protected cvar"));
        }
        Ok(())
    }
    fn configstring(&mut self, _i: usize) -> String {
        String::new()
    }
    fn userinfo(&mut self, _s: Seat) -> String {
        String::new()
    }
    fn set_userinfo(&mut self, _s: Seat, _v: &str) {}
    fn send_console_command(&mut self, _mode: ExecMode, _c: &str) {}
    fn send_server_command(&mut self, _s: Option<Seat>, _c: &str) -> Result<GameStep, ModuleFault> {
        Ok(HostStep::Done(()))
    }
    fn link_entity(&mut self, world: &mut dyn WorldEntities, number: usize) {
        self.log.push(format!("link:{number}"));
        world.set_linked(number, true);
        world.bump_linkcount(number);
    }
    fn unlink_entity(&mut self, world: &mut dyn WorldEntities, number: usize) {
        world.set_linked(number, false);
    }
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
    fn set_brush_model(
        &mut self,
        world: &mut dyn WorldEntities,
        number: usize,
        name: &str,
    ) -> Result<(), ModuleFault> {
        let Some(rest) = name.strip_prefix('*') else {
            return Err(ModuleFault::drop("not a brush model"));
        };
        let index: i32 = rest.parse().unwrap_or(0);
        world.set_modelindex(number, index);
        world.set_bounds(number, [-8.0; 3], [8.0; 3]);
        world.set_bmodel(number, true);
        world.set_contents(number, -1);
        self.link_entity(world, number);
        Ok(())
    }
    fn bot_allocate_client(&mut self, world: &mut dyn WorldEntities) -> Option<Seat> {
        world.set_number(0, 0);
        Some(Seat::new(0))
    }
    fn bot_free_client(
        &mut self,
        world: &mut dyn WorldEntities,
        seat: Seat,
    ) -> Result<(), ModuleFault> {
        let flags = world.sv_flags(seat.index());
        world.set_sv_flags(seat.index(), flags & !sv_flags::BOT);
        Ok(())
    }
    fn user_cmd(&mut self, _s: Seat) -> Option<UserCmd> {
        None
    }
    fn read_file(&mut self, _n: &str) -> Option<Vec<u8>> {
        None
    }
    fn argv(&mut self) -> Vec<String> {
        Vec::new()
    }
    fn real_time(&mut self) -> RealTime {
        RealTime::default()
    }
    fn server_info(&mut self) -> String {
        String::new()
    }
    fn cvar_reset(&mut self, _name: &str) -> Result<(), ModuleFault> {
        Ok(())
    }
    fn cvar_value(&mut self, _name: &str) -> CvarValue {
        CvarValue::default()
    }
    fn in_pvs_ignore_portals(&mut self, _eye: Vec3, _target: Vec3) -> bool {
        true
    }
    fn adjust_area_portal_state(&mut self, _entity: usize, _open: bool) {}
    fn areas_connected(&mut self, _area1: i32, _area2: i32) -> bool {
        true
    }
    fn trace_capsule(
        &mut self,
        world: &dyn WorldEntities,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        pass_entity: i32,
        content_mask: i32,
    ) -> Trace {
        self.trace(world, start, mins, maxs, end, pass_entity, content_mask)
    }
    fn entity_contact(
        &mut self,
        _world: &dyn WorldEntities,
        _mins: Vec3,
        _maxs: Vec3,
        _entity: usize,
        _capsule: bool,
    ) -> bool {
        false
    }
    fn entity_token(&mut self) -> Option<String> {
        None
    }
    fn file_list(&mut self, _directory: &str, _extension: &str) -> Vec<String> {
        Vec::new()
    }
    fn write_file(&mut self, _name: &str, _bytes: &[u8]) -> bool {
        false
    }
    fn debug_polygon_create(&mut self, _color: i32, _points: &[Vec3]) -> Option<i32> {
        None
    }
    fn debug_polygon_delete(&mut self, _handle: i32) {}
}

/// Game fake: private state beside the split world. Supports
/// single drop, cascaded multi-depth drops with immediate queries
/// during nesting, configstring overflow driving, and unbounded
/// module recursion for depth-bound tests.
struct Game {
    world: NativeWorld,
    frames: i32,
    disconnected: Vec<u32>,
    fail_disconnect: bool,
    cascade_drop: Option<(Seat, Seat)>,
    query_during_disconnect: bool,
    run_configstring: bool,
    chain_forever: bool,
}

impl Game {
    fn new() -> Self {
        let mut world = NativeWorld::new(8, 4);
        world.entities[1].set_number(1);
        Self {
            world,
            frames: 0,
            disconnected: Vec::new(),
            fail_disconnect: false,
            cascade_drop: None,
            query_during_disconnect: false,
            run_configstring: false,
            chain_forever: false,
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
                if self.run_configstring {
                    let step = host.set_configstring(&self.world, 0, "map\\dm1")?;
                    drive_game_step(self, host, step)?;
                } else {
                    let step = host.drop_client(Seat::new(1), "overflow")?;
                    drive_game_step(self, host, step)?;
                }
                Ok(GameAnswer::Done)
            }
            GameCall::ClientDisconnect { seat } => {
                if self.fail_disconnect {
                    return Err(ModuleFault::drop("disconnect refused"));
                }
                self.disconnected.push(seat.get());
                self.world.set_linked(seat.index(), false);
                if self.query_during_disconnect {
                    // Immediate read + write world queries while
                    // an outer host call is suspended on the stack.
                    let hit = host.trace(
                        &self.world,
                        [0.0; 3],
                        [0.0; 3],
                        [0.0; 3],
                        [50.0, 0.0, 0.0],
                        -1,
                        1,
                    );
                    assert_eq!(hit.entity, 1);
                    host.set_brush_model(&mut self.world, 5, "*3")?;
                }
                if let Some((trigger, target)) = self.cascade_drop
                    && seat == trigger
                {
                    let step = host.drop_client(target, "cascade")?;
                    drive_game_step(self, host, step)?;
                }
                if self.chain_forever {
                    let step = host.drop_client(seat, "loop")?;
                    drive_game_step(self, host, step)?;
                }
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
            "trace:entities=8",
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
    assert_eq!(host.log, vec!["trace:entities=8", "drop:1:overflow"]);
}

#[test]
fn stacked_nested_drops_and_immediate_queries_settle_lifo() {
    // Drop seat 1 -> inside ClientDisconnect(1), run immediate
    // trace + set_brush_model queries and drop seat 2 -> settle
    // seat 2 first, then seat 1, clearing SVF_BOT on both.
    let mut game = Game::new();
    game.world.set_sv_flags(1, sv_flags::BOT);
    game.world.set_sv_flags(2, sv_flags::BOT);
    game.cascade_drop = Some((Seat::new(1), Seat::new(2)));
    game.query_during_disconnect = true;
    let mut host = Host::default();
    game.dispatch(
        &mut host,
        GameCall::RunFrame {
            level_time_ms: 1000,
        },
    )
    .unwrap();
    assert_eq!(game.disconnected, vec![1, 2]);
    assert_eq!(game.world.sv_flags(1) & sv_flags::BOT, 0);
    assert_eq!(game.world.sv_flags(2) & sv_flags::BOT, 0);
    assert_eq!(game.world.entity(5).modelindex(), 3);
    assert!(game.world.is_linked(5));
    assert!(host.pending.is_empty());
    let r2 = host
        .log
        .iter()
        .position(|l| l == "resume:ClientDisconnect { seat: Seat(2) }:Done")
        .expect("inner seat 2 resumed");
    let r1 = host
        .log
        .iter()
        .position(|l| l == "resume:ClientDisconnect { seat: Seat(1) }:Done")
        .expect("outer seat 1 resumed");
    assert!(r2 < r1, "LIFO settle order: {:?}", host.log);
}

#[test]
fn configstring_overflow_chains_multiple_drops_and_clears_bot_flags() {
    // Seat 0 sets SVF_NOSERVERINFO (skipped); seats 1 and 2 both
    // overflow and settle in one drive_game_step resume chain.
    let mut game = Game::new();
    game.world
        .set_sv_flags(0, sv_flags::BOT | sv_flags::NOSERVERINFO);
    game.world.set_sv_flags(1, sv_flags::BOT);
    game.world.set_sv_flags(2, sv_flags::BOT);
    game.run_configstring = true;
    let mut host = Host {
        overflow_seats: vec![Seat::new(0), Seat::new(1), Seat::new(2)],
        ..Host::default()
    };
    game.dispatch(&mut host, GameCall::RunFrame { level_time_ms: 50 })
        .unwrap();
    assert_eq!(game.disconnected, vec![1, 2]);
    assert_ne!(game.world.sv_flags(0) & sv_flags::BOT, 0);
    assert_eq!(game.world.sv_flags(1) & sv_flags::BOT, 0);
    assert_eq!(game.world.sv_flags(2) & sv_flags::BOT, 0);
    assert!(host.pending.is_empty());
}

#[test]
fn module_driven_drop_recursion_faults_cleanly_at_depth_bound() {
    let mut game = Game::new();
    game.chain_forever = true;
    let mut host = Host::default();
    let fault = game
        .dispatch(&mut host, GameCall::RunFrame { level_time_ms: 50 })
        .unwrap_err();
    assert!(fault.is_fatal());
    assert_eq!(fault.message(), "nested game call depth exceeded");
    assert_eq!(
        game.disconnected.len(),
        game_api::sdk_types::MAX_NESTED_DEPTH
    );
}

#[test]
fn driver_resume_chain_faults_cleanly_past_max_nested_depth() {
    let mut game = Game::new();
    let mut host = Host {
        infinite_chain: true,
        ..Host::default()
    };
    let fault = game
        .dispatch(&mut host, GameCall::RunFrame { level_time_ms: 50 })
        .unwrap_err();
    assert!(fault.is_fatal());
    assert_eq!(fault.message(), "nested game call depth exceeded");
    assert_eq!(
        game.disconnected.len(),
        game_api::sdk_types::MAX_NESTED_DEPTH
    );
}
