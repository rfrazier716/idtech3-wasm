//! Sandbox, server side. The game module the engine runs as the
//! authority: it reads the map's entity lump, finds the spawn
//! point, places the player there, and moves them from the
//! usercmds the client sends. The moving is the shared side's
//! `walk::step`, run here over the host's trace; the server owns
//! the result and publishes it. Written against `contracts` plus
//! this game's shared side, so it cannot name the client half
//! (guardrails `game sides`).
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use contracts::{
    Admission, ConnectInfo, Entity, EntityShared, EntityWords, FrameStep, GameFault, InitInfo,
    PlayerWords, Seat, ServerCtx, ServerGame, TraceResult, UserCmd, Vec3, Word,
};
use sandbox_shared as shared;
use shared::walk::{self, Mover};
use shared::{entity_word as ew, player_word as pw};

/// Entity slots reserved for seats: entity number = seat index.
const MAX_SEATS: usize = 64;

// ANCHOR: player
/// One seat's state: connected, begun, and the movement state the
/// shared routine runs over.
#[derive(Clone, Copy, Debug, Default)]
struct Player {
    connected: bool,
    begun: bool,
    mover: Mover,
    /// The yaw the player should face at spawn. The first command
    /// turns it into `delta_angles`; until then nothing moves.
    spawn_yaw: f32,
    awaiting_first_command: bool,
}
// ANCHOR_END: player

// ANCHOR: advance
/// Move one player by one command. This is the whole of the
/// server's movement: the shared routine, over whatever answers
/// the trace. In the game that is the host's world; in the tests
/// it is a floor.
fn advance<T>(player: &mut Player, cmd: &UserCmd, trace: &mut T) -> Result<(), GameFault>
where
    T: FnMut(walk::Sweep) -> Result<TraceResult, GameFault>,
{
    if player.awaiting_first_command {
        player.mover.begin(cmd, player.spawn_yaw);
        player.awaiting_first_command = false;
    }
    walk::step(&mut player.mover, cmd, trace)
}
// ANCHOR_END: advance

/// The server game. Constructed once per server spawn through
/// [`new`], the non-capturing constructor composition registers.
#[derive(Debug, Default)]
pub struct SandboxServer {
    level_time: i32,
    max_clients: i32,
    spawn_origin: Vec3,
    spawn_yaw: f32,
    have_spawn: bool,
    players: Vec<Player>,
}

/// The constructor `sandbox-app` registers as
/// `contracts::ServerConstructor`.
pub fn new() -> Box<dyn ServerGame> {
    Box::new(SandboxServer::default())
}

fn set_i32(words: &mut EntityWords, index: usize, value: i32) {
    words.set_word(index, Word::from_i32(value));
}
fn set_vec3(words: &mut EntityWords, index: usize, value: Vec3) {
    for (i, component) in value.iter().enumerate() {
        words.set_word(index + i, Word::from_f32(*component));
    }
}
fn player_i32(words: &mut PlayerWords, index: usize, value: i32) {
    words.set_word(index, Word::from_i32(value));
}
fn player_vec3(words: &mut PlayerWords, index: usize, value: Vec3) {
    for (i, component) in value.iter().enumerate() {
        words.set_word(index + i, Word::from_f32(*component));
    }
}

fn entity_num(raw: i32) -> contracts::EntityNum {
    contracts::EntityNum::new(raw, 1024).expect("entity number in stock range")
}

fn invisible(number: i32) -> Entity {
    let mut state = EntityWords::zeroed();
    set_i32(&mut state, ew::NUMBER, number);
    set_i32(&mut state, ew::E_TYPE, shared::ET_INVISIBLE);
    set_i32(&mut state, ew::GROUND_ENTITY_NUM, shared::ENTITYNUM_NONE);
    Entity {
        state,
        shared: EntityShared {
            owner: shared::ENTITYNUM_NONE,
            ..EntityShared::default()
        },
    }
}

impl SandboxServer {
    fn player(&mut self, seat: Seat) -> &mut Player {
        if self.players.len() <= seat.index() {
            self.players.resize(seat.index() + 1, Player::default());
        }
        &mut self.players[seat.index()]
    }

    /// Publish one seat: the entity other clients see, and the
    /// player state its own client renders its view from.
    fn publish_player(&self, ctx: &mut ServerCtx<'_>, index: usize) -> Result<(), GameFault> {
        let Some(player) = self.players.get(index).copied() else {
            return Ok(());
        };
        if !player.begun {
            return Ok(());
        }
        let (origin, velocity) = (player.mover.body.origin, player.mover.body.velocity);
        let ground = if player.mover.ground.on_ground {
            player.mover.ground.entity_num
        } else {
            shared::ENTITYNUM_NONE
        };
        // Other clients see the body turn with the yaw only.
        let angles = [0.0, player.mover.view[1], 0.0];
        let mut state = EntityWords::zeroed();
        set_i32(&mut state, ew::NUMBER, index as i32);
        set_i32(&mut state, ew::E_TYPE, shared::ET_PLAYER);
        set_i32(&mut state, ew::CLIENT_NUM, index as i32);
        set_vec3(&mut state, ew::ORIGIN, origin);
        set_i32(&mut state, ew::POS_TR_TYPE, shared::TR_INTERPOLATE);
        set_i32(&mut state, ew::POS_TR_TIME, self.level_time);
        set_vec3(&mut state, ew::POS_TR_BASE, origin);
        set_vec3(&mut state, ew::POS_TR_DELTA, velocity);
        set_vec3(&mut state, ew::ANGLES, angles);
        set_i32(&mut state, ew::APOS_TR_TYPE, shared::TR_INTERPOLATE);
        set_vec3(&mut state, ew::APOS_TR_BASE, angles);
        set_i32(&mut state, ew::GROUND_ENTITY_NUM, ground);
        let entity = Entity {
            state,
            shared: EntityShared {
                mins: shared::PLAYER_MINS,
                maxs: shared::PLAYER_MAXS,
                contents: shared::CONTENTS_BODY,
                current_origin: origin,
                current_angles: angles,
                owner: shared::ENTITYNUM_NONE,
                ..EntityShared::default()
            },
        };
        ctx.world().set_entity(entity_num(index as i32), &entity)?;

        let mut ps = PlayerWords::zeroed();
        player_i32(&mut ps, pw::COMMAND_TIME, player.mover.command_time);
        player_vec3(&mut ps, pw::ORIGIN, origin);
        player_vec3(&mut ps, pw::VELOCITY, velocity);
        player_i32(&mut ps, pw::GRAVITY, walk::GRAVITY as i32);
        player_i32(&mut ps, pw::SPEED, walk::SPEED as i32);
        for (i, delta) in player.mover.delta_angles.iter().enumerate() {
            player_i32(&mut ps, pw::DELTA_ANGLES + i, *delta);
        }
        player_i32(&mut ps, pw::GROUND_ENTITY_NUM, ground);
        player_i32(&mut ps, pw::CLIENT_NUM, index as i32);
        player_vec3(&mut ps, pw::VIEW_ANGLES, player.mover.view);
        player_i32(&mut ps, pw::VIEW_HEIGHT, shared::VIEW_HEIGHT);
        let seat = Seat::new(index as i32, MAX_SEATS as u32).expect("seat in range");
        ctx.world().set_player(seat, &ps)?;
        ctx.world().link(entity_num(index as i32))
    }
}

/// Split the map's entity lump into blocks of key/value pairs.
/// The lump is the text of the `.map` entities, quoted pairs in
/// braces; the engine hands it over as bytes and interprets none
/// of it.
fn entity_blocks(text: &[u8]) -> Vec<Vec<(String, String)>> {
    let mut tokens: Vec<String> = Vec::new();
    let mut i = 0;
    while i < text.len() {
        match text[i] {
            b' ' | b'\t' | b'\r' | b'\n' | 0 => i += 1,
            b'"' => {
                let start = i + 1;
                let mut end = start;
                while end < text.len() && text[end] != b'"' {
                    end += 1;
                }
                tokens.push(String::from_utf8_lossy(&text[start..end]).into_owned());
                i = end + 1;
            }
            _ => {
                let start = i;
                while i < text.len() && !matches!(text[i], b' ' | b'\t' | b'\r' | b'\n' | 0) {
                    i += 1;
                }
                tokens.push(String::from_utf8_lossy(&text[start..i]).into_owned());
            }
        }
    }
    let mut blocks = Vec::new();
    let mut pos = 0;
    while pos < tokens.len() {
        if tokens[pos] != "{" {
            break;
        }
        pos += 1;
        let mut block = Vec::new();
        while pos < tokens.len() && tokens[pos] != "}" {
            if pos + 1 >= tokens.len() {
                break;
            }
            block.push((tokens[pos].clone(), tokens[pos + 1].clone()));
            pos += 2;
        }
        pos += 1;
        blocks.push(block);
    }
    blocks
}

fn parse_vec3(text: &str) -> Vec3 {
    let mut out = [0.0; 3];
    for (slot, part) in out.iter_mut().zip(text.split_whitespace()) {
        *slot = part.parse().unwrap_or(0.0);
    }
    out
}

// ANCHOR: find_spawn
/// The first `sandbox_spawn` in the lump: its `origin` and
/// `angle` (yaw, degrees). `None` if the map has none.
fn find_spawn(lump: &[u8]) -> Option<(Vec3, f32)> {
    entity_blocks(lump).iter().find_map(|block| {
        let get = |key: &str| {
            block
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
                .unwrap_or("")
        };
        (get("classname") == shared::SPAWN_CLASSNAME).then(|| {
            (
                parse_vec3(get("origin")),
                get("angle").parse().unwrap_or(0.0),
            )
        })
    })
}
// ANCHOR_END: find_spawn

impl ServerGame for SandboxServer {
    fn init(&mut self, ctx: &mut ServerCtx<'_>, info: InitInfo) -> Result<(), GameFault> {
        self.level_time = info.level_time;
        self.players.clear();

        let max_clients = ctx.cvars().integer(b"sv_maxclients");
        self.max_clients = if (1..=MAX_SEATS as i32).contains(&max_clients) {
            max_clients
        } else {
            MAX_SEATS as i32
        };

        match find_spawn(ctx.world().map_entities()) {
            Some((origin, yaw)) => {
                self.spawn_origin = origin;
                self.spawn_yaw = yaw;
                self.have_spawn = true;
            }
            None => {
                self.spawn_origin = [0.0, 0.0, 64.0];
                self.spawn_yaw = 0.0;
                self.have_spawn = false;
                ctx.log().print(
                    format!(
                        "sandbox: WARNING no {} in this map, spawning at 0 0 64\n",
                        shared::SPAWN_CLASSNAME
                    )
                    .as_bytes(),
                );
            }
        }

        ctx.world().set_entity_count(MAX_SEATS as u32)?;
        for seat in 0..MAX_SEATS {
            ctx.world()
                .set_entity(entity_num(seat as i32), &invisible(seat as i32))?;
        }

        ctx.net()
            .set_configstring(shared::CS_GAME_VERSION, b"sandbox-1")?;
        ctx.net().set_configstring(
            shared::CS_LEVEL_START_TIME,
            format!("{}", self.level_time).as_bytes(),
        )?;
        ctx.log().print(b"sandbox: game initialized\n");
        Ok(())
    }

    fn frame(&mut self, ctx: &mut ServerCtx<'_>, step: FrameStep) -> Result<(), GameFault> {
        let FrameStep::Tick { time } = step else {
            return Ok(());
        };
        self.level_time = time;
        for index in 0..self.players.len() {
            self.publish_player(ctx, index)?;
        }
        Ok(())
    }

    fn client_connect(
        &mut self,
        _ctx: &mut ServerCtx<'_>,
        seat: Seat,
        _info: ConnectInfo,
    ) -> Result<Admission, GameFault> {
        if seat.index() as i32 >= self.max_clients {
            return Ok(Admission::Refuse(b"Server is full".to_vec()));
        }
        self.player(seat).connected = true;
        Ok(Admission::Admit)
    }

    fn client_begin(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        if seat.index() as i32 >= self.max_clients {
            return Ok(());
        }
        let (origin, yaw) = (self.spawn_origin, self.spawn_yaw);
        let mut mover = Mover::at(origin);
        mover.view = [0.0, yaw, 0.0];
        *self.player(seat) = Player {
            connected: true,
            begun: true,
            mover,
            spawn_yaw: yaw,
            awaiting_first_command: true,
        };
        self.publish_player(ctx, seat.index())?;
        ctx.log().print(
            format!(
                "sandbox: client {} spawned at {:.0} {:.0} {:.0}\n",
                seat.index(),
                origin[0],
                origin[1],
                origin[2]
            )
            .as_bytes(),
        );
        Ok(())
    }

    fn client_command(&mut self, _ctx: &mut ServerCtx<'_>, _seat: Seat) -> Result<(), GameFault> {
        Ok(())
    }

    fn client_think(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        let index = seat.index();
        if index as i32 >= self.max_clients || !self.player(seat).begun {
            return Ok(());
        }
        let cmd = ctx.net().usercmd(seat);
        // ANCHOR: think
        // The pass entity is the player's own body, so its sweeps
        // do not stop on itself.
        let pass = index as i32;
        let world = ctx.world();
        advance(&mut self.players[index], &cmd, &mut |sweep| {
            world.trace(&sweep.request(pass, walk::MASK_PLAYERSOLID, false))
        })?;
        // ANCHOR_END: think
        self.publish_player(ctx, index)
    }

    fn client_disconnect(&mut self, ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        let index = seat.index();
        ctx.world().unlink(entity_num(index as i32))?;
        ctx.world()
            .set_entity(entity_num(index as i32), &invisible(index as i32))?;
        *self.player(seat) = Player::default();
        Ok(())
    }

    fn console_command(&mut self, _ctx: &mut ServerCtx<'_>) -> Result<bool, GameFault> {
        Ok(false)
    }

    fn shutdown(&mut self, ctx: &mut ServerCtx<'_>, _restart: bool) -> Result<(), GameFault> {
        ctx.log().print(b"sandbox: shutdown\n");
        self.players.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructor_builds_a_fresh_game() {
        let _game = new();
    }

    #[test]
    fn find_spawn_reads_the_first_spawn_block() {
        let lump = b"{\n\"classname\" \"worldspawn\"\n}\n{\n\"classname\" \"sandbox_spawn\"\n\"origin\" \"-128 0 24\"\n\"angle\" \"90\"\n}\n{\n\"classname\" \"sandbox_spawn\"\n\"origin\" \"1 2 3\"\n}\n";
        assert_eq!(find_spawn(lump), Some(([-128.0, 0.0, 24.0], 90.0)));
    }

    #[test]
    fn find_spawn_is_none_without_a_spawn() {
        assert_eq!(find_spawn(b"{\n\"classname\" \"worldspawn\"\n}\n"), None);
    }

    /// A world that is one floor, top face at z = 0.
    fn floor(sweep: walk::Sweep) -> Result<TraceResult, GameFault> {
        let bottom_start = sweep.start[2] + sweep.mins[2];
        let bottom_end = sweep.end[2] + sweep.mins[2];
        let mut hit = TraceResult {
            all_solid: false,
            start_solid: false,
            fraction: 1.0,
            end_pos: sweep.end,
            plane: contracts::Plane::default(),
            surface_flags: 0,
            contents: 0,
            entity_num: shared::ENTITYNUM_NONE,
        };
        if bottom_end >= 0.0 {
            return Ok(hit);
        }
        hit.plane.normal = [0.0, 0.0, 1.0];
        hit.plane.kind = 2;
        hit.contents = 1;
        hit.entity_num = shared::ENTITYNUM_WORLD;
        if bottom_start < 0.0 {
            hit.all_solid = true;
            hit.start_solid = true;
            hit.fraction = 0.0;
            hit.end_pos = sweep.start;
        } else {
            hit.fraction = bottom_start / (bottom_start - bottom_end);
            for (i, end) in hit.end_pos.iter_mut().enumerate() {
                *end = sweep.start[i] + (sweep.end[i] - sweep.start[i]) * hit.fraction;
            }
        }
        Ok(hit)
    }

    fn spawned(yaw: f32) -> Player {
        let mut mover = Mover::at([0.0, 0.0, 24.0]);
        mover.view = [0.0, yaw, 0.0];
        Player {
            connected: true,
            begun: true,
            mover,
            spawn_yaw: yaw,
            awaiting_first_command: true,
        }
    }

    fn command(time: i32, forward: i8, up: i8) -> UserCmd {
        UserCmd {
            server_time: time,
            angles: [0; 3],
            buttons: 0,
            weapon: 0,
            forward,
            right: 0,
            up,
        }
    }

    #[test]
    fn the_server_moves_a_player_with_the_shared_routine() {
        // The server's step and a direct call of the shared walk
        // over the same commands land on the same bits: there is no
        // second copy of the movement rules in the server.
        let mut server = spawned(0.0);
        let mut direct = Mover::at([0.0, 0.0, 24.0]);
        direct.begin(&command(1000, 0, 0), 0.0);
        let mut first = true;
        for time in (1000..1600).step_by(50) {
            let cmd = command(time, 127, 0);
            advance(&mut server, &cmd, &mut floor).unwrap();
            if !first {
                walk::step(&mut direct, &cmd, &mut floor).unwrap();
            }
            first = false;
        }
        assert!(server.mover.body.origin[0] > 40.0);
        assert_eq!(server.mover.body.origin, direct.body.origin);
        assert_eq!(server.mover.body.velocity, direct.body.velocity);
    }

    #[test]
    fn the_first_command_sets_the_spawn_angles_once() {
        let mut player = spawned(90.0);
        let mut first = command(1000, 0, 0);
        first.angles = [0, 4000, 0];
        advance(&mut player, &first, &mut floor).unwrap();
        assert!(!player.awaiting_first_command);
        assert!((player.mover.view[1] - 90.0).abs() < 0.1);
        // Turning the mouse afterwards turns the view; the spawn
        // adjustment is not applied again.
        let mut turned = command(1050, 0, 0);
        turned.angles = [0, 4000 + 2048, 0];
        advance(&mut player, &turned, &mut floor).unwrap();
        assert!((player.mover.view[1] - 101.25).abs() < 0.1);
    }

    #[test]
    fn a_fault_in_the_trace_reaches_the_host() {
        let mut player = spawned(0.0);
        advance(&mut player, &command(1000, 0, 0), &mut floor).unwrap();
        let result = advance(&mut player, &command(1100, 127, 0), &mut |_| {
            Err(GameFault::Drop(String::from("trace")))
        });
        assert!(result.is_err());
    }

    #[test]
    fn seats_are_dense_by_index() {
        let mut server = SandboxServer::default();
        server.player(Seat::new(2, 8).unwrap()).connected = true;
        assert_eq!(server.players.len(), 3);
        assert!(!server.players[0].connected);
        assert!(server.players[2].connected);
    }
}
