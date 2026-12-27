//! The cbot host: composition root for the client-side bot instrument.
//!
//! Sibling to [`crate::server_host`]. It owns the [`cbot::Cbot`]
//! instance, its seed and lifecycle, and the scratch buffers a frame
//! view is built into. Per frame the binder hands it copied client
//! facts (latest snapshot, configstrings, control settings) plus
//! borrows of the existing collision world; the host builds the
//! client-visible [`cbot::FrameView`], constructs the [`cbot::World`]
//! adapter over `collision::Space` and the snapshot's solids, and
//! returns the intent for the C shim to stamp into the usercmd path.
//!
//! Nothing here reads server state or guest memory. The facts are
//! exactly what the client received, copied at the binder boundary.
use alloc::vec::Vec;

use cbot::{
    ConfigView, EntityView, FrameView, Intent, NO_ENTITY, PlayerView, SOLID_BRUSH_MODEL, SweepHit,
    SweepRequest, WORLD_ENTITY, World,
};
use collision::{Bounds, Pose, Rules, Scratch, Space, Sweep, Vec3};

pub use cbot::NavLoad;

/// Entity types that never clip movement, as client prediction
/// builds its solid list (`CG_BuildSolidList`): items and triggers
/// are touch volumes, not solids.
const ET_ITEM: i32 = 2;
const ET_PUSH_TRIGGER: i32 = 8;
const ET_TELEPORT_TRIGGER: i32 = 9;
/// `CONTENTS_BODY`: what an encoded-bbox solid is made of.
const CONTENTS_BODY: i32 = 0x0200_0000;
/// Gravity trajectory evaluation assumes, as the stock trajectory
/// code does.
const GRAVITY: f32 = 800.0;
/// Mixed into a harness seed so cbot's stream differs from every
/// other seeded stream in the match.
const SEED_MIX: u64 = 0x6362_6f74_5f73_6565; // "cbot_see"

/// Harness fault injection for the cbot check, so it can prove
/// each assertion notices its own failure mode. `Inject` bypasses
/// cbot's intent entirely; `Still` and `Blind` are cbot behavior
/// faults (no movement; no fire or weapon switch).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CbotFault {
    #[default]
    None,
    Inject,
    Still,
    Blind,
    /// Navigation loaded for scoring, steering as slice 1.
    NoNav,
}

/// The default-off controls, read by name in the C shim. They are
/// not pre-registered cvars: registering one would shift guest cvar
/// handles in default-off runs and perturb corpus goldens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CbotSettings {
    pub enabled: bool,
    /// `cl_cbot_seed`; zero derives the seed from `harness_seed`.
    pub seed_setting: i32,
    pub harness_seed: i32,
    pub debug: bool,
    pub fault: CbotFault,
}

/// One trajectory as the snapshot carries it. Plain data with a C
/// layout: the binder fills these from the client's snapshot, and
/// the C shim's struct mirrors this definition.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TrajectoryFacts {
    pub kind: i32,
    pub time: i32,
    pub duration: i32,
    pub base: [f32; 3],
    pub delta: [f32; 3],
}

/// The local player as the latest snapshot reports it, plus the
/// client's current view angles. Health, armor, team, and weapons
/// are extracted by the C shim from the stat and persistant arrays.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerFacts {
    pub client_num: i32,
    pub command_time: i32,
    pub origin: [f32; 3],
    pub velocity: [f32; 3],
    pub view_angles: [f32; 3],
    pub health: i32,
    pub armor: i32,
    pub team: i32,
    pub weapon: i32,
    pub weapon_state: i32,
    pub weapons: i32,
    pub ammo: [i32; 16],
    pub powerups: [i32; 16],
    pub pm_type: i32,
    pub pm_flags: i32,
    pub ground_entity: i32,
    pub view_height: i32,
}

/// One snapshot entity as received, trajectories unevaluated. The
/// host evaluates them at snapshot time when building the view.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntityFacts {
    pub number: i32,
    pub entity_type: i32,
    pub flags: i32,
    pub pos: TrajectoryFacts,
    pub apos: TrajectoryFacts,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub model_index: i32,
    pub client_num: i32,
    pub solid: i32,
    pub event: i32,
    pub event_parm: i32,
    pub powerups: i32,
    pub weapon: i32,
    pub ground_entity: i32,
}

/// Configstring facts copied out of the gamestate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConfigFacts<'a> {
    pub items_present: &'a [u8],
    pub flag_status: &'a [u8],
    pub scores: [i32; 2],
    pub warmup_time: i32,
    pub intermission: bool,
}

/// One frame of copied client facts, valid for the call.
#[derive(Clone, Copy)]
pub struct CbotFrame<'a> {
    /// In a game with a valid snapshot, not playing a demo.
    pub active: bool,
    /// The client's current server-time estimate; the engine stamps
    /// this on the usercmd.
    pub server_time: i32,
    /// Server time the snapshot describes.
    pub snapshot_time: i32,
    pub map_name: &'a [u8],
    pub server_id: i32,
    pub me: &'a PlayerFacts,
    pub entities: &'a [EntityFacts],
    pub config: ConfigFacts<'a>,
    /// Collision rules from the engine's cvars, as the client trace
    /// path reads them. Debug-surface recording is forced off in
    /// the adapter: cbot sweeps must not leave side effects in the
    /// shared collision world.
    pub rules: Rules,
    /// Platform `(sin, cos)`, for trajectory and brush-model axes.
    pub trig: fn(f64) -> (f64, f64),
}

/// Counters the check and the debug print read. They describe the
/// instrument, never feed back into decisions.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CbotDiagnostics {
    pub seed: u64,
    pub resets: u64,
    pub decides: u64,
    pub intents: u64,
    pub fault_bypasses: u64,
    pub entities_seen_max: usize,
    pub nav: cbot::NavDiagnostics,
    pub combat: cbot::CombatDiagnostics,
    pub frame: cbot::FrameDiagnostics,
    pub state: cbot::StateSnapshot,
}

/// The host's answer for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CbotAnswer {
    pub intent: Option<Intent>,
    /// This frame reset the bot (enable, seed, map, or server
    /// change); the shim prints its debug line here.
    pub reset: bool,
    pub diagnostics: CbotDiagnostics,
}

/// Owns the cbot instance and its lifecycle. One per engine, held
/// by the binder's console engine; no globals.
pub struct CbotHost {
    bot: cbot::Cbot,
    was_enabled: bool,
    seed: u64,
    map_name: Vec<u8>,
    server_id: i32,
    entities: Vec<EntityView>,
    diagnostics: CbotDiagnostics,
}

impl Default for CbotHost {
    fn default() -> Self {
        Self::new()
    }
}

impl CbotHost {
    pub fn new() -> Self {
        Self {
            bot: cbot::Cbot::new(0),
            was_enabled: false,
            seed: 0,
            map_name: Vec::new(),
            server_id: 0,
            entities: Vec::new(),
            diagnostics: CbotDiagnostics::default(),
        }
    }

    pub fn diagnostics(&self) -> CbotDiagnostics {
        self.diagnostics
    }

    /// Offers one map's AAS bytes (or `None` when missing or
    /// withheld) plus the entity lump from the collision world.
    /// Called by the shim when the map identity changes, before
    /// the frame's decide. Checksum mismatch is reported in the
    /// result as a warning, never a gate.
    pub fn load_map(
        &mut self,
        aas: Option<&[u8]>,
        space: &Space,
        expected_checksum: i32,
    ) -> cbot::NavLoad {
        let entity_lump = space.entity_bytes().unwrap_or(&[]);
        let load = self.bot.load_map(aas, entity_lump, expected_checksum);
        self.diagnostics.nav = self.bot.nav_diagnostics();
        self.diagnostics.combat = self.bot.combat_diagnostics();
        self.diagnostics.frame = self.bot.frame_diagnostics();
        self.diagnostics.state = self.bot.state_snapshot();
        load
    }

    /// The seed a frame runs under: the explicit setting, or the
    /// harness seed mixed with a cbot constant.
    fn seed_for(settings: &CbotSettings) -> u64 {
        if settings.seed_setting != 0 {
            i64::from(settings.seed_setting) as u64
        } else {
            u64::from(settings.harness_seed as u32) ^ SEED_MIX
        }
    }

    /// Decides one frame. `space` and `scratch` are the existing
    /// collision world the C shim lends for the call; the adapter
    /// borrows them and leaves no state behind.
    pub fn decide(
        &mut self,
        settings: &CbotSettings,
        frame: &CbotFrame<'_>,
        space: &Space,
        scratch: &mut Scratch,
    ) -> CbotAnswer {
        if !settings.enabled {
            self.was_enabled = false;
            return CbotAnswer {
                intent: None,
                reset: false,
                diagnostics: self.diagnostics,
            };
        }

        let seed = Self::seed_for(settings);
        let reset = !self.was_enabled
            || seed != self.seed
            || frame.map_name != self.map_name.as_slice()
            || frame.server_id != self.server_id;
        self.was_enabled = true;
        if reset {
            self.bot.reset(seed);
            self.seed = seed;
            self.map_name.clear();
            self.map_name.extend_from_slice(frame.map_name);
            self.server_id = frame.server_id;
            self.diagnostics.seed = seed;
            self.diagnostics.resets += 1;
        }

        self.bot.set_fault(match settings.fault {
            CbotFault::Still => cbot::Fault::Still,
            CbotFault::Blind => cbot::Fault::Blind,
            CbotFault::NoNav => cbot::Fault::NoNav,
            CbotFault::None | CbotFault::Inject => cbot::Fault::None,
        });
        if settings.fault == CbotFault::Inject {
            self.diagnostics.fault_bypasses += 1;
            return CbotAnswer {
                intent: None,
                reset,
                diagnostics: self.diagnostics,
            };
        }

        self.entities.clear();
        self.entities.extend(
            frame
                .entities
                .iter()
                .map(|e| entity_view(e, frame.snapshot_time, frame.trig)),
        );
        self.diagnostics.entities_seen_max =
            self.diagnostics.entities_seen_max.max(self.entities.len());

        let view = FrameView {
            active: frame.active,
            server_time: frame.server_time,
            snapshot_time: frame.snapshot_time,
            snapshot_age_ms: frame.server_time.saturating_sub(frame.snapshot_time),
            map_name: frame.map_name,
            server_id: frame.server_id,
            me: player_view(frame.me),
            entities: &self.entities,
            config: ConfigView {
                items_present: frame.config.items_present,
                flag_status: frame.config.flag_status,
                scores: frame.config.scores,
                warmup_time: frame.config.warmup_time,
                intermission: frame.config.intermission,
            },
        };

        let mut world = CollisionWorld {
            space,
            scratch,
            rules: Rules {
                record_debug: false,
                ..frame.rules
            },
            solids: &self.entities,
            trig: frame.trig,
        };
        self.diagnostics.decides += 1;
        let intent = self.bot.decide(&view, &mut world);
        self.diagnostics.nav = self.bot.nav_diagnostics();
        self.diagnostics.combat = self.bot.combat_diagnostics();
        self.diagnostics.frame = self.bot.frame_diagnostics();
        self.diagnostics.state = self.bot.state_snapshot();
        if intent.is_some() {
            self.diagnostics.intents += 1;
        }
        CbotAnswer {
            intent,
            reset,
            diagnostics: self.diagnostics,
        }
    }
}

fn player_view(facts: &PlayerFacts) -> PlayerView {
    PlayerView {
        client_num: facts.client_num,
        command_time: facts.command_time,
        origin: facts.origin,
        velocity: facts.velocity,
        view_angles: facts.view_angles,
        health: facts.health,
        armor: facts.armor,
        team: facts.team,
        weapon: facts.weapon,
        weapon_state: facts.weapon_state,
        weapons: facts.weapons,
        ammo: facts.ammo,
        powerups: facts.powerups,
        pm_type: facts.pm_type,
        pm_flags: facts.pm_flags,
        ground_entity: facts.ground_entity,
        view_height: facts.view_height,
    }
}

fn entity_view(facts: &EntityFacts, at_time: i32, trig: fn(f64) -> (f64, f64)) -> EntityView {
    EntityView {
        number: facts.number,
        entity_type: facts.entity_type,
        flags: facts.flags,
        origin: evaluate(&facts.pos, at_time, trig),
        velocity: evaluate_delta(&facts.pos, at_time, trig),
        angles: evaluate(&facts.apos, at_time, trig),
        model_index: facts.model_index,
        client_num: facts.client_num,
        solid: facts.solid,
        event: facts.event,
        event_parm: facts.event_parm,
        powerups: facts.powerups,
        weapon: facts.weapon,
        ground_entity: facts.ground_entity,
    }
}

/// Trajectory position at `at_time`, the stock formulas. An unknown
/// kind answers its base instead of raising: the snapshot came from
/// a server, and a sensing instrument must not drop the connection
/// over a value it only reads.
fn evaluate(tr: &TrajectoryFacts, at_time: i32, trig: fn(f64) -> (f64, f64)) -> [f32; 3] {
    let mut result = tr.base;
    match tr.kind {
        0 | 1 => {} // stationary, interpolate
        2 => {
            // linear
            let dt = (at_time - tr.time) as f32 * 0.001;
            for i in 0..3 {
                result[i] += dt * tr.delta[i];
            }
        }
        3 => {
            // linear stop
            let mut at = at_time;
            if at > tr.time + tr.duration {
                at = tr.time + tr.duration;
            }
            let dt = ((at - tr.time) as f32 * 0.001).max(0.0);
            for i in 0..3 {
                result[i] += dt * tr.delta[i];
            }
        }
        4 => {
            // sine
            let phase = if tr.duration == 0 {
                0.0
            } else {
                let turns = (at_time - tr.time) as f32 / tr.duration as f32;
                trig(f64::from(turns) * core::f64::consts::TAU).0 as f32
            };
            for i in 0..3 {
                result[i] += phase * tr.delta[i];
            }
        }
        5 => {
            // gravity
            let dt = (at_time - tr.time) as f32 * 0.001;
            for i in 0..3 {
                result[i] += dt * tr.delta[i];
            }
            result[2] -= 0.5 * GRAVITY * dt * dt;
        }
        _ => {}
    }
    result
}

/// Trajectory velocity at `at_time`, the stock formulas.
fn evaluate_delta(tr: &TrajectoryFacts, at_time: i32, trig: fn(f64) -> (f64, f64)) -> [f32; 3] {
    match tr.kind {
        2 => tr.delta, // linear
        3 => {
            // linear stop
            if at_time > tr.time + tr.duration {
                [0.0; 3]
            } else {
                tr.delta
            }
        }
        4 => {
            // sine: derivative of the position phase, stock factor
            if tr.duration == 0 {
                [0.0; 3]
            } else {
                let turns = (at_time - tr.time) as f32 / tr.duration as f32;
                let phase = trig(f64::from(turns) * core::f64::consts::TAU).1 as f32 * 0.5;
                tr.delta.map(|d| d * phase)
            }
        }
        5 => {
            // gravity
            let dt = (at_time - tr.time) as f32 * 0.001;
            let mut result = tr.delta;
            result[2] -= GRAVITY * dt;
            result
        }
        _ => [0.0; 3],
    }
}

/// The [`World`] adapter: collision space plus the snapshot's solid
/// entities, composed the way client prediction clips movement
/// (`CG_Trace` then `CG_ClipMoveToEntities`).
struct CollisionWorld<'a> {
    space: &'a Space,
    scratch: &'a mut Scratch,
    rules: Rules,
    solids: &'a [EntityView],
    trig: fn(f64) -> (f64, f64),
}

impl CollisionWorld<'_> {
    /// Axes `[forward, -right, up]` for a brush entity's angles in
    /// degrees, or `None` when it is not turned.
    fn axes(&self, angles: [f32; 3]) -> Option<[Vec3; 3]> {
        if angles.iter().all(|&a| a == 0.0) {
            return None;
        }
        let turn = |degrees: f32| {
            let radians = (f64::from(degrees) * (core::f64::consts::TAU / 360.0)) as f32;
            let (s, c) = (self.trig)(f64::from(radians));
            (s as f32, c as f32)
        };
        let (sp, cp) = turn(angles[0]);
        let (sy, cy) = turn(angles[1]);
        let (sr, cr) = turn(angles[2]);
        let forward = [cp * cy, cp * sy, -sp];
        let right = [
            -sr * sp * cy + -cr * -sy,
            -sr * sp * sy + -cr * cy,
            -sr * cp,
        ];
        let up = [cr * sp * cy + -sr * -sy, cr * sp * sy + -sr * cy, cr * cp];
        Some([Vec3(forward), Vec3(right.map(|v| -v)), Vec3(up)])
    }

    fn sweep_solid(&mut self, request: &SweepRequest, solid: &EntityView) -> Option<SweepHit> {
        if solid.solid == SOLID_BRUSH_MODEL {
            let handle = self.space.submodel_handle(solid.model_index).ok()?;
            let sweep = Sweep {
                start: Vec3(request.start),
                end: Vec3(request.end),
                bounds: Bounds {
                    mins: Vec3(request.mins),
                    maxs: Vec3(request.maxs),
                },
                mask: request.mask,
                capsule: false,
            };
            let pose = Pose {
                origin: Vec3(solid.origin),
                axes: self.axes(solid.angles),
            };
            let outcome = self
                .space
                .sweep_transformed(handle, sweep, pose, self.rules, self.scratch)
                .ok()?;
            let trace = outcome.trace;
            Some(SweepHit {
                fraction: trace.fraction,
                end: trace.end_pos.0,
                normal: trace.plane.normal.0,
                contents: trace.contents,
                surface_flags: trace.surface_flags,
                entity: solid.number,
                all_solid: trace.all_solid,
                start_solid: trace.start_solid,
            })
        } else {
            if request.mask & CONTENTS_BODY == 0 {
                return None;
            }
            sweep_encoded_box(request, solid)
        }
    }
}

impl World for CollisionWorld<'_> {
    fn sweep(&mut self, request: SweepRequest) -> SweepHit {
        let sweep = Sweep {
            start: Vec3(request.start),
            end: Vec3(request.end),
            bounds: Bounds {
                mins: Vec3(request.mins),
                maxs: Vec3(request.maxs),
            },
            mask: request.mask,
            capsule: false,
        };
        let mut best = match self.space.sweep(0, sweep, self.rules, self.scratch) {
            Ok(outcome) => {
                let trace = outcome.trace;
                SweepHit {
                    fraction: trace.fraction,
                    end: trace.end_pos.0,
                    normal: trace.plane.normal.0,
                    contents: trace.contents,
                    surface_flags: trace.surface_flags,
                    entity: if trace.fraction != 1.0 {
                        WORLD_ENTITY
                    } else {
                        NO_ENTITY
                    },
                    all_solid: trace.all_solid,
                    start_solid: trace.start_solid,
                }
            }
            Err(_) => SweepHit::clear(request.end),
        };
        if best.all_solid {
            return best;
        }
        for solid in self.solids {
            if solid.solid == 0
                || solid.number == request.skip_entity
                || matches!(
                    solid.entity_type,
                    ET_ITEM | ET_PUSH_TRIGGER | ET_TELEPORT_TRIGGER
                )
            {
                continue;
            }
            let Some(hit) = self.sweep_solid(&request, solid) else {
                continue;
            };
            if hit.all_solid {
                best.all_solid = true;
                best.entity = solid.number;
                return best;
            }
            if hit.start_solid {
                best.start_solid = true;
            }
            if hit.fraction < best.fraction {
                let started_inside = best.start_solid;
                best = hit;
                best.start_solid |= started_inside;
            }
        }
        best
    }

    fn sees(&mut self, eye: [f32; 3], target: [f32; 3]) -> bool {
        self.space.sees(Vec3(eye), Vec3(target)).unwrap_or(false)
    }
}

/// Sweeps the request box against one encoded-bbox solid,
/// analytically. The encoding packs the half-width and the vertical
/// extents into `solid`; the box never turns. Expanding the solid
/// by the request bounds turns the box sweep into a ray slab test.
fn sweep_encoded_box(request: &SweepRequest, solid: &EntityView) -> Option<SweepHit> {
    let x = (solid.solid & 255) as f32;
    let zd = ((solid.solid >> 8) & 255) as f32;
    let zu = (((solid.solid >> 16) & 255) - 32) as f32;
    let mins = [-x, -x, -zd];
    let maxs = [x, x, zu];
    let mut lo = [0.0; 3];
    let mut hi = [0.0; 3];
    for i in 0..3 {
        lo[i] = solid.origin[i] + mins[i] - request.maxs[i];
        hi[i] = solid.origin[i] + maxs[i] - request.mins[i];
    }
    let start_inside = (0..3).all(|i| request.start[i] > lo[i] && request.start[i] < hi[i]);
    let end_inside = (0..3).all(|i| request.end[i] > lo[i] && request.end[i] < hi[i]);
    if start_inside && end_inside {
        return Some(SweepHit {
            fraction: 0.0,
            end: request.start,
            normal: [0.0; 3],
            contents: CONTENTS_BODY,
            surface_flags: 0,
            entity: solid.number,
            all_solid: true,
            start_solid: true,
        });
    }
    let mut enter = 0.0f32;
    let mut leave = 1.0f32;
    let mut normal = [0.0; 3];
    for i in 0..3 {
        let delta = request.end[i] - request.start[i];
        if delta == 0.0 {
            if request.start[i] <= lo[i] || request.start[i] >= hi[i] {
                return None;
            }
            continue;
        }
        let mut near = (lo[i] - request.start[i]) / delta;
        let mut far = (hi[i] - request.start[i]) / delta;
        let mut sign = -1.0f32;
        if near > far {
            core::mem::swap(&mut near, &mut far);
            sign = 1.0;
        }
        if near > enter {
            enter = near;
            normal = [0.0; 3];
            normal[i] = sign;
        }
        leave = leave.min(far);
        if enter > leave {
            return None;
        }
    }
    if enter >= 1.0 || leave <= 0.0 {
        return None;
    }
    let fraction = enter.max(0.0);
    Some(SweepHit {
        fraction,
        end: core::array::from_fn(|i| {
            request.start[i] + fraction * (request.end[i] - request.start[i])
        }),
        normal,
        contents: CONTENTS_BODY,
        surface_flags: 0,
        entity: solid.number,
        all_solid: false,
        start_solid: start_inside,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trig(angle: f64) -> (f64, f64) {
        (angle.sin(), angle.cos())
    }

    fn settings() -> CbotSettings {
        CbotSettings {
            enabled: true,
            seed_setting: 0,
            harness_seed: 1337,
            debug: false,
            fault: CbotFault::None,
        }
    }

    fn player() -> PlayerFacts {
        PlayerFacts {
            client_num: 3,
            view_angles: [0.0, 90.0, 0.0],
            health: 100,
            weapon: 5,
            pm_type: cbot::movement::NORMAL,
            ..PlayerFacts::default()
        }
    }

    fn frame<'a>(me: &'a PlayerFacts, entities: &'a [EntityFacts]) -> CbotFrame<'a> {
        CbotFrame {
            active: true,
            server_time: 10_000,
            snapshot_time: 9_950,
            map_name: b"aggressor",
            server_id: 7,
            me,
            entities,
            config: ConfigFacts::default(),
            rules: Rules::default(),
            trig,
        }
    }

    #[test]
    fn disabled_host_never_decides_and_reenable_resets() {
        let mut host = CbotHost::new();
        let me = player();
        let space = Space::new();
        let mut scratch = Scratch::new();
        let mut off = settings();
        off.enabled = false;
        let answer = host.decide(&off, &frame(&me, &[]), &space, &mut scratch);
        assert_eq!(answer.intent, None);
        assert_eq!(answer.diagnostics.decides, 0);

        let answer = host.decide(&settings(), &frame(&me, &[]), &space, &mut scratch);
        assert!(answer.reset);
        assert!(answer.intent.is_some());
        let answer = host.decide(&settings(), &frame(&me, &[]), &space, &mut scratch);
        assert!(!answer.reset);
        assert_eq!(answer.diagnostics.resets, 1);
        assert_eq!(answer.diagnostics.intents, 2);
    }

    #[test]
    fn seed_map_and_server_changes_reset() {
        let mut host = CbotHost::new();
        let me = player();
        let space = Space::new();
        let mut scratch = Scratch::new();
        host.decide(&settings(), &frame(&me, &[]), &space, &mut scratch);

        let mut seeded = settings();
        seeded.seed_setting = 99;
        let answer = host.decide(&seeded, &frame(&me, &[]), &space, &mut scratch);
        assert!(answer.reset);
        assert_eq!(answer.diagnostics.seed, 99);

        let mut moved = frame(&me, &[]);
        moved.map_name = b"oa_shouse";
        assert!(host.decide(&seeded, &moved, &space, &mut scratch).reset);

        let mut restarted = frame(&me, &[]);
        restarted.map_name = b"oa_shouse";
        restarted.server_id = 8;
        assert!(host.decide(&seeded, &restarted, &space, &mut scratch).reset);
        assert_eq!(host.diagnostics().resets, 4);
    }

    #[test]
    fn harness_seed_derivation_is_stable_and_mixed() {
        let a = CbotHost::seed_for(&settings());
        assert_eq!(a, CbotHost::seed_for(&settings()));
        assert_ne!(a, 1337);
        let mut explicit = settings();
        explicit.seed_setting = -5;
        assert_eq!(CbotHost::seed_for(&explicit), (-5i64) as u64);
    }

    #[test]
    fn inject_fault_bypasses_intent_and_counts() {
        let mut host = CbotHost::new();
        let me = player();
        let space = Space::new();
        let mut scratch = Scratch::new();
        let mut faulty = settings();
        faulty.fault = CbotFault::Inject;
        let answer = host.decide(&faulty, &frame(&me, &[]), &space, &mut scratch);
        assert_eq!(answer.intent, None);
        assert_eq!(answer.diagnostics.fault_bypasses, 1);
        assert_eq!(answer.diagnostics.decides, 0);
    }

    #[test]
    fn still_and_blind_faults_reach_the_bot() {
        let me = player();
        let space = Space::new();
        let mut scratch = Scratch::new();
        for fault in [CbotFault::Still, CbotFault::Blind] {
            let mut host = CbotHost::new();
            let mut faulty = settings();
            faulty.fault = fault;
            let answer = host.decide(&faulty, &frame(&me, &[]), &space, &mut scratch);
            let intent = answer.intent.expect("fault still decides");
            if fault == CbotFault::Still {
                assert_eq!((intent.forward, intent.right, intent.up), (0, 0, 0));
                assert_eq!(intent.buttons, 0);
            } else {
                assert_eq!(intent.buttons & cbot::buttons::ATTACK, 0);
                assert_eq!(intent.weapon, me.weapon);
            }
        }
    }

    #[test]
    fn load_map_without_aas_falls_back_and_reports() {
        let mut host = CbotHost::new();
        let space = Space::new();
        let load = host.load_map(None, &space, 0);
        assert!(!load.loaded);
        assert!(!host.diagnostics().nav.loaded);
        let load = host.load_map(Some(b"not an aas file"), &space, 7);
        assert!(!load.loaded);
        assert_eq!(load.checksum_match, None);
    }

    #[test]
    fn trajectories_evaluate_at_snapshot_time() {
        let linear = TrajectoryFacts {
            kind: 2,
            time: 1_000,
            duration: 0,
            base: [10.0, 0.0, 0.0],
            delta: [100.0, 0.0, 0.0],
        };
        assert_eq!(evaluate(&linear, 1_500, trig), [60.0, 0.0, 0.0]);
        assert_eq!(evaluate_delta(&linear, 1_500, trig), [100.0, 0.0, 0.0]);

        let gravity = TrajectoryFacts {
            kind: 5,
            time: 0,
            duration: 0,
            base: [0.0, 0.0, 1000.0],
            delta: [0.0, 0.0, 0.0],
        };
        assert_eq!(evaluate(&gravity, 1_000, trig), [0.0, 0.0, 600.0]);
        assert_eq!(evaluate_delta(&gravity, 1_000, trig), [0.0, 0.0, -800.0]);

        let stopped = TrajectoryFacts {
            kind: 3,
            time: 0,
            duration: 500,
            base: [0.0; 3],
            delta: [100.0, 0.0, 0.0],
        };
        assert_eq!(evaluate(&stopped, 5_000, trig), [50.0, 0.0, 0.0]);
        assert_eq!(evaluate_delta(&stopped, 5_000, trig), [0.0; 3]);

        let unknown = TrajectoryFacts {
            kind: 99,
            base: [1.0, 2.0, 3.0],
            ..TrajectoryFacts::default()
        };
        assert_eq!(evaluate(&unknown, 5_000, trig), [1.0, 2.0, 3.0]);
    }

    fn solid_entity(number: i32, origin: [f32; 3]) -> EntityView {
        // Encoded box: half-width 15, 24 below and 32 above origin.
        let solid = 15 | (24 << 8) | ((32 + 32) << 16);
        EntityView {
            number,
            entity_type: 1,
            origin,
            solid,
            ..EntityView::default()
        }
    }

    fn request(skip_entity: i32, mask: i32) -> SweepRequest {
        SweepRequest {
            start: [0.0, 0.0, 0.0],
            end: [100.0, 0.0, 0.0],
            mins: [-15.0, -15.0, -24.0],
            maxs: [15.0, 15.0, 32.0],
            mask,
            skip_entity,
        }
    }

    #[test]
    fn adapter_clips_against_snapshot_solids() {
        let space = Space::new();
        let mut scratch = Scratch::new();
        let solids = [solid_entity(9, [60.0, 0.0, 0.0])];
        let mut world = CollisionWorld {
            space: &space,
            scratch: &mut scratch,
            rules: Rules::default(),
            solids: &solids,
            trig,
        };
        // No map loaded: the world sweep is clear, the snapshot
        // solid at x=60 stops the box when its face reaches x=45,
        // so the origin travels 30 of 100 units.
        let hit = world.sweep(request(3, -1));
        assert_eq!(hit.entity, 9);
        assert!((hit.fraction - 0.3).abs() < 1e-6, "{}", hit.fraction);
        assert_eq!(hit.normal, [-1.0, 0.0, 0.0]);
        assert_eq!(hit.contents, CONTENTS_BODY);

        // Skipping the solid, and a mask without body contents,
        // both sweep clear.
        assert_eq!(world.sweep(request(9, -1)).entity, NO_ENTITY);
        assert_eq!(world.sweep(request(3, 1)).entity, NO_ENTITY);
        // No map, no visibility.
        assert!(!world.sees([0.0; 3], [10.0, 0.0, 0.0]));
    }

    #[test]
    fn adapter_ignores_items_and_triggers() {
        let space = Space::new();
        let mut scratch = Scratch::new();
        let mut item = solid_entity(9, [60.0, 0.0, 0.0]);
        item.entity_type = ET_ITEM;
        let mut trigger = solid_entity(10, [60.0, 0.0, 0.0]);
        trigger.entity_type = ET_TELEPORT_TRIGGER;
        let solids = [item, trigger];
        let mut world = CollisionWorld {
            space: &space,
            scratch: &mut scratch,
            rules: Rules::default(),
            solids: &solids,
            trig,
        };
        assert_eq!(world.sweep(request(3, -1)).entity, NO_ENTITY);
    }
}
