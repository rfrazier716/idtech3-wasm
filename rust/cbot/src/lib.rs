//! A client-side bot used as a test instrument.
//!
//! Cbot decides like a player would: it sees the latest snapshot the
//! client received, plus map geometry through the narrow [`World`]
//! capability the host hands it per call, and it answers with the
//! intent for one usercmd. It never sees server state, guest memory,
//! or entities outside the snapshot. The host stamps the intent into
//! the normal client input path, so packet encoding, server intake,
//! and cgame prediction all see the same command a human would have
//! produced.
//!
//! Slice 1b steers toward visible goals, fights visible enemies,
//! and roams when neither is available. Slice 3 adds AAS-graph-lite
//! navigation ([`nav`]): when the host offers a parseable `.aas`
//! plus the BSP entity lump, goals are routed over reachabilities
//! with entity-lump item/spawn/roam goals and nominal respawn
//! memory. Missing or invalid AAS, or the `no-nav` fault, falls
//! back to slice 1 steering. Combat still decides only from the
//! snapshot; navigation knowledge is map data a player could load,
//! not server state.
#![no_std]
#![forbid(unsafe_code)]

pub mod nav;

extern crate alloc;

use alloc::vec::Vec;
use nav::{GoalKind as MapGoalKind, Nav, Reach};

/// Player movement types, as the snapshot reports them (`pm_type`).
pub mod movement {
    /// Normal movement: can accelerate and turn.
    pub const NORMAL: i32 = 0;
    /// No-clip movement.
    pub const NOCLIP: i32 = 1;
    /// Spectating; still runs into walls.
    pub const SPECTATOR: i32 = 2;
    /// Dead; free falling, attack respawns.
    pub const DEAD: i32 = 3;
    /// Frozen in place.
    pub const FREEZE: i32 = 4;
    /// Intermission; no movement.
    pub const INTERMISSION: i32 = 5;
    /// Single-player intermission; no movement.
    pub const SP_INTERMISSION: i32 = 6;
}

/// `pm_flags` bits the decision code reads.
pub mod movement_flags {
    /// Ducked.
    pub const DUCKED: i32 = 1;
    /// Following another player while spectating.
    pub const FOLLOW: i32 = 4096;
    /// Spectating as a scoreboard.
    pub const SCOREBOARD: i32 = 8192;
}

/// Usercmd button bits.
pub mod buttons {
    /// Fire, and respawn while dead.
    pub const ATTACK: i32 = 1;
    /// Walking; cannot be inferred from a small move value alone.
    pub const WALKING: i32 = 16;
}

/// Entity types from the snapshot (`entityState_t.eType`).
pub mod entity_type {
    pub const GENERAL: i32 = 0;
    pub const PLAYER: i32 = 1;
    pub const ITEM: i32 = 2;
    pub const MISSILE: i32 = 3;
    pub const MOVER: i32 = 4;
}

/// Entity flag bits the decision code reads.
pub mod entity_flags {
    pub const DEAD: i32 = 0x0000_0001;
    pub const TELEPORT_BIT: i32 = 0x0000_0004;
    pub const NO_DRAW: i32 = 0x0000_0080;
}

/// Weapon numbers (`weapon_t`). Zero is no weapon, as a dead
/// player's snapshot reports.
pub mod weapon {
    pub const NONE: i32 = 0;
    pub const GAUNTLET: i32 = 1;
    pub const MACHINEGUN: i32 = 2;
    pub const SHOTGUN: i32 = 3;
    pub const GRENADE_LAUNCHER: i32 = 4;
    pub const ROCKET_LAUNCHER: i32 = 5;
    pub const LIGHTNING: i32 = 6;
    pub const RAILGUN: i32 = 7;
    pub const PLASMAGUN: i32 = 8;
    pub const BFG: i32 = 9;
    pub const GRAPPLING_HOOK: i32 = 10;
    pub const NAILGUN: i32 = 11;
    pub const PROX_LAUNCHER: i32 = 12;
    pub const CHAINGUN: i32 = 13;
}

/// Contents masks for sweeps, as client prediction and shot traces
/// compose them (`MASK_PLAYERSOLID`, `MASK_SHOT`).
pub mod contents {
    pub const SOLID: i32 = 1;
    pub const PLAYER_CLIP: i32 = 0x0001_0000;
    pub const BODY: i32 = 0x0200_0000;
    pub const CORPSE: i32 = 0x0400_0000;
    pub const PLAYER_SOLID: i32 = SOLID | PLAYER_CLIP | BODY;
    pub const SHOT: i32 = SOLID | BODY | CORPSE;
}

/// Harness fault injection, set by the host from
/// `harness_cbot_fault`. Faults exist so the check can prove each
/// assertion notices its own failure mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fault {
    #[default]
    None,
    /// Decide normally but emit no movement: distance and places
    /// assertions must fail.
    Still,
    /// Move and aim but never fire or switch weapon: the shots
    /// assertion must fail.
    Blind,
    /// Load navigation for area scoring but steer as slice 1:
    /// the area-coverage assertion must fail.
    NoNav,
}

/// The entity number a sweep reports for the world itself.
pub const WORLD_ENTITY: i32 = 1022;
/// The entity number a sweep reports when nothing was hit.
pub const NO_ENTITY: i32 = 1023;
/// The `solid` value marking an inline brush model entity.
pub const SOLID_BRUSH_MODEL: i32 = 0x00ff_ffff;

/// What the client knows about itself from the latest snapshot.
///
/// `view_angles` is the client's current absolute view direction in
/// degrees (pitch, yaw, roll), the angles the next usercmd would
/// carry if the player did nothing. Health, armor, team, and the
/// weapons bitmask are extracted by the host from the snapshot's
/// stat and persistant arrays, so this crate never indexes game
/// arrays by magic number.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerView {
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

/// One entity from the latest snapshot, at snapshot time.
///
/// `origin` and `velocity` are the entity's trajectory evaluated at
/// the snapshot's server time, and `angles` is its angular trajectory
/// evaluated the same way, so decision code never re-derives
/// trajectory math. Event entities keep their raw `entity_type`
/// (event types are offset above the ordinary range) and `event`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntityView {
    pub number: i32,
    pub entity_type: i32,
    pub flags: i32,
    pub origin: [f32; 3],
    pub velocity: [f32; 3],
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

/// The configstring facts a player could read off the scoreboard and
/// the map's item layout. Strings are copied bytes, valid for the
/// call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConfigView<'a> {
    /// One byte per item index: `b'1'` when the item is present on
    /// this map, `b'0'` when it is not.
    pub items_present: &'a [u8],
    /// Flag status text for team games; empty in free-for-all.
    pub flag_status: &'a [u8],
    /// Team scores, or the not-present sentinel in free-for-all.
    pub scores: [i32; 2],
    /// Server time the match restarts after warmup; zero when live.
    pub warmup_time: i32,
    /// The match has ended and intermission is showing.
    pub intermission: bool,
}

/// Everything cbot may sense for one decision: the latest snapshot,
/// copied into plain values by the host.
///
/// `active` is false when the client is not in a game, is playing a
/// demo, or holds no valid snapshot; the host also gates on it, and
/// [`Cbot::decide`] refuses inactive views so the rule holds for
/// every caller. `server_time` is the client's current estimate,
/// the time the engine will stamp on the usercmd; `snapshot_time`
/// is the server time the snapshot describes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameView<'a> {
    pub active: bool,
    pub server_time: i32,
    pub snapshot_time: i32,
    pub snapshot_age_ms: i32,
    pub map_name: &'a [u8],
    pub server_id: i32,
    pub me: PlayerView,
    pub entities: &'a [EntityView],
    pub config: ConfigView<'a>,
}

/// The intent for one usercmd, before the engine stamps it.
///
/// `view_angles` is absolute, in degrees. The host synchronizes the
/// client's view angles from it and lets the engine stamp
/// `serverTime` and the encoded angles, so prediction and the server
/// read the same command.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Intent {
    pub view_angles: [f32; 3],
    pub buttons: i32,
    pub weapon: i32,
    pub forward: i8,
    pub right: i8,
    pub up: i8,
}

/// One swept-box question for the map and the snapshot's solids.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SweepRequest {
    pub start: [f32; 3],
    pub end: [f32; 3],
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    /// Contents mask: only brushes and entities made of these
    /// contents stop the sweep.
    pub mask: i32,
    /// Entity to ignore, normally the bot's own; [`NO_ENTITY`]
    /// ignores nothing.
    pub skip_entity: i32,
}

/// The answer to a [`SweepRequest`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SweepHit {
    /// How far the box travelled, 0 to 1.
    pub fraction: f32,
    pub end: [f32; 3],
    /// Surface normal at the hit; zero when nothing was hit.
    pub normal: [f32; 3],
    pub contents: i32,
    pub surface_flags: i32,
    /// What was hit: an entity number, [`WORLD_ENTITY`], or
    /// [`NO_ENTITY`] for a clear sweep.
    pub entity: i32,
    pub all_solid: bool,
    pub start_solid: bool,
}

impl SweepHit {
    /// A sweep that reached its end.
    pub fn clear(end: [f32; 3]) -> Self {
        Self {
            fraction: 1.0,
            end,
            normal: [0.0; 3],
            contents: 0,
            surface_flags: 0,
            entity: NO_ENTITY,
            all_solid: false,
            start_solid: false,
        }
    }
}

/// Map geometry as a player can sense it, handed to each decision as
/// a capability. The host implements it over the collision world and
/// the snapshot's solid entities; this crate never names the
/// collision subsystem.
pub trait World {
    /// Sweeps a box through the world and the snapshot's solids,
    /// composed the way client prediction clips movement.
    fn sweep(&mut self, request: SweepRequest) -> SweepHit;

    /// Whether the map's recorded visibility says `target` may be
    /// visible from `eye`. This is potential visibility, not a
    /// firing solution: combat must also sweep the shot.
    fn sees(&mut self, eye: [f32; 3], target: [f32; 3]) -> bool;
}

/// What kind of goal steering is currently serving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GoalKind {
    Item,
    Pursuit,
    Roam,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Goal {
    kind: GoalKind,
    /// Snapshot entity number for item goals; [`NO_ENTITY`] else.
    entity: i32,
    origin: [f32; 3],
    /// Server time after which the goal is abandoned.
    until: i32,
    /// Closest horizontal distance achieved, for progress checks.
    best_distance: f32,
    /// Server time of the last meaningful progress toward it.
    progress_at: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RouteGoal {
    origin: [f32; 3],
    /// Index into the nav goals, when the goal came from there.
    goal_index: Option<usize>,
    until: i32,
    best_distance: f32,
    progress_at: i32,
    /// Item utility (or tour value) at pick time, so a hurt or
    /// unarmored bot can abandon a low-value tour goal when a
    /// survival goal becomes worth more.
    utility: f32,
    picked_at: i32,
}

/// Navigation diagnostics for the host debug print and check.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NavDiagnostics {
    pub areas_total: u32,
    pub areas_visited: u32,
    pub travel_mask: u32,
    pub goal_arrivals: u32,
    /// A parsed graph is loaded.
    pub loaded: bool,
    /// Routing is actively steering (loaded and not no-nav).
    pub routing: bool,
    pub goal_origin: [f32; 3],
    pub waypoint: [f32; 3],
    pub route_step: u32,
    pub route_steps: u32,
}

/// Combat counters for the host debug print and eval. Fire
/// commands are attack intents issued with a same-frame visible
/// enemy (line of sight established by `pick_enemy`); they are
/// not shots the game necessarily discharged, which only the
/// ledger's ammunition deltas can prove.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CombatDiagnostics {
    pub fire_cmds: u32,
    pub fire_los_cmds: u32,
    /// Fire commands by post-aim error at the gate, degrees:
    /// at most 2, at most 5, over 5 (splash/shotgun budgets).
    pub aim_le2: u32,
    pub aim_le5: u32,
    pub aim_gt5: u32,
    /// Frames an in-range, loaded enemy was not fired on solely
    /// because post-aim error exceeded the weapon budget.
    pub blocked_aim: u32,
    /// Completed weapon switches observed in snapshots.
    pub switches_completed: u32,
}

/// Per-frame decision trace for the event scrubber (debug only,
/// never feeds decisions). blocked: 0 none/fire, 1 switching,
/// 2 no ammo, 3 out of range, 4 aim budget, 5 no visible enemy,
/// 6 dead/inactive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameDiagnostics {
    pub target_client: i32,
    pub target_range: f32,
    pub aim_error_deg: f32,
    pub los: bool,
    pub fire: bool,
    pub blocked: i32,
    pub desired_weapon: i32,
}
impl Default for FrameDiagnostics {
    fn default() -> Self {
        Self {
            target_client: -1,
            target_range: -1.0,
            aim_error_deg: -1.0,
            los: false,
            fire: false,
            blocked: 6,
            desired_weapon: 0,
        }
    }
}

/// Internal-state snapshot for the event scrubber (debug only).
/// goal_kind: 0 none, 1 item, 2 pursuit, 3 roam.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StateSnapshot {
    pub goal_kind: i32,
    pub goal_entity: i32,
    pub goal_origin: [f32; 3],
    pub goal_until: i32,
    pub route_goal_origin: [f32; 3],
    pub route_until: i32,
    pub route_repath_at: i32,
    pub target_client: i32,
    pub target_last_seen: i32,
    pub aim: [f32; 2],
    pub aim_error: [f32; 2],
    pub desired_until: i32,
    pub next_switch_at: i32,
    pub anchor_origin: [f32; 3],
    pub anchor_at: i32,
    pub stuck_count: u32,
    pub recovery_until: i32,
    pub recovery_yaw: f32,
    pub recovery_back: bool,
    pub blacklist_count: u32,
    pub roam_yaw: f32,
    pub roam_pitch: f32,
    pub roam_until: i32,
    pub current_area: i32,
    pub visited_count: u32,
    pub decisions: u64,
    pub rng_lo: u32,
}

/// What one `load_map` call produced, for the host debug print.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavLoad {
    pub loaded: bool,
    pub areas: u32,
    pub goals: u32,
    /// `Some(true/false)` when an expected BSP checksum was
    /// supplied; mismatch is a warning, never a gate.
    pub checksum_match: Option<bool>,
}

/// The bot. State is seeded and deterministic: no wall clock, no
/// engine randomness, no iteration order surprises.
#[derive(Clone, Debug, PartialEq)]
pub struct Cbot {
    seed: u64,
    rng: u64,
    decisions: u64,
    fault: Fault,
    /// Parsed AAS graph plus entity-lump goals for the current
    /// map, when the host offered a valid file.
    nav: Option<Nav>,
    /// Distinct AAS areas entered since reset, for coverage
    /// diagnostics. Recorded even under the no-nav fault, so the
    /// fallback leg is scored by the same point-to-area lookup.
    visited: Vec<bool>,
    visited_count: u32,
    current_area: i32,
    /// Bitmask of travel types actually followed, by type number.
    travel_mask: u32,
    /// Routed goals reached since reset.
    goal_arrivals: u32,
    /// Current route: reachability steps and the step being
    /// followed, plus the goal they serve.
    route: Vec<Reach>,
    route_step: usize,
    route_waypoint: [f32; 3],
    route_goal: Option<RouteGoal>,
    route_repath_at: i32,
    /// Map goals that proved unreachable recently (origin, until).
    nav_blacklist: [([f32; 3], i32); 8],
    nav_blacklist_next: usize,
    goal: Option<Goal>,
    /// Recently abandoned item entities and when they may be
    /// chosen again, so an unreachable visible item cannot wedge
    /// the bot in a re-pick loop.
    blacklist: [(i32, i32); 8],
    blacklist_next: usize,
    roam_yaw: f32,
    roam_pitch: f32,
    roam_until: i32,
    /// Enemy client number being fought or pursued, -1 for none.
    last_frame: FrameDiagnostics,
    target_client: i32,
    target_origin: [f32; 3],
    target_seen_at: i32,
    /// Smoothed aim angles the intent carries; `None` until the
    /// first living decision adopts the client's view.
    aim: Option<[f32; 3]>,
    aim_error: [f32; 2],
    aim_error_until: i32,
    strafe_sign: f32,
    strafe_until: i32,
    /// Stuck detection anchor: where the bot was, and when.
    anchor_origin: [f32; 3],
    anchor_at: i32,
    stuck_count: u32,
    recovery_until: i32,
    recovery_yaw: f32,
    recovery_back: bool,
    jump_until: i32,
    next_jump_at: i32,
    next_weapon_switch_at: i32,
    /// Desired weapon latched until the snapshot weapon matches
    /// it or the latch times out. Without the latch the intent
    /// blips to the preferred weapon for one frame, then back to
    /// the still-current weapon, cancelling the switch before
    /// the game completes it (eval, 2026-12-24).
    desired_weapon: i32,
    desired_until: i32,
    combat: CombatDiagnostics,
    last_server_time: i32,
}

impl Cbot {
    pub fn new(seed: u64) -> Self {
        let mut bot = Self {
            seed,
            rng: 0,
            decisions: 0,
            fault: Fault::None,
            nav: None,
            visited: Vec::new(),
            visited_count: 0,
            current_area: 0,
            travel_mask: 0,
            goal_arrivals: 0,
            route: Vec::new(),
            route_step: 0,
            route_waypoint: [0.0; 3],
            route_goal: None,
            route_repath_at: 0,
            nav_blacklist: [([0.0; 3], 0); 8],
            nav_blacklist_next: 0,
            goal: None,
            blacklist: [(-1, 0); 8],
            blacklist_next: 0,
            roam_yaw: 0.0,
            roam_pitch: 0.0,
            roam_until: 0,
            last_frame: FrameDiagnostics::default(),
            target_client: -1,
            target_origin: [0.0; 3],
            target_seen_at: i32::MIN / 2,
            aim: None,
            aim_error: [0.0; 2],
            aim_error_until: 0,
            strafe_sign: 1.0,
            strafe_until: 0,
            anchor_origin: [0.0; 3],
            anchor_at: 0,
            stuck_count: 0,
            recovery_until: 0,
            recovery_yaw: 0.0,
            recovery_back: false,
            jump_until: 0,
            next_jump_at: 0,
            next_weapon_switch_at: 0,
            desired_weapon: weapon::NONE,
            desired_until: 0,
            combat: CombatDiagnostics::default(),
            last_server_time: 0,
        };
        bot.reset(seed);
        bot
    }

    /// Starts over from `seed`: same seed, same decisions. The
    /// harness fault survives a reset; the host sets it per frame.
    pub fn reset(&mut self, seed: u64) {
        self.seed = seed;
        // SplitMix64 state; zero is a fine state, the increment
        // below moves it before the first draw.
        self.rng = seed;
        self.decisions = 0;
        // Map data survives a seed reset; coverage and route
        // state do not. A map change goes through load_map.
        self.visited = alloc::vec![false; self.nav.as_ref().map_or(0, |nav| nav.area_count())];
        self.visited_count = 0;
        self.travel_mask = 0;
        self.goal_arrivals = 0;
        self.route.clear();
        self.route_step = 0;
        self.route_goal = None;
        self.route_repath_at = 0;
        self.nav_blacklist = [([0.0; 3], 0); 8];
        self.nav_blacklist_next = 0;
        self.goal = None;
        self.blacklist = [(-1, 0); 8];
        self.blacklist_next = 0;
        self.roam_yaw = self.range_f32(-180.0, 180.0);
        self.roam_pitch = self.range_f32(-16.0, 10.0);
        self.roam_until = 0;
        self.target_client = -1;
        self.target_seen_at = i32::MIN / 2;
        self.aim = None;
        self.aim_error = [0.0; 2];
        self.aim_error_until = 0;
        self.strafe_sign = if self.next_u64() & 1 == 0 { 1.0 } else { -1.0 };
        self.strafe_until = 0;
        self.anchor_at = 0;
        self.stuck_count = 0;
        self.recovery_until = 0;
        self.jump_until = 0;
        self.next_jump_at = 0;
        self.next_weapon_switch_at = 0;
        self.desired_weapon = weapon::NONE;
        self.desired_until = 0;
        self.combat = CombatDiagnostics::default();
        self.last_server_time = 0;
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// Decisions made since the last reset, counting refusals.
    pub fn decisions(&self) -> u64 {
        self.decisions
    }

    pub fn nav_offered(&self) -> bool {
        self.nav.is_some()
    }

    pub fn nav_diagnostics(&self) -> NavDiagnostics {
        NavDiagnostics {
            areas_total: self.nav.as_ref().map_or(0, |nav| nav.area_count() as u32),
            areas_visited: self.visited_count,
            travel_mask: self.travel_mask,
            goal_arrivals: self.goal_arrivals,
            loaded: self.nav.is_some(),
            routing: self.nav.is_some() && self.fault != Fault::NoNav,
            goal_origin: self.route_goal.map_or([0.0; 3], |goal| goal.origin),
            waypoint: self.route_waypoint,
            route_step: self.route_step as u32,
            route_steps: self.route.len() as u32,
        }
    }

    pub fn combat_diagnostics(&self) -> CombatDiagnostics {
        self.combat
    }

    pub fn frame_diagnostics(&self) -> FrameDiagnostics {
        self.last_frame
    }

    pub fn state_snapshot(&self) -> StateSnapshot {
        StateSnapshot {
            goal_kind: match self.goal.map(|g| g.kind) {
                None => 0,
                Some(GoalKind::Item) => 1,
                Some(GoalKind::Pursuit) => 2,
                Some(GoalKind::Roam) => 3,
            },
            goal_entity: self.goal.map_or(-1, |g| g.entity),
            goal_origin: self.goal.map_or([0.0; 3], |g| g.origin),
            goal_until: self.goal.map_or(0, |g| g.until),
            route_goal_origin: self.route_goal.map_or([0.0; 3], |g| g.origin),
            route_until: self.route_goal.map_or(0, |g| g.until),
            route_repath_at: self.route_repath_at,
            target_client: self.target_client,
            target_last_seen: self.target_seen_at,
            aim: self.aim.map_or([0.0; 2], |a| [a[0], a[1]]),
            aim_error: self.aim_error,
            desired_until: self.desired_until,
            next_switch_at: self.next_weapon_switch_at,
            anchor_origin: self.anchor_origin,
            anchor_at: self.anchor_at,
            stuck_count: self.stuck_count,
            recovery_until: self.recovery_until,
            recovery_yaw: self.recovery_yaw,
            recovery_back: self.recovery_back,
            blacklist_count: self.blacklist.iter().filter(|(e, _)| *e >= 0).count() as u32
                + self
                    .nav_blacklist
                    .iter()
                    .filter(|(_, until)| *until > self.last_server_time)
                    .count() as u32,
            roam_yaw: self.roam_yaw,
            roam_pitch: self.roam_pitch,
            roam_until: self.roam_until,
            current_area: self.current_area,
            visited_count: self.visited_count,
            decisions: self.decisions,
            rng_lo: self.rng as u32,
        }
    }

    pub fn set_fault(&mut self, fault: Fault) {
        self.fault = fault;
    }

    pub fn fault(&self) -> Fault {
        self.fault
    }

    /// Offers one map's navigation data. `aas` is `None` when the
    /// file is missing or withheld; an unparseable file is treated
    /// the same. Either way slice 1 steering remains. A checksum
    /// mismatch against `expected_checksum` (0 = unknown) is
    /// reported in the result, not gated on.
    pub fn load_map(
        &mut self,
        aas: Option<&[u8]>,
        entity_lump: &[u8],
        expected_checksum: i32,
    ) -> NavLoad {
        self.nav = aas.and_then(|bytes| Nav::parse(bytes, entity_lump));
        self.visited = alloc::vec![false; self.nav.as_ref().map_or(0, |nav| nav.area_count())];
        self.visited_count = 0;
        self.travel_mask = 0;
        self.goal_arrivals = 0;
        self.route.clear();
        self.route_step = 0;
        self.route_goal = None;
        self.route_repath_at = 0;
        match &self.nav {
            Some(nav) => NavLoad {
                loaded: true,
                areas: nav.area_count() as u32,
                goals: nav.goals.len() as u32,
                checksum_match: if expected_checksum != 0 {
                    Some(nav.bsp_checksum == expected_checksum)
                } else {
                    None
                },
            },
            None => NavLoad::default(),
        }
    }

    /// One draw from the seeded stream (SplitMix64).
    pub fn next_u64(&mut self) -> u64 {
        self.rng = self.rng.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn unit_f32(&mut self) -> f32 {
        // Top 24 bits, exactly representable.
        (self.next_u64() >> 40) as f32 / 16_777_216.0
    }

    fn range_f32(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit_f32()
    }

    fn range_i32(&mut self, lo: i32, hi: i32) -> i32 {
        if hi <= lo {
            return lo;
        }
        lo + (self.next_u64() % (hi - lo) as u64) as i32
    }

    /// Decides one usercmd's intent, or `None` when cbot must not
    /// drive: inactive client, spectating, intermission, or frozen.
    ///
    /// A living player steers toward a visible goal, fights a
    /// visible enemy, or roams. A dead player presses attack to
    /// respawn. Every fact comes from `view` and `world`; nothing
    /// here can see past the snapshot.
    pub fn decide(&mut self, view: &FrameView<'_>, world: &mut dyn World) -> Option<Intent> {
        self.decisions += 1;
        if !view.active || view.config.intermission {
            self.last_frame = FrameDiagnostics::default();
            return None;
        }
        let now = view.server_time;
        let dt_ms = if self.last_server_time == 0 {
            50
        } else {
            (now - self.last_server_time).clamp(0, 250)
        };
        self.last_server_time = now;
        match view.me.pm_type {
            movement::DEAD => {
                self.last_frame = FrameDiagnostics::default();
                self.desired_weapon = weapon::NONE;
                self.goal = None;
                // The route goal does not survive death: respawn
                // re-picks from the spawn point (armor first),
                // instead of trekking back to a stale objective.
                self.route_goal = None;
                self.route.clear();
                self.route_step = 0;
                self.target_client = -1;
                self.aim = Some(view.me.view_angles);
                self.anchor_origin = view.me.origin;
                self.anchor_at = now;
                return Some(Intent {
                    view_angles: view.me.view_angles,
                    buttons: buttons::ATTACK,
                    weapon: view.me.weapon,
                    forward: 0,
                    right: 0,
                    up: 0,
                });
            }
            movement::NORMAL | movement::NOCLIP => {}
            _ => return None,
        }
        if view.me.health <= 0 {
            self.last_frame = FrameDiagnostics::default();
            // Snapshot says dead before pm_type flips; respawn.
            return Some(Intent {
                view_angles: view.me.view_angles,
                buttons: buttons::ATTACK,
                weapon: view.me.weapon,
                forward: 0,
                right: 0,
                up: 0,
            });
        }

        self.record_area(view.me.origin);
        let eye = eye_of(view);
        let enemy = self.pick_enemy(view, world, eye);
        if let Some(enemy) = enemy {
            self.target_client = enemy.client_num;
            self.target_origin = enemy.origin;
            self.target_seen_at = now;
        }

        self.last_frame = FrameDiagnostics {
            target_client: enemy.as_ref().map_or(-1, |e| e.client_num),
            target_range: enemy
                .as_ref()
                .map_or(-1.0, |e| length(sub(e.origin, view.me.origin))),
            los: enemy.is_some(),
            blocked: if enemy.is_some() { 0 } else { 5 },
            ..FrameDiagnostics::default()
        };
        let chosen_weapon = if self.fault == Fault::Blind {
            view.me.weapon
        } else {
            self.choose_weapon(view, enemy.as_ref(), now)
        };

        // Movement direction in world space, and where to look.
        // Hurt and not cornered: break off toward a goal (health
        // utility dominates then) while still looking and firing
        // at the enemy. Trading shots at low health is how the
        // instrument spends its life dead instead of driving.
        let enemy_range = enemy
            .as_ref()
            .map(|e| length(sub(e.origin, view.me.origin)));
        let cornered = enemy_range.is_some_and(|d| d < 180.0);
        // A visible enemy inside fighting range takes over
        // movement: strafe and hold the weapon's range instead
        // of touring through the fight on a route. Hurt bots
        // break off toward goals (health utility dominates)
        // while still looking and firing; far enemies are shot
        // at on the move without abandoning the route.
        let (move_dir, look, up_override) = if let Some(enemy) = enemy.as_ref() {
            let outgunned = matches!(
                enemy.weapon,
                weapon::ROCKET_LAUNCHER | weapon::LIGHTNING | weapon::RAILGUN | weapon::PLASMAGUN
            ) && matches!(chosen_weapon, weapon::MACHINEGUN | weapon::SHOTGUN)
                && view.me.armor == 0
                && view.me.health < 110;
            let effective = view.me.health + view.me.armor;
            if cornered || (effective >= 75 && !outgunned && enemy_range.is_some_and(|d| d < 550.0))
            {
                let (dir, look) = self.combat_motion(view, world, enemy, chosen_weapon, now);
                (dir, look, None)
            } else {
                let (dir, _, up) = self.goal_motion(view, world, now);
                let eye = eye_of(view);
                (
                    dir,
                    angles_to(eye, aim_point(view, enemy, chosen_weapon)),
                    up,
                )
            }
        } else {
            self.goal_motion(view, world, now)
        };
        let look = self.aim_toward(view, look, enemy.as_ref(), chosen_weapon, now, dt_ms);
        // Fire is decided on the post-aim intent angles this
        // command actually carries, not last frame's aim.
        let firing = enemy.as_ref().is_some_and(|e| {
            self.fault != Fault::Blind && self.fire_gate(view, e, chosen_weapon, look)
        });
        self.last_frame.fire = firing && self.fault != Fault::Still;
        self.last_frame.desired_weapon = self.desired_weapon;

        let (forward, right, up) = if self.fault == Fault::Still {
            (0, 0, 0)
        } else {
            let (forward, right, jump_up) = move_axes(move_dir, look[1], self.jump_until > now);
            (forward, right, up_override.unwrap_or(jump_up))
        };
        Some(Intent {
            view_angles: look,
            buttons: if firing && self.fault != Fault::Still {
                buttons::ATTACK
            } else {
                0
            },
            weapon: if self.fault == Fault::Blind {
                view.me.weapon
            } else {
                chosen_weapon
            },
            forward,
            right,
            up,
        })
    }

    /// The visible enemy worth fighting: snapshot players other
    /// than the bot, not dead or undrawn, passing both the PVS
    /// test and a shot-mask sweep. Free-for-all is the scope: the
    /// snapshot carries no teammate marker this crate may read, so
    /// in a team game every other player reads as an enemy.
    fn pick_enemy(
        &mut self,
        view: &FrameView<'_>,
        world: &mut dyn World,
        eye: [f32; 3],
    ) -> Option<EntityView> {
        let mut best: Option<(f32, EntityView)> = None;
        for entity in view.entities {
            if entity.entity_type != entity_type::PLAYER
                || entity.client_num < 0
                || entity.client_num == view.me.client_num
                || entity.flags & (entity_flags::DEAD | entity_flags::NO_DRAW) != 0
            {
                continue;
            }
            let center = add(entity.origin, [0.0, 0.0, 10.0]);
            let distance = length(sub(center, eye));
            if distance > 2400.0 {
                continue;
            }
            if !world.sees(eye, center) {
                continue;
            }
            let hit = world.sweep(SweepRequest {
                start: eye,
                end: center,
                mins: [0.0; 3],
                maxs: [0.0; 3],
                mask: contents::SHOT,
                skip_entity: view.me.client_num,
            });
            // Clear means the sweep reached the enemy's body, or
            // stopped only inside its bounding box.
            let reached = hit.entity == entity.number
                || hit.fraction >= 1.0
                || hit.fraction * distance >= distance - 28.0;
            if !reached {
                continue;
            }
            // Nearer and more central wins; the current target
            // sticks unless another is clearly better.
            let yaw_to = yaw_of(sub(center, eye));
            let off_axis = angle_diff(yaw_to, view.me.view_angles[1]).abs();
            let mut score = distance + off_axis * 3.0;
            if entity.client_num == self.target_client {
                score -= 340.0;
            }
            if best.as_ref().is_none_or(|(s, _)| score < *s) {
                best = Some((score, *entity));
            }
        }
        best.map(|(_, entity)| entity)
    }

    /// Whether firing this frame is sane: range for the weapon,
    /// ammunition, and post-aim error inside the weapon budget.
    /// Line of sight was established by `pick_enemy` this same
    /// frame, so fire stops the frame sight breaks. Counts the
    /// outcome for the debug summary.
    fn fire_gate(
        &mut self,
        view: &FrameView<'_>,
        enemy: &EntityView,
        chosen_weapon: i32,
        aim: [f32; 3],
    ) -> bool {
        if chosen_weapon != view.me.weapon {
            self.last_frame.blocked = 1;
            return false;
        }
        if !weapon_has_ammo(view, chosen_weapon) {
            self.last_frame.blocked = 2;
            return false;
        }
        let eye = eye_of(view);
        let center = add(enemy.origin, [0.0, 0.0, 10.0]);
        let distance = length(sub(center, eye));
        let (min_range, max_range) = weapon_range(chosen_weapon);
        self.last_frame.target_range = distance;
        if distance < min_range || distance > max_range {
            self.last_frame.blocked = 3;
            return false;
        }
        // Aim error budget by weapon class: hitscan strict,
        // projectile splash looser, shotgun spread loosest.
        // Hitscan budget scales with range: a fixed degree budget
        // is a body-width at 250 units and a clean miss at 600.
        let budget_deg = match chosen_weapon {
            weapon::RAILGUN => (700.0 / distance.max(1.0)).clamp(0.9, 2.2),
            weapon::MACHINEGUN | weapon::CHAINGUN | weapon::LIGHTNING => {
                (820.0 / distance.max(1.0)).clamp(1.1, 3.6)
            }
            weapon::PLASMAGUN => (1100.0 / distance.max(1.0)).clamp(2.0, 5.0),
            weapon::ROCKET_LAUNCHER | weapon::GRENADE_LAUNCHER | weapon::BFG => 6.5,
            weapon::SHOTGUN => 11.0,
            weapon::GAUNTLET => 14.0,
            _ => 4.5,
        };
        // Error is measured against the led aim point the intent
        // is actually tracking, not the snapshot body center:
        // leading a strafing target is correct aim, not error.
        let desired = angles_to(eye, aim_point(view, enemy, chosen_weapon));
        let error = angle_diff(desired[1], aim[1])
            .abs()
            .max((desired[0] - aim[0]).abs());
        self.last_frame.aim_error_deg = error;
        if error > budget_deg {
            self.combat.blocked_aim += 1;
            self.last_frame.blocked = 4;
            return false;
        }
        self.last_frame.blocked = 0;
        self.combat.fire_cmds += 1;
        self.combat.fire_los_cmds += 1;
        if error <= 2.0 {
            self.combat.aim_le2 += 1;
        } else if error <= 5.0 {
            self.combat.aim_le5 += 1;
        } else {
            self.combat.aim_gt5 += 1;
        }
        true
    }

    /// The weapon to carry this frame. A desired switch latches:
    /// intent keeps naming the desired weapon until the snapshot
    /// weapon matches it (switch completed, cooldown starts) or
    /// the latch times out (cooldown before retry). Empty current
    /// weapon switches immediately, cooldown or not.
    fn choose_weapon(&mut self, view: &FrameView<'_>, enemy: Option<&EntityView>, now: i32) -> i32 {
        let current = view.me.weapon;
        if self.desired_weapon != weapon::NONE {
            if current == self.desired_weapon {
                self.desired_weapon = weapon::NONE;
                self.combat.switches_completed += 1;
                self.next_weapon_switch_at = now + 900;
            } else if now > self.desired_until || !weapon_has_ammo(view, self.desired_weapon) {
                self.desired_weapon = weapon::NONE;
                self.next_weapon_switch_at = now + 900;
            } else {
                return self.desired_weapon;
            }
        }
        let distance = enemy.map(|e| length(sub(e.origin, view.me.origin)));
        // Stickiness: a loaded weapon already in its fighting
        // band keeps firing. Range-band preference alone thrashes
        // switches as distance crosses band edges, and every
        // switch is frames of not shooting.
        if let Some(d) = distance
            && weapon_has_ammo(view, current)
            && keep_current_weapon(view, current, d)
        {
            return current;
        }
        let preferred = preferred_weapon(view, distance);
        if preferred == current || preferred == weapon::NONE {
            return current;
        }
        let current_empty = !weapon_has_ammo(view, current);
        if current_empty || now >= self.next_weapon_switch_at {
            self.desired_weapon = preferred;
            self.desired_until = now + 1500;
            return preferred;
        }
        current
    }

    /// Movement and look while an enemy is visible: hold the
    /// weapon's preferred range, strafe with seeded flips, jump
    /// occasionally, look at the led target.
    fn combat_motion(
        &mut self,
        view: &FrameView<'_>,
        world: &mut dyn World,
        enemy: &EntityView,
        chosen_weapon: i32,
        now: i32,
    ) -> ([f32; 3], [f32; 3]) {
        let eye = eye_of(view);
        let center = add(enemy.origin, [0.0, 0.0, 10.0]);
        let distance = length(sub(center, eye));
        let look = angles_to(eye, aim_point(view, enemy, chosen_weapon));

        if now >= self.strafe_until {
            self.strafe_sign = if self.unit_f32() < 0.5 { 1.0 } else { -1.0 };
            self.strafe_until = now + self.range_i32(450, 1000);
        }
        let to_enemy = normalize2(sub(enemy.origin, view.me.origin));
        let side = [
            -to_enemy[1] * self.strafe_sign,
            to_enemy[0] * self.strafe_sign,
            0.0,
        ];
        let preferred = preferred_range(chosen_weapon);
        let radial = if distance > preferred + 70.0 {
            1.0
        } else if distance < preferred - 70.0 {
            -0.9
        } else {
            0.0
        };
        let mut dir = normalize2(add(scale(to_enemy, radial), scale(side, 1.0)));
        dir = self.steer(view, world, dir, now, enemy.origin);
        self.maybe_jump(view, now, true);
        (dir, look)
    }

    /// Movement and look with no visible enemy: serve the current
    /// goal, pick a visible item, pursue a recently seen enemy, or
    /// roam. Look follows movement with a slight downward pitch.
    fn goal_motion(
        &mut self,
        view: &FrameView<'_>,
        world: &mut dyn World,
        now: i32,
    ) -> ([f32; 3], [f32; 3], Option<i8>) {
        if self.nav.is_some()
            && self.fault != Fault::NoNav
            && let Some(motion) = self.nav_motion(view, world, now)
        {
            return motion;
        }
        self.refresh_goal(view, world, now);
        let goal = self.goal.expect("refresh_goal always leaves a goal");
        let to_goal = sub(goal.origin, view.me.origin);
        let distance = length2(to_goal);
        let mut dir = if distance > 1.0 {
            normalize2(to_goal)
        } else {
            yaw_dir(self.roam_yaw)
        };
        if now < self.recovery_until {
            dir = if self.recovery_back {
                scale(yaw_dir(self.recovery_yaw), -1.0)
            } else {
                yaw_dir(self.recovery_yaw)
            };
        }
        let steered = self.steer(view, world, dir, now, goal.origin);
        // Jump for a goal above, or over a low obstacle the probe
        // found, when grounded.
        if goal.origin[2] - view.me.origin[2] > 42.0 && distance < 190.0 {
            self.request_jump(view, now);
        }
        self.maybe_jump(view, now, false);
        // Look toward the goal's height, with a seeded wander so
        // roaming pitch is not a flat line on flat maps.
        let pitch =
            ((-(goal.origin[2] - view.me.origin[2]) * 0.06) + self.roam_pitch).clamp(-38.0, 38.0);
        let look = [pitch, yaw_of(steered), 0.0];
        (steered, look, None)
    }

    fn record_area(&mut self, origin: [f32; 3]) {
        let Some(nav) = &self.nav else { return };
        let area = nav.point_area(origin);
        self.current_area = area;
        if area > 0
            && let Some(slot) = self.visited.get_mut(area as usize)
            && !*slot
        {
            *slot = true;
            self.visited_count += 1;
        }
    }

    /// Routed movement: follow reachability steps toward a map
    /// goal chosen by utility, route cost, and unvisited areas on
    /// the path, so the instrument tours the map instead of
    /// pacing one room. `None` when no route is available this
    /// frame; the caller falls back to slice 1 steering.
    fn nav_motion(
        &mut self,
        view: &FrameView<'_>,
        world: &mut dyn World,
        now: i32,
    ) -> Option<([f32; 3], [f32; 3], Option<i8>)> {
        self.watch_stuck(view, now);
        // Arrival, expiry, and progress checks on the route goal.
        if let Some(mut goal) = self.route_goal {
            let distance = length(sub(goal.origin, view.me.origin));
            if distance < goal.best_distance - 40.0 {
                goal.best_distance = distance;
                goal.progress_at = now;
            }
            if length2(sub(goal.origin, view.me.origin)) < 48.0
                && (goal.origin[2] - view.me.origin[2]).abs() < 80.0
            {
                self.goal_arrivals += 1;
                if let Some(index) = goal.goal_index
                    && let Some(nav) = &mut self.nav
                    && let Some(map_goal) = nav.goals.get_mut(index)
                {
                    // Nominal respawn memory, with a floor
                    // so touring rotates instead of camping
                    // a 5-second weapon cycle.
                    map_goal.available_at = now + map_goal.respawn_ms.max(18_000);
                }
                self.route_goal = None;
                self.route.clear();
                self.route_step = 0;
            } else if now >= goal.until || now - goal.progress_at > 4000 {
                self.nav_blacklist[self.nav_blacklist_next] = (goal.origin, now + 20000);
                self.nav_blacklist_next = (self.nav_blacklist_next + 1) % self.nav_blacklist.len();
                self.route_goal = None;
                self.route.clear();
                self.route_step = 0;
            } else if now - goal.picked_at > 2500
                && goal.utility < 75.0
                && (view.me.health < 55 || view.me.armor < 30)
            {
                // A low-value tour goal picked while healthy does
                // not survive becoming hurt or unarmored: re-pick
                // with survival utility priced in. No blacklist:
                // the goal was not unreachable, just outbid.
                self.route_goal = None;
                self.route.clear();
                self.route_step = 0;
            } else {
                self.route_goal = Some(goal);
            }
        }
        if self.route_goal.is_none() {
            if !self.pick_route(view, now) {
                return None;
            }
            self.route_repath_at = now + 4000;
        } else if now >= self.route_repath_at {
            // Repath to the same goal from wherever we are; picking
            // a fresh goal every few seconds would wander forever
            // and arrive nowhere.
            self.repath_route(view);
            self.route_repath_at = now + 4000;
        }
        let goal = self.route_goal?;
        // Advance past steps whose end we have reached.
        while self.route_step < self.route.len() {
            let step = self.route[self.route_step];
            let to_end = length2(sub(step.end, view.me.origin));
            let area_here = self
                .nav
                .as_ref()
                .map_or(0, |nav| nav.point_area(view.me.origin));
            let passed = dot2(sub(view.me.origin, step.end), sub(step.end, step.start)) > 0.0
                && to_end < 160.0;
            if to_end < 64.0 || area_here == step.area || passed {
                if step.travel >= 0 && step.travel < 32 {
                    self.travel_mask |= 1u32 << step.travel;
                }
                self.route_step += 1;
            } else {
                break;
            }
        }
        let (waypoint, travel) = if self.route_step < self.route.len() {
            let step = self.route[self.route_step];
            // Head for the step start first when it is not yet
            // close: reachability start/end points are where the
            // travel maneuver begins and lands.
            let to_start = length2(sub(step.start, view.me.origin));
            if to_start > 64.0 && length2(sub(step.end, view.me.origin)) > to_start {
                (step.start, nav::travel::WALK)
            } else if step.travel == nav::travel::WALK
                && self.route_step + 1 < self.route.len()
                && length2(sub(step.end, view.me.origin)) < 220.0
            {
                // Corner-cutting lookahead along the route, as
                // botlib's BotAddToTarget does: aim at the next
                // crossing instead of stopping at this one.
                (self.route[self.route_step + 1].start, step.travel)
            } else {
                (step.end, step.travel)
            }
        } else {
            (goal.origin, nav::travel::WALK)
        };
        self.route_waypoint = waypoint;
        let to_waypoint = sub(waypoint, view.me.origin);
        let mut dir = normalize2(to_waypoint);
        if length2(dir) < 0.01 {
            dir = yaw_dir(view.me.view_angles[1]);
        }
        if now < self.recovery_until {
            dir = if self.recovery_back {
                scale(yaw_dir(self.recovery_yaw), -1.0)
            } else {
                yaw_dir(self.recovery_yaw)
            };
        }
        let steered = self.steer(view, world, dir, now, waypoint);
        // Travel-type actions.
        let mut up_override = None;
        match travel {
            nav::travel::JUMP
            | nav::travel::BARRIER_JUMP
            | nav::travel::WATER_JUMP
            | nav::travel::DOUBLE_JUMP
            | nav::travel::RAMP_JUMP
            | nav::travel::STRAFE_JUMP => {
                if length2(to_waypoint) < 150.0 {
                    self.request_jump(view, now);
                }
            }
            nav::travel::CROUCH => {
                // Negative up is crouch in the usercmd.
                up_override = Some(-127);
            }
            nav::travel::SWIM => {
                up_override = Some(if to_waypoint[2] > 24.0 {
                    127
                } else if to_waypoint[2] < -24.0 {
                    -127
                } else {
                    0
                });
            }
            _ => {}
        }
        if goal.origin[2] - view.me.origin[2] > 42.0
            && length2(sub(goal.origin, view.me.origin)) < 190.0
            && travel == nav::travel::WALK
        {
            self.request_jump(view, now);
        }
        self.maybe_jump(view, now, false);
        let pitch = ((-(waypoint[2] - view.me.origin[2]) * 0.06) + self.roam_pitch * 0.4)
            .clamp(-38.0, 38.0);
        let look = [pitch, yaw_of(steered), 0.0];
        Some((steered, look, up_override))
    }

    /// Recomputes the route to the current goal from the current
    /// area. Keeps the old route when no new one exists.
    fn repath_route(&mut self, view: &FrameView<'_>) {
        let (Some(nav), Some(goal)) = (&self.nav, self.route_goal) else {
            return;
        };
        let from = nav.fuzzy_area(view.me.origin);
        let to = nav.fuzzy_area(goal.origin);
        if from <= 0 || to <= 0 {
            return;
        }
        let (cost, parent) = nav.route_from(from);
        if cost.get(to as usize).copied().unwrap_or(u32::MAX) == u32::MAX {
            return;
        }
        let steps = nav.route_steps(&parent, from, to);
        if !steps.is_empty() || self.route.is_empty() {
            self.route = steps;
            self.route_step = 0;
        }
    }

    /// Chooses a routed goal and fills `self.route`. Scoring:
    /// item utility or tour value, plus unvisited areas along the
    /// path (coverage is the instrument's job), minus route time.
    /// A recently seen enemy outranks touring when healthy.
    fn pick_route(&mut self, view: &FrameView<'_>, now: i32) -> bool {
        let Some(nav) = &self.nav else { return false };
        let from = nav.fuzzy_area(view.me.origin);
        if from <= 0 || !nav.has_reachability(from) {
            return false;
        }
        let (cost, parent) = nav.route_from(from);
        // Candidate: (score, origin, goal_index, area, utility)
        type Candidate = (f32, [f32; 3], Option<usize>, i32, f32);
        let mut best: Option<Candidate> = None;
        let mut consider =
            |score: f32, origin: [f32; 3], index: Option<usize>, area: i32, utility: f32| {
                if best.as_ref().is_none_or(|(s, _, _, _, _)| score > *s) {
                    best = Some((score, origin, index, area, utility));
                }
            };
        for (index, map_goal) in nav.goals.iter().enumerate() {
            if map_goal.available_at > now {
                continue;
            }
            if self
                .nav_blacklist
                .iter()
                .any(|&(origin, until)| origin == map_goal.origin && now < until)
            {
                continue;
            }
            let utility = match map_goal.kind {
                MapGoalKind::Item(item) => item_utility(view, item),
                MapGoalKind::Spawn => 45.0,
                MapGoalKind::Roam => 55.0,
            };
            if utility <= 0.0 {
                continue;
            }
            let area = nav.fuzzy_area(map_goal.origin);
            if area <= 0 {
                continue;
            }
            let route_cost = cost.get(area as usize).copied().unwrap_or(u32::MAX);
            if route_cost == u32::MAX {
                continue;
            }
            let steps = nav.route_steps(&parent, from, area);
            let unvisited = steps
                .iter()
                .filter(|step| {
                    !self
                        .visited
                        .get(step.area as usize)
                        .copied()
                        .unwrap_or(true)
                })
                .count() as f32;
            let seconds = route_cost as f32 / 320.0;
            // Objective and coverage scoring: armor, health,
            // weapons and ammo at 0.6 utility (armor still tops
            // the table), unvisited areas along the path priced
            // strongly so routing tours instead of pacing the
            // nearest item loop, route time priced lightly. Pure
            // objective scoring collapsed area coverage below the
            // steering fallback ratio the check asserts.
            let score = utility * 0.6 + unvisited * 24.0 - seconds * 3.0;
            consider(score, map_goal.origin, Some(index), area, utility);
        }
        // Pursuit of a recently seen enemy, routed.
        if self.target_client >= 0 && now - self.target_seen_at < 2200 && view.me.health >= 50 {
            let area = nav.fuzzy_area(self.target_origin);
            if area > 0 && cost.get(area as usize).copied().unwrap_or(u32::MAX) != u32::MAX {
                consider(80.0, self.target_origin, None, area, 80.0);
            }
        }
        let Some((_, origin, goal_index, area, utility)) = best else {
            return false;
        };
        let steps = nav.route_steps(&parent, from, area);
        if steps.is_empty() && length(sub(origin, view.me.origin)) > 120.0 {
            return false;
        }
        // Keep the existing goal identity when repathing to it, so
        // arrival and progress state survive.
        let same = self
            .route_goal
            .is_some_and(|goal| goal.origin == origin && goal.goal_index == goal_index);
        self.route = steps;
        self.route_step = 0;
        if !same {
            self.route_goal = Some(RouteGoal {
                origin,
                goal_index,
                until: now + 20000,
                best_distance: length(sub(origin, view.me.origin)),
                progress_at: now,
                utility,
                picked_at: now,
            });
        }
        true
    }

    /// Keeps `self.goal` valid: tracks a live item goal, abandons
    /// expired or unprogressing goals, and picks the next one.
    fn refresh_goal(&mut self, view: &FrameView<'_>, world: &mut dyn World, now: i32) {
        if let Some(goal) = self.goal {
            let mut goal = goal;
            let mut alive = now < goal.until;
            if goal.kind == GoalKind::Item {
                match view
                    .entities
                    .iter()
                    .find(|e| e.number == goal.entity && e.entity_type == entity_type::ITEM)
                {
                    Some(entity) if entity.flags & entity_flags::NO_DRAW == 0 => {
                        goal.origin = entity.origin;
                    }
                    _ => alive = false,
                }
            }
            let distance = length2(sub(goal.origin, view.me.origin));
            if distance < goal.best_distance - 28.0 {
                goal.best_distance = distance;
                goal.progress_at = now;
            }
            if goal.kind == GoalKind::Item && distance < 42.0 {
                alive = false; // reached; pickup is the game's call
            }
            if alive && goal.kind != GoalKind::Roam && now - goal.progress_at > 2600 {
                // Visible but not getting closer: unreachable from
                // here without navigation. Blacklist and move on.
                if goal.kind == GoalKind::Item {
                    self.blacklist[self.blacklist_next] = (goal.entity, now + 9000);
                    self.blacklist_next = (self.blacklist_next + 1) % self.blacklist.len();
                }
                alive = false;
            }
            self.goal = if alive { Some(goal) } else { None };
        }
        // A roam or pursuit goal yields to a visible item worth
        // taking; an item goal itself is sticky until reached,
        // expired, or proven unreachable.
        if self.goal.is_some_and(|goal| goal.kind == GoalKind::Item) {
            return;
        }
        if self.goal.is_some() && self.pick_item(view, world).is_none() {
            return;
        }
        if let Some(item) = self.pick_item(view, world) {
            self.goal = Some(Goal {
                kind: GoalKind::Item,
                entity: item.number,
                origin: item.origin,
                until: now + 7000,
                best_distance: length2(sub(item.origin, view.me.origin)),
                progress_at: now,
            });
            return;
        }
        if self.target_client >= 0 && now - self.target_seen_at < 2200 {
            self.goal = Some(Goal {
                kind: GoalKind::Pursuit,
                entity: NO_ENTITY,
                origin: self.target_origin,
                until: now + 2400,
                best_distance: length2(sub(self.target_origin, view.me.origin)),
                progress_at: now,
            });
            return;
        }
        if now >= self.roam_until {
            self.roam_yaw = wrap_deg(self.roam_yaw + self.range_f32(-130.0, 130.0));
            self.roam_pitch = self.range_f32(-24.0, 14.0);
            self.roam_until = now + self.range_i32(3200, 6500);
        }
        let origin = add(view.me.origin, scale(yaw_dir(self.roam_yaw), 640.0));
        self.goal = Some(Goal {
            kind: GoalKind::Roam,
            entity: NO_ENTITY,
            origin,
            until: now + self.range_i32(2600, 4600),
            best_distance: 640.0,
            progress_at: now,
        });
    }

    /// The visible item worth walking to, by utility over distance.
    /// Only snapshot items count, only when the map's item table
    /// says the item is present, and only when potentially visible
    /// or close enough that snapshot presence already implies it.
    fn pick_item(&mut self, view: &FrameView<'_>, world: &mut dyn World) -> Option<EntityView> {
        let eye = eye_of(view);
        let mut best: Option<(f32, EntityView)> = None;
        for entity in view.entities {
            if entity.entity_type != entity_type::ITEM || entity.flags & entity_flags::NO_DRAW != 0
            {
                continue;
            }
            let index = entity.model_index;
            if !(1..=48).contains(&index) {
                continue;
            }
            if !view.config.items_present.is_empty() {
                match view.config.items_present.get(index as usize) {
                    Some(b'1') => {}
                    _ => continue,
                }
            }
            if self
                .blacklist
                .iter()
                .any(|&(number, until)| number == entity.number && view.server_time < until)
            {
                continue;
            }
            let utility = item_utility(view, index);
            if utility <= 0.0 {
                continue;
            }
            let distance = length(sub(entity.origin, view.me.origin));
            if distance > 1500.0 {
                continue;
            }
            if distance > 240.0 && !world.sees(eye, entity.origin) {
                continue;
            }
            let score = utility - distance * 0.055;
            if best.as_ref().is_none_or(|(s, _)| score > *s) {
                best = Some((score, *entity));
            }
        }
        // A weak goal beats standing still only when it is near.
        match best {
            Some((score, entity)) if score > -18.0 => Some(entity),
            _ => None,
        }
    }

    /// Wall sliding and stuck recovery around a desired direction.
    /// Probes the player box ahead; on a hit, slides along the
    /// surface, takes a tangent when the slide dies, and asks for
    /// a jump over low obstacles. Stuck detection watches actual
    /// displacement, not intent.
    fn steer(
        &mut self,
        view: &FrameView<'_>,
        world: &mut dyn World,
        desired: [f32; 3],
        now: i32,
        goal_origin: [f32; 3],
    ) -> [f32; 3] {
        self.watch_stuck(view, now);
        if now < self.recovery_until {
            // Recovery direction was chosen when stuck fired; the
            // caller already applied it for goal motion. Combat
            // keeps its strafe; just slide it below.
        }
        let origin = view.me.origin;
        // Ledge guard: grounded, goal not intentionally below or
        // above (ledge step, jump pad), and no ground within a
        // long drop ahead means this direction walks off a cliff.
        // Deflect to the nearest heading that keeps ground.
        let goal_dz = goal_origin[2] - origin[2];
        let goal_horiz = length2(sub(goal_origin, origin));
        let intentional_drop = goal_dz < -140.0 && goal_horiz < 120.0;
        if view.me.ground_entity != NO_ENTITY && !intentional_drop && goal_dz < 70.0 {
            let ground_ahead = |world: &mut dyn World, dir: [f32; 3]| {
                let ahead = add(origin, scale(dir, 64.0));
                let hit = world.sweep(SweepRequest {
                    start: add(ahead, [0.0, 0.0, 24.0]),
                    end: add(ahead, [0.0, 0.0, -96.0]),
                    mins: [-15.0, -15.0, -24.0],
                    maxs: [15.0, 15.0, 32.0],
                    mask: contents::PLAYER_SOLID,
                    skip_entity: view.me.client_num,
                });
                hit.fraction < 0.999 || hit.all_solid
            };
            if !ground_ahead(world, desired) {
                let base_yaw = yaw_of(desired);
                for offset in [50.0, -50.0, 100.0, -100.0, 150.0, -150.0] {
                    let dir = yaw_dir(base_yaw + offset);
                    if ground_ahead(world, dir) {
                        return dir;
                    }
                }
                return scale(desired, -1.0);
            }
        }
        let probe = |world: &mut dyn World, dir: [f32; 3], lift: f32| {
            world.sweep(SweepRequest {
                start: add(origin, [0.0, 0.0, lift]),
                end: add(add(origin, [0.0, 0.0, lift]), scale(dir, 78.0)),
                mins: [-15.0, -15.0, -24.0],
                maxs: [15.0, 15.0, 32.0],
                mask: contents::PLAYER_SOLID,
                skip_entity: view.me.client_num,
            })
        };
        let hit = probe(world, desired, 0.0);
        if hit.fraction >= 0.999 || hit.all_solid {
            return desired;
        }
        // Low obstacle: clear at jump height means jump it.
        if view.me.ground_entity != NO_ENTITY {
            let raised = probe(world, desired, 40.0);
            if raised.fraction >= 0.999 {
                self.request_jump(view, now);
                return desired;
            }
        }
        let normal = [hit.normal[0], hit.normal[1], 0.0];
        let normal_len = length2(normal);
        if normal_len < 0.01 {
            return desired;
        }
        let normal = scale(normal, 1.0 / normal_len);
        let into = dot2(desired, normal);
        let slide = normalize2(sub(desired, scale(normal, into)));
        if length2(slide) > 0.25 && dot2(slide, desired) > -0.2 {
            // Prefer the slide that keeps some goal progress; if
            // the goal is behind the wall, slide either way.
            let _ = goal_origin;
            return slide;
        }
        // Head-on wall: take a tangent, seeded side first, and
        // remember it as the roam heading so the next goal does
        // not immediately re-choose the same wall.
        let tangent_a = [-normal[1], normal[0], 0.0];
        let tangent_b = scale(tangent_a, -1.0);
        let (first, second) = if self.unit_f32() < 0.5 {
            (tangent_a, tangent_b)
        } else {
            (tangent_b, tangent_a)
        };
        for tangent in [first, second] {
            if probe(world, tangent, 0.0).fraction > 0.55 {
                self.roam_yaw = yaw_of(tangent);
                self.roam_until = now + 2600;
                return tangent;
            }
        }
        self.roam_yaw = yaw_of(first);
        first
    }

    /// Displacement-based stuck detection. Intent without progress
    /// for most of a second starts a recovery: jump-strafe first,
    /// then back-off with a seeded turn, then a fresh roam heading.
    /// Teleports and respawns reset the anchor instead of firing.
    fn watch_stuck(&mut self, view: &FrameView<'_>, now: i32) {
        let origin = view.me.origin;
        if self.anchor_at == 0 || length(sub(origin, self.anchor_origin)) > 320.0 {
            self.anchor_origin = origin;
            self.anchor_at = now;
            return;
        }
        if now - self.anchor_at < 750 {
            return;
        }
        let moved = length2(sub(origin, self.anchor_origin));
        self.anchor_origin = origin;
        self.anchor_at = now;
        if moved >= 26.0 {
            self.stuck_count = 0;
            return;
        }
        if view.me.ground_entity == NO_ENTITY {
            return; // airborne against a wall is not stuck yet
        }
        self.stuck_count += 1;
        if self.stuck_count >= 2 {
            // Twice stuck on the same route: the waypoint is
            // unreachable from here whatever the graph says.
            // Blacklist the goal and re-pick instead of cycling
            // recovery against the same wall (tuning DB: route
            // goal [224,192,336] dwelled 537 frames).
            if let Some(goal) = self.route_goal.take() {
                self.nav_blacklist[self.nav_blacklist_next] = (goal.origin, now + 25000);
                self.nav_blacklist_next = (self.nav_blacklist_next + 1) % self.nav_blacklist.len();
                self.route.clear();
                self.route_step = 0;
            }
        }
        let side = if self.unit_f32() < 0.5 { 1.0 } else { -1.0 };
        match self.stuck_count % 3 {
            1 => {
                self.recovery_yaw = wrap_deg(view.me.view_angles[1] + side * 75.0);
                self.recovery_back = false;
                self.recovery_until = now + 520;
                self.request_jump(view, now);
            }
            2 => {
                self.recovery_yaw = wrap_deg(view.me.view_angles[1] + side * 35.0);
                self.recovery_back = true;
                self.recovery_until = now + 620;
            }
            _ => {
                self.roam_yaw =
                    wrap_deg(view.me.view_angles[1] + side * self.range_f32(95.0, 165.0));
                self.roam_until = now + 4200;
                self.recovery_yaw = self.roam_yaw;
                self.recovery_back = false;
                self.recovery_until = now + 900;
                if let Some(goal) = self.goal
                    && goal.kind == GoalKind::Item
                {
                    self.blacklist[self.blacklist_next] = (goal.entity, now + 9000);
                    self.blacklist_next = (self.blacklist_next + 1) % self.blacklist.len();
                }
                self.goal = None;
            }
        }
    }

    fn request_jump(&mut self, view: &FrameView<'_>, now: i32) {
        if view.me.ground_entity != NO_ENTITY && now >= self.next_jump_at {
            self.jump_until = now + 170;
            self.next_jump_at = now + 650;
        }
    }

    /// Occasional seeded jumps: more in combat, rare while roaming,
    /// so the up axis varies like a player's would.
    fn maybe_jump(&mut self, view: &FrameView<'_>, now: i32, combat: bool) {
        if now < self.next_jump_at || view.me.ground_entity == NO_ENTITY {
            return;
        }
        let chance = if combat { 0.30 } else { 0.10 };
        if self.unit_f32() < chance {
            self.jump_until = now + 170;
        }
        self.next_jump_at = now + self.range_i32(900, 2600);
    }

    /// Turns the smoothed aim toward `look` with rate limits, lag,
    /// and a seeded error cone in combat. Roaming aim tracks the
    /// movement heading more loosely.
    fn aim_toward(
        &mut self,
        view: &FrameView<'_>,
        look: [f32; 3],
        enemy: Option<&EntityView>,
        chosen_weapon: i32,
        now: i32,
        dt_ms: i32,
    ) -> [f32; 3] {
        let current = self.aim.unwrap_or(view.me.view_angles);
        let mut desired = look;
        if enemy.is_some() {
            if now >= self.aim_error_until {
                let cone = match chosen_weapon {
                    weapon::RAILGUN => 0.25,
                    weapon::SHOTGUN | weapon::GAUNTLET => 1.2,
                    _ => 0.3,
                };
                self.aim_error = [self.range_f32(-cone, cone), self.range_f32(-cone, cone)];
                self.aim_error_until = now + self.range_i32(220, 420);
            }
            desired[0] += self.aim_error[0];
            desired[1] = wrap_deg(desired[1] + self.aim_error[1]);
        }
        let dt = dt_ms as f32 / 1000.0;
        let yaw_rate = if enemy.is_some() { 900.0 } else { 320.0 };
        let pitch_rate = if enemy.is_some() { 650.0 } else { 220.0 };
        // Lag: close a fraction of the remaining angle, capped by
        // the turn rate. Combat lag is small: at 0.42 the trace DB
        // showed aim error still averaging 8.5 degrees six frames
        // into a target episode, which is most of the fight.
        let lag = if enemy.is_some() { 0.85 } else { 0.32 };
        let yaw_step =
            (angle_diff(desired[1], current[1]) * lag).clamp(-yaw_rate * dt, yaw_rate * dt);
        let pitch_step = ((desired[0] - current[0]) * lag).clamp(-pitch_rate * dt, pitch_rate * dt);
        let aim = [
            (current[0] + pitch_step).clamp(-89.0, 89.0),
            wrap_deg(current[1] + yaw_step),
            0.0,
        ];
        self.aim = Some(aim);
        aim
    }
}

fn eye_of(view: &FrameView<'_>) -> [f32; 3] {
    add(view.me.origin, [0.0, 0.0, view.me.view_height as f32])
}

/// Whether the snapshot says the bot owns a weapon. A zero
/// weapons bitmask with a weapon in hand means the host read the
/// wrong stat index for this guest (the missionpack layout shifts
/// it); the held weapon and the gauntlet are still certainly owned.
fn owns_weapon(view: &FrameView<'_>, weapon: i32) -> bool {
    if !(1..16).contains(&weapon) {
        return false;
    }
    if view.me.weapons & (1 << weapon) != 0 {
        return true;
    }
    view.me.weapons == 0 && (weapon == view.me.weapon || weapon == weapon::GAUNTLET)
}

fn weapon_has_ammo(view: &FrameView<'_>, weapon: i32) -> bool {
    if weapon == weapon::GAUNTLET {
        return owns_weapon(view, weapon::GAUNTLET);
    }
    owns_weapon(view, weapon) && view.me.ammo[weapon as usize] > 0
}

/// Range band a weapon may fire in, units.
fn weapon_range(weapon: i32) -> (f32, f32) {
    match weapon {
        weapon::GAUNTLET => (0.0, 84.0),
        weapon::SHOTGUN => (0.0, 620.0),
        weapon::GRENADE_LAUNCHER => (140.0, 1100.0),
        weapon::ROCKET_LAUNCHER => (150.0, 1800.0),
        weapon::LIGHTNING => (0.0, 760.0),
        weapon::PLASMAGUN => (0.0, 1300.0),
        weapon::BFG => (170.0, 1500.0),
        weapon::GRAPPLING_HOOK => (0.0, 0.0),
        _ => (0.0, 2600.0),
    }
}

/// Range combat movement tries to hold for a weapon.
fn preferred_range(weapon: i32) -> f32 {
    match weapon {
        weapon::GAUNTLET => 42.0,
        weapon::SHOTGUN => 210.0,
        weapon::GRENADE_LAUNCHER => 480.0,
        weapon::ROCKET_LAUNCHER => 400.0,
        weapon::LIGHTNING => 360.0,
        weapon::RAILGUN => 720.0,
        weapon::PLASMAGUN => 340.0,
        weapon::BFG => 520.0,
        _ => 310.0,
    }
}

/// Lead for aim, seconds: projectile flight time plus the
/// snapshot-to-shot latency every weapon pays. Hitscan still
/// needs the latency term: the snapshot body is where the enemy
/// was, and a strafing bot moves ~16 units in 50 ms, which at
/// fighting range is most of its width.
fn lead_seconds(weapon: i32, distance: f32, snapshot_age_ms: i32) -> f32 {
    let latency = 0.02 + snapshot_age_ms.clamp(0, 120) as f32 / 1000.0;
    let speed = match weapon {
        weapon::ROCKET_LAUNCHER => 900.0,
        weapon::GRENADE_LAUNCHER => 700.0,
        weapon::PLASMAGUN => 2000.0,
        weapon::BFG => 2000.0,
        weapon::GAUNTLET => return 0.0,
        _ => return latency,
    };
    (distance / speed + latency).min(0.7)
}

/// Where to aim at an enemy with a weapon: led by its snapshot
/// velocity, splash weapons at the feet of a grounded target so
/// the blast does the work, everything else at the torso.
fn aim_point(view: &FrameView<'_>, enemy: &EntityView, chosen_weapon: i32) -> [f32; 3] {
    let eye = eye_of(view);
    let distance = length(sub(enemy.origin, eye));
    let lead = lead_seconds(chosen_weapon, distance, view.snapshot_age_ms);
    let z = match chosen_weapon {
        weapon::ROCKET_LAUNCHER | weapon::GRENADE_LAUNCHER | weapon::BFG
            if enemy.ground_entity != NO_ENTITY =>
        {
            -16.0
        }
        _ => 8.0,
    };
    add(
        add(enemy.origin, [0.0, 0.0, z]),
        scale(enemy.velocity, lead),
    )
}

/// Whether the current weapon is already good enough at this
/// range that switching costs more shots than it gains.
fn keep_current_weapon(view: &FrameView<'_>, current: i32, distance: f32) -> bool {
    use weapon::*;
    match current {
        LIGHTNING => distance < 740.0,
        ROCKET_LAUNCHER => (170.0..1250.0).contains(&distance),
        PLASMAGUN => distance < 1050.0,
        CHAINGUN => distance < 1100.0,
        SHOTGUN => distance < 340.0,
        RAILGUN => distance > 400.0,
        MACHINEGUN => {
            // The machinegun yields only to a clearly better
            // weapon with real ammunition behind it.
            let lg = weapon_has_ammo(view, LIGHTNING)
                && view.me.ammo[LIGHTNING as usize] >= 20
                && distance < 700.0;
            let rl = weapon_has_ammo(view, ROCKET_LAUNCHER)
                && view.me.ammo[ROCKET_LAUNCHER as usize] >= 3
                && (200.0..950.0).contains(&distance);
            let rail = weapon_has_ammo(view, RAILGUN) && distance > 850.0;
            let sg = weapon_has_ammo(view, SHOTGUN) && distance < 160.0;
            let pg = weapon_has_ammo(view, PLASMAGUN)
                && view.me.ammo[PLASMAGUN as usize] >= 15
                && distance < 520.0;
            !(lg || rl || rail || sg || pg)
        }
        _ => false,
    }
}

/// Best owned weapon with ammunition for a range, or the general
/// carry preference when no enemy is visible.
fn preferred_weapon(view: &FrameView<'_>, distance: Option<f32>) -> i32 {
    use weapon::*;
    let order: &[i32] = match distance {
        Some(d) if d < 110.0 => &[
            SHOTGUN,
            LIGHTNING,
            PLASMAGUN,
            MACHINEGUN,
            CHAINGUN,
            ROCKET_LAUNCHER,
            GAUNTLET,
        ],
        Some(d) if d < 380.0 => &[
            ROCKET_LAUNCHER,
            LIGHTNING,
            PLASMAGUN,
            SHOTGUN,
            BFG,
            CHAINGUN,
            MACHINEGUN,
            GRENADE_LAUNCHER,
            RAILGUN,
        ],
        Some(d) if d < 900.0 => &[
            RAILGUN,
            ROCKET_LAUNCHER,
            LIGHTNING,
            PLASMAGUN,
            BFG,
            CHAINGUN,
            MACHINEGUN,
            GRENADE_LAUNCHER,
            SHOTGUN,
        ],
        Some(_) => &[
            RAILGUN,
            MACHINEGUN,
            CHAINGUN,
            ROCKET_LAUNCHER,
            PLASMAGUN,
            BFG,
            GRENADE_LAUNCHER,
        ],
        None => &[
            ROCKET_LAUNCHER,
            RAILGUN,
            LIGHTNING,
            PLASMAGUN,
            SHOTGUN,
            BFG,
            CHAINGUN,
            MACHINEGUN,
            GRENADE_LAUNCHER,
            GAUNTLET,
        ],
    };
    for &candidate in order {
        if weapon_has_ammo(view, candidate) {
            // Splash weapons at point blank are suicide, not fire
            // discipline; the range band in may_fire also gates.
            if distance.is_some_and(|d| d < 150.0)
                && matches!(candidate, ROCKET_LAUNCHER | GRENADE_LAUNCHER | BFG)
            {
                continue;
            }
            return candidate;
        }
    }
    if weapon_has_ammo(view, GAUNTLET) {
        return GAUNTLET;
    }
    view.me.weapon
}

/// Item index to the weapon it grants, for weapon and ammo items.
/// Indices are the stock item table order the snapshot's
/// `model_index` carries for items.
fn item_weapon(index: i32) -> Option<i32> {
    use weapon::*;
    Some(match index {
        8 => GAUNTLET,
        9 | 18 => SHOTGUN,
        10 | 19 => MACHINEGUN,
        11 | 20 => GRENADE_LAUNCHER,
        12 | 23 => ROCKET_LAUNCHER,
        13 | 22 => LIGHTNING,
        14 | 24 => RAILGUN,
        15 | 21 => PLASMAGUN,
        16 | 25 => BFG,
        17 => GRAPPLING_HOOK,
        37 | 46 => NAILGUN,
        38 | 47 => PROX_LAUNCHER,
        39 | 48 => CHAINGUN,
        _ => return None,
    })
}

fn is_ammo_item(index: i32) -> bool {
    matches!(index, 18..=25 | 37..=39)
}

/// How much walking to this item is worth, before distance. Zero
/// means never: flags, grapple, and items the bot cannot use.
fn item_utility(view: &FrameView<'_>, index: i32) -> f32 {
    let health = view.me.health;
    let armor = view.me.armor;
    match index {
        // Armor shards, combat, body.
        1 => {
            if armor < 100 {
                34.0
            } else {
                6.0
            }
        }
        2 => {
            if armor < 85 {
                125.0 + (85 - armor) as f32 * 0.7
            } else {
                12.0
            }
        }
        3 => {
            if armor < 130 {
                150.0 + (130 - armor) as f32 * 0.55
            } else {
                20.0
            }
        }
        // Health small, medium, large, mega.
        4 => {
            if health < 90 {
                30.0
            } else {
                0.0
            }
        }
        5 => {
            if health < 95 {
                42.0 + (95 - health) as f32 * 0.85
            } else {
                0.0
            }
        }
        6 => {
            if health < 100 {
                // Critical health outranks even a first weapon.
                let critical = if health < 50 { 70.0 } else { 0.0 };
                62.0 + (100 - health) as f32 * 1.05 + critical
            } else {
                8.0
            }
        }
        7 => {
            let critical = if health < 50 { 70.0 } else { 0.0 };
            let base = if health >= 100 { 58.0 } else { 92.0 };
            base + (125 - health).max(0) as f32 * 0.8 + critical
        }
        // Powerups: quad, enviro, haste, invis, regen, flight.
        28 => 130.0,
        29 => 45.0,
        30 => 70.0,
        31 => 65.0,
        32 => 80.0,
        33 => 55.0,
        // Holdables and persistent powerups.
        26 | 27 | 34 | 35 | 36 => 42.0,
        40..=43 => 50.0,
        _ => {
            let Some(granted) = item_weapon(index) else {
                return 0.0;
            };
            if granted == weapon::GRAPPLING_HOOK {
                return 0.0;
            }
            let owned = owns_weapon(view, granted);
            if is_ammo_item(index) {
                if !owned {
                    return 4.0;
                }
                let ammo = view.me.ammo[granted as usize];
                if ammo <= 0 {
                    72.0
                } else if ammo < 12 {
                    48.0
                } else if ammo < 40 {
                    24.0
                } else {
                    5.0
                }
            } else if !owned {
                // A first real weapon changes every later fight;
                // it outranks consumables unless hurt badly.
                match granted {
                    weapon::ROCKET_LAUNCHER | weapon::RAILGUN => 125.0,
                    weapon::LIGHTNING | weapon::PLASMAGUN | weapon::BFG => 115.0,
                    weapon::SHOTGUN => 95.0,
                    weapon::GAUNTLET => 8.0,
                    _ => 96.0,
                }
            } else if view.me.ammo[granted as usize] < 10 {
                52.0
            } else {
                14.0
            }
        }
    }
}

/// World-space desired direction to usercmd axes relative to the
/// look yaw. Forward is along the view, right is strafe.
fn move_axes(dir: [f32; 3], look_yaw: f32, jump: bool) -> (i8, i8, i8) {
    let (sin, cos) = sin_cos_deg(look_yaw);
    // View forward (cos, sin); view right (sin, -cos) in Quake's
    // yaw convention (yaw 0 faces +x, 90 faces +y, right is -y).
    let forward = dir[0] * cos + dir[1] * sin;
    let right = dir[0] * sin - dir[1] * cos;
    (axis(forward), axis(right), if jump { 127 } else { 0 })
}

fn axis(value: f32) -> i8 {
    (value.clamp(-1.0, 1.0) * 127.0) as i8
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot2(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

fn length(a: [f32; 3]) -> f32 {
    sqrt(a[0] * a[0] + a[1] * a[1] + a[2] * a[2])
}

fn length2(a: [f32; 3]) -> f32 {
    sqrt(a[0] * a[0] + a[1] * a[1])
}

/// Deterministic square root for `no_std`: a bit-hack seed plus
/// Newton iterations. Inputs here are squared distances, always
/// finite and non-negative.
fn sqrt(value: f32) -> f32 {
    if value <= 0.0 {
        return 0.0;
    }
    let mut guess = f32::from_bits((value.to_bits() >> 1) + 0x1fc0_0000);
    for _ in 0..4 {
        guess = 0.5 * (guess + value / guess);
    }
    guess
}

fn normalize2(a: [f32; 3]) -> [f32; 3] {
    let len = length2(a);
    if len < 0.001 {
        return [0.0; 3];
    }
    [a[0] / len, a[1] / len, 0.0]
}

fn wrap_deg(mut angle: f32) -> f32 {
    while angle > 180.0 {
        angle -= 360.0;
    }
    while angle <= -180.0 {
        angle += 360.0;
    }
    angle
}

fn angle_diff(a: f32, b: f32) -> f32 {
    wrap_deg(a - b)
}

fn yaw_dir(yaw: f32) -> [f32; 3] {
    let (sin, cos) = sin_cos_deg(yaw);
    [cos, sin, 0.0]
}

fn yaw_of(dir: [f32; 3]) -> f32 {
    atan2_deg(dir[1], dir[0])
}

/// Pitch/yaw in degrees from `eye` to `target`. Quake pitch is
/// positive looking down.
fn angles_to(eye: [f32; 3], target: [f32; 3]) -> [f32; 3] {
    let delta = sub(target, eye);
    let horizontal = length2(delta);
    [
        -atan2_deg(delta[2], horizontal),
        atan2_deg(delta[1], delta[0]),
        0.0,
    ]
}

/// Deterministic sine/cosine for degrees, polynomial on the first
/// quadrant. Accuracy is far beyond aim and steering needs, and
/// the same build always answers the same value.
fn sin_cos_deg(degrees: f32) -> (f32, f32) {
    // Truncating reduction instead of `%`: float remainder lowers to
    // an fmodf host import, which is not a declared seam.
    let turns = (degrees / 360.0) as i32;
    let mut angle = degrees - turns as f32 * 360.0;
    if angle < 0.0 {
        angle += 360.0;
    }
    let quadrant = (angle / 90.0) as i32;
    let within = (angle - quadrant as f32 * 90.0) * (core::f32::consts::PI / 180.0);
    let (s, c) = sin_cos_small(within);
    match quadrant {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

fn sin_cos_small(x: f32) -> (f32, f32) {
    let x2 = x * x;
    let sin = x * (1.0 + x2 * (-1.0 / 6.0 + x2 * (1.0 / 120.0 + x2 * (-1.0 / 5040.0))));
    let cos = 1.0 + x2 * (-0.5 + x2 * (1.0 / 24.0 + x2 * (-1.0 / 720.0 + x2 / 40320.0)));
    (sin, cos)
}

/// Deterministic atan2 in degrees via argument reduction and a
/// rational approximation of atan on [0, 1].
fn atan2_deg(y: f32, x: f32) -> f32 {
    if x == 0.0 && y == 0.0 {
        return 0.0;
    }
    let ax = x.abs();
    let ay = y.abs();
    let (ratio, complement) = if ay <= ax {
        (ay / ax, false)
    } else {
        (ax / ay, true)
    };
    // atan(r) for r in [0, 1]: the Abramowitz-Stegun 4.4.49
    // form, accurate to about 0.005 radians before reduction.
    let atan =
        core::f32::consts::FRAC_PI_4 * ratio - ratio * (ratio - 1.0) * (0.2447 + 0.0663 * ratio);
    let mut degrees = atan * (180.0 / core::f32::consts::PI);
    if complement {
        degrees = 90.0 - degrees;
    }
    if x < 0.0 {
        degrees = 180.0 - degrees;
    }
    if y < 0.0 {
        degrees = -degrees;
    }
    degrees
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// Open field, everything visible.
    struct OpenWorld;

    impl World for OpenWorld {
        fn sweep(&mut self, request: SweepRequest) -> SweepHit {
            ground_hit(&request).unwrap_or_else(|| SweepHit::clear(request.end))
        }

        fn sees(&mut self, _eye: [f32; 3], _target: [f32; 3]) -> bool {
            true
        }
    }

    /// A wall plane at x = `wall_x` spanning all y/z, plus optional
    /// blindness. Sweeps that cross it stop there with a -x normal;
    /// point sweeps report the world, box sweeps likewise.
    struct WallWorld {
        wall_x: f32,
        blind: bool,
    }

    /// Downward sweeps (the ledge guard's ground probe) hit a
    /// ground plane at z=40, the test player's feet.
    fn ground_hit(request: &SweepRequest) -> Option<SweepHit> {
        if request.end[2] >= request.start[2] - 50.0 {
            return None;
        }
        Some(SweepHit {
            fraction: 0.2,
            end: request.end,
            normal: [0.0, 0.0, 1.0],
            contents: contents::SOLID,
            surface_flags: 0,
            entity: WORLD_ENTITY,
            all_solid: false,
            start_solid: false,
        })
    }

    impl World for WallWorld {
        fn sweep(&mut self, request: SweepRequest) -> SweepHit {
            if let Some(hit) = ground_hit(&request) {
                return hit;
            }
            let reach = request.maxs[0];
            let start = request.start[0] + reach;
            let end = request.end[0] + reach;
            if start < self.wall_x && end >= self.wall_x {
                let fraction = (self.wall_x - start) / (end - start);
                return SweepHit {
                    fraction,
                    end: [
                        request.start[0] + fraction * (request.end[0] - request.start[0]),
                        request.start[1] + fraction * (request.end[1] - request.start[1]),
                        request.start[2],
                    ],
                    normal: [-1.0, 0.0, 0.0],
                    contents: contents::SOLID,
                    surface_flags: 0,
                    entity: WORLD_ENTITY,
                    all_solid: false,
                    start_solid: false,
                };
            }
            SweepHit::clear(request.end)
        }

        fn sees(&mut self, eye: [f32; 3], target: [f32; 3]) -> bool {
            !self.blind && (eye[0] < self.wall_x) == (target[0] < self.wall_x)
        }
    }

    fn player() -> PlayerView {
        let mut me = PlayerView {
            client_num: 3,
            origin: [0.0, 0.0, 64.0],
            view_angles: [0.0, 0.0, 0.0],
            health: 100,
            armor: 0,
            weapon: weapon::MACHINEGUN,
            weapons: (1 << weapon::GAUNTLET) | (1 << weapon::MACHINEGUN),
            pm_type: movement::NORMAL,
            ground_entity: WORLD_ENTITY,
            view_height: 26,
            ..PlayerView::default()
        };
        me.ammo[weapon::MACHINEGUN as usize] = 100;
        me.ammo[weapon::GAUNTLET as usize] = -1;
        me
    }

    fn view<'a>(me: PlayerView, entities: &'a [EntityView], now: i32) -> FrameView<'a> {
        FrameView {
            active: true,
            server_time: now,
            snapshot_time: now - 50,
            snapshot_age_ms: 50,
            map_name: b"aggressor",
            server_id: 7,
            me,
            entities,
            config: ConfigView::default(),
        }
    }

    fn item(number: i32, index: i32, origin: [f32; 3]) -> EntityView {
        EntityView {
            number,
            entity_type: entity_type::ITEM,
            origin,
            model_index: index,
            ..EntityView::default()
        }
    }

    fn enemy(client: i32, origin: [f32; 3]) -> EntityView {
        EntityView {
            number: client,
            entity_type: entity_type::PLAYER,
            origin,
            client_num: client,
            solid: 15 | (24 << 8) | (64 << 16),
            weapon: weapon::MACHINEGUN,
            ..EntityView::default()
        }
    }

    #[test]
    fn steers_toward_a_visible_item() {
        // Rocket launcher straight ahead at +x; the bot faces +x
        // and should run forward toward it.
        let entities = [item(40, 12, [420.0, 0.0, 64.0])];
        let mut bot = Cbot::new(1337);
        let intent = bot
            .decide(&view(player(), &entities, 10_000), &mut OpenWorld)
            .expect("intent");
        assert!(intent.forward > 100, "forward {}", intent.forward);
        assert!(intent.right.abs() < 30, "right {}", intent.right);
        assert_eq!(intent.buttons, 0);
    }

    #[test]
    fn hurt_bot_prefers_health_over_a_weapon() {
        let mut me = player();
        me.health = 30;
        // Large health behind-left, rocket ahead: health wins.
        let entities = [
            item(40, 12, [300.0, 0.0, 64.0]),
            item(41, 6, [-260.0, 120.0, 64.0]),
        ];
        let mut bot = Cbot::new(5);
        let mut last = None;
        for step in 0..12 {
            last = bot.decide(&view(me, &entities, 10_000 + step * 50), &mut OpenWorld);
        }
        let intent = last.expect("intent");
        // Looking toward the health means yaw near 155 degrees.
        assert!(
            angle_diff(intent.view_angles[1], 155.0).abs() < 45.0,
            "yaw {}",
            intent.view_angles[1]
        );
    }

    #[test]
    fn wall_slide_turns_movement_along_the_wall() {
        // Goal beyond a wall at x=60, offset in +y. Head-on probe
        // hits; the slide must keep a +y component instead of
        // pressing straight into the wall.
        let entities = [item(40, 12, [420.0, 300.0, 64.0])];
        let mut bot = Cbot::new(9);
        let mut world = WallWorld {
            wall_x: 60.0,
            blind: false,
        };
        let mut intent = None;
        for step in 0..14 {
            intent = bot.decide(&view(player(), &entities, 10_000 + step * 50), &mut world);
        }
        let intent = intent.expect("intent");
        // Facing the slide direction: movement is mostly forward
        // in view space, and the view yaw has turned away from the
        // straight line to the goal (35 degrees) toward +y.
        assert!(intent.forward > 60, "forward {}", intent.forward);
        assert!(
            intent.view_angles[1] > 35.0,
            "yaw {} should slide toward +y",
            intent.view_angles[1]
        );
    }

    #[test]
    fn stuck_detection_recovers_with_a_turn() {
        // No goal entities; roam heading seeded. The bot reports
        // the same origin for over a second while grounded, which
        // must trigger a recovery turn or back-off.
        let mut bot = Cbot::new(21);
        let me = player();
        let first = bot
            .decide(&view(me, &[], 10_000), &mut OpenWorld)
            .expect("intent");
        let mut recovered = false;
        for step in 1..40 {
            let intent = bot
                .decide(&view(me, &[], 10_000 + step * 50), &mut OpenWorld)
                .expect("intent");
            if intent.forward < 0
                || angle_diff(intent.view_angles[1], first.view_angles[1]).abs() > 40.0
                || intent.up > 0
            {
                recovered = true;
            }
        }
        assert!(recovered, "stuck bot never recovered");
    }

    #[test]
    fn unreachable_item_is_blacklisted_not_wedged() {
        // Item visible but the bot never gets closer (origin frozen
        // in the test view). After the progress window the goal
        // must be abandoned for roam or another goal.
        let entities = [item(40, 12, [900.0, 0.0, 64.0])];
        let mut bot = Cbot::new(3);
        let me = player();
        for step in 0..80 {
            bot.decide(&view(me, &entities, 10_000 + step * 50), &mut OpenWorld);
        }
        assert!(
            bot.blacklist.iter().any(|&(n, _)| n == 40),
            "item 40 was never blacklisted"
        );
    }

    #[test]
    fn fires_at_a_visible_enemy_when_aim_settles() {
        let entities = [enemy(1, [420.0, 30.0, 64.0])];
        let mut bot = Cbot::new(77);
        let mut fired = false;
        for step in 0..30 {
            let intent = bot
                .decide(
                    &view(player(), &entities, 10_000 + step * 50),
                    &mut OpenWorld,
                )
                .expect("intent");
            if intent.buttons & buttons::ATTACK != 0 {
                fired = true;
            }
        }
        assert!(fired, "never fired at a visible enemy");
    }

    #[test]
    fn no_fire_without_line_of_sight() {
        // Enemy beyond a wall: PVS says no, sweep says blocked.
        // The bot must not fire, whatever it does about movement.
        let entities = [enemy(1, [420.0, 0.0, 64.0])];
        let mut bot = Cbot::new(77);
        let mut world = WallWorld {
            wall_x: 200.0,
            blind: false,
        };
        for step in 0..30 {
            let intent = bot
                .decide(&view(player(), &entities, 10_000 + step * 50), &mut world)
                .expect("intent");
            assert_eq!(intent.buttons & buttons::ATTACK, 0, "fired through a wall");
        }
    }

    #[test]
    fn blind_fault_never_fires_or_switches() {
        let mut me = player();
        me.weapons |= 1 << weapon::ROCKET_LAUNCHER;
        me.ammo[weapon::ROCKET_LAUNCHER as usize] = 10;
        let entities = [enemy(1, [420.0, 0.0, 64.0])];
        let mut bot = Cbot::new(77);
        bot.set_fault(Fault::Blind);
        for step in 0..30 {
            let intent = bot
                .decide(&view(me, &entities, 10_000 + step * 50), &mut OpenWorld)
                .expect("intent");
            assert_eq!(intent.buttons & buttons::ATTACK, 0);
            assert_eq!(intent.weapon, weapon::MACHINEGUN);
        }
    }

    #[test]
    fn still_fault_emits_no_movement() {
        let entities = [item(40, 12, [420.0, 0.0, 64.0])];
        let mut bot = Cbot::new(77);
        bot.set_fault(Fault::Still);
        let intent = bot
            .decide(&view(player(), &entities, 10_000), &mut OpenWorld)
            .expect("intent");
        assert_eq!((intent.forward, intent.right, intent.up), (0, 0, 0));
        assert_eq!(intent.buttons, 0);
    }

    #[test]
    fn empty_current_weapon_switches_immediately() {
        let mut me = player();
        me.weapon = weapon::ROCKET_LAUNCHER;
        me.weapons |= 1 << weapon::ROCKET_LAUNCHER;
        me.ammo[weapon::ROCKET_LAUNCHER as usize] = 0;
        let entities = [enemy(1, [420.0, 0.0, 64.0])];
        let mut bot = Cbot::new(1);
        let intent = bot
            .decide(&view(me, &entities, 10_000), &mut OpenWorld)
            .expect("intent");
        assert_eq!(intent.weapon, weapon::MACHINEGUN);
        assert_eq!(intent.buttons & buttons::ATTACK, 0, "fired while switching");
    }

    #[test]
    fn zero_weapons_bitmask_still_fires_the_held_weapon() {
        // Host read the wrong stat index for this guest: weapons
        // reads zero while a machinegun is in hand with ammunition.
        let mut me = player();
        me.weapons = 0;
        me.armor = 6; // the bitmask, misread as armor
        let entities = [enemy(1, [420.0, 0.0, 64.0])];
        let mut bot = Cbot::new(77);
        let mut fired = false;
        for step in 0..30 {
            let intent = bot
                .decide(&view(me, &entities, 10_000 + step * 50), &mut OpenWorld)
                .expect("intent");
            assert_eq!(intent.weapon, weapon::MACHINEGUN);
            fired |= intent.buttons & buttons::ATTACK != 0;
        }
        assert!(fired);
    }

    #[test]
    fn picks_shotgun_close_and_rail_far() {
        let mut me = player();
        for w in [weapon::SHOTGUN, weapon::RAILGUN, weapon::ROCKET_LAUNCHER] {
            me.weapons |= 1 << w;
            me.ammo[w as usize] = 10;
        }
        let close = [enemy(1, [90.0, 0.0, 64.0])];
        let mut bot = Cbot::new(1);
        let intent = bot
            .decide(&view(me, &close, 10_000), &mut OpenWorld)
            .expect("intent");
        assert_eq!(intent.weapon, weapon::SHOTGUN);

        let far = [enemy(1, [1400.0, 0.0, 64.0])];
        let mut bot = Cbot::new(1);
        let intent = bot
            .decide(&view(me, &far, 10_000), &mut OpenWorld)
            .expect("intent");
        assert_eq!(intent.weapon, weapon::RAILGUN);
    }

    fn armed() -> PlayerView {
        let mut me = player();
        for w in [weapon::SHOTGUN, weapon::ROCKET_LAUNCHER, weapon::RAILGUN] {
            me.weapons |= 1 << w;
            me.ammo[w as usize] = 10;
        }
        me
    }

    #[test]
    fn weapon_latch_persists_until_snapshot_matches() {
        // Regression for the eval defect: intent blipped to the
        // preferred weapon for one frame, then back to the
        // still-current weapon, cancelling every switch.
        let entities = [enemy(1, [500.0, 0.0, 64.0])];
        let mut bot = Cbot::new(1);
        let mut me = armed();
        let first = bot
            .decide(&view(me, &entities, 10_000), &mut OpenWorld)
            .expect("intent");
        let desired = first.weapon;
        assert_ne!(desired, weapon::MACHINEGUN);
        for step in 1..20 {
            let intent = bot
                .decide(&view(me, &entities, 10_000 + step * 50), &mut OpenWorld)
                .expect("intent");
            assert_eq!(intent.weapon, desired, "latch dropped at step {step}");
            assert_eq!(intent.buttons & buttons::ATTACK, 0, "fired while switching");
        }
        // Snapshot catches up: switch completed, counted once,
        // and intent stays on the new weapon.
        me.weapon = desired;
        let intent = bot
            .decide(&view(me, &entities, 11_000), &mut OpenWorld)
            .expect("intent");
        assert_eq!(intent.weapon, desired);
        assert_eq!(bot.combat_diagnostics().switches_completed, 1);
    }

    #[test]
    fn weapon_latch_timeout_releases_with_cooldown() {
        let entities = [enemy(1, [500.0, 0.0, 64.0])];
        let mut bot = Cbot::new(1);
        let me = armed();
        let first = bot
            .decide(&view(me, &entities, 10_000), &mut OpenWorld)
            .expect("intent");
        assert_ne!(first.weapon, weapon::MACHINEGUN);
        // Snapshot never matches; after the 1500 ms latch the
        // intent returns to the current weapon and stays there
        // through the retry cooldown instead of re-blipping.
        let mut released = false;
        for step in 1..70 {
            let intent = bot
                .decide(&view(me, &entities, 10_000 + step * 50), &mut OpenWorld)
                .expect("intent");
            if step * 50 > 1500 && step * 50 < 2300 {
                assert_eq!(intent.weapon, weapon::MACHINEGUN, "step {step}");
                released = true;
            }
        }
        assert!(released);
        assert_eq!(bot.combat_diagnostics().switches_completed, 0);
    }

    #[test]
    fn empty_weapon_switch_latches_immediately_despite_cooldown() {
        let entities = [enemy(1, [500.0, 0.0, 64.0])];
        let mut bot = Cbot::new(1);
        let mut me = armed();
        // Complete a switch to start the cooldown.
        let first = bot
            .decide(&view(me, &entities, 10_000), &mut OpenWorld)
            .expect("intent");
        me.weapon = first.weapon;
        bot.decide(&view(me, &entities, 10_050), &mut OpenWorld);
        // Current weapon empties inside the cooldown: switch now.
        me.ammo[me.weapon as usize] = 0;
        let intent = bot
            .decide(&view(me, &entities, 10_100), &mut OpenWorld)
            .expect("intent");
        assert_ne!(intent.weapon, me.weapon);
        let again = bot
            .decide(&view(me, &entities, 10_150), &mut OpenWorld)
            .expect("intent");
        assert_eq!(again.weapon, intent.weapon, "empty switch did not latch");
    }

    #[test]
    fn fire_gate_uses_post_aim_angles_and_hitscan_budget() {
        // Enemy 20 degrees off the starting view. Pre-aim error
        // exceeds the machinegun budget; as aim_toward settles,
        // fire must start only once post-aim error is inside
        // budget, and every fire command is counted with LOS.
        let entities = [enemy(1, [400.0, 145.0, 64.0])];
        let mut bot = Cbot::new(77);
        let me = player();
        let mut first_fire_step = None;
        for step in 0..40 {
            let intent = bot
                .decide(&view(me, &entities, 10_000 + step * 50), &mut OpenWorld)
                .expect("intent");
            if intent.buttons & buttons::ATTACK != 0 && first_fire_step.is_none() {
                first_fire_step = Some(step);
                let desired_yaw =
                    yaw_of(sub([400.0, 145.0, 74.0], eye_of(&view(me, &entities, 0))));
                assert!(
                    angle_diff(desired_yaw, intent.view_angles[1]).abs() <= 3.0,
                    "fired at post-aim error {} deg",
                    angle_diff(desired_yaw, intent.view_angles[1]).abs()
                );
            }
        }
        assert!(first_fire_step.is_some(), "never fired after aim settled");
        let combat = bot.combat_diagnostics();
        assert!(combat.fire_cmds > 0);
        assert_eq!(combat.fire_cmds, combat.fire_los_cmds);
        assert_eq!(
            combat.fire_cmds,
            combat.aim_le2 + combat.aim_le5 + combat.aim_gt5
        );
        assert!(combat.blocked_aim > 0, "aim budget never blocked");
    }

    #[test]
    fn dead_player_asks_to_respawn() {
        let mut me = player();
        me.pm_type = movement::DEAD;
        me.health = 0;
        let mut bot = Cbot::new(1);
        let intent = bot
            .decide(&view(me, &[], 10_000), &mut OpenWorld)
            .expect("respawn intent");
        assert_eq!(intent.buttons, buttons::ATTACK);
        assert_eq!((intent.forward, intent.right, intent.up), (0, 0, 0));
    }

    #[test]
    fn spectator_intermission_and_frozen_players_are_not_driven() {
        let mut bot = Cbot::new(1);
        for pm_type in [
            movement::SPECTATOR,
            movement::FREEZE,
            movement::INTERMISSION,
            movement::SP_INTERMISSION,
        ] {
            let mut me = player();
            me.pm_type = pm_type;
            assert_eq!(bot.decide(&view(me, &[], 10_000), &mut OpenWorld), None);
        }
    }

    #[test]
    fn inactive_and_intermission_views_are_refused() {
        let mut bot = Cbot::new(1);
        let mut inactive = view(player(), &[], 10_000);
        inactive.active = false;
        assert_eq!(bot.decide(&inactive, &mut OpenWorld), None);
        let mut intermission = view(player(), &[], 10_000);
        intermission.config.intermission = true;
        assert_eq!(bot.decide(&intermission, &mut OpenWorld), None);
    }

    #[test]
    fn same_seed_same_decisions() {
        let entities = [
            item(40, 12, [420.0, 100.0, 64.0]),
            enemy(1, [600.0, -80.0, 64.0]),
        ];
        let run = |seed: u64| -> Vec<Intent> {
            let mut bot = Cbot::new(seed);
            let mut me = player();
            let mut intents = Vec::new();
            for step in 0..60 {
                // Walk the view origin forward so steering and
                // stuck logic see motion.
                me.origin[0] += 9.0;
                me.origin[1] += 2.0;
                let intent = bot
                    .decide(&view(me, &entities, 10_000 + step * 50), &mut OpenWorld)
                    .expect("intent");
                me.view_angles = intent.view_angles;
                intents.push(intent);
            }
            intents
        };
        assert_eq!(run(4242), run(4242));
        assert_ne!(run(4242), run(4243));
    }

    #[test]
    fn seeded_stream_repeats_after_reset() {
        let mut bot = Cbot::new(42);
        let first: [u64; 4] = core::array::from_fn(|_| bot.next_u64());
        bot.reset(42);
        let second: [u64; 4] = core::array::from_fn(|_| bot.next_u64());
        assert_eq!(first, second);
        bot.reset(43);
        assert_ne!(first[0], bot.next_u64());
    }

    #[test]
    fn load_map_records_whether_navigation_was_offered() {
        let mut bot = Cbot::new(1);
        assert!(!bot.load_map(None, b"{ }", 0).loaded);
        assert!(!bot.nav_offered());
        // Garbage bytes are missing navigation, not a panic.
        assert!(!bot.load_map(Some(b"aas"), b"{ }", 0).loaded);
        assert!(!bot.nav_offered());
    }

    #[test]
    fn trig_helpers_are_accurate_enough() {
        for degrees in [-179.0, -90.0, -45.0, 0.0, 30.0, 90.0, 135.0, 179.0] {
            let (sin, cos) = sin_cos_deg(degrees);
            assert!(
                (sin * sin + cos * cos - 1.0).abs() < 0.001,
                "unit {degrees}"
            );
            let dir = yaw_dir(degrees);
            assert!(
                angle_diff(yaw_of(dir), degrees).abs() < 0.2,
                "yaw round trip {degrees}: {}",
                yaw_of(dir)
            );
        }
    }
}
