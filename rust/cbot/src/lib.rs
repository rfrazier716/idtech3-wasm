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
//! Slice 1a is inert on purpose: an active, living player holds the
//! current view angles and asks for no movement, which proves the
//! injection seam before steering behavior fills it. A dead player
//! asks to respawn. Steering, combat, and navigation arrive in later
//! slices behind this same interface.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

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

/// The bot. State is seeded and deterministic: no wall clock, no
/// engine randomness, no iteration order surprises.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cbot {
    seed: u64,
    rng: u64,
    decisions: u64,
    /// Whether AAS navigation data was offered for the current map.
    /// Slice 1a records the fact only; routing arrives in slice 3.
    nav_offered: bool,
}

impl Cbot {
    pub fn new(seed: u64) -> Self {
        let mut bot = Self {
            seed,
            rng: 0,
            decisions: 0,
            nav_offered: false,
        };
        bot.reset(seed);
        bot
    }

    /// Starts over from `seed`: same seed, same decisions.
    pub fn reset(&mut self, seed: u64) {
        self.seed = seed;
        // SplitMix64 state; zero is a fine state, the increment
        // below moves it before the first draw.
        self.rng = seed;
        self.decisions = 0;
        self.nav_offered = false;
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// Decisions made since the last reset, counting refusals.
    pub fn decisions(&self) -> u64 {
        self.decisions
    }

    pub fn nav_offered(&self) -> bool {
        self.nav_offered
    }

    /// Offers one map's navigation data. Slice 1a stores nothing:
    /// the entity lump is the host's to keep until the parser lands,
    /// and `aas` is `None` when the file is missing or withheld.
    pub fn load_map(&mut self, aas: Option<&[u8]>, entity_lump: &[u8]) {
        let _ = entity_lump;
        self.nav_offered = aas.is_some_and(|bytes| !bytes.is_empty());
    }

    /// One draw from the seeded stream (SplitMix64).
    pub fn next_u64(&mut self) -> u64 {
        self.rng = self.rng.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Decides one usercmd's intent, or `None` when cbot must not
    /// drive: inactive client, spectating, intermission, or frozen.
    ///
    /// Slice 1a behavior is inert. A living player holds the current
    /// view angles with no movement and no buttons, keeping the
    /// current weapon. A dead player presses attack to respawn.
    pub fn decide(&mut self, view: &FrameView<'_>, world: &mut dyn World) -> Option<Intent> {
        let _ = world;
        self.decisions += 1;
        if !view.active {
            return None;
        }
        match view.me.pm_type {
            movement::NORMAL | movement::NOCLIP => Some(Intent {
                view_angles: view.me.view_angles,
                buttons: 0,
                weapon: view.me.weapon,
                forward: 0,
                right: 0,
                up: 0,
            }),
            movement::DEAD => Some(Intent {
                view_angles: view.me.view_angles,
                buttons: buttons::ATTACK,
                weapon: view.me.weapon,
                forward: 0,
                right: 0,
                up: 0,
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct OpenWorld;

    impl World for OpenWorld {
        fn sweep(&mut self, request: SweepRequest) -> SweepHit {
            SweepHit::clear(request.end)
        }

        fn sees(&mut self, _eye: [f32; 3], _target: [f32; 3]) -> bool {
            true
        }
    }

    fn view(pm_type: i32) -> FrameView<'static> {
        FrameView {
            active: true,
            server_time: 10_000,
            snapshot_time: 9_950,
            snapshot_age_ms: 50,
            map_name: b"aggressor",
            server_id: 7,
            me: PlayerView {
                client_num: 3,
                view_angles: [10.0, 90.0, 0.0],
                health: 100,
                weapon: 5,
                pm_type,
                ..PlayerView::default()
            },
            entities: &[],
            config: ConfigView::default(),
        }
    }

    #[test]
    fn living_player_holds_view_and_asks_for_no_movement() {
        let mut bot = Cbot::new(1337);
        let intent = bot
            .decide(&view(movement::NORMAL), &mut OpenWorld)
            .expect("active living player gets an intent");
        assert_eq!(intent.view_angles, [10.0, 90.0, 0.0]);
        assert_eq!(intent.buttons, 0);
        assert_eq!(intent.weapon, 5);
        assert_eq!((intent.forward, intent.right, intent.up), (0, 0, 0));
    }

    #[test]
    fn dead_player_asks_to_respawn() {
        let mut bot = Cbot::new(1337);
        let intent = bot
            .decide(&view(movement::DEAD), &mut OpenWorld)
            .expect("dead player gets a respawn intent");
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
            assert_eq!(bot.decide(&view(pm_type), &mut OpenWorld), None);
        }
    }

    #[test]
    fn inactive_view_is_refused_even_when_alive() {
        let mut bot = Cbot::new(1);
        let mut inactive = view(movement::NORMAL);
        inactive.active = false;
        assert_eq!(bot.decide(&inactive, &mut OpenWorld), None);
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
        bot.load_map(None, b"{ }");
        assert!(!bot.nav_offered());
        bot.load_map(Some(b"aas"), b"{ }");
        assert!(bot.nav_offered());
        bot.reset(1);
        assert!(!bot.nav_offered());
    }
}
