//! Sandbox, server side. The game module the engine runs as the
//! authority: it reads the map's entity lump, finds the spawn
//! point, and places one stationary player there. There is no
//! movement yet; later slices add it. Written against `contracts`
//! plus this game's shared side, so it cannot name the client
//! half (guardrails `game sides`).
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use contracts::{
    Admission, ConnectInfo, Entity, EntityShared, EntityWords, FrameStep, GameFault, InitInfo,
    PlayerWords, Seat, ServerCtx, ServerGame, Vec3, Word,
};
use sandbox_shared as shared;
use shared::{entity_word as ew, player_word as pw};

/// Entity slots reserved for seats: entity number = seat index.
const MAX_SEATS: usize = 64;

/// One seat's state: connected, begun, and where it stands.
#[derive(Clone, Copy, Debug, Default)]
struct Player {
    connected: bool,
    begun: bool,
    origin: Vec3,
    yaw: f32,
    command_time: i32,
}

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
        let angles = [0.0, player.yaw, 0.0];
        let mut state = EntityWords::zeroed();
        set_i32(&mut state, ew::NUMBER, index as i32);
        set_i32(&mut state, ew::E_TYPE, shared::ET_PLAYER);
        set_i32(&mut state, ew::CLIENT_NUM, index as i32);
        set_vec3(&mut state, ew::ORIGIN, player.origin);
        set_i32(&mut state, ew::POS_TR_TYPE, shared::TR_STATIONARY);
        set_i32(&mut state, ew::POS_TR_TIME, self.level_time);
        set_vec3(&mut state, ew::POS_TR_BASE, player.origin);
        set_vec3(&mut state, ew::ANGLES, angles);
        set_i32(&mut state, ew::APOS_TR_TYPE, shared::TR_STATIONARY);
        set_vec3(&mut state, ew::APOS_TR_BASE, angles);
        set_i32(&mut state, ew::GROUND_ENTITY_NUM, shared::ENTITYNUM_WORLD);
        let entity = Entity {
            state,
            shared: EntityShared {
                mins: shared::PLAYER_MINS,
                maxs: shared::PLAYER_MAXS,
                contents: shared::CONTENTS_BODY,
                current_origin: player.origin,
                current_angles: angles,
                owner: shared::ENTITYNUM_NONE,
                ..EntityShared::default()
            },
        };
        ctx.world().set_entity(entity_num(index as i32), &entity)?;

        let mut ps = PlayerWords::zeroed();
        player_i32(&mut ps, pw::COMMAND_TIME, player.command_time);
        player_vec3(&mut ps, pw::ORIGIN, player.origin);
        player_i32(&mut ps, pw::GROUND_ENTITY_NUM, shared::ENTITYNUM_WORLD);
        player_i32(&mut ps, pw::CLIENT_NUM, index as i32);
        player_vec3(&mut ps, pw::VIEW_ANGLES, angles);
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
        *self.player(seat) = Player {
            connected: true,
            begun: true,
            origin,
            yaw,
            command_time: 0,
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
        // No movement yet: the command only advances the clock
        // the client's snapshot carries.
        self.players[index].command_time = ctx.net().usercmd(seat).server_time;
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

    #[test]
    fn seats_are_dense_by_index() {
        let mut server = SandboxServer::default();
        server.player(Seat::new(2, 8).unwrap()).connected = true;
        assert_eq!(server.players.len(), 3);
        assert!(!server.players[0].connected);
        assert!(server.players[2].connected);
    }
}
