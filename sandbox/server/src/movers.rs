//! Brush movers: the doors and platforms of the map.
//!
//! The map gives a brush and a few numbers (how far, how fast, how
//! long to wait). The `world-entities` SDK supplies the two-position
//! state machine ([`BinaryMover`]) and the pushing
//! ([`try_push_mover_team`]). What this module adds is the game's
//! side of both: how a lump entity becomes a part, how a part is
//! published to the host and the clients, and what the world looks
//! like to the pusher (our players are the only things that can be
//! carried or blocked).
//!
//! A mover never writes the game's entity itself. It answers with a
//! trajectory; the game copies that into the replicated entity
//! words, and the client evaluates the same trajectory at its render
//! time. The server places the part at the trajectory's position once
//! per server frame, carrying or stopping whoever is in the way.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use contracts::{
    Entity, EntityNum, EntityShared, EntityWords, GameFault, ServerCtx, TraceRequest, Vec3, Word,
};
use sandbox_shared as shared;
use shared::entity_word as ew;
use shared::mover_wire;
use shared::walk::MASK_PLAYERSOLID;
use world_entities::{
    Activation, Arrival, BinaryMover, BinaryMoverState, BlockResponse, Candidate, EntityRecord,
    MoverChannel, MoverDelta, PushScratch, PushWorld, RiderDelta, movedir_from_angles,
    try_push_mover_team,
};

use crate::Player;
use crate::table::{Kind as EntityKind, Table};

/// `SVF_USE_CURRENT_ORIGIN` (g_public.h): link and clip at
/// `currentOrigin`, which is how a brush entity moves.
const SVF_USE_CURRENT_ORIGIN: i32 = 0x80;
/// `SOLID_BMODEL` (q_shared.h).
const SOLID_BMODEL: i32 = 0xffffff;

// ANCHOR: mover_spec
/// A mover as the map wrote it, before the host has measured its brush.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub entity: EntityNum,
    /// The `*N` the map compiler gave the brush entity.
    pub model: String,
    kind: Kind,
    /// Milliseconds to wait open before going back (`wait_ms`).
    wait_ms: i32,
    /// Units per second (`speed`); zero means the stock 100.
    speed: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// Slides along `angle` (stock: -1 up, -2 down) by its own size
    /// less `lip`.
    Door { angle: f32, lip: f32 },
    /// Travels by `offset` from where the map built it.
    Platform { offset: Vec3 },
}
// ANCHOR_END: mover_spec

/// One mover in play: its state machine, where it is now, and the
/// numbers the host gave its brush.
#[derive(Clone, Debug)]
pub struct Part {
    pub entity: EntityNum,
    pub model_index: i32,
    /// The brush's bounds, authored position (the mover's origin is
    /// its offset from there).
    pub mins: Vec3,
    pub maxs: Vec3,
    /// Offset from the authored position, as of the last placement.
    pub origin: Vec3,
    pub mover: BinaryMover,
    /// Which seats were standing on the part after the last frame,
    /// one bit each, so boarding and leaving can be reported once.
    riders: u64,
}

impl Spec {
    /// Build the part once the host has measured the brush.
    pub fn resolve(&self, mins: Vec3, maxs: Vec3) -> Result<Part, String> {
        let model_index: i32 = self
            .model
            .strip_prefix('*')
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| format!("mover model {:?} is not *N", self.model))?;
        let pos1 = [0.0; 3];
        let pos2 = match self.kind {
            Kind::Door { angle, lip } => BinaryMover::door_pos2(
                pos1,
                movedir_from_angles([0.0, angle, 0.0]),
                mins,
                maxs,
                lip,
            ),
            Kind::Platform { offset } => offset,
        };
        if pos2 == pos1 {
            return Err(format!("mover {} does not go anywhere", self.model));
        }
        Ok(Part {
            entity: self.entity,
            model_index,
            mins,
            maxs,
            origin: pos1,
            mover: BinaryMover::new(MoverChannel::Origin, pos1, pos2, self.speed, self.wait_ms),
            riders: 0,
        })
    }
}

// ANCHOR: find_movers
/// Every door and platform in the lump, in lump order, and a line
/// for each that could not be built.
pub fn find_specs(records: &[EntityRecord<'_>], table: &Table) -> (Vec<Spec>, Vec<String>) {
    let mut specs = Vec::new();
    let mut problems = Vec::new();
    for (i, record) in records.iter().enumerate() {
        let Some((entity, kind)) = table.get(i) else {
            continue;
        };
        if !matches!(kind, EntityKind::Door | EntityKind::Platform) {
            continue;
        }
        let Some(model) = record.get("model").and_then(|v| v.as_str()) else {
            problems.push(format!("mover entity {} has no model", entity.get()));
            continue;
        };
        let number = |key: &str, default: f32| record.get(key).map_or(default, |v| v.f32_stock());
        let spec = |kind| Spec {
            entity,
            model: model.to_string(),
            kind,
            wait_ms: number("wait_ms", 0.0) as i32,
            speed: number("speed", 0.0),
        };
        specs.push(if kind == EntityKind::Door {
            spec(Kind::Door {
                angle: number("angle", 0.0),
                lip: number("lip", 0.0),
            })
        } else {
            let Some(offset) = record.get("move").map(|v| v.vec3_stock()) else {
                problems.push(format!("platform {model} has no move"));
                continue;
            };
            spec(Kind::Platform { offset })
        });
    }
    (specs, problems)
}
// ANCHOR_END: find_movers

// ANCHOR: publish_part
/// Write the part into the host's world and the snapshots: its brush
/// model, its trajectory and where it is now. The trajectory is what
/// a client draws from; the current origin is what the server's own
/// traces clip against.
pub fn publish(ctx: &mut ServerCtx<'_>, part: &Part) -> Result<(), GameFault> {
    let mut state = EntityWords::zeroed();
    let mut set = |index: usize, word: Word| {
        state.set_word(index, word);
    };
    set(ew::NUMBER, Word::from_i32(part.entity.get() as i32));
    set(ew::E_TYPE, Word::from_i32(shared::ET_MOVER));
    for (axis, value) in part.origin.iter().enumerate() {
        set(ew::ORIGIN + axis, Word::from_f32(*value));
    }
    mover_wire::write_pos(&part.mover.trajectory(), &mut set);
    set(ew::APOS_TR_TYPE, Word::from_i32(shared::TR_STATIONARY));
    set(ew::MODEL_INDEX, Word::from_i32(part.model_index));
    set(ew::SOLID, Word::from_i32(SOLID_BMODEL));
    set(
        ew::GROUND_ENTITY_NUM,
        Word::from_i32(shared::ENTITYNUM_NONE),
    );
    let entity = Entity {
        state,
        shared: EntityShared {
            sv_flags: SVF_USE_CURRENT_ORIGIN,
            bmodel: true,
            mins: part.mins,
            maxs: part.maxs,
            contents: -1,
            current_origin: part.origin,
            owner: shared::ENTITYNUM_NONE,
            ..EntityShared::default()
        },
    };
    ctx.world().set_entity(part.entity, &entity)?;
    ctx.world().link(part.entity)
}
// ANCHOR_END: publish_part

/// Begin moving (or extend the wait, or reverse) as the script asked.
/// Returns the console line for what the mover did.
pub fn activate(ctx: &mut ServerCtx<'_>, part: &mut Part, now: i32) -> Result<String, GameFault> {
    let what = match part.mover.activate(now) {
        Activation::Move { state, .. } => match state {
            BinaryMoverState::Moving1To2 => "opening",
            _ => "reversing",
        },
        Activation::HoldOpen { .. } => "held open",
    };
    publish(ctx, part)?;
    Ok(format!("sandbox: mover {} {what}", part.entity.get()))
}

// ANCHOR: pusher
/// The pusher's view of the game: the host's world for the boxes and
/// traces, and our seated players as the only things that can ride or
/// be in the way. `PushWorld` has no way to fail, so a host fault is
/// kept and every later call is a no-op; the caller reads it after.
struct Pusher<'a, 'c> {
    ctx: &'a mut ServerCtx<'c>,
    players: &'a mut [Player],
    part: &'a mut Part,
    fault: Option<GameFault>,
}

impl Pusher<'_, '_> {
    fn player(&self, entity: EntityNum) -> Option<&Player> {
        self.players.get(entity.index()).filter(|p| p.begun)
    }

    fn player_mut(&mut self, entity: EntityNum) -> Option<&mut Player> {
        self.players.get_mut(entity.index()).filter(|p| p.begun)
    }
}

impl PushWorld for Pusher<'_, '_> {
    type Saved = Vec3;

    fn entities_in_box(
        &mut self,
        mins: Vec3,
        maxs: Vec3,
        exclude: EntityNum,
        out: &mut Vec<EntityNum>,
    ) {
        if self.fault.is_some() {
            return;
        }
        let found = self.ctx.world().entities_in_box(mins, maxs, 64);
        out.extend(found.into_iter().filter(|&e| e != exclude));
    }

    fn place_mover(&mut self, _mover: EntityNum, origin: Vec3, _angles: Vec3) {
        self.part.origin = origin;
        if self.fault.is_none()
            && let Err(fault) = publish(self.ctx, self.part)
        {
            self.fault = Some(fault);
        }
    }

    fn candidate(&self, entity: EntityNum) -> Option<Candidate> {
        let player = self.player(entity)?;
        let body = player.mover.body;
        let ground = player.mover.ground;
        Some(Candidate {
            origin: body.origin,
            absmin: [0, 1, 2].map(|i| body.origin[i] + body.mins[i] - 1.0),
            absmax: [0, 1, 2].map(|i| body.origin[i] + body.maxs[i] + 1.0),
            ground: if ground.on_ground {
                EntityNum::new(ground.entity.word(), 1022)
            } else {
                None
            },
        })
    }

    fn save(&self, entity: EntityNum) -> Vec3 {
        self.player(entity)
            .map_or([0.0; 3], |p| p.mover.body.origin)
    }

    fn displace(&mut self, entity: EntityNum, delta: &RiderDelta, _riding: bool) {
        if let Some(player) = self.player_mut(entity) {
            player.mover.body.origin = delta.apply_sequential(player.mover.body.origin);
        }
    }

    fn test_position(&mut self, entity: EntityNum) -> Option<EntityNum> {
        if self.fault.is_some() {
            return None;
        }
        let body = self.player(entity)?.mover.body;
        let hit = self.ctx.world().trace(&TraceRequest {
            start: body.origin,
            end: body.origin,
            mins: body.mins,
            maxs: body.maxs,
            pass_entity: entity.get() as i32,
            content_mask: MASK_PLAYERSOLID,
            capsule: false,
        });
        match hit {
            Ok(hit) if hit.start_solid || hit.all_solid => {
                Some(EntityNum::new(hit.entity.word(), 1024).unwrap_or(self.part.entity))
            }
            Ok(_) => None,
            Err(fault) => {
                self.fault = Some(fault);
                None
            }
        }
    }

    fn restore_position(&mut self, entity: EntityNum, saved: Vec3) {
        if let Some(player) = self.player_mut(entity) {
            player.mover.body.origin = saved;
        }
    }

    fn restore(&mut self, entity: EntityNum, saved: Vec3) {
        self.restore_position(entity, saved);
    }

    fn clear_ground(&mut self, entity: EntityNum) {
        if let Some(player) = self.player_mut(entity) {
            player.mover.ground = shared::walk::GroundState::AIRBORNE;
        }
    }

    fn commit(&mut self, _entity: EntityNum) {}

    /// Whoever is in the way stays where they are and the mover
    /// waits: no crushing, no reversing.
    fn blocked(&mut self, _mover: EntityNum, _obstacle: EntityNum) -> BlockResponse {
        BlockResponse::Stop
    }
}
// ANCHOR_END: pusher

/// Who is standing on the part now, and a line for each player who
/// just stepped on or off it. The server decides this from the
/// ground entity the movement step found, the same fact the pusher
/// uses to carry a rider.
fn report_riders(players: &[Player], part: &mut Part) -> Vec<String> {
    let mut lines = Vec::new();
    let mut now = 0u64;
    for (seat, player) in players.iter().enumerate().take(64) {
        let ground = player.mover.ground;
        if player.begun && ground.on_ground && ground.entity.word() == part.entity.get() as i32 {
            now |= 1 << seat;
        }
    }
    for (seat, player) in players.iter().enumerate().take(64) {
        let (was, is) = (part.riders & (1 << seat) != 0, now & (1 << seat) != 0);
        if was != is {
            let at = player.mover.body.origin;
            lines.push(format!(
                "sandbox: client {seat} {} mover {} at {:.0} {:.0} {:.0}",
                if is { "boards" } else { "leaves" },
                part.entity.get(),
                at[0],
                at[1],
                at[2]
            ));
        }
    }
    part.riders = now;
    lines
}

// ANCHOR: run_part
/// One server frame for one part: move it to where its trajectory
/// says it is at `now`, carrying or stopping players on the way, then
/// let the state machine arrive or start back. `frame_ms` is how much
/// time a blocked mover loses.
pub fn run(
    ctx: &mut ServerCtx<'_>,
    players: &mut [Player],
    part: &mut Part,
    now: i32,
    frame_ms: i32,
) -> Result<Vec<String>, GameFault> {
    let mut lines = Vec::new();
    let moving = matches!(
        part.mover.state,
        BinaryMoverState::Moving1To2 | BinaryMoverState::Moving2To1
    );
    let mut moved = false;
    if moving {
        let target = part.mover.trajectory().position_at(now);
        let delta = MoverDelta {
            mover: part.entity,
            origin: part.origin,
            angles: [0.0; 3],
            translation: [0, 1, 2].map(|i| target[i] - part.origin[i]),
            rotation: [0.0; 3],
            mins: part.mins,
            maxs: part.maxs,
            absmin: [0, 1, 2].map(|i| part.origin[i] + part.mins[i]),
            absmax: [0, 1, 2].map(|i| part.origin[i] + part.maxs[i]),
            stop_on_contact: false,
        };
        let mut scratch = PushScratch::new();
        let mut world = Pusher {
            ctx: &mut *ctx,
            players,
            part: &mut *part,
            fault: None,
        };
        let pushed = try_push_mover_team(&[delta], &mut world, &mut scratch);
        if let Some(fault) = world.fault.take() {
            return Err(fault);
        }
        match pushed {
            Ok(()) => moved = true,
            Err(blocked) => {
                // The part was put back. Hold the trajectory: the
                // time spent waiting is not travelled.
                part.mover.state_time_ms = part.mover.state_time_ms.wrapping_add(frame_ms);
                lines.push(format!(
                    "sandbox: mover {} blocked by {}",
                    blocked.mover.get(),
                    blocked.obstacle.get()
                ));
            }
        }
    }
    let step = part.mover.step(now, moved);
    if matches!(step.team_state, Some((BinaryMoverState::Moving2To1, _))) {
        lines.push(format!("sandbox: mover {} returning", part.entity.get()));
    }
    match step.arrival {
        Some(Arrival::Pos2) => {
            lines.push(format!("sandbox: mover {} at far end", part.entity.get()))
        }
        Some(Arrival::Pos1) => lines.push(format!("sandbox: mover {} at start", part.entity.get())),
        _ => {}
    }
    if moving || step.update.is_some() {
        publish(ctx, part)?;
    }
    lines.extend(report_riders(players, part));
    Ok(lines)
}
// ANCHOR_END: run_part

#[cfg(test)]
mod tests {
    use super::*;
    use world_entities::parse_entity_lump;

    const LUMP: &[u8] = b"{\n\"classname\" \"worldspawn\"\n}\n\
{\n\"classname\" \"sandbox_door\"\n\"model\" \"*1\"\n\"angle\" \"-1\"\n\"lip\" \"8\"\n\"speed\" \"160\"\n\"wait_ms\" \"3000\"\n}\n\
{\n\"classname\" \"sandbox_platform\"\n\"model\" \"*2\"\n\"move\" \"0 160 0\"\n\"speed\" \"80\"\n\"wait_ms\" \"4000\"\n}\n\
{\n\"classname\" \"sandbox_platform\"\n\"model\" \"*3\"\n}\n";

    fn specs() -> (Vec<Spec>, Vec<String>) {
        let records: Vec<_> = parse_entity_lump(LUMP).map_while(Result::ok).collect();
        let table = Table::new(&records, 64);
        find_specs(&records, &table)
    }

    #[test]
    fn the_lump_gives_a_door_and_a_platform_and_reports_the_bad_one() {
        let (specs, problems) = specs();
        assert_eq!(specs.len(), 2);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("no move"));
        assert_eq!(specs[0].entity.get(), 64);
        assert_eq!(specs[1].entity.get(), 65);
    }

    #[test]
    fn a_door_travels_its_own_height_less_the_lip() {
        let (specs, _) = specs();
        let door = specs[0]
            .resolve([192.0, 256.0, 0.0], [320.0, 272.0, 128.0])
            .unwrap();
        assert_eq!(door.mover.pos2, [0.0, 0.0, 120.0]);
        // 120 units at 160 per second.
        assert_eq!(door.mover.duration_ms, 750);
        assert_eq!(door.mover.wait_ms, 3000);
        assert_eq!(door.model_index, 1);
    }

    #[test]
    fn a_platform_travels_its_offset() {
        let (specs, _) = specs();
        let plat = specs[1].resolve([0.0; 3], [64.0, 64.0, 16.0]).unwrap();
        assert_eq!(plat.mover.pos2, [0.0, 160.0, 0.0]);
        assert_eq!(plat.mover.duration_ms, 2000);
    }

    #[test]
    fn a_mover_that_goes_nowhere_is_refused() {
        let spec = Spec {
            entity: EntityNum::new(64, 1024).unwrap(),
            model: "*1".into(),
            kind: Kind::Platform { offset: [0.0; 3] },
            wait_ms: 0,
            speed: 0.0,
        };
        assert!(spec.resolve([0.0; 3], [1.0; 3]).is_err());
    }
}
